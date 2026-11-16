# sync-playback(検証 003:同期再生)

指示書: [`docs/tasks/003-sync-playback-spike.md`](../../docs/tasks/003-sync-playback-spike.md)。結果は指示書の「報告」節に書いた。

照合が出した「曲・位置・速度」で MV を再生し、口が合って見えるかを確かめる試作(Rust)。本体からは使わない。
ルートの Cargo workspace には入れていない(`Cargo.toml` に空の `[workspace]` を置いてある)。

- 照合は Rust に移していない。001 の Python が出した結果(`results/<モード>__<条件>__<方式>.jsonl`)を、
  **時刻 `t` にちょうど届いたもの**として時刻順に読む。先の時刻の結果は見ない
- 再生位置は ADR 0001 の式で、フレームごとにアンカーから計算する(前のフレームに足していかない)
- 動画は `ffmpeg.exe` を子プロセスで起動し、RGBA の生の映像をパイプで受ける。各フレームの時刻は `showinfo` が出す `pts_time`
- 表示は wgpu(DX12 → だめなら Vulkan)+ winit。文字は 8x8 のビットマップ(ASCII だけ)
- 音は `play` のときだけ、テスト音声(`mixes/<モード>/<条件>.wav`)をこの試作が既定の出力から鳴らす。
  **鳴っている音の時刻**(出力のコールバックで書いたフレーム数 − 出力の遅れ)を基準時計にする

## 準備

- Rust(stable、MSVC)と Visual Studio Build Tools
- `ffmpeg.exe` が PATH にあること(別の場所なら環境変数 `FFMPEG` にフルパス)
- 作業フォルダ(Windows から読める場所。例 `G:\vj-work`)に次を置く。001・002 の作業フォルダ(WSL の `~/vj-work`)からコピーする:
  - `library\songs.json`(照合データの曲番号 → MV のファイル名)
  - `mixes\<モード>\truth.json`、`mixes\<モード>\<条件>.wav`(`play` だけ使う)
  - `results\<モード>__<条件>__ABC.jsonl`
- MV フォルダ(例 `G:\VJMV\MV`)。読むだけで書き込まない。`truth.json` と `songs.json` の曲名 = MV のファイル名(拡張子なし)で対応を取る。
  見つからない曲は推測で埋めず、黒のまま(起動時に「注:」と出る)

```powershell
cd G:\vj\spikes\sync-playback
cargo build --release
```

`target\` はこのフォルダの中(G:)にできる(約 0.5 GB)。

## 実行

```powershell
$exe = "G:\vj\spikes\sync-playback\target\release\sync-playback.exe"

# 採点(窓なし・音なし)。再解析の間隔 オフ / 15 秒 / 30 秒を順に実時間で流す(1 本 8 分強 × 3)
& $exe score G:\vj-work G:\VJMV\MV --mode A --cond clean
& $exe score G:\vj-work G:\VJMV\MV --mode A --cond mic_ext-lo-near-talk-fxna

# 位置の採点だけ速く(時刻を決め打ちし、デコードを待つ。処理時間と落としたフレームは参考にならない)
& $exe score G:\vj-work G:\VJMV\MV --mode A --cond clean --fast

# 再生(窓が開き、音が鳴る)。下の「目で確かめる手順」を先に読むこと
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean

# 音を出さずに窓だけ確かめる(10 秒で閉じる)
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean --mute --exit-after 10

