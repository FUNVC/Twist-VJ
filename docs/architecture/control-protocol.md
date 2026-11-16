# エンジンとUIの間の約束(制御プロトコル)v1

> 状態:決定(2026-11-16)。今日の本番に UI つきの版を間に合わせるために、まず「別プロセスのエンジン」と「UI」をこの約束でつなぐ。
> 考え方は `data-model.md` のとおり:**エンジンが正、UIは写し。UIはコマンドを送り、エンジンは状態を返す。**
> 将来エンジンを同じプロセスに入れても、コマンドと状態の形はそのまま使う。変えるときは両方の担当と監督に知らせる。

## つなぎ方
- エンジン(いまは `spikes/sync-playback` の `live`)が `127.0.0.1` の TCP ポートで待つ。引数 `--control-port <番号>`(0 なら空きを選び、標準エラーに `CONTROL_PORT=<番号>` と書く)
- UI がエンジンを子プロセスとして起動し、接続する。接続は1本。切れたらエンジンはそのまま出力を続け、次の接続を待つ(**UI が落ちても映像は止まらない**)
- 両方向とも、UTF-8 の JSON を1行ずつ(改行区切り)。知らない項目は無視する。壊れた行は捨てる

## エンジン → UI

### `hello`(接続直後に1回)
```json
{"type":"hello","protocol":1,"displays":[{"index":0,"name":"\\\\.\\DISPLAY1","width":1920,"height":1080}]}
```

### `state`(1秒に10回。毎回、全体を送る。差分ではない)
```json
{"type":"state","time":1794000000.1,
 "match":{"state":"locked","song":"曲名","file":"C:\\mv\\a.mp4","pos":102.3,"duration":245.0,"speed":1.03,
          "conf":85.2,"locked_for":40.2,"refined_ago":12.0,"next_refine_in":3.0,"correcting":false,
          "nudge_ms":0,"latency_ms":40,"reanalysis_sec":15,"mode":"auto"},
 "matcher":{"alive":true,"line_age":0.2,"level_db":-18.5},
 "output":{"display":1,"fullscreen":true,"width":1920,"height":1080,"fps":60.0},
 "layers":[
   {"id":"generic","kind":"manual","name":"汎用素材","opacity":1.0,"blend":"normal","link":"when_no_match","link_factor":0.0,
    "file":"C:\\v\\loop.mp4","pos":3.2,"duration":16.0},
   {"id":"auto","kind":"auto","name":"自動(MV)","opacity":1.0,"blend":"normal","link":"always","link_factor":1.0,
    "file":"C:\\mv\\a.mp4","pos":102.3,"duration":245.0}
 ]}
```
- `match.state`:`listening`(待機)/ `checking`(見つけて持続条件を確かめている)/ `pending`(確認待ち)/ `locked` / `releasing`。
  ロックしていないとき `song` などは `null`
- `matcher.level_db`:入力の最大(dBFS)。わからなければ `null`。`alive` は照合の側から行が届いているか
- `layers`:**並びは重ね順(先頭が一番下)**。`link_factor` は連動による係数(0〜1)。`file` は何も入っていなければ `null`
- `auto` レイヤーは必ず1つある。`file`・`pos` は `match` と同じ内容
- `output` には次の**任意の項目**が付くことがある(011。古いエンジンにはない。UI はなくても動くこと)。すべて直近 10 秒の値:
  - `fps` は「画面の更新の速さ」(描画の回数)。映像そのもののなめらかさとは別に、次の項目で見る
  - `frame_ms_p50` / `frame_ms_p95` / `frame_ms_max`:フレームの間隔(ms)の中央値・95%・最大
  - `work_ms_p50` / `work_ms_p95` / `work_ms_max`:1 フレームの処理(ms。表示の待ち=垂直同期の待ちを除く)。`wait_ms_p50` / `wait_ms_p95`:表示の待ち
  - `late_frames`(起動から)/ `late_frames_10s`:間に合わなかったフレーム(間隔がリフレッシュの 1.5 倍を超えた)の数
  - `decode_stalls`(起動から)/ `decode_stalls_10s`:デコードが間に合わず同じ絵を出した回数(動画の 1 フレームにつき 1 回。見えているレイヤーだけ数える)
  - `unpresented_10s`:画面に出せなかったフレーム(最小化など)。`refresh_hz`:出力先の画面のリフレッシュレート
  - `focused` / `minimized`:出力の窓が前面か・最小化されているか

