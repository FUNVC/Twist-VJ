# CLAUDE.md

DJの音を聴いて勝手に映像を合わせる半自動VJソフト。名前は **Twist-VJ**(リポジトリ: https://github.com/FUNVC/Twist-VJ)。

## 最初に読む
- `docs/README.md`(docs の索引)
- `docs/process.md`(役割と運用ルール)

## 守ること
- **docs が唯一の正**。仕様は `docs/` にある。`HANDOFF.md` は経緯の記録
- **実装エージェントは仕様を変えない**。穴や矛盾を見つけたら実装せず、指示書の「報告」に書いて止まる
- 指示書(`docs/tasks/NNN-名前.md`)の「参照」にある docs だけを読み、「やらないこと」を越えない
- 設計判断は ADR に書く(`docs/architecture/adr/`)
- **クレート名やコード中に製品名を埋め込まない**(`Twist-VJ` も旧仮称の `vj` も)。製品名を出すのは README・配布物・UI の表示文字列だけ
- **MV・音源・生成したテスト音声をコミットしない**。素材はリポジトリの外に置き、パスは引数で受け取る
- `spikes/` は本体から依存しない

## 構成の補足
- `crates/match` のパッケージ名は `matcher`(`match` は Rust の予約語でパッケージ名にできない)
- ライセンスは GPL-3.0