# 頭出しの速さ(音は出ない)
& $exe bench-seek G:\VJMV\MV
```

`cargo run --release -- score ...` でも同じ。全部のオプションは `--help`。

採点の表は標準出力と `<作業フォルダ>\sync\score__<モード>__<条件>__<タグ>.md`(タグの既定は実時間 `rt`、`--fast` は `fast`)に書く。
`--dump` を付けると、ティックごとの値を `ticks__*.csv` に書く。

### 主なオプション

| オプション | 既定 | 中身 |
|---|---|---|
| `--theta` | 8 | 確信度のしきい値(002 の「持続 3 時点+しきい値 8」) |
| `--persist-sec` | 1.5 | 持続条件。結果は 0.5 秒ごとなので 3 時点 |
| `--settle-sec` | 5 | ロックから速度を更新し続ける時間(この間は結果が来るたびにアンカーを置き換える) |
| `--lose-sec` | 2 | ロック中の曲がどの候補にも出なくなってから黒に戻すまで |
| `--intervals` / `--interval` | off,15,30 / off | 再解析の間隔(`play` はキー 1/2/3 でも切り替え) |
| `--reanalysis-n` | 1 | 再解析に使う結果の数。1 = その時点の結果をそのまま。N = 直近 N 個の中央値 |
| `--settle-n` | 1 | ロック直後の速度更新に使う結果の数。1 = その時点の第 1 候補。N = ロック後の直近 N 個の中央値 |
| `--lose-theta` | `--theta` と同じ | 外すときの確信度(低くするとヒステリシス) |
| `--absorb-sec` | 1.0 | 補正の差を吸収する時間(0 = 飛ばす) |
| `--absorb-max-ms` | 300 | 吸収する差の上限。越えたら飛ばす |
| `--fade-sec` | 0.5 | フェードイン・アウト |
| `--size` | 1280x720 | デコードする大きさ(縦横比を保って黒で埋める) |
| `--out-fps` | 60 | `score` の出力のフレームレート(`play` は画面の垂直同期) |
| `--gain-db` | -20 | `play` の音量。0 より大きくはできない |
| `--start` / `--exit-after` | 0 / なし | `play` を途中から始める / 自動で閉じる |
| `--latency-ms` | 0 | 遅延補正(映像を何 ms 前倒しするか) |

### `play` のキー

| キー | 動き |
|---|---|
| ← / → | ナッジ −10 / +10 ms(Shift で 100 ms)。0 で戻す |
| ↑ / ↓ | 遅延補正 +10 / −10 ms(Shift で 100 ms) |
| R | 再ロック(次に届く結果で再解析する) |
| 1 / 2 / 3 | 再解析 オフ / 15 秒 / 30 秒 |
| F | フルスクリーン |
| H | 文字を隠す / 出す |
| Q / Esc | 終わる(終わると、表示の間隔・処理時間・重複・飛ばしのまとめが出る) |

画面左上の文字:状態(`LOCK song <番号> seg <区間>` / `FADE OUT` / `BLACK`)、テスト音声の時刻、MV 上の位置、速度、
吸収中か(`absorbing true`)、ナッジ・遅延補正・再解析の間隔、**正解との差**(出したフレームの時刻 − 鳴っている位置。遅延補正とナッジを含む)。

## 目で確かめる手順(オーナー向け)

**音量に注意。** テスト音声はフルスケール近くまで入っている。`play` は既定で音を 20 dB 下げて鳴らすが、
**最初は Windows の音量を 10〜20% くらいの小さめにし、オーディオインターフェースの出力のつまみも絞ってから**始める。
ヘッドホンを耳につけたまま始めない。鳴り方を確かめてから、Windows の音量で聞きやすくする
(足りなければ `--gain-db -10`、`--gain-db 0` と上げる)。

毎回、PowerShell に先にこれを貼る:

```powershell
$exe = "G:\vj\spikes\sync-playback\target\release\sync-playback.exe"
```

起動すると窓が開き、すぐ音が鳴り始める。MV はロックしてから(最初の曲は約 3 秒後)フェードインする。
ロックしていないとき、ライブラリ外の曲のときは黒。ミックス A は約 8 分で、終わると窓が閉じる。途中でやめるときは Q。

### 1. 全体を通して見る(約 8 分)

```powershell
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean
```

ミックス A の区間(速度は DJ がかけた速さ):

| 区間 | だいたいの時刻 | 曲 | 速度 |
|---|---|---|---|
| 0 | 0:00〜1:04 | BV1U1WR6YEYh(点亮奇遇时刻) | 0.94 |
| 1 | 0:53〜1:45 | BV1nMpM6JEUs(猫是猫的猫) | 1.03 |
| 2 | 1:29〜2:19 | 愛の歌 | 1.03 |
| 3 | 2:08〜3:12 | メロリアンガール | 1.00 |
| 4 | 2:59〜3:54 | Earth Sci. | 0.97 |
| 5 | 3:37〜4:31 | BV1nMpM6JEUs | 1.03 |
| 6 | 4:21〜5:06 | BV1Vc436xE4v(ライブラリ外。黒になるのが正しい) | 1.06 |
| 7 | 4:47〜5:36 | 愛の歌 | 0.94 |
| 8 | 5:25〜6:23 | BV1U1WR6YEYh | 1.06 |
| 9 | 6:08〜6:50 | メロリアンガール | 1.00 |
| 10 | 6:35〜7:22 | BV1Vc436xE4v(ライブラリ外) | 0.97 |
| 11 | 7:10〜8:10 | Earth Sci. | 0.94 |

見るところ:歌詞の字幕が出るタイミング、口の動き、ドラムやカットの切り替わりと音の頭。

### 2. 遅延補正を合わせる(1 曲分)

```powershell
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean --start 140
```

メロリアンガール(速度 1.00。前後の曲と重ならない 2:20〜2:59)。↑/↓ で遅延補正を 10 ms ずつ動かし、いちばん合って見える値を探す。
画面の `latency` の値を控える。そのあと → を 3〜5 回押して(+30〜50 ms)、ずれに気づくかを見る(0 キーで戻す)。

### 3. 速さの違う区間

```powershell
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean --start 336   # 1.06 倍(区間 8。5:36〜6:08 は他の曲と重ならない)
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean --start 443   # 0.94 倍(区間 11。7:23〜8:10)
```

2 で決めた遅延補正があれば `--latency-ms <値>` を付ける。動きが滑らかか、カクつくか、ときどき引っかかるかを見る。

### 4. 再解析の補正が目につくか

```powershell
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond clean --start 140 --interval 15
```

15 秒ごとに位置を直す。直している間は画面の `absorbing` が `true` になる(既定で 1 秒)。
そのとき映像が一瞬速くなる・遅くなる・飛ぶのが見えるか。R キーで手動の再ロックもできる。

### 5.(できれば)マイクで録った音で

```powershell
& $exe play G:\vj-work G:\VJMV\MV --mode A --cond mic_ext-lo-near-talk-fxna
```

002 の 2 本目の録音(話し声・物音入り)をそのまま鳴らす。照合はその録音の結果を使う。

### 答えてほしいこと

| # | 項目 | 答え方 |
|---|---|---|
| 1 | 口・歌詞・カットが音と合って見えるか(区間ごと) | 合っている / 映像が遅い / 映像が早い / わからない |
| 2 | いちばん合って見えた遅延補正の値 | ms(画面の `latency`) |
| 3 | ナッジで何 ms ずらすと気づくか | ms |
| 4 | 1.06 倍・0.94 倍で、動きがカクつくか(1.00 倍と比べて) | 気にならない / 少し気になる / 気になる |
| 5 | 再解析の補正(`absorbing true` のとき)が見えたか | 見えない / 見えたが気にならない / 気になる |
| 6 | 曲の切り替わり(つなぎの途中で MV が替わる・黒に戻る)の時刻は自然か | 自然 / 早すぎる / 遅すぎる。気になった区間 |
| 7 | ライブラリ外の区間(6・10)で黒になったか、間違った MV が出なかったか | はい / いいえ |
| 8 | 終わったときに PowerShell に出た「play のまとめ」 | そのまま貼る |
| 9 | 画面のリフレッシュレート、使った出力機器(スピーカー・オーディオインターフェース) | |

## live(005:本番用)

指示書: [`docs/tasks/005-live-quick-build.md`](../../docs/tasks/005-live-quick-build.md) の B。
照合の側(`spikes/audio-match/live_match.py`)が標準出力に書く JSON 1 行ずつ(形は指示書)を読み、MV を出す。
ロックしていないとき・MV を出せないとき・照合が止まったときは**汎用素材**(指定フォルダの動画を名前順にループ)を出す。

```powershell
$exe = "G:\vj\spikes\sync-playback\target\release\sync-playback.exe"

