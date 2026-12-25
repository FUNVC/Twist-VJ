# 013 macOS で動かす

## 目的
操作画面・エンジン・照合を macOS(Apple Silicon)でも動かす。Windows の動きは変えない。

## 参照
- `docs/architecture/adr/0004-macos-support.md`
- `docs/architecture/control-protocol.md`
- `docs/tasks/011-performance.md`(エンジンを優先する理由)

## やること
1. エンジン(`spikes/sync-playback`):Metal で描く。`--from-cmd` を `/bin/sh` で起動し、終わるときに照合の側も止める。窓が隠れても省電力の対象にしない
2. 操作画面(`app`):実行ファイルの名前、FFmpeg の場所、保存先、照合の起動、ファイル選択、キー(⌘S、delete)を macOS に合わせる
3. `packaging/build_macos.sh`:`.app` を作る

## やらないこと
- Developer ID の署名・公証、Intel Mac 向けのビルド、FFmpeg の同梱
- UI なしの試作版(`launch.ps1`)の macOS 版
- ハードウェアデコード
- `product/` の仕様の変更

## 完了条件
```
cargo test --workspace が通る
cargo test --manifest-path spikes/sync-playback/Cargo.toml が通る
packaging/build_macos.sh <出力フォルダ> で .app ができ、codesign --verify --strict が通る
.app の app に ENGINE_MATCHER_ARGS="--simulate <wav>" を渡して起動すると、照合データの作成・ロック・MV の表示まで進む
エンジンを終えたあと、player・matcher-live・ffmpeg のプロセスが残らない
```

## 報告

### 報告(2026-12-24、実装エージェント)

確認した Mac は M4 Max、macOS 27.2.1、内蔵 3456×2234 とサブ 1920×1080 の 2 画面。
素材は合成音(`make_dummy_material.py`)とテストパターンの動画 3 本で、パスには空白・日本語・`'` を入れた。照合は `--simulate`。

**確かめたこと**
- `packaging/build_macos.sh` で `.app` ができ、`codesign --verify --strict` とテストが通る
- Windows(GitHub Actions の windows-latest)でビルドとテストが通る
- 照合データの作成、ロック、MV の表示、プレビュー、次の曲への切り替えまで進む。出力は約 115〜120 fps、処理は 95% で 1 ms 前後(デコードは 1280×720)
- 操作画面を終えたあと、また player だけを強制終了したあとに、player・matcher-live・ffmpeg が残らない
- サブディスプレイの出力は、ほかのアプリを前面にしても表示され続ける
- フォルダ・クリップ・セットの選択ダイアログが開く(選んだ結果の取り込みは未確認)

**途中で変えたこと**
- macOS の全画面(専用の Space)では、ほかのアプリに切り替えたときに出力が消えた。枠のない窓で覆う方式にした(ADR 0004)

**確かめていないこと**
- 実際の音での照合・口の合い方(遅延補正の値)。内蔵マイクの入力は約 23 分エラーなしで動いたが、照合の結果は見ていない
- メインのディスプレイだけのときの全画面、動作中のディスプレイの切り替え、⌘S と delete キー
- 1 時間以上の連続動作
- 変更後の Windows の実機での動作

**仕様との食い違い**
- `product/spec.md` の「やらないこと(MVP)」に Mac版 がある。仕様は変えていないので、オーナーの判断が要る
