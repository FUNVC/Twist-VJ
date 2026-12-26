# matcher(crates/match)

照合(ADR 0003 のピーク対ハッシュ)。`spikes/audio-match/` の Python 試作(`common.py`・`matcher.py`)の移植。
入力は 16 kHz モノラルの音の塊、出力は候補(曲・位置・速度・確信度)。このクレート本体は音声デバイスも映像も知らない。
ファイルの読み込み(ffmpeg / wav)とマイク入力(cpal)は `examples/` の実行ファイルだけが持つ。

## 実行ファイル(Windows。リポジトリの直下で)

```
cargo test -p matcher
cargo build --release -p matcher --examples

# 照合データの作成(MV の音声を ffmpeg.exe で取り出す。ffmpeg は PATH か環境変数 FFMPEG)
cargo run --release -p matcher --example build_library -- <MVフォルダ> <照合データのフォルダ> [--exclude ファイル名の一部] [--hash 20|32] [--reuse 前の照合データ]

# ファイルで照合(001 の run_match.py と同じ形の jsonl。score.py でそのまま採点できる)
cargo run --release -p matcher --example run_match -- <照合データのフォルダ> <テスト音声.wav> <結果.jsonl> [--method A|AB|ABC] [--augment 曲数] [--limit 秒]

# Python の結果との突き合わせ(時刻ごとの第 1 候補)
cargo run --release -p matcher --example compare -- <結果.jsonl> <Python の結果.jsonl> [--theta 10]

# 本番用(005 の「プロセス間の約束」の形で標準出力に 1 行ずつ)
target\release\examples\live.exe --list-devices
target\release\examples\live.exe <照合データのフォルダ> [--device 番号|名前の一部] [--channel 1|2|mean] [--method A]
target\release\examples\live.exe <照合データのフォルダ> --simulate <テスト音声.wav> [--limit 秒]

# テンポの解析だけをファイルで(実時間を待たない)。時刻ごとの BPM を tsv に、truth.json があれば区間ごとの表を標準出力に
cargo run --release -p matcher --example tempo_scan -- <テスト音声> [--out 結果.tsv] [--truth truth.json] [--chunk 0.5] [--limit 秒]
```

- `run_match` のテスト音声は `.wav`(scipy の `resample_poly` と同じ式で 16 kHz に)、`.f32`(16 kHz モノラル f32le。
  Python の `to_match_sr` の出力をそのまま渡して突き合わせる用)、そのほか(ffmpeg で 16 kHz に)。
  処理時間は `<結果>.meta.json` に書く。`--augment N` は照合データの曲を複製して N 曲相当にする測定用(人工的に増やした照合データ)
- `live` の主な引数: `--device`(省くと既定の入力)、`--channel 1|2|mean`(既定 1)、`--method`(既定 A = テンポのみ。軽い)、
  `--chunk 0.5`、`--max-lag 1.5`(これより遅れたら古い音を捨てて追いつき、標準エラーに警告)、`--stall-sec 2`(入力がこの秒数来なければ再接続)、
  `--fallback-after 10`(指定した・使っていたデバイスが見つからないまま、この回数失敗したら既定の入力に切り替える)、
  `--duration 秒`(確認用)、`--stat-every 10`(状態を標準エラーに書く間隔)
- `live` の標準出力は JSON の行だけ。ログ・警告・状態は標準エラー
- `live` の行には `"tempo": {"bpm", "beat_epoch", "conf"}`(`docs/architecture/control-protocol.md` の「追加 v1.1」)が付く。
  決まるまで(周期のはっきりした音が 3〜5 秒続くまで)と 10 秒を超える無音のあとは `null`

## テンポの解析(`src/tempo.rs`)

`TempoTracker::push(&chunk16k) -> Option<TempoEstimate { bpm, beat_sample, conf }>`。0.5 秒ごとに呼ぶ前提。照合とは独立で、照合が当たっているかに関係なく動く。

