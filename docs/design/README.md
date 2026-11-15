# design

デザインシステム(オーナー担当)と、画面の設計。

- `ui-brief.md`:Figma でモックを組むための仕様。画面の構成、各領域の内容、コンポーネントと状態、作る画面の一覧
- `tokens.json`:デザイントークン(色・寸法・時間・文字・影)。Rust 側の定数名つき。**実装の正**
- `components.md`:コンポーネントの状態と使うトークン、iced で実装するときの約束、仮のキー割り当て
- `mock-report.md`:ui-brief §9 への返答(作った画面、領域分け、追加したもの、選んだ案、未決の点)

Figma:`VJ Design System`(https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System)
- VJ Foundations:トークンの見本
- VJ Components:コンポーネント(左列=汎用、右列=この製品専用)とアイコン
- VJ Screens:ui-brief §7 の画面モック
- VJ Archive (MVP外):今は使わない部品

トークンを変えるときは Figma と `tokens.json` の両方を直す。方向性は `docs/product/decisions.md` を参照。

## Figma

- デザインシステムと仮のモック:https://www.figma.com/design/GMqxrEMkVW5cvkcWFERlZc/VJ-Design-System?node-id=2004-2
- **モックと docs が食い違うときは docs を優先する。** モックはイメージとして扱う(オーナー、2026-11-16)
