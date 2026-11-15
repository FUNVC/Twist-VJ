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

# 4. 採点(既定のしきい値 30。掃引表も出す)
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
