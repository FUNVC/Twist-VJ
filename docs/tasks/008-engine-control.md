# 008 エンジンに制御の口とレイヤーを足す(今日の本番に間に合わせる)

## 目的
オーナーが **今日 18 時の本番で、UI つきの版を使う**。試作の再生プログラム(`spikes/sync-playback` の `live`)をエンジンとして使い、
UI から操作できるように制御プロトコルを足す。続けて、手動レイヤーを複数持てるようにする。
検証は最小限、実装を早く。ただし **止まらない・黒画面にならない** は最優先で、いま動いている動作を壊さないこと。

## 参照
- `docs/architecture/control-protocol.md`(UI との約束。**これがこの指示書の中心**。勝手に変えない。変える必要が出たら、変えずに報告する)
- `docs/product/spec.md` の「レイヤー」「自動照合」
- `docs/tasks/005-live-quick-build.md`(いまの `live` の動きと、照合の側との約束)
- `spikes/sync-playback/README.md`、`crates/match/README.md`、`packaging/`

## 前提
- 触ってよいのは `spikes/sync-playback/`、`crates/match/examples/`(`live.rs` と `build_library.rs` への追加のみ)、`packaging/`。
  `app/`、`crates/ui-kit/`、`examples/gallery/` には触らない(別の担当が編集中)。`crates/match/src/` の照合の中身は変えない
- 既存の引数とキー操作は、そのまま動き続けること(制御の接続がなくても、いまの試作版と同じに使える)
- 朝に作ったインストーラー(`preview-20261116-0342-b19d76c`)が保険として残っている。それでも、区切りごとにビルドが通り動く状態を保つ

## やること(段階ごと。上から順に、区切りごとに動く状態にする)

### 段階1:制御の口
1. `--control-port`:接続を受け、`hello` と、1秒に10回の `state` を送る。接続が切れても出力を続け、次の接続を待つ
2. 段階1のコマンド(ナッジ、遅延補正、MVを下げる、再ロック、再解析の間隔、出力先とフルスクリーン、終了)
3. `state.match` を埋める(`checking` を含む)。`state.matcher`(行が届いているか、入力レベル)。`state.output`
4. 照合の側:行に `level_db` を足す。`build_library` に `--json` を足す
5. 制御の読み書きで描画が遅れないこと(別スレッド。詰まったら古い `state` を捨てる)

### 段階2:レイヤー
6. 手動レイヤーを複数持つ。重ね順、不透明度、連動設定(常に表示 / MVがないときだけ)。隠れている間はデコードを止める
7. クリップの起動(ループ、速度)、レイヤーを空にする、追加・削除・並べ替え。起動は押した瞬間に見えること(先頭フレームまでの時間を測って報告する)
8. いまの「汎用素材のフォルダを順に流す」動きは、制御の接続がないときの既定として残す

### 段階3:仕上げ
9. 出力プレビュー(`--preview-port`)、ブレンドモード、確認待ちモード(`pending`、確定・却下)

### まとめ
10. `packaging/`:インストーラーに UI(`app.exe`。007 の担当が作る)を含め、スタートメニューから UI を起動する形にする。
    いまの試作版(UI なし)の起動も残す。**`app.exe` がまだなくても配布物が作れること**(あれば入れる)

## やらないこと
- UI(`app/`)
- 照合の方式や精度に関わる変更
- 本体のクレート(`crates/engine`、`crates/media`)への作り直し。今日は試作のまま使う。本体への移し方は報告に書く
- 網羅的な検証

## 完了条件
```
sync-playback.exe live <汎用素材> --window --exit-after 30 --control-port 47800 --from-cmd "<照合の起動>"
  … 別の端末から接続すると hello と state が届き、コマンド(ナッジ、MVを下げる、不透明度、クリップの起動)が効く
```
確かめるための小さな道具(接続して状態を表示し、コマンドを送る)を作ってよい。音を出すコマンドは実行しない。窓は自動的に閉じる形で確かめる。

