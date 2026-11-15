# audio-match(検証 001:音声照合・ファイル入力)

指示書: [`docs/tasks/001-audio-match-spike.md`](../../docs/tasks/001-audio-match-spike.md)。結果は指示書の「報告」節に書いた。

「流れている音から、ライブラリ内のどの曲の、どの位置が、何%の速度で鳴っているか」を当てる試作(Python)。
本体からは使わない。

## 準備

```
cd spikes/audio-match
# リポジトリは G: にある。仮想環境は WSL 側に作る(/mnt/g 上に作ると遅い。ADR 0002)
export UV_PROJECT_ENVIRONMENT=$HOME/vj-work/.venv
uv sync                     # 依存を入れる(Python 3.10 以上。今回は uv が入れた 3.12.15 で実行)
```

- **ffmpeg は pip の `imageio-ffmpeg` に同梱のバイナリを使う**(Linux 側に ffmpeg がなくてよい、sudo 不要)。
  別の ffmpeg を使うときは環境変数 `FFMPEG` にパスを入れる。
- テンポ・音の高さの変更は Rubber Band(`pylibrb`、R3 エンジン・オフライン処理)。
  残響と歪みは `pedalboard`。どちらも pip で入る。
- 照合は numpy だけで書いてある(BLAS は使わない)。並列で走らせるときは `OMP_NUM_THREADS=1` を推奨。

## 素材と作業フォルダ

**素材(MV・音源)と生成物はリポジトリに入れない。** パスは引数で渡す。素材フォルダには書き込まない。

- 素材フォルダ: 下(再帰)にある動画ファイル(mp4 など)が MV。音声ファイル(mp3/m4a/flac など)が原曲。
  原曲と MV の対応はファイル名で取る(括弧の中・先頭のトラック番号を除いて一致または前方一致、一意のときだけ)。
  対応の取れない MV は MV 自身の音声からテスト音声を作る。
- 作業フォルダ: `library/`(照合データ)、`mixes/`(テスト音声と正解)、`results/`(照合の出力)、
  `scores.md`(採点表)、`reanalysis.md`(再解析の測定)ができる。

## 実行

```
# 1. 照合データ(--exclude で指定した MV はライブラリ外の曲として使う)
uv run python build_library.py /mnt/g/VJMV /home/usamimi/vj-work --exclude BV1Vc436xE4v

# 2. テスト音声(モード A/B/C × 条件 clean/reverb_noise/bass_dist)と正解 JSON
uv run python make_testmix.py /mnt/g/VJMV /home/usamimi/vj-work

# 3. ストリーミング照合(0.5 秒ずつ渡す。方式 A / AB / ABC)
OMP_NUM_THREADS=1 uv run python run_match.py /home/usamimi/vj-work -j 10

# 4. 採点(既定のしきい値 10。掃引表も出す)
uv run python score.py /home/usamimi/vj-work

# 5. 再解析の測定
uv run python reanalyze.py /home/usamimi/vj-work
```

代用素材(合成音、著作物なし)での動作確認:

```
uv run python make_dummy_material.py /home/usamimi/vj-work/dummy-material
uv run python build_library.py /home/usamimi/vj-work/dummy-material /home/usamimi/vj-work/dummy --exclude song_05
uv run python make_testmix.py  /home/usamimi/vj-work/dummy-material /home/usamimi/vj-work/dummy
OMP_NUM_THREADS=1 uv run python run_match.py /home/usamimi/vj-work/dummy -j 10
uv run python score.py /home/usamimi/vj-work/dummy
```

## ファイル

| ファイル | 中身 |
|---|---|
| `common.py` | ffmpeg での読み込み、ピーク抽出(ストリーミング)、ピーク対のハッシュ、照合データの読み書き |
| `matcher.py` | ストリーミング照合器(仮説ごとのハッシュ引き → 切片の度数 → 直線当て)と再解析 |
| `build_library.py` | MV の音声 → 照合データ |
| `make_testmix.py` | 原曲 → 擬似 DJ ミックス(正解つき)、悪条件版。原曲と MV の時刻合わせ |
| `run_match.py` | テスト音声を塊で渡して照合し、時刻ごとの推定を JSONL に書く |
| `score.py` | 採点(判定の決まりはファイル先頭に書いた) |
| `reanalyze.py` | 再解析の精度と所要時間 |
| `make_dummy_material.py` | 動作確認用の合成音素材 |