## UI → エンジン

| コマンド | 例 | 段階 |
|---|---|---|
| ナッジ | `{"cmd":"nudge","ms":10}`(足す値。`"reset":true` で 0 に戻す) | 1 |
| 遅延補正 | `{"cmd":"set_latency","ms":40}` | 1 |
| MVを下げる | `{"cmd":"release"}` | 1 |
| 再ロック | `{"cmd":"relock"}` | 1 |
| 再解析の間隔 | `{"cmd":"set_reanalysis","sec":15}`(0 = オフ) | 1 |
| 出力 | `{"cmd":"set_output","display":1,"fullscreen":true}` | 1 |
| 終了 | `{"cmd":"quit"}` | 1 |
| 不透明度 | `{"cmd":"set_opacity","layer":"auto","value":0.62}` | 2 |
| クリップの起動 | `{"cmd":"trigger_clip","layer":"generic","file":"C:\\v\\x.mp4","loop":true,"speed":1.0}` | 2 |
| レイヤーを空にする | `{"cmd":"stop_layer","layer":"generic"}` | 2 |
| 連動設定 | `{"cmd":"set_link","layer":"logo","link":"always"}` | 2 |
| レイヤーの追加 | `{"cmd":"add_layer","id":"logo","name":"ロゴ","index":2}` | 2 |
| レイヤーの削除 | `{"cmd":"remove_layer","layer":"logo"}`(`auto` は消せない) | 2 |
| 並べ替え | `{"cmd":"move_layer","layer":"auto","index":0}` | 2 |
| ブレンド | `{"cmd":"set_blend","layer":"logo","mode":"add"}`(`normal` / `add` / `screen` / `multiply`) | 3 |
| 切り替えモード | `{"cmd":"set_mode","mode":"confirm"}` | 3 |
| 確定・却下 | `{"cmd":"confirm"}` / `{"cmd":"reject"}` | 3 |

- 段階は作る順番。**段階1だけでも本番に出せること。** エンジンは知らないコマンドを無視し、標準エラーに書く
- 失敗(ファイルがない、など)は次の `state` に反映されるだけでよい。加えて `{"type":"error","message":"…"}` を送ってよい
- **クリップの並び(どのレイヤーのどの列に何があるか)は UI が持つ。** エンジンが知るのは、レイヤーと、いま流しているファイルだけ
- 手動レイヤーにクリップが起動されていて `link` が `when_no_match` のとき、MV がロックしたら隠れ、外れたら戻る(仕様どおり)

## 出力プレビュー(段階3)
`--preview-port <番号>` で別の TCP ポートを開く。接続すると、いま出している絵を縮小したもの(幅 320、RGBA8)を1秒に10回ほど送る。
1枚は `幅(u32 LE) 高さ(u32 LE) 画素(幅×高さ×4 バイト)`。プレビューの取り出しで出力が遅れてはいけない(遅れそうなら間引く)。

**頻度(011)**:接続した側は、同じ接続に UTF-8 の JSON を1行送って頻度を選べる。`{"fps":5}`(1秒あたりの枚数。0〜10、0 = 送らない。既定は 10。接続し直すと既定に戻る)。
エンジンは選ばれた頻度より多くは取り出さない(0 のときは取り出しそのものをしない)。知らない行は無視する。
この行を読まない古いエンジンは 1秒に10回のまま送るので、UI の側でも間引く。UI は設定(オフ / 5 / 10、既定 5)に従い、窓が前面でないときは 2、最小化中は 0 を送る。

## 照合の側に足すもの
`docs/tasks/005-live-quick-build.md` の行に、任意の項目 `"level_db"`(その塊の入力の最大、dBFS)を足す。なくても動くこと。
照合データの作成(`build_library`)には `--json` を足し、1曲ごとに `{"file":"…","status":"done"|"failed","error":"…","index":3,"total":30}` を標準出力に書く(UI のライブラリ表示用)。