# ディスプレイの番号を見る
& $exe live --list-displays

# 本番:照合の側を live から起動する(PowerShell のパイプ「a | b」は使わない。下の注意)
& $exe live G:\vj-work\generic --display 1 --from-cmd "<照合の側のコマンドライン>"

# A ができる前の試し:003 の結果を実時間で流す(壊れた行・存在しないファイル・6 秒の途絶を混ぜる)。30 秒で閉じる
& $exe live G:\vj-work\generic --window --status --exit-after 30 --from-cmd "$exe feed G:\vj-work G:\VJMV\MV --mode A --cond clean --inject-errors"
```

cmd.exe なら `feed ... | sync-playback.exe live ...` のパイプでも動く。

**注意:Windows PowerShell 5.1 で `a | b` とつなぐと、live に 1 行も届かなかった**(上流が終わるまで渡さないように見える。原因は調べていない)。
日本語のパスの文字化けの心配もあるので、`--from-cmd`(cmd.exe /c で起動して、その標準出力を直接読む)か cmd.exe のパイプを使う。

| 引数 | 既定 | 中身 |
|---|---|---|
| 1 つ目(位置) | なし | 汎用素材のフォルダ。なし・空なら、当たらないときは黒 |
| `--display N` | 主ディスプレイ | フルスクリーン(枠なし)で出すディスプレイ |
| `--window` | | 窓で出す(試し用) |
| `--from-cmd "…"` | なし(標準入力) | 照合の側を起動して読む。live を閉じると止める。照合の側が死んでも live は続く(起動し直さない) |
| `--status` | 隠す | 状態の文字を最初から出す |
| `--stale-sec` | 3 | 照合の行がこの秒数来なければ汎用素材に戻し、画面に `MATCHER STOPPED` と出す |
| `--latency-ms` | 0 | 遅延補正(映像を何 ms 前倒しするか) |
| `--exit-after` | なし | 自動で閉じる(試し用) |
| `--gpu` | high | 使う GPU。`high`(高性能)/ `low`(省電力 = 内蔵 GPU)/ 名前の一部(例 `intel`)。起動時に `GPU の候補` が標準エラーに並ぶ(011) |
| `--priority` | above | `above`:エンジンと ffmpeg の CPU の優先度クラスを「通常より上」、GPU の優先度も上げ、Windows の省電力の調整(EcoQoS)を切る。`high`:さらに上。`normal`:何もしない(011) |
| `--offscreen` | | 合成を一度オフスクリーン(1280x720)に描いてから画面に出す(011 より前の描き方。比べる用。既定は画面に直接重ねる) |

**計測(011)**:10 秒ごとに標準エラーへ `計測(直近10秒): 描画 … 回(… fps)・間隔 中央/95%/最大・処理 中央/95%/最大・表示の待ち・間に合わない … 回・デコード待ち … 回・画面に出せず … 回・前面・最小化・レイヤー・プレビュー` の 1 行。
「間隔」はフレームの始まりの間隔(画面の更新の速さ)、「処理」は 1 フレームの処理(表示の待ちを除く)、「間に合わない」は間隔がリフレッシュの 1.5 倍を超えたフレーム、
「デコード待ち」はデコードが間に合わず同じ絵を出した回数(動画の 1 フレームにつき 1 回)。同じ値を state の `output` にも入れる(`frame_ms_p95` など。control-protocol.md)。

live の既定(003 の数値で推した値。引数で変えられる):`--theta 8 --lose-theta 5 --lose-sec 3 --settle-n 5 --reanalysis-n 5 --interval 15 --absorb-sec 2 --fade-sec 0.5`。

| キー | 動き |
|---|---|
| ← / → | ナッジ −10 / +10 ms(Shift で 100 ms)。0 で戻す |
| ↑ / ↓ | 遅延補正 +10 / −10 ms(Shift で 100 ms) |
| D(または Backspace / Delete) | MV を下げる(いまの MV をやめ、別の曲が当たるまで汎用素材) |
| R | 再ロック(次の行で再解析) |
| 1 / 2 / 3 | 再解析 オフ / 15 秒 / 30 秒 |
| H(または S) | 状態の文字を出す / 隠す |
| F | フルスクリーン / 窓 |
| Esc を 2 回(2 秒以内) | 終わる(1 回だけでは終わらない) |

### UI からの操作(008)

`--control-port <番号>`(0 なら空きを選び、標準エラーに `CONTROL_PORT=<番号>`)で、`127.0.0.1` の TCP で UI からの接続を待つ。
約束は `docs/architecture/control-protocol.md`。接続がなくても今までどおり動く(キーも効く)。
`--preview-port <番号>` で出力プレビュー(幅 320、RGBA8、1 秒に約 10 回)。接続した側が `{"fps":5}` の行を送ると頻度を変える(0 = 取り出さない。011)。

```powershell
& $exe live G:\vj-work\generic --window --status --control-port 47800 --preview-port 47801 --from-cmd "G:\path\run_matcher.cmd"
# 別の端末から:届いたものを表示し、台本(1 行に「秒 JSON」)のコマンドを送る
& $exe ctl 47800 script.txt --for 30 --every 1 --preview 47801
```

レイヤーは下から「汎用素材」(`generic`。フォルダを順に流す。MV が出ている間は隠れる)、「自動(MV)」(`auto`)。
UI から手動レイヤーを足し、クリップを起動できる。隠れているレイヤー(不透明度 0、または連動で隠れている)はデコードを止める。
ループしないクリップが終わると、そのレイヤーは空になる。

閉じると「live のまとめ」(描画したフレーム数、入力の行数・壊れた行、フレームの内訳 MV / 汎用素材 / 切り替え中 / 黒)が出る。

## ファイル

| ファイル | 中身 |
|---|---|
| `src/main.rs` | 引数、`bench-seek` |
| `src/data.rs` | `truth.json`・結果の JSONL・`songs.json`・MV フォルダの読み込み |
| `src/sync.rs` | アンカーと吸収(ADR 0001 の式)、ロックの流れ(持続・ロック直後の速度更新・再解析・差し替え・外れ) |
| `src/decoder.rs` | `ffmpeg.exe` の子プロセスでのデコード(先読みのキュー、`showinfo` で時刻) |
| `src/player.rs` | score と play で共通:ロック → デコーダーの起動・頭出し → 最も近いフレームを選ぶ → フェード |
| `src/score.rs` | 窓なしの採点と表 |
| `src/play.rs` | 窓(wgpu + winit)、音(cpal)と基準時計、キー、文字 |
| `src/live.rs` | 005 の live:標準入力(または `--from-cmd`)の JSON、汎用素材のループ、MV との混ぜ合わせ、キー。008 のレイヤー・コマンド・state |
| `src/control.rs` | 008:制御の口(TCP、JSON 1 行ずつ)と出力プレビューの口。読み書きは別スレッド |
| `src/comp.rs` | 008:レイヤーを重ねる描画(オフスクリーンに重ね順で描き、画面へ。ブレンド、プレビューの読み出し) |