## 方式の要点

- 16 kHz モノラル、STFT 1024 点・ホップ 128(8 ms)。120 Hz〜5 kHz のスペクトルの局所最大をピークにする。
- ピーク対 (アンカーの対数周波数, 周波数差, 時間差) を 20 ビットのハッシュにする。周波数は 1/3 半音刻み。
- 照合データは原曲の速度の 1 通りだけ。速度や音の高さの違いは、照合時に「仮説」として入力側のピーク対を
  変換してから引く(テンポ α 倍 → 時間差 × α、k 半音 → 対数周波数を 3k ずらす、マスターテンポなし → 両方)。
  - 方式 `A`: テンポ 0.915〜1.085 を 1% 刻み(17 仮説)。格子は試験の速度(±0/3/6%)からわざと半刻みずらしてある
  - 方式 `AB`: `A` × 音の高さ −3〜+3 半音(119 仮説)
  - 方式 `ABC`: `AB` + マスターテンポなしの線(136 仮説)
- 一致の (入力時刻, 原曲時刻) から 切片 = 原曲時刻 − α × 入力時刻 の度数を数え(直近 6 秒)、
  上位の候補に直線を当て直す(直近 15 秒)。傾き = 速度、直線の現在時刻での値 = 位置。
- 確信度 = 直近 6 秒で直線に乗った一致の数。

---

# マイク入力の検証(002)

指示書: [`docs/tasks/002-audio-match-mic.md`](../../docs/tasks/002-audio-match-mic.md)。結果は指示書の「報告」節に書く。

001 のテスト音声を実際にスピーカーで鳴らし、マイクで録って、001 と同じ照合・採点に通す。
**録音は Windows、時刻合わせ・照合・採点は WSL**。

## 流れ

```
(Windows) play_record.py      テスト音声の前後に合図(チャープ)をつけて鳴らし、同時に録音する → 録音.wav + 録音.json
(WSL)     align_recording.py  合図で録音の時刻を正解の時刻に直す → <作業フォルダ>/mixes/<モード>/<条件名>.wav
(WSL)     run_match.py        001 と同じ照合(--conds <条件名>)
(WSL)     score.py            001 と同じ採点。001 の行とマイクの行を並べる
```

## ファイル(002 で足したもの)

| ファイル | 中身 |
|---|---|
| `mic_signal.py` | 鳴らす音の組み立て(合図 + テスト音声)。Windows と WSL の両方で使う。numpy だけに依存 |
| `play_record.py` | (Windows)デバイスの一覧、鳴らしながら録音、録音の記録 JSON |
| `requirements-windows.txt` | Windows 側の仮想環境に入れるもの(numpy, sounddevice, soundfile) |
| `align_recording.py` | (WSL)録音の時刻合わせ。遅れ・時計の速さの違い・直した後の残差を出す |
| `make_sim_recording.py` | (WSL)模擬録音(既知の遅れ・時計の違い・響き・雑音を足したもの)。道具の動作確認用 |

## オーナーにやってもらうこと(Windows の PowerShell)

### 0. 準備(初回だけ。済んでいれば飛ばす)

仮想環境は `G:\vj-work\win-venv` に作ってある(2026-11-15)。作り直すときだけ:

```powershell
& "$env:USERPROFILE\.local\bin\uv.exe" venv G:\vj-work\win-venv --python 3.11
& "$env:USERPROFILE\.local\bin\uv.exe" pip install --python G:\vj-work\win-venv\Scripts\python.exe -r G:\vj\spikes\audio-match\requirements-windows.txt
```

