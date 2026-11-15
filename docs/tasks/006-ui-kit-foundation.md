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

### 進み具合 1(2026-11-16):トークン・テーマ・フォント — 007 向けの使い方

**iced の版と features**:iced 0.14.0。ルートの `Cargo.toml` の `[workspace.dependencies]` に
`iced = { version = "0.14", default-features = false, features = ["wgpu", "tiny-skia", "crisp", "canvas", "svg", "advanced", "thread-pool"] }`。
使う側は `iced = { workspace = true }` と `ui-kit = { path = "../crates/ui-kit" }` を書く。

**トークン**(`docs/design/tokens.json` から `crates/ui-kit/build.rs` がビルド時に生成。JSON を直せば再ビルドで反映)
- `ui_kit::color::*`(`iced::Color`、セマンティック。コンポーネントはこれを使う)/ `ui_kit::palette::*`(参照元。直接使わない)
- `ui_kit::dim::*`(`f32`。`SPACING_*`・`RADIUS_*`・`SIZE_*`・`BORDER_WIDTH*` など。tokens.json の `rust` 欄の名前そのまま)
- `ui_kit::comp::*`(`f32`。Figma の部品の形から読んだ寸法。変数にはないもの。例 `comp::TOGGLE_WIDTH`)
- `ui_kit::motion::*`(`u64` ミリ秒。`FAST` 80 / `BASE` 120 / `MAX` 150 / `PULSE_PERIOD` / `RELEASE_FADE`)。`ui_kit::ms(motion::FAST)` で `Duration`
- `ui_kit::text::*`(文字スタイル `ui_kit::TextStyle { font, size, line_height }`:`TITLE` `HEADING` `BODY` `LABEL` `CAPTION` `OVERLINE` `MONO_METER` `MONO_VALUE` `MONO_CAPTION`)
  - 使い方:`text::LABEL.text("再ロック")` → `iced::widget::Text`、`text::LABEL.colored("再ロック", color::TEXT_SECONDARY)`
- `ui_kit::effect::*`(`iced::Shadow`:`ELEVATION_OVERLAY` `GLOW_ACCENT` `GLOW_CUE` `GLOW_LIVE`)
- 数値の表示:`ui_kit::numeric::{signed, fixed, pad, with_unit}` で文字列をそろえ、`text::MONO_VALUE` / `MONO_CAPTION` で出す(等幅数字)

**フォントとテーマの登録**
```rust
let app = iced::application(boot, update, view)
    .theme(|_: &State| ui_kit::theme())
    .style(|_, theme| ui_kit::theme::base_style(theme));
ui_kit::setup(app).run()   // Noto Sans JP と JetBrains Mono を登録し、既定フォントを Noto Sans JP にする
```
- フォント:`ui_kit::font::{UI, MONO}`(`iced::Font`)、`ui_kit::font::weight(font, Weight::Bold)`、
  バイト列 `ui_kit::font::{NOTO_SANS_JP_BYTES, JETBRAINS_MONO_BYTES}`(可変フォント。`assets/fonts/` に OFL の文と一緒に置いた)
- アイコン:`ui_kit::icon::view(icon::LOCK, dim::SIZE_ICON_MD, color::TEXT_SECONDARY)`。31 個すべて `icon::ALL`

ウィジェット(`ui_kit::widget::*`)は続けて足す。名前を出したら変えない。

### 進み具合 2(2026-11-16):ウィジェット・ギャラリー・直書きの検査

**ウィジェットの公開 API**(`ui_kit::widget as w`。押せるものは iced の `Button` を返すので `.on_press(msg)` をつける。つけないと無効)
| 部品 | 関数 |
|---|---|
| Button | `w::button(label, Variant::{Primary,Secondary,Ghost,Danger})`、`w::icon_button(icon, label, variant)`、Focus 表示は `.style(w::button_style(variant, true))` |
| Keycap / Key Hint | `w::keycap(key, KeyState::{Normal,Emphasized,Pressed})`、`w::key_hint(key, label, state)` |
| Key Button | `w::key_button(key, label, KeyState)`(`Pressed` はキーボードのキーが押されている間に渡す)、`w::key_button_style(state)` |
| State Badge | `w::state_badge(BadgeState::{Listening,Checking,Pending,Locked,Releasing,Unanalyzed,Analyzing,Done,Failed})`。`BadgeState::label()/icon()/foreground()/background()` も公開 |
| Badge | `w::badge(label, Tone::{Live,Cue,Accent,Success,Warning,Neutral}, dot: bool)` |
| Fader(横・縦) | `w::fader(range, value, Orientation::{Horizontal,Vertical}).default_value(d).on_change(f).on_release(msg).length(len)` → `Element` に `.into()` |
| Knob | `w::knob(range, value).unit("ms").decimals(0).default_value(d).on_change(f)` → `Element::from(..)` |
| Segmented Switch | `w::segmented(a, b, Side::{A,B}, Some(fn(Side)->Msg))`(`None` で無効) |
| Level Meter | `w::level_meter(level 0..=1, db: Option<f32>, LevelState::{Silent,Ok,Clip})`(無音・過大の判定は呼ぶ側) |
| Confidence Meter | `w::confidence_meter(Confidence::{Low,Mid,High})` |
| Panel Header | `w::panel_header(title, meta: Option<String>, action: Option<(&str, Msg)>)` |
| Toggle | `w::toggle(on, Option<Msg>)` |
| Number Field | `w::number_field(value, unit, Option<impl Fn(String)->Msg>, on_submit: Option<Msg>)`、入力欄の style は `w::input_style`(テキスト入力全般に流用できる) |
| Tab | `w::tab(label, active)` |
| Parameter Row | `w::parameter_row(label, w::fader(..), value_text)` |
| Blend Select | `w::blend_select(BlendMode, on_select)`、`BlendMode::ALL` |
| その他 | `w::number(text, color)` / `w::number_small(..)`(等幅数字)、`w::divider()` |