## 報告
終わったらこの節に追記する(段階ごとに。短くてよい)。

- できた段階と、確かめたこと・確かめていないこと
- 制御プロトコルで決めきれなかった点、UI の担当に伝えるべきこと
- レイヤーを増やしたときの負荷(同時にデコードする本数と、1フレームの処理時間)
- 本番で起きそうな問題と対処

### 段階1 完了(2026-11-16 08:45、実装エージェント)— UI の担当・監督向けの先出し

**段階1 完了。** あわせて段階2(レイヤー)・段階3 のコマンド(ブレンド・確認待ち・プレビュー)も入っている(下の「確かめたこと」参照)。
ビルドは `spikes/sync-playback` で `cargo build --release`。exe は `G:\vj\spikes\sync-playback\target\release\sync-playback.exe`。

**起動のしかた**(UI がエンジンを子プロセスとして起動する形):
```
sync-playback.exe live <汎用素材フォルダ> --display 1 --control-port 0 --from-cmd "<照合の起動コマンドを書いた .cmd のパス>"
  … 標準エラーに CONTROL_PORT=<番号> が出る(0 のとき空きを選ぶ。番号を決め打ちしてもよい:--control-port 47800)
  … 窓で試すときは --window(--status で状態の文字も出す)
  … 出力プレビュー:--preview-port 0(標準エラーに PREVIEW_PORT=<番号>)
```
- 照合の側の起動:`matcher-live.exe <照合データ> [--device N]` を .cmd に書き、そのパスを `--from-cmd` に渡す(`packaging/launch.ps1` と同じ)。`--from-cmd` で起動した照合の側は窓を出さない
- 照合の側の行に `level_db` が付くようになった(`crates/match/examples/live.rs`)。`build_library --json` も入れた
- 確認用の道具:`sync-playback.exe ctl <ポート> [台本] --for 秒 --every 秒`(届いたものを表示し、台本「秒 JSON」の行を送る)

**実際に送っている state の例**(`--window`、照合は `--simulate clean.wav`。ロックして 2 秒後。1 行。読みやすく改行した):
```json
{"type":"state","time":1794785764.13,
 "match":{"state":"locked","song":"bilibili_BV1U1WR6YEYh_852x480","file":"G:\\VJMV\\MV\\bilibili_BV1U1WR6YEYh_852x480.mp4",
          "pos":3.816,"duration":183.79,"speed":0.9443,"conf":29.73,"locked_for":1.036,"refined_ago":0.042,"next_refine_in":13.95,
          "correcting":true,"nudge_ms":0.0,"latency_ms":0.0,"reanalysis_sec":15.0,"mode":"auto"},
 "matcher":{"alive":true,"line_age":0.006,"level_db":-8.1},
 "output":{"display":0,"fullscreen":false,"width":853,"height":480,"fps":165.2},
 "layers":[
  {"id":"generic","kind":"manual","name":"汎用素材","opacity":1.0,"blend":"normal","link":"when_no_match","link_factor":0.43,
   "file":"G:\\vj-work\\generic\\generic_01_testsrc.mp4","pos":3.9,"duration":10.0},
  {"id":"auto","kind":"auto","name":"自動(MV)","opacity":1.0,"blend":"normal","link":"always","link_factor":1.0,
   "file":"G:\\VJMV\\MV\\bilibili_BV1U1WR6YEYh_852x480.mp4","pos":3.816,"duration":183.79}]}
```
hello の例:`{"displays":[{"height":1080,"index":0,"name":"\\\\.\\DISPLAY1","width":1920}],"protocol":1,"type":"hello"}`