テスト音声は `G:\vj-work\mixes\A\clean.wav`(B・C も同じ形)に置いてある。録音は `G:\vj-work\rec\<ミックス>\` に置く。

以下、毎回この 2 行を先に貼る:

```powershell
$py = "G:\vj-work\win-venv\Scripts\python.exe"
$pr = "G:\vj\spikes\audio-match\play_record.py"
```

### 1. デバイスの番号を確かめる(音は出ない)

```powershell
& $py $pr --list
```

`== Windows WASAPI` の中から、使うマイクの番号を探す(2026-11-15 の時点では `35: マイク (WebCamera)`、
`37: Mic/Inst/Line In 1/2 (Studio 24c)`)。**音は「既定の出力」から出る**。スピーカーが既定の出力になっているか、
Windows のサウンド設定で確かめる(違うときは `--output <番号>` で指定できる)。

### 2. 音量の確認(20 秒だけ鳴らす。約 35 秒)

**音量に注意。** テスト音声はフルスケール近く(最大 0.9)まで入っている。
**最初は Windows の音量を 10〜20% くらいの小さめにし、オーディオインターフェースの出力のつまみも絞って**、少しずつ上げる。
ヘッドホンを耳につけたまま鳴らさない。いちばん最初の 1 回は、念のため音そのものを 20 dB 下げて鳴らす(`--gain-db -20`):

```powershell
& $py $pr G:\vj-work\mixes\A\clean.wav G:\vj-work\rec\A\check_web.wav --input 35 --limit 20 --force --gain-db -20
```

鳴り方を確かめたら、`--gain-db -20` を外して同じコマンドで音量を合わせる(本番の録音は `--gain-db` なしで、音量は Windows とつまみで決める)。

開始前に Enter を待つ(Ctrl+C でやめられる)。終わると「入力の最大 … dBFS」「クリップ」が出る。

- 「小さめ」の目安: 入力の最大が **−30〜−10 dBFS**、クリップ 0
- −40 dBFS より小さいと警告が出る。マイクを近づけるか、音量を少し上げる
- `check_*.wav` は確認用(何度上書きしてもよい)。採点には使わない

### 3. 本番の録音(1 本あたり ミックス A で約 8.5 分、B で約 8 分、C で約 7.5 分)

1 本ごとに次の形で貼る。`<番号>`、`<条件名>`、`<メモ>` を書き換える。

```powershell
& $py $pr G:\vj-work\mixes\A\clean.wav G:\vj-work\rec\A\<条件名>.wav --input <番号> --note "<メモ>"
```

- **条件名**は `mic_<マイク>-<音量>-<距離>-<雑音>-<加工>`(英数字と `-` だけ)
  - マイク: `web`(Web カメラのマイク)/ `int`(ノート PC の内蔵マイク)/ `ext`(オーディオインターフェースにつないだマイク)
  - 音量: `lo`(小さめ。上の目安)/ `hi`(大きめ。マイクが歪むくらい)
  - 距離: `near`(スピーカーから 50 cm くらい)/ `far`(部屋の反対側)
  - 雑音: `quiet`(静か)/ `talk`(話し声・物音をかぶせる)
  - 加工: `fxon` / `fxoff`(Windows の「オーディオの強化」。設定 → システム → サウンド → 入力のデバイス → 「オーディオの強化」)。
    その項目がないマイクは `fxna`
- **メモ**には、マイクとスピーカーの距離(m)、Windows の音量(%)、入力レベル(%)、オーディオの強化の状態、
  メーカーのソフト(Realtek・Dolby など)の加工があればその状態、かぶせた雑音の中身を書く。JSON に残る
- 同じ名前のファイルがあると止まる(上書きしない)。録り直すときは `--force`
- 録音中は「入力の最大」と「クリップ」が 1 秒ごとに出る

**録る条件(上から順に。A は必須、B・C は時間があれば)**

| # | ミックス | 条件名 | やること |
|---|---|---|---|
| 1 | A | `mic_web-lo-near-quiet-fxon` | 基準。オーディオの強化オン、50 cm、小さめ、静か |
| 2 | A | `mic_web-lo-near-quiet-fxoff` | 1 からオーディオの強化だけオフ |
| 3 | A | `mic_web-hi-near-quiet-fxon` | 1 から大きめに(下の注意) |
| 4 | A | `mic_web-lo-far-quiet-fxon` | 1 からマイクを部屋の反対側に |
| 5 | A | `mic_web-lo-near-talk-fxon` | 1 に話し声・物音をかぶせる(しゃべる、スマホで話し声を流す、手をたたく など) |
| 6 | A | `mic_ext-lo-near-quiet-fxna` | 外付けマイク(つなげる場合)。1 と同じ置き方 |
| 7 | A | `mic_ext-hi-near-quiet-fxna` | 外付けマイクで大きめ |
| 8 | B | `mic_web-lo-near-quiet-fxon` | 1 と同じ条件でミックス B(`mixes\B\clean.wav` → `rec\B\`) |
| 9 | C | `mic_web-lo-near-quiet-fxon` | 1 と同じ条件でミックス C(`mixes\C\clean.wav` → `rec\C\`) |

A の 7 本で約 1 時間、B・C を足して約 1 時間 20 分。Web カメラのマイクにオーディオの強化の項目がなければ 2 は飛ばし、
1・3〜5 の名前を `fxna` にする。ノート PC の内蔵マイクで録れるなら、`web` を `int` にして 1〜5 を録る(本番に近い)。

例(# 1):

```powershell
& $py $pr G:\vj-work\mixes\A\clean.wav G:\vj-work\rec\A\mic_web-lo-near-quiet-fxon.wav --input 35 --note "WebCamera, 0.5m, Windows音量15%, 入力レベル80%, オーディオの強化オン"
```

**「大きめ」の注意**: 耳やスピーカーを傷めないこと。スピーカーは「うるさいが耳が痛くない」までにとどめ、
それでもマイクが歪まないときは Windows の **入力レベル(マイクのボリューム)を上げて**マイク側で歪ませる。
どちらで歪ませたかをメモに書く。録音後に「クリップ」が 0 より大きければ歪んでいる。

### 4. 渡すもの

`G:\vj-work\rec\A\`(と `B\`、`C\`)にできた `mic_*.wav` と同じ名前の `mic_*.json`。
置いたままでよい(WSL から読む)。録れなかった条件と理由を一言添える。

## WSL 側(時刻合わせ・照合・採点)

```
cd spikes/audio-match
export UV_PROJECT_ENVIRONMENT=$HOME/vj-work/.venv
W=/home/usamimi/vj-work