操作の感度(Shift の倍率 0.1、ホイール 2%、ダブルクリック 400ms、つまみのドラッグ 200px で全域)は docs にも Figma にも値がないので、
`ui_kit::widget::interaction` に仮の値を置いた(見た目のトークンではないので tokens.json には入れていない)。

**ギャラリー**:`cargo run -p gallery`(操作できる)、`cargo run -p gallery -- --screenshot <出力.png>`(10 フレーム待って PNG を書いて終了)。
PNG は `G:\vj-work\ui\gallery.png`(1600×1000、表示倍率 1.0)。Figma の 09 の画像は `G:\vj-work\figma\09-components.png`。

**直書きの検査**:`crates/ui-kit/tests/no_literals.rs`。`src/` の手書きのコードに `Color::from_rgb*` / `Color { }` / `#RRGGBB` と、
0・1・2 以外の数値リテラルがないことを確かめる(`widget/interaction.rs` とテストのコードは除く。どうしても要る行は `// literal-ok: 理由`)。

## 報告(2026-11-16)

### 作ったもの
- `docs/design/tokens.json`:Figma の変数と照合。`font-family/ui` を Figma の文字スタイルに合わせ `Noto Sans JP` に直した(旧値 `Gen Interface JP`)。
  `component` 節を足した(Figma の部品の形から読んだ寸法・不透明度。変数にはない値)
- `crates/ui-kit`:`build.rs`(トークン生成)、`src/{lib,font,typography,theme,numeric,icon}.rs`、`src/widget/*.rs`、`assets/fonts/`(可変フォント2つ+OFL)、`assets/icons/`(31 個の SVG。Figma から書き出し)、`tests/no_literals.rs`
- `examples/gallery`:`src/main.rs`(起動・PNG 保存)、`src/view.rs`(一覧)
- ルートの `Cargo.toml`:`[workspace.dependencies]` に iced を足しただけ

### iced
- iced 0.14.0(crates.io の最新安定版。2026-11-16 に確認)。features は `wgpu, tiny-skia, crisp, canvas, svg, advanced, thread-pool`(既定の x11/wayland/web-colors 等は外した)
- 独自ウィジェット(`advanced`):Fader。canvas:Knob。svg:アイコン。ほかは button / container / text_input / pick_list / stack の style 上書き
- この PC で窓を開いて PNG を保存できた。003 で出た DX12 の初期化失敗は、今回の起動では表に出なかった(どのバックエンドで動いたかのログは取っていない)
- 詰まった点:特になし。iced 0.14 の `window::screenshot` で PNG を作れる

### トークンの持ち方
- **ビルド時の生成**にした(`build.rs` が `docs/design/tokens.json` を読み `OUT_DIR/tokens.rs` に定数を書く)。理由:
  定数(`const`)として使えて型が付き、名前を消すとコンパイルで気づける。実行時に JSON の場所を探さなくてよい(配布物が単純)。
  JSON の変更は `rerun-if-changed` で再ビルドに反映される。ホットリロードを足すときは、同じ JSON を実行時に読む `Tokens` 構造体を生成物に足せばよい
