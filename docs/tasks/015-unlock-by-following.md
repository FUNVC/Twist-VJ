# 015 ロック中の曲を追って、外す判定を外れにくくする

## 目的
雑音があると、ロック中の曲が鳴っているのに MV が外れ、同じ曲をロックし直すことが多い。つなぎの間に黒を挟むことも多い。
外す判定を、ロック中の曲だけを確かめる一致数に変える。

## 参照
- `docs/architecture/adr/0006-unlock-by-following-locked-song.md`(仕様はここ)
- `docs/architecture/adr/0003-match-by-peak-pair-hash.md`
- `docs/architecture/adr/0005-hash-width-by-song-count.md`
- `docs/architecture/control-protocol.md` の「照合の側 → エンジン」
- `docs/tasks/005-live-quick-build.md` の「プロセス間の約束」

## やること
1. `build_library`:32 ビットの照合データに `pairs.bin` を書く。1 曲のぶんだけを読める形にする。`--reuse` では `pairs.bin` も使い回す
2. `crates/match`:直線を追って「直近の一致数」を数える処理(ADR 0006 の 1〜3)
3. `live`(照合の側):行に `follow` を足す(ADR 0006 の 4〜5)
4. エンジン(`spikes/sync-playback`):外す判定を ADR 0006 の 6〜11 にする。引数を足す

| 引数 | `live` の既定 | 中身 |
|---|---|---|
| `--lose-hits` | 2 | 支えとみなす `hits` |
| `--lose-sec` | 6 | `follow` が来ているロックで、支えがこの秒数来なければ外す |
| `--lose-zero-sec` | 3 | `hits` が 1 以上のものがこの秒数来なければ外す |
| `--lose-hold-sec` | 4 | 候補待ちで待つ最大の秒数。0 で待たない |
| `--lose-hold-theta` | 6 | 候補待ちで見る、別の曲の第 1 候補の確信度 |
| `--lose-cands-sec` | 3 | `follow` が一度も来ていないロックで、今までの判定で外すまでの秒数 |

5. `spikes/sync-playback/README.md` の引数の表を合わせる

## やらないこと
- MV を出す条件(`--theta`、持続条件)、別の曲への乗り換え、確信度の数え方の変更
- エンジンから照合の側へ知らせる経路の追加
- 操作画面(`app`)の変更
- 20 ビットと 32 ビットを切り替える曲数の変更

## 完了条件
```
cargo test --workspace が通る
cargo test --manifest-path spikes/sync-playback/Cargo.toml が通る
同じ照合データと音声で、run_match の出力が変更前と一致する
--reuse を付けて作った照合データ(pairs.bin を含む)が、付けずに作ったものと一致する
live --simulate <入っている曲の wav> の行に follow があり、曲が鳴っている間は hits が 2 以上の行が続く
pairs.bin のない 32 ビットの照合データでも live が動き、行に follow がない
エンジンのテストに次がある:
  - 支えが 6 秒来ないと外れ、6 秒以内なら外れない
  - hits が 1 以上のものが 3 秒来ないと外れる
  - 別の曲の第 1 候補(確信度 6 以上)が出ている間は、外すのを最大 4 秒待つ。--lose-hold-sec 0 では待たない
  - 直近 1 秒以内に支えがあれば、同じ曲の別の位置に取り直さない
  - follow のない行だけを渡すと、変更前と同じ時点で外れる
```

## 報告
終わったら、次をこのセクションに追記する。
- 完了条件の結果
- 追っている曲のピーク対を `pairs.bin` から読むのにかかった時間と、`live` のメモリ(1000 曲規模の照合データで)
- 1 行を書くまでの処理時間が、変更前からどれだけ増えたか
- 入っている曲を雑音つきで 1 曲通しで流したときに外れた回数(変更前と変更後)
- 仕様の穴や矛盾を見つけた場合は、実装せずにここに書く
