#!/bin/bash
# 配布用フォルダとインストーラーを作る(WSL から実行)。出力は G:\vj-work\dist。
# 使い方: packaging/build_dist.sh [ffmpeg.exe の場所(WSL のパス)]
set -euo pipefail
REPO=/mnt/g/vj
OUT=/mnt/g/vj-work/dist
STAGE=$OUT/stage
FF=${1:-"/mnt/c/Users/husay/AppData/Local/Microsoft/WinGet/Packages/Gyan.FFmpeg_Microsoft.Winget.Source_8wekyb3d8bbwe/ffmpeg-9.0.2-full_build/bin/ffmpeg.exe"}
VER="${VJ_VERSION:-$(date +%Y%m%d-%H%M)-$(git -C $REPO rev-parse --short HEAD)}"
CARGO='%USERPROFILE%\.cargo\bin\cargo.exe'
# ノートPCに VC++ ランタイムがなくても動くよう、ランタイムを実行ファイルに含める
ENVS='set RUSTFLAGS=-C target-feature=+crt-static&& set CARGO_TARGET_DIR=G:\vj-work\dist-target&&'
cd $REPO
cmd.exe /c "$ENVS $CARGO build --release -p matcher --examples" 2>&1 | tr -d '\r' | tail -2
cmd.exe /c "$ENVS $CARGO build --release --manifest-path spikes\\sync-playback\\Cargo.toml" 2>&1 | tr -d '\r' | tail -2
T=/mnt/g/vj-work/dist-target/release
# UI(app.exe、指示書 007)。環境変数 APP_EXE(WSL のパス)で作り済みのものを渡せる。
# なければここでビルドを試し、失敗しても UI なしで配布物を作る(試作版の起動だけになる)
APP=${APP_EXE:-}
if [ -z "$APP" ]; then
  if cmd.exe /c "$ENVS $CARGO build --release -p app" 2>&1 | tr -d '\r' | tail -2; then
    [ -f "$T/app.exe" ] && APP="$T/app.exe"
  fi
fi
if [ -n "$APP" ] && [ -f "$APP" ]; then HAS_APP=1; else HAS_APP=0; echo "注: app.exe がない。UI なしで作る"; fi
rm -rf "$STAGE"; mkdir -p "$STAGE"
cp $T/sync-playback.exe "$STAGE/player.exe"
cp $T/examples/live.exe "$STAGE/matcher-live.exe"
cp $T/examples/build_library.exe "$STAGE/build-library.exe"
cp "$FF" "$STAGE/ffmpeg.exe"
[ "$HAS_APP" = 1 ] && cp "$APP" "$STAGE/app.exe"
cp packaging/start.cmd "$STAGE/"
# PowerShell 5.1 が日本語を読めるよう BOM つき UTF-8 にする
printf '\xEF\xBB\xBF' > "$STAGE/launch.ps1"; cat packaging/launch.ps1 >> "$STAGE/launch.ps1"
cp LICENSE "$STAGE/LICENSE.txt"
cp packaging/README-dist.txt "$STAGE/README.txt"
echo "$VER" > "$STAGE/VERSION.txt"
printf '\xEF\xBB\xBF' > "$STAGE/installer.iss"; cat packaging/installer.iss >> "$STAGE/installer.iss"
cd "$STAGE"
ISCC="$(ls /mnt/c/Users/*/AppData/Local/Programs/Inno\ Setup\ 6/ISCC.exe | head -1)"
WSLENV=VJ_DIST_VERSION:VJ_DIST_OUT:VJ_HAS_APP VJ_HAS_APP="$HAS_APP" VJ_DIST_VERSION="$VER" VJ_DIST_OUT='G:\vj-work\dist' "$ISCC" /Q installer.iss
rm -f "$STAGE/installer.iss"
ls -la $OUT/*.exe
