# 0004 macOS でも同じ構成(3 プロセス)で動かす

- 状態:提案(`product/spec.md` の「やらないこと(MVP)」に Mac版 があるので、オーナーの判断が要る)
- 日付:2026-12-24

## 背景
対象OSは Windows が主軸(`product/decisions.md`)。描画は wgpu、音声入力は `cpal`、デコードは FFmpeg で、どれも macOS に対応している。
macOS で動かない原因は、プロセスの起動・ファイル選択・保存先・GPU の選び方が Windows の書き方だけになっていることだった。

## 決定
- 操作画面・エンジン・照合の 3 プロセスの構成と、制御の約束(`control-protocol.md`)は変えない。OS で違うところだけ `cfg` で分ける
- GPU は、macOS では Metal だけを使う
- 照合の起動は、Windows では `.cmd` と `cmd.exe`、macOS では `.sh` と `/bin/sh` を使う
- ファイル選択は、macOS では `osascript` を使う(Windows の PowerShell と同じく、依存するクレートを増やさない)
- 保存先は、macOS では `~/Library/Application Support/vj-preview`
- FFmpeg は macOS の配布物に含めず、Homebrew などで入れたものを探して使う
- 出力の全画面は、macOS では枠のない窓で画面を覆う。メイン以外のディスプレイでは、メニューバーやほかのアプリより手前に置く。macOS の全画面は専用の Space に移るので、ほかのアプリに切り替えると出力が消えることがある
- macOS では `.app` の形にして配る

## 理由
- 描画と照合の本体を分けずに済み、Windows の動きを変えない
- マイクの許可は `.app` の `Info.plist` に使う理由を書かないと求められない。`.app` から起動した子プロセス(照合)には、`.app` の許可が使われる
- Homebrew の FFmpeg は多数の動的ライブラリに依存していて、実行ファイルだけを写しても動かない

## 影響
- OS で分かれるコードを変えるときは、Windows と macOS の両方でビルドを確かめる
- 署名は ad-hoc なので、ほかの Mac に配るには Developer ID の署名と公証が要る