**値の癖(UI の担当へ)**
- 項目の並びはアルファベット順で届く(`type` が先頭とは限らない)。JSON として読むこと
- 数は小数で届く(`nudge_ms` も `0.0`)。`duration` は ffmpeg が出した尺で、デコーダーが動き始めるまで `null`
- `song` は照合データの曲名(= MV のファイル名から拡張子を除いたもの)
- `auto` の `link_factor` は MV の混ぜ具合(フェード込み、0〜1)。ロックしていない・確認待ちのときは 0
- 汎用素材(`generic`)は `when_no_match`:MV が出きると 0.5 秒で 0 に下がり、MV が下がり始めると即 1 に戻る(最後の絵から再開)
- `match` に約束にない `checking: {"song","count","need"}` を足すことがある(持続条件を確かめている途中の曲)。無視してよい
- 手動レイヤーの項目に、約束にない `loop`・`speed`(クリップのとき)、`starting`(起動して最初のフレーム待ちのファイル)を足すことがある
- 失敗は `{"type":"error","message":"…"}` も送る(レイヤーがない、ファイルがない、起動できない、など)
- クリップの起動は、最初のフレームが来るまで前の絵を出し続け、来たら差し替える(この PC で 74〜91 ms)
- 接続は 1 本。新しい接続が来たら古い接続を切る。切れても出力は続く

### 段階2・まとめ・段階3 の報告(2026-11-16、実装エージェント)

**できた段階**:段階1・段階2・まとめ(packaging)・段階3(プレビュー、ブレンド、確認待ち)。約束(control-protocol.md)は変えていない。

**変えたファイル**
- `spikes/sync-playback/src/live.rs`(作り直し:レイヤー、コマンド、state)、`src/control.rs`(新:制御とプレビューの口)、`src/comp.rs`(新:重ねる描画)、
  `src/main.rs`(引数 `--control-port`・`--preview-port`、確認用の `ctl`)、`src/decoder.rs`(尺を読む)、`src/player.rs`・`src/sync.rs`(状態を取り出す口だけ。動きは同じ)、`README.md`
- `crates/match/examples/live.rs`(行に `level_db`)、`crates/match/examples/build_library.rs`(`--json`)
- `packaging/build_dist.sh`・`installer.iss`・`README-dist.txt`(app.exe があれば入れ、スタートメニュー「VJ」を app.exe に。UI なしの試作版の起動も残す)

**確かめたこと**(すべて `--window --exit-after`、照合は `matcher-live --simulate clean.wav`。音は出していない。`sync-playback ctl` で接続)
- 接続すると hello と state(1 秒に約 10 回)が届く。切断・再接続しても出力は続き、次の接続で hello から届く
- 段階1:nudge(+10 を 2 回で 20、reset で 0)、set_latency 40、set_reanalysis 30(`next_refine_in` が 30 から)、release(MV を下げ、同じ曲は別の曲が当たるまで出ない)、relock、set_output(窓のまま)、知らないコマンドは無視して標準エラーへ、壊れた行は捨てる、存在しないレイヤーには `{"type":"error"}`
- `match.state`:`listening` → `checking`(count 1→2、need 3)→ `locked`、release 後 `releasing` → `listening`。確認待ちモードで `pending` → confirm で `locked`(MV がフェードイン、汎用素材が下がる)
- 段階2:add_layer / trigger_clip(loop、speed 1.5・2.0)/ set_opacity / set_blend(add・multiply・screen)/ move_layer / set_link / stop_layer / remove_layer。壊れたファイルの trigger_clip は前の絵のまま error を返す
- クリップの起動から最初のフレームまで:74〜103 ms(この PC、1280x720)。最初のフレームが来るまで前の絵を出し続ける
- プレビュー:320x180 を 1 秒に約 10 枚受け取れた。ブレンドを変えると明るさの平均が変わる(multiply 66 / screen 138)
- 制御の接続なし(いまの試作版と同じ起動)でも、汎用素材と MV が切り替わる
- 配布物:app.exe なし(`APP_EXE=/nonexistent`)で `build_dist.sh` が通った(`vj-preview-setup-20261116-0837-b48cb06.exe`)。続けて既定のまま走らせると、その時点の `app/` がビルドでき、app.exe 入りのインストーラーができた(`vj-preview-setup-20261116-0841-b48cb06.exe`。中の app.exe は 08:41 時点の 007 の作りかけ)
- ビルドが終わってから、制御なしの起動をもう一度通した:MV 1363 フレーム・汎用素材 517・黒 15(起動直後だけ)、クリップの最初のフレームまで 92 ms

