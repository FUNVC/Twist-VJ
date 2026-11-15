# UIモック報告(ui-brief §9 への返答)

> 2026-11-16。Figma:`VJ Design System`(https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System)
> ブリーフ:`ui-brief.md`。トークン:`tokens.json`。コンポーネント:`components.md`。

## 1. 作った画面(VJ Screens ページ)

| # | 画面 | Figma |
|---|---|---|
| 1 | 本番・ロック中(代表) 1920×1080 | [node 2027:2](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2027-2) |
| 1 | 本番・ロック中 1366×768 | [node 2033:3794](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2033-3794) |
| 2 | 本番・待機 | [node 2029:524](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2029-524) |
| 3 | 本番・確認待ち | [node 2029:1152](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2029-1152) |
| 4 | 本番・解除中 | [node 2029:1799](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2029-1799) |
| 5 | 仕込み(ライブラリを開き解析中、クリップをドロップ中) | [node 2030:1819](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2030-1819) |
| 6 | 会場セットアップ(設定パネル) | [node 2031:2461](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2031-2461) |
| 7 | はじめて開いたとき | [node 2032:2911](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2032-2911) |
| 8 | 困ったとき(+注釈) | [node 2033:3207](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2033-3207) |
| 9 | コンポーネント一覧(§6 の全状態) | [node 2035:4024](https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2035-4024) |

画面はすべて VJ Components のインスタンスで組んである。状態の違う画面は、同じ骨格のまま variant を切り替えただけ。

## 2. 領域分け(§3)

**ブリーフの案をそのまま採用**:A トップバー / B レイヤースタック(左・可変)/ 右カラム(C 出力プレビュー → D 自動照合 → E ライブラリ)/ F キーヒント。

| 領域 | 1920×1080 | 1366×768 | 考え方 |
|---|---|---|---|
| A | 高さ40(`size/topbar`) | 同じ | 端から:ロゴの置き場所 → セット名・未保存 → 音声入力 → 出力 → (空き)→ 負荷 → 設定 |
| F | 高さ36(`size/keyhint-bar`) | 同じ | 右端に「キーの対象」 |
| 右カラム | 560(`size/side-column`) | 400(`size/side-column-min`) | 幅は固定、B が残りを取る。C は16:9固定 |
| B | 残り(約1336) | 残り(約942) | レイヤー行の左 360 は固定。クリップ列が収まらなければ横スクロール(1366 では約3.5個見える) |
| E | 本番中は高さ40の1行に畳む | 同じ | 仕込みでは開き、D を1行に畳む(画面5)。**D と E は片方を開くと片方が畳まれる** |

- 最小:1366×768。これより小さい窓は想定しない(提案)。右カラム 400 未満にはしない
- 最大:2560 幅などでは B だけが広がる(クリップがより多く見える)。右カラムは 560 のまま
- 1366 では D をコンパクト表示にする(サムネ・説明・設定の読み取り表示・合わせ直し/次の再解析を隠す)

## 3. デザインシステムに追加したもの

すでに Figma で追加済み。今後の変更は `tokens.json` と Figma を両方直す。

### トークン

| 追加 | 理由 |
|---|---|
| `state/listening` `pending` `locked` `releasing`(各 `-muted`) | 自動照合の4状態を、行・パネル・バッジで同じ色で示すため。待機=ニュートラル、確認待ち=雫(光る)、ロック中=瑠璃(落ち着き)、解除中=くすんだグレー |
| `danger/default` `danger/muted` | エラー(無音・出力先なし・ファイル欠落・解析失敗)。従来の `live/*` は「ON AIR」の意味なので分けた |
| `meter/track` `ok` `hot` `clip` | レベルメーターと確信度メーター |
| `focus/hover-target` | 「ショートカットの対象=カーソルの下」を示す枠。キーボードフォーカス(`border/focus`)とは別物 |
| `motion/fast` 80・`base` 120・`max` 150・`pulse-period` 1600・`release-fade` 2000(ms) | ブリーフの「150ms 以下」を値にした。時間のトークンが無かった |
| `size/keycap` `topbar` `keyhint-bar` `layer-strip` `layer-row` `layer-thumb-width` `side-column` `side-column-min` `meter-height` | 画面の骨格の寸法 |

あわせて、すべての VJ 変数にスコープを設定した(背景=塗り、文字=文字色、枠=線、余白=間隔…)。Primitives は公開対象外にし、コンポーネントからは Semantic だけを参照する。

### コンポーネント

