#!/bin/bash
# macOS 用の .app を作る(この Mac と同じ CPU 向け)。FFmpeg は含めない(brew install ffmpeg で入れる)。
# 使い方: packaging/build_macos.sh <出力フォルダ>
# 署名は ad-hoc。作り直すたびにマイクの許可を聞かれるのを避けるには、CODESIGN_IDENTITY に証明書の名前を渡す(security find-identity -v -p codesigning で調べる)
set -euo pipefail
OUT=${1:?使い方: packaging/build_macos.sh <出力フォルダ>}
REPO=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
cd "$REPO"
VER="${VJ_VERSION:-$(date +%Y%m%d-%H%M)-$(git rev-parse --short HEAD)}"
# spikes は別の workspace なので、出力先をそろえる
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$REPO/target}"
cargo build --release --locked -p app
cargo build --release --locked -p matcher --examples
cargo build --release --locked --manifest-path spikes/sync-playback/Cargo.toml

T=$CARGO_TARGET_DIR/release
APP="$OUT/VJ Preview.app"
BIN="$APP/Contents/MacOS"
mkdir -p "$BIN" "$APP/Contents/Resources"
install -m 755 "$T/app" "$BIN/app"
install -m 755 "$T/sync-playback" "$BIN/player"
install -m 755 "$T/examples/live" "$BIN/matcher-live"
install -m 755 "$T/examples/build_library" "$BIN/build-library"
install -m 644 LICENSE "$APP/Contents/Resources/LICENSE.txt"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>app</string>
  <key>CFBundleIdentifier</key><string>io.github.usamimi39.vj-preview</string>
  <key>CFBundleName</key><string>VJ Preview</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>CFBundleVersion</key><string>0.0.0</string>
  <key>VJBuildVersion</key><string>$VER</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>流れている曲を聴き取り、合う映像を出すために使います。音は保存も送信もしません。</string>
</dict>
</plist>
PLIST
# 中の実行ファイルを先に署名してから、全体を署名する
SIGN="${CODESIGN_IDENTITY:--}"
for f in player matcher-live build-library; do codesign --force --sign "$SIGN" "$BIN/$f"; done
codesign --force --sign "$SIGN" "$APP"
codesign --verify --strict "$APP"
echo "$APP"
