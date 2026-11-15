# 006 UI の土台(トークン、基本ウィジェット、ギャラリー)

## 目的
本体のUIを作り始める。最初に、Figma のデザインシステムを Rust 側の「トークン」と「ウィジェット」に移し、
それを一覧できるギャラリーを作る。以後の画面はこの部品だけで組む。

## 参照
- `docs/design/ui-brief.md`(§2 見た目と操作感の決まり、§6 コンポーネントと状態)
- `docs/design/README.md`(Figma のリンク。**モックと docs が食い違うときは docs を優先する**)
- `docs/product/decisions.md`(操作感の決まりごと、デザインの方向)
- `docs/architecture/stack.md`(iced 0.14。エンジンをUIライブラリに依存させない)
- `docs/archive/handoff-v1.md` の §9「エージェントに守らせる仕組み」(有効な部分)
- Figma:fileKey `GMqxrEMkVW5cvkcWFERlZc`
  - Foundations:`2004:3`(色・文字・余白・角丸・効果)、`2035:5853`(追加トークン:照合の状態、メーター、時間 motion/*、寸法 size/*)
  - Components:ページ `2005:2`。この指示書の対象は下の「やること 3」に挙げたものだけ
  - 「09 コンポーネント一覧」:`2035:4024`(状態を並べた見本。ギャラリーの見比べ先)

## 前提
- 置き場所は `crates/ui-kit`(トークンとウィジェット)と `examples/gallery`(ギャラリー)。ほかのクレート、`app/`、`spikes/`、`packaging/` に触らない
  (今日の本番で使う試作版が `spikes/` と `crates/match` にある。壊さないこと)
- UI ライブラリは iced 0.14。実装前に、いま公開されている版と API を docs.rs などで確かめること(記憶に頼らない)
- **色・余白・文字・角丸・時間を、ウィジェットのコードに直接書かない。** 必ずトークンから取る
- フォントは Noto Sans JP と JetBrains Mono(どちらも SIL OFL)。ファイルを `crates/ui-kit/assets/fonts/` に置き、ライセンス文も一緒に置く。
  配布元は公式(Google Fonts / JetBrains)のものを使う
- 製品名をコードやクレート名に入れない

## やること
1. **トークン**:Figma の変数を `docs/design/tokens.json` に書き出す(色はセマンティックな名前を正とし、パレットは参照元として残す。
   文字スタイル、余白、角丸、枠線、寸法 size/*、時間 motion/*、効果)。Figma にあって読み取れなかったものは、推測で埋めずに報告する
2. **テーマ**:`tokens.json` から Rust のテーマ(定数または構造体)を作る。手で写さず、ビルド時の生成か実行時の読み込みにする。
   どちらにしたかと理由を報告する。数値は等幅数字(JetBrains Mono)で出す仕組みを含める
3. **基本ウィジェット**(Figma の Components にある状態をすべて):
   Button(4種)、Badge、Toggle、Fader(横・縦、微調整・初期値と違う、を含む)、Knob、Number Field、Tab、Panel Header、Parameter Row、
   Keycap、Key Hint、Key Button、State Badge、Level Meter、Confidence Meter、Segmented Switch、Blend Select、アイコン(Figma の Icons の 31 個)
   - つまみとフェーダーの操作:Shift+ドラッグで微調整、ダブルクリックで初期値、ホバー中のホイールで増減
   - アニメーションは `motion/max`(150 ms)以下
4. **ギャラリー**:`examples/gallery` で、上のウィジェットを状態ごとに並べて表示する。実際に操作できること。
   画面を PNG に保存して終了する引数をつける(見比べと、今後の崩れの検出に使う)
5. **直書きの検査**:`crates/ui-kit` のウィジェットのコードに色や寸法の直書きがないことを確かめる検査(テストまたはスクリプト)を1つ作る
6. **見比べ**:ギャラリーの PNG と Figma の「09 コンポーネント一覧」を見比べ、違いを直す。直しきれなかった違いは一覧にして報告する

## やらないこと
- このソフト専用の大きな部品(Clip、Layer Strip、Auto Row Summary、Match Panel、Output Preview、Library Row)と画面のレイアウト。次の指示書 007 で行う
- エンジン・照合との接続、映像の表示
- テーマのホットリロード(トークンを実行時に読み直す仕組み。作りやすい形にはしておく)
- Figma のファイルへの書き込み
- MIDI 割り当て中・モジュレーション中の状態

## 完了条件
```
cargo build -p ui-kit -p gallery
cargo test -p ui-kit                      … 直書きの検査を含めて通る
cargo run -p gallery -- --screenshot <出力.png>   … PNG を書いて終了する
cargo run -p gallery                      … 窓が開き、ウィジェットを操作できる
```
`cargo build --workspace` が通ること(ほかのクレートを壊していないこと)。

## 報告
終わったらこの節に追記する。

- 作ったものと、ギャラリーの PNG の置き場所(リポジトリの外。`G:\vj-work\ui\` など)
- iced の版と、使った機能(独自ウィジェット、canvas、shader など)。詰まった点
- トークンの持ち方(生成か読み込みか)と、Figma から読み取れなかったもの
- Figma との違いで残ったもの
- デザインシステムに足したほうがよいもの、直したほうがよいもの(オーナーへの提案)
- 日本語の表示と IME について確かめたこと
- 007(専用の部品と画面)に進むときに決める必要があること