- 方式:10 ms 刻みのスペクトルフラックス(低域 〜190 Hz と中域 190 Hz〜4 kHz を別にならして足す)→ 時定数 4 秒で忘れる自己相関 →
  70〜180 BPM を 120 BPM 付近を好む重みで選ぶ。いまの値の ±4% は細かく追い(なめらかに寄せる)、遠い値(倍・半分・3/4 など)へは、
  はっきり強い状態が 3 回(1.5 秒)続いたときだけ乗り換える。拍の頭は直近 4 秒の櫛で測り、近い測定には少しずつ寄せ、
  周期の 12% より遠い測定は同じずれが 6 回(3 秒)続いたときだけ移る
- `beat_sample` は push した通しのサンプル番号(最後のサンプル以前で最も新しい拍)。呼ぶ側が自分の時計に直す(`live` は `epoch` と同じ直線)
- `conf`:自己相関の山の高さから。無音(直近 1 秒が -60 dBFS 未満)では 0。周期性が弱いとき(話し声・雑音)は BPM を動かさず 0 付近
- 重さ:1 コアで実時間の約 0.07%(0.5 秒の塊あたり 約 0.35 ms)
- 単体テストは合成したドラム・クリック・雑音だけを使う

## ハッシュの種類(`build_library --hash`)

| | `--hash 20`(500 曲までの既定) | `--hash 32`(それより多いときの既定) |
|---|---|---|
| 中身 | ピーク対 (q1 8 + dq 6 + dt 6 ビット)。001 の Python と同じ | アンカー + 相手 2 つ (q1 8 + dq2 6 + dt2 6 + dq3 6 + dt3 6 ビット)。相手はピーク対と同じ範囲から時刻の早い順に 8 個まで、その 2 つの組すべて |
| 結果 | Python と同じ(確信度も同じ尺度) | 確信度が低めに出る。**しきい値は 10 ではなく 5 くらいが同じ働き** |
| 重さ(方式 A、1 コア) | 5 曲 2%、50 曲相当 約 11%、300 曲相当 実時間を超える | 300 曲相当でも 2〜3% |
| 照合データ | 1 曲(3 分)あたり 約 1 MB | 約 1.9 MB |

照合データのフォルダにどちらの種類かが入っているので、`run_match` と `live` は自動で合わせる。
`live` は 32 ビットの確信度を 2 倍して書くので、読む側のしきい値は 20 ビットと同じでよい(`run_match` は元の値のまま書く)。

`live` の動作中に照合データのフォルダが差し替えられると、照合を続けたまま新しい照合データに移る(`Session`、[ADR 0007](../../docs/architecture/adr/0007-watch-and-hot-swap-library.md))。

## 照合データの形式

`<フォルダ>/songs.json`(曲の一覧。`path` は MV の絶対パス)と `<フォルダ>/fingerprints.bin`
(`MFP1`、版、ハッシュのビット数 20/32、曲数、曲ごとの (ハッシュ u32, 原曲フレーム u32) の並び)。
Python の `.npz` とは互換でない。曲の順(= 曲番号)はパスの文字列の順で、Python の build_library.py を WSL で走らせたときと同じ。

## 外から見た使い方

```rust
use std::sync::Arc;
use matcher::{Library, Method, StreamingMatcher};

let lib = Arc::new(Library::load(path)?);              // songs.json + fingerprints.bin
let mut m = StreamingMatcher::new(lib.clone(), Method::A);
let est: Vec<matcher::Estimate> = m.push(&chunk16k);   // 0.5 秒ごとなど。確信度の高い順
// Estimate { song, pos(push した最後のサンプルの時点の原曲位置 [s]), speed, conf, hyp, a, b }
```

- `matcher::build_song_hashes(&x16, HashKind::Pair20) -> SongHashes`、`Library::from_songs(songs, &hashes, kind)`、`Library::save(dir)` で照合データを作る
- `matcher::dsp::Resampler`:有理比のリサンプラ(塊で流せる。出力 m は入力の m·down/up に中心が来る)