- `build_library --json`:1 本ごとに 1 行出る(汎用素材の 3 本で試し、音声のない動画・壊れた動画が `failed` と `error` つきで出た。`done` の行は MV で未確認)。日本語は `\uXXXX` で書かれる(JSON としては正しい)

**確かめていないこと**:フルスクリーン・2 台目のディスプレイへの `set_output`(この PC はディスプレイ 1 台)、マイク入力での通し、長時間(数時間)の連続、インストーラーを入れて app.exe から起動すること、reject(却下)

**負荷**(この PC、RTX 5070、165 Hz、1280x720 でデコード):MV 1 本+手動レイヤー 6 枚(ループ、不透明度 0.3、add)= 同時にデコード 7 本(ループの切れ目では次を先に起動するので一時的に +1)。
1 フレームの処理(描画の命令を出す前まで。デコード済みの絵の転送を含む)平均 0.79 ms・最大 6.5 ms、表示 165 fps を保った。レイヤー 2 枚のときは平均 0.2〜0.4 ms。
ノート PC ではデコード(ffmpeg が CPU で行う)が先に詰まるはず。**cargo のビルドが走っている間は、クリップの最初のフレームまで 2.8 秒かかり、MV が出なかった**(CPU を取り合うため)。

**UI の担当に伝えること**(段階1 の節の「値の癖」に加えて)
- 起動時のレイヤーは `generic`(下)と `auto`。UI のセットにレイヤーがあれば、`add_layer` で足し、要らなければ `stop_layer` / `remove_layer` する。`generic` も手動レイヤーなので、`trigger_clip` するとフォルダ順の再生はやめてそのクリップになる(戻す口はない。戻したいときはエンジンを起動し直す)
- `add_layer` の既定の連動は `always`。手動レイヤーは 16 枚まで
- ループしないクリップが終わると、そのレイヤーは空(`file: null`)になる
- `set_mode confirm` にした時点で出ている曲は確定済みとして扱う。確認待ちの間も MV は裏でデコードしているので、confirm するとすぐ出る
- `reject` は「MV を下げる」と同じ(その曲は、別の曲が当たるまで出ない)
- `set_output` の `fullscreen:false` は窓にして、そのディスプレイの左上近くに置く
- `output.fps` は描画の回数(垂直同期)。動画のフレームレートではない
- `level_db` は照合の側が 16 kHz に直した後の、0.5 秒の塊の最大。無音は -120

**本番で起きそうな問題と対処**
- CPU が足りない(MV が出ない、クリップの出だしが遅い):ほかのアプリ(ブラウザ、ビルド)を閉じる。手動レイヤーを減らす・不透明度 0 にする(隠れたレイヤーはデコードを止める)
- UI が落ちた:映像は出続ける。UI を起動し直して接続し直せばよい(エンジンは次の接続を待っている)。エンジンを UI の子プロセスにしていると、UI の終わり方によっては一緒に終わる可能性がある(UI 側で確かめてほしい)
- 制御のポートが使われている:エンジンは制御なしで動き続ける(標準エラーに書く)。`--control-port 0` を使えば起きない
- DX12 は失敗して Vulkan で動く(既知。起動が 1 秒ほど遅いだけ)
- MV が違う・止めたい:UI の「MV を下げる」(エンジンの窓が前にあれば D キーも効く)

**本体への移し方(メモ)**:`control.rs` はそのまま `crates/engine` の制御層にできる(コマンドの解釈は `live.rs` の `App::command`、状態は `App::state_json`)。
`comp.rs` の重ね方(オフスクリーンに重ね順、ブレンドは固定機能の合成)は本体の合成器の最小形。クリップの再生(`Clip`)は `crates/media` の再生器に置き換える。
同じプロセスに入れるときは、TCP の代わりにチャンネルでコマンドと state を渡せばよい(形はそのまま)。
