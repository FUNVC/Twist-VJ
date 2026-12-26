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
照合データの作成(`build_library`)には `--json` を足し、1曲ごとに `{"file":"…","status":"done"|"failed","error":"…","index":3,"total":30}` を標準出力に書く(UI のライブラリ表示用)。終了コードは、照合データを書けたら 0、作っている間に MV が見つからなくなって書かなかったら 3、ほかの失敗は 1 か 2。

---

# 追加 v1.1:マスターテンポと、拍ごとのスロット切り替え(2026-11-16)

仕様は `docs/product/spec.md` の「拍ごとの切り替え」。既存の項目とコマンドは変えない。ここにあるものはすべて追加で、相手が知らなくても動くこと。

## 照合の側 → エンジン(行に足す任意の項目)
```json
{"t":123.5,"epoch":1794000000.123,"cands":[],"level_db":-12.0,
 "tempo":{"bpm":128.02,"beat_epoch":1794000000.050,"conf":0.82}}
```
- `bpm`:いま聞こえている音のテンポ。`beat_epoch`:拍の頭の1つがマイクに入った時刻(UNIX 秒)。`conf`:0〜1。わからないときは `tempo` を付けないか `null`
- テンポの解析は、照合が当たっているかどうかに関係なく **常に動く**

## エンジンのマスターテンポ
エンジンは1つの「マスターテンポ」(BPM と拍の位置)を持ち、止めずに進め続ける。
- `source = "auto"`:解析の値に合わせる(急に飛ばさず、なめらかに寄せる。確信度が低い値は使わない)。解析が取れなくなったら **最後のテンポのまま進める**(`"hold"` と表示)
- `source = "manual"`:タップや ± で人が決めた値。解析の値では上書きしない。`tempo_auto` で `auto` に戻る
- 拍の位置には遅延補正(`latency_ms`)を、映像と同じ向きでかける

## `state` に足す項目
```json
"tempo":{"bpm":128.0,"source":"auto","beat_count":5123,"beat_phase":0.37,
         "detected_bpm":127.9,"detected_conf":0.82}
```
- `beat_count`:起動からの拍の通し番号(整数)。`beat_phase`:いまの拍の中での位置(0〜1)。`state` は1秒に10回なので、
  UI は `bpm` と受け取った時刻から拍の点滅を自分で進める
- `source`:`auto` / `hold` / `manual`。`detected_*` は解析の生の値(なければ `null`)

レイヤーに足す項目:
```json
{"id":"generic", …, "sequence":{"files":["C:\\v\\a.mp4","C:\\v\\b.png"],"index":1,"step_beats":2}}
```
`sequence` は切り替えを使っていないレイヤーでは `null`。`index` はいま出しているもの。レイヤーの `file` は、いま出しているファイル。

## コマンド

| コマンド | 例 | 意味 |
|---|---|---|
| タップ | `{"cmd":"tap"}` | 受け取った時刻を1拍として数える。2 秒以内の間隔で 2 回以上続くと、BPM と拍の位置を決めて `manual` にする |
| BPM の補正 | `{"cmd":"bpm_adjust","delta":1.0}` | いまの BPM に足す。`manual` になる。拍の位置は保つ |
| BPM の指定 | `{"cmd":"set_bpm","bpm":128.0}` | `manual` になる |
| 倍・半分 | `{"cmd":"tempo_scale","factor":2.0}`(または 0.5) | 解析が倍や半分のテンポを拾ったときの直し。`auto` のまま、以後の解析の値にも同じ倍率をかける |
| 拍の頭を合わせる | `{"cmd":"beat_resync"}` | 受け取った時刻を拍の頭にする。BPM は変えない |
| 自動に戻す | `{"cmd":"tempo_auto"}` | `auto` に戻す。倍率は 1 に戻す |
| 切り替えの設定 | `{"cmd":"set_sequence","layer":"generic","items":[{"file":"C:\\v\\a.mp4","loop":true,"speed":1.0},{"file":"C:\\v\\b.png"}],"step_beats":1}` | 下を参照 |

### `set_sequence`
- `items` が 0 個:切り替えをやめる(レイヤーは空になる)。1 個:それを出し続ける。2 個以上:`step_beats` 拍ごとに、並び順で次へ **カットで** 切り替えてループする
- `step_beats`:1 / 2 / 4 / 8。切り替えの時刻は `beat_count` を `step_beats` で割り切れる拍の頭(どのレイヤーも同じ拍で切り替わる)
- `items` の動画はすべて裏で再生し続け、切り替えは「どれを見せるか」だけにする(切り替えの瞬間に読み込みで待たせない)。
  動画は見えていない間も進み続ける。画像は負荷がかからない
- 同じ `items` で `step_beats` だけ変えた場合や、`items` の一部だけ変えた場合に、残るものの再生を最初からやり直さない
- 切り替え中のレイヤーに `trigger_clip` が来たら、切り替えをやめてそのクリップを出す。`stop_layer` も切り替えをやめる
- 連動(`when_no_match`)で隠れている間は、いままでどおりデコードを止めてよい。戻ったときは、そのときの拍に合う位置から続ける

---

# 追加 v1.2:ロック中の曲の一致数

理由と数え方は [ADR 0006](adr/0006-unlock-by-following-locked-song.md)。既存の項目は変えない。相手が知らなくても動くこと。

## 照合の側 → エンジン(行に足す任意の項目)
```json
{"t":123.5,"epoch":1794000000.123,"cands":[],
 "follow":[{"song":"id","file":"path/to/mv.mp4","pos":45.678,"speed":1.03,"hits":7}]}
```
- `follow`:照合の側が追っている曲(最大 2 つ)。`song` と `file` は `cands` と同じで、エンジンはこの組で曲を引く。`pos` はその行の時点での原曲の位置(秒)、`speed` は再生速度、`hits` は直近 2 秒で一致のあった入力側アンカーの数
- 追っている曲がなければ空の配列。追うためのデータ(`pairs.bin`)がない照合データでは `follow` を付けない
- エンジンは、ロック中の曲が `follow` にある行では `hits` で外す判定をし、ない行では `cands` で判定する

---

# 追加 v1.3:照合データの差し替え

理由は [ADR 0007](adr/0007-watch-and-hot-swap-library.md)。行とコマンドは変えず、`state` に任意の項目を 1 つ足す。UI と照合の側は、照合データのフォルダを通してやり取りする。

- UI は新しい照合データを別のフォルダに全部書いてから、ファイルごとに名前を変えて本番の場所に移す。書きかけのものを本番の場所に置かない
- UI は、前の `songs.json` を最初に外し、新しい `songs.json` を最後に置く。`songs.json` があれば、ほかのファイルもそろっている
- 照合の側は `songs.json` の更新時刻と大きさを 1 秒ごとに見て、変わっていたら裏で読む。読めなければ、前の照合データのまま続ける
- 照合の側の起動が差し替えと重なったら、読めるまで読み直す。フォルダが変わらないまま 3 秒読めなければ終了する
- `state` の `matcher.ended`(任意):照合の側が終了していれば `true`。`alive` は照合データを読んでいる間や入力の途切れでも `false` になるので、終了したかはこの項目で見る。古いエンジンにはなく、UI は `false` とみなす
- UI は、照合データを差し替えたときに `matcher.ended` が `true` なら、エンジンを起動し直す
- 差し替えの前後で、行の `t`・`epoch`・`tempo` は途切れない。同じ MV の `song` と `file` も変わらない
