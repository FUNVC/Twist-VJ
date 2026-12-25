# リポジトリ構成(暫定)

> 出典:`HANDOFF.md` v2 §10(2026-11-15)。以後はこのファイルが正。

製品名・リポジトリ名は `Twist-VJ`(https://github.com/FUNVC/Twist-VJ)。クレート名やコード中には製品名を埋め込まない(名前の変更がコードに波及しないようにするため)。ローカルのフォルダ名は何でもよい。

```
vj/ (Cargo workspace)
├─ crates/engine     合成・レイヤー・ブレンド・出力
├─ crates/media      デコード・先読み・可変速再生
├─ crates/match      音声入力・照合・ロック状態の管理   ← v2で追加
├─ crates/params     パラメーター・コマンド・Undo
├─ crates/ui-kit     デザイントークン+独自ウィジェット
├─ app/              本体
├─ examples/gallery  ウィジェットギャラリー
├─ spikes/           技術検証の試作(本体から依存しない)  ← v2で追加
├─ docs/
│  ├─ product/       仕様・利用シナリオ・やらないこと
│  ├─ architecture/  データモデル・ADR
│  ├─ design/        tokens.json・principles・layout・components
│  ├─ tasks/         指示書                              ← v2で追加
│  └─ archive/       v1のハンドオフなど、過去の経緯        ← v2で追加
├─ HANDOFF.md        経緯の記録(正は docs)
└─ CLAUDE.md
```

- **検証用のMV・音源・生成したテスト音声はリポジトリの外に置く**か、`.gitignore` で確実に除外する。GPLのリポジトリに他人の著作物を入れない