# 時刻合わせ(録音 1 本あたり 10 秒ほど)。直した録音は $W/mixes/<モード>/<条件名>.wav、一覧は $W/mic/alignment.md
for m in A B C; do for f in /mnt/g/vj-work/rec/$m/mic_*.wav; do [ -e "$f" ] || continue
  uv run python align_recording.py $W "$f" --mode $m --name "$(basename "$f" .wav)"; done; done

# 照合(001 と同じ。方式 A / AB / ABC すべて)
OMP_NUM_THREADS=1 uv run python run_match.py $W --conds mic_web-lo-near-quiet-fxon mic_web-lo-near-quiet-fxoff ... -j 9

# 採点。001 の 3 条件と mic_* を並べた表を scores_mic.md に書く(001 の scores.md は上書きしない)
uv run python score.py $W --out scores_mic.md
```

- `align_recording.py` は、録音 JSON に記録されたテスト音声の SHA-256 が `$W/mixes/<モード>/clean.wav` と
  一致しないと止まる(ミックスの取り違えを防ぐ)。001 の条件名(clean など)は使えない。既にある結果は `--force` なしでは上書きしない
- `--limit` で一部だけ鳴らした録音(`check_*`)にも使える。そのときは数値だけ出し、WAV は書かない(`$W/mic/checks/`)
- 録音が複数チャンネルのときは既定で 1 チャンネル目を使う(`--channel 1` / `--channel mean` で変えられる)。
  マイクアレイの左右を平均すると高い音が打ち消し合うことがあるため
- `score.py` は既定で 001 の 3 条件と `mic_*` を並べる。模擬録音(`sim_*`)は `--conds` に名前を書いたときだけ

## 時刻合わせのしかた

鳴らす音: 無音 1 秒 → 合図 → 無音 1.5 秒 → テスト音声 → 無音 1.5 秒 → 合図 → 無音 1.5 秒。
合図は 300 Hz → 6 kHz の指数スイープ 0.5 秒を 3 つ、0 / 0.8 / 2.0 秒に並べたもの(間隔を不揃いにして偽の山を避ける)。

1. 録音の頭の方で合図(前)を、そこから公称の間隔だけ先で合図(後)を、相関で探す(極性の反転は気にしない)
2. 時計の比 r = 録音で測った前後の合図の間隔 ÷ 再生側の間隔。時計の速さの違い[%] = (r − 1) × 100
   (正 = 録音側の時計が速い)。2 回目は r 倍に伸ばした型で探し直す(チャープは伸びると山が 0.04 ms ほど偏るため)
3. 録音を「録音の時刻 = 合図(前)の位置 + r × 再生の時刻」で読み直し(窓つき sinc 補間)、t = 0 をテスト音声の頭にそろえる
4. **直した後の残差**: 直した録音とテスト音声を 4 秒窓・10 秒おきに GCC-PHAT で比べ、窓ごとのずれ(ms)を出す。
   途中で音が途切れた(サンプルの取りこぼし)・時計が揺れた、などがあればここに出る
5. **遅れ(ソフト)**: 出力に最初の音を渡した時点で入力が受け取っていたフレーム数を基準に、合図が録音に現れるまでの時間。
   = 出力の遅れ + 空気中(1 m で約 2.9 ms)+ 入力の遅れ。コールバック 1 回分のばらつきを含む。
   本番の「遅延補正」で効くのは入力側だけで、出力側(PC のスピーカーまで)はこの試験の都合で入っている。
   PortAudio が報告する入出力の遅れ(`input_latency_reported_ms` など)も JSON に残す。
   **遅れ(時刻印)** は PortAudio の DAC/ADC の時刻から出した値で、ドライバーが時刻を返さないときは出ない

模擬録音での確かめ方(既知の値を取り戻せるか):

```
uv run python make_sim_recording.py $W $W/rec_sim/A/sim_s1.wav --mode A --delay 0.2345 --clock-ppm 100 --snr-db 20 --room
uv run python align_recording.py $W $W/rec_sim/A/sim_s1.wav --mode A --name sim_s1
```

---

# 本番用の照合(005)

指示書: [`docs/tasks/005-live-quick-build.md`](../../docs/tasks/005-live-quick-build.md) の A。

マイク(またはライン入力)から聴いて照合し、0.5 秒ごとに候補を **標準出力に JSON で 1 行**書く(形は指示書の「プロセス間の約束」)。
ログ・警告・状態は標準エラーだけに書く。再生の側(`spikes/sync-playback` の `live`)にパイプでつなぐ。

## 準備(Windows の PowerShell。PC ごとに初回だけ)

仮想環境は `G:\vj-work\venv-live` に作る(ノート PC では場所を読み替える。C: に置かなくてよい)。
`pyproject.toml` の依存のうち、テスト音声の生成用(pedalboard・pylibrb)は Windows では入らない。

```powershell
cd G:\vj\spikes\audio-match
$env:UV_PROJECT_ENVIRONMENT = "G:\vj-work\venv-live"
$env:UV_CACHE_DIR = "G:\vj-work\uv-cache"       # ダウンロードの置き場も G: に(C: の空きを使わない)
& "$env:USERPROFILE\.local\bin\uv.exe" sync --python 3.11
```

以下、毎回この 2 行を先に貼る:

```powershell
$py = "G:\vj-work\venv-live\Scripts\python.exe"
cd G:\vj\spikes\audio-match
```

## 照合データを作る(MV フォルダを変えたとき・ノート PC に移したとき。1 コマンド)

```powershell
& $py build_library.py G:\VJMV\MV G:\vj-work\live --no-audio
```

- MV フォルダの下(再帰)の動画をすべて入れる。`songs.json` の `path` に **MV の絶対パス**が入り、出力の `file` になる。
  ノート PC では MV の場所が変わるので、そこでこのコマンドを実行し直す(1 曲 1 秒ほど)
- 読めない動画・音声のない動画は `[飛ばす]` と出して続ける
- 作業フォルダ(`G:\vj-work\live`)の下に `library\` ができる

## デバイスの一覧(音は出ない)

```powershell
& $py live_match.py G:\vj-work\live --list-devices
```

`== Windows WASAPI` の中から入力デバイスの番号か名前を選ぶ。番号は PC ごと・抜き差しで変わるので、**名前の一部で指定する方が安全**
(例 `--device "Studio 24c"`)。省くと WASAPI の既定の入力。

## 本番の起動

```powershell
& $py live_match.py G:\vj-work\live --device "Studio 24c" | <再生の側のコマンド>
```

| 引数 | 既定 | 意味 |
|---|---|---|
| `--device` | WASAPI の既定の入力 | 番号 または 名前の一部 |
| `--channel` | `1` | 使うチャンネル `1` / `2` / `mean`(ステレオのライン入力なら `mean` でもよい。マイクアレイでは `1`) |
| `--method` | `A` | 照合の方式。`A`(テンポのみ、軽い)/ `AB` / `ABC`(重い。曲数が少ないときだけ) |
| `--chunk` | `0.5` | 照合の塊の秒数。重いときは `1.0` にすると処理は約半分(行の間隔も 1 秒になる) |
| `--max-lag` | `1.5` | これより遅れたら古い音を捨てて追いつく(捨てた分は無音として扱い、時刻はずらさない) |
| `--stall-sec` | `2` | 入力がこの秒数来なければ再接続する |
| `--fallback-after` | `10` | 使っていたデバイスが見つからないまま再接続がこの回数失敗したら、既定の入力に切り替える |
| `--simulate <wav>` | | マイクの代わりに wav を実時間で流す(音は出さない)。`--limit 秒` で先頭だけ |
| `--duration` | | マイク入力を指定秒数で終える(確認用) |

標準エラーに 10 秒ごとに「入力の最大 dBFS」「処理の時間(塊に対する %)」「最後の行の音の古さ」が出る。
処理が 100% に近づいたら曲数を減らすか `--chunk 1.0`。

### 動作確認(マイクなし)

```powershell
& $py live_match.py G:\vj-work\live --simulate G:\vj-work\mixes\A\clean.wav > G:\vj-work\live\out.jsonl
```

### 曲数を増やしたときの処理時間(人工的に複製した照合データで測る)

```powershell
& $py bench_live.py G:\vj-work\live G:\vj-work\mixes\A\clean.wav --songs 0 20 30 50
```

ノート PC で一度これを走らせ、「最大 %」が 60% を超えない曲数までを本番で使う。

## epoch(基準時計)の求め方

- 録音コールバックの `inputBufferAdcTime`(塊の先頭サンプルが AD 変換された時刻。PortAudio のストリーム時計)を使う
- ストリーム時計 → UNIX 秒の換算: 同じコールバックの中で `currentTime` と高精度のシステム時刻
  (Windows は `GetSystemTimePreciseAsFileTime`。Python 3.11 の `time.time()` は 15.6 ms 刻みなので使わない)を読み、
  その差の直近約 3000 回分の最小値
- 塊ごとの (通しのサンプル番号, 時刻) に直近 60 秒で直線を当てる(傾き = 実際のサンプリング周波数。±1000 ppm 以内のときだけ採用、
  切片は中央値)。コールバックの揺れを均し、録音機器とシステム時刻の速さの違いも追う
- 行の `epoch` = その行の最後のサンプル(境界)の番号を直線に入れた値。照合にかかった時間は入らない
- リサンプル(soxr、位相の遅れなし)の出力 n 個目 = 入力の n × (入力の周波数 / 16000) 個目として対応させる
- 音を捨てたとき・再接続したときは、途切れた長さだけ無音を照合器に渡して `t` と `epoch` の対応を保つ(20 秒を超える途切れは照合器を作り直す)

**誤差の見立て**: 002 の録音(Studio 24c、WASAPI、latency=high)では、時刻印から出した遅れがソフトで数えた遅れより 10 ms 大きかった
(`inputBufferAdcTime` が `currentTime` より 10 ms 後になっている。PortAudio の WASAPI の作り)。この **一定のずれ**は再生の側の遅延補正で吸収する。
揺れ(コールバックごとのばらつき)は直線当てで 1 ms 程度以下に均されるはず。WASAPI 以外(MME など)ではずれの大きさが変わるので、遅延補正を合わせ直す。