- 数値は等幅数字:`text::MONO_*`(JetBrains Mono)+ `numeric::{signed, fixed, pad, with_unit}`(マイナスは U+2212、符号つきで桁をそろえる)
- Figma から**変数として**読めず、今回の照合で確かめていないもの(tokens.json の既存の値をそのまま残した):
  `size/control-lg`、`size/icon-sm/md/lg`、`size/panel-header`、`decor/dot-size`、`decor/dot-gap`。
  motion/* と size/keycap ほか文字で書かれた寸法は 2035:5853 の文字と一致を確認した。色・文字スタイル・効果は変数と一致
- Figma の変数にない値(`component` 節に置いた):トグル 32×18・ノブ 12、フェーダーの溝 4・溝の角丸 2・つまみ 10×20・目印 2×10、つまみ 36・円弧 4・本体 24・指針 2×7・270°、
  メーターのセグメント 4×10・間隔 2・角丸 1・20 本(14/17 で色が変わる)・dB 欄 52、確信度の棒 4 幅・4〜14 高、バッジのドット 6、状態バッジ 高さ 20・アイコン 12、
  タブ 30+2、Parameter Row のラベル 64・値 40、Number Field 96、Blend Select 112、無効時の不透明度(Key Button 0.6・Segmented 0.4・Knob 0.5)

### Figma と docs の食い違い(docs を優先した)
- Button の Danger は Figma で `live/*` を使っている。tokens.json では `live` は「この製品では未使用」で、同じ値の `danger/*` がある → `danger/*` を使った
- `size/meter-height`(6)はどのメーターの部品でも使われていない(レベルメーターは 10、確信度は 4〜14)
- Keycap などの glow は Figma の CSS 出力で 5px だが、効果の変数 `glow/cue` は blur 10 → 変数の値を使った
- Knob の Modified の目印(初期値の点)は Figma で枠の外にはみ出して切れている → 円弧の外側に見えるように描いた

### Figma との違いで残ったもの
- Knob:ドラッグ中・微調整中の glow を描いていない(canvas にぼかしがない)
- Blend Select:右端は iced の三角(Figma は chevron-down アイコン)。開いたメニューに check アイコンがない。メニューの行の高さは iced 任せ
- Segmented Switch:ホバー時に外枠が border/emphasized にならない(選んでいない側の文字色だけ変わる)
- Key Button:マウスで押したとき、中のキーキャップは Pressed にならない(ボタンの面と枠だけ変わる。キーキャップの状態は呼ぶ側が `KeyState` で渡す)
- Button の Focus:iced のボタンにフォーカスがないので、呼ぶ側が `button_style(variant, true)` で表す
- Badge のドットの点滅(「点滅させてよい」)と、状態の切り替えのアニメーションは入れていない(どれも瞬時に切り替わるので 150ms の上限は守っている)
- アイコンの縦位置がラベルの文字より少し上に見える(アイコンつきボタン)
- 細かな寸法の見比べ(1px 単位)はしていない。大きな崩れはないことを PNG で確かめた

### デザインシステムへの提案(オーナーへ)
- `component` 節の値(上の一覧)を Figma の変数にするか決めてほしい。特に溝・セグメントの角丸 1・2 は radius の変数にない
- `size/meter-height` を使わないなら消す。使うならメーターの部品を合わせる
- Danger ボタンを `danger/*` に結び直す(`live/*` の扱いが未決のため)
- 操作の感度(`widget::interaction`)を docs に決めてほしい
- 無効時の不透明度が部品ごとに違う(0.4 / 0.5 / 0.6)。1つの変数にそろえるか

### 日本語の表示と IME
- 日本語は Noto Sans JP で表示できた(ひらがな・カタカナ・漢字・太さ違い)。可変フォントの wght 軸で Regular / Medium / Bold を出している
- IME は**未確認**(窓を開いたまま手で入力する確認はしていない。オーナーが同じ PC で作業中のため)。iced 0.14 の text_input の IME 対応は 007 で手で確かめる必要がある

### 確認したこと
- `cargo build -p ui-kit -p gallery`:通った(警告なし)
- `cargo test -p ui-kit`:通った(数値の書式 1、直書きの検査 2)
- `cargo run -p gallery -- --screenshot G:\vj-work\ui\gallery.png`:PNG を書いて終了した
- `cargo run -p gallery`(操作):**未実行**(自動で閉じない窓を開かない決まりのため。手で確かめてほしい)
- `cargo build --workspace`:**通らなかった**。原因は `app/src/view.rs`(007 の担当が並行して作業中のコード。`iced::Length: From<u16>` など)。ui-kit と gallery は通る

### 007 に進むときに決める必要があること
- 操作の感度の値、無効時の不透明度、`component` 節の扱い(上の提案)
- レベルメーターの無音・過大の閾値(ウィジェットは状態を受け取るだけ。判定をエンジン側のどこで持つか)
- Blend Select の項目(仕様未決。いまは Figma の提案の 6 つ)
- 高DPI(100〜200%)での見え方の確認(今回は 100% のみ)