新規:Clip、Layer Strip、Auto Row Summary、Match Panel、Output Preview、Knob、Blend Select、Segmented Switch、Level Meter、Confidence Meter、State Badge、Keycap、Key Hint、Key Button、Library Row、アイコン31個。
既存に追加:Fader に Fine(Shift 微調整)と Modified(初期値と違う)。
アーカイブ(MVP外):Beat Indicator、BPM Display、旧 Clip Slot。

### まだ足りないもの(作っていない)

| 追加したいもの | 理由 |
|---|---|
| Match Panel に `Density=Compact` | 1366 では画面ごとに隠す指定をしている。部品の variant にしたほうが実装と揃う |
| Segmented Switch の3択 | 再解析の間隔(オフ / 15秒 / 30秒)。設定パネルでは手組みで代用した |
| Alert Banner / Alert Chip | 画面8で手組みした。エラーの出し方を部品として固定したい |
| 負荷の詳細ポップオーバー | §4 A の「クリックでレイヤーごとの負荷(提案)」。描いていない |
| ドラッグの影(OS からのファイルドロップ) | 画面5で手組み |

## 4. 「提案」の箇所で選んだ形

| 箇所 | 選んだ形 | 理由 |
|---|---|---|
| 表示言語 | 日本語。Lock / Nudge / Key Shift などは英語のまま | ブリーフどおり |
| 領域分け | §2 のとおり | ブリーフの案で 1366 まで収まった |
| 待機→ロックの約1.5秒 | **見せる**。State Badge の `Checking`(照合中:loader アイコン、枠だけ少し強く) | 何も起きていないように見える時間を作らない。動きは待機よりわずかに増える程度 |
| 設定パネル | 右からスライド、幅480、右カラムの上に重なる。B は隠さない | 全画面を覆わない。レイヤーとクリップは見えたまま |
| 再生中のクリップの色 | `accent`(瑠璃)。`live`(赤)は使わない | 静かな画面(原則4)。各行に1つずつ再生中があるので、赤だと常に騒がしい |
| 押した瞬間 | 再生中バッジと進捗が即座に出て、雫色のフラッシュが一瞬かかる | 「押し込んだ」ではなく「もう鳴っている」 |
| 連動で隠れている | サムネに eye-off、名前の下に「連動で非表示(MV再生中)」を瑠璃色で、不透明度とクリップ列を薄く | 自分で不透明度0にした状態(数字が 0%)と見分ける |
| 確信度 | 5本の棒(本数=強さ)+「確信度 高」 | 数字より強さ。色が読めなくても本数で読める |
| ブレンドモードの項目 | Normal / Add / Screen / Multiply / Overlay / Lighten | 仕様に無いので仮置き |
| マイク無音の警告 | 数秒(仮に3秒)続いたら出す | 曲間の無音で毎回出ないように |
| キーの割り当て | `components.md` の表(仮) | 仕様未決 |

## 5. 決まっておらず、決めないと描けなかった点

1. **キーの割り当て**。仮で描いた。特に「MVを下げる」(Del)と「レイヤー停止」(S)は誤爆したくない操作
2. **ブレンドモードの種類**
3. **ライブラリの曲の MV ファイルが消えていたとき** の動き。仕様の解析状態(未解析/解析中/済み/失敗)に「見つからない」が無い。モックでは「曲は当たったが汎用素材のまま続け、D の上にバナー、ライブラリの集計に『見つからない』」と描いた
4. **解除の理由を見せるか**。データモデルは理由(曲が終わった・聞こえない・尺が尽きた・下げた)を流すので、モックでは解除中の説明文に理由を出した
5. **確認待ちのまま放っておいたらどうなるか**(時間切れで待機に戻る? 曲が終わるまで待つ?)。描いていない
6. **マイク無音の判定時間**(上の仮3秒)。出力は止めず汎用素材を流し続ける前提で描いた
7. **出力「停止中」と「出力先なし」の違い**。前者はユーザーが止めた、後者はディスプレイが無い、と分けて描いた
8. **不透明度・速度などの初期値**。Modified(初期値と違う)の基準になる
9. **レイヤーの削除の手段**。追加ボタンは描いたが、削除(右クリックメニュー? キー?)は未決
10. **`live/*` トークンの扱い**。この製品では使わなかった。消すか、出力中の表示に使うか
11. **製品名・ロゴ**。トップバー左に88×24の置き場所だけ空けた
12. UIフォント Gen Interface JP は Figma に無いため Noto Sans JP で代用している(寸法は同じ前提)
