#!/bin/bash
# ScriptMap を作って、この Mac だけの形（ad-hoc）で署名する。できた物は dist/ScriptMap.app
#   --dev         名前・識別子・保存先が別の確認用アプリを、一時フォルダに作る（普段使いのアプリとデータに触らない）
#   --keep-cache  ビルドの中間物を消さずに残す（何度も作り直す時）
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
TAURI_DIR="$ROOT_DIR/src-tauri"
ICON_SRC="$TAURI_DIR/icons/icon.icns"
DIST_DIR="$ROOT_DIR/dist"
mkdir -p "$DIST_DIR"
APP_BUNDLE="$DIST_DIR/ScriptMap.app"
STAGING_BUNDLE="$DIST_DIR/.ScriptMap.app.staging"

KEEP_CACHE=false
DEV_BUILD=false
for arg in "$@"; do
  case "$arg" in
    --keep-cache) KEEP_CACHE=true ;;
    --dev) DEV_BUILD=true ;;
  esac
done
if [ "$DEV_BUILD" = true ]; then
  DEV_ROOT="${TMPDIR:-/tmp}"
  DEV_ROOT="${DEV_ROOT%/}/scriptmap-dev"
  mkdir -p "$DEV_ROOT/data"
  APP_BUNDLE="$DEV_ROOT/ScriptMapDev.app"
  STAGING_BUNDLE="$DEV_ROOT/.ScriptMapDev.app.staging"
fi

if [ -n "${CARGO_TARGET_DIR:-}" ]; then
  # 自分で場所を指定したときは、ほかの用途と共用かもしれないので消さない
  KEEP_CACHE=true
else
  export CARGO_TARGET_DIR="${TMPDIR:-/tmp}/scriptmap-cargo-target"
fi
# Homebrew の cmake / clang 等を確実に解決
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"

# できたアプリの中に、作った人のフォルダの場所（ユーザー名）を残さない
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=/home"$'\x1f'"--remap-path-prefix=$CARGO_TARGET_DIR=/build"$'\x1f'"--remap-path-prefix=$ROOT_DIR=/src"
C_MAPS="-ffile-prefix-map=$HOME=/home -ffile-prefix-map=$CARGO_TARGET_DIR=/build"
export CFLAGS="${CFLAGS:-} $C_MAPS"
export CXXFLAGS="${CXXFLAGS:-} $C_MAPS"
export MACOSX_DEPLOYMENT_TARGET=14.2

echo "=== [1/5] アイコン確認 ==="
if [ ! -f "$ICON_SRC" ]; then
  echo "エラー: $ICON_SRC が見つかりません" >&2
  exit 1
fi

echo "=== [2/5] Rust (Tauri v2 + whisper.cpp Metal) Release ビルド開始 ==="
echo "CARGO_TARGET_DIR = $CARGO_TARGET_DIR"
cargo build --release --locked --manifest-path "$TAURI_DIR/Cargo.toml" --bin ScriptMap

BIN_PATH="$CARGO_TARGET_DIR/release/ScriptMap"
if [ ! -x "$BIN_PATH" ]; then
  echo "エラー: ビルド済みバイナリが見つかりません: $BIN_PATH" >&2
  exit 1
fi

echo "=== [3/5] ステージングバンドル構成 (v3.3.0) ==="
rm -rf "$STAGING_BUNDLE"
mkdir -p "$STAGING_BUNDLE/Contents/MacOS"
mkdir -p "$STAGING_BUNDLE/Contents/Resources"

cp "$BIN_PATH" "$STAGING_BUNDLE/Contents/MacOS/ScriptMap"
chmod +x "$STAGING_BUNDLE/Contents/MacOS/ScriptMap"
cp "$ICON_SRC" "$STAGING_BUNDLE/Contents/Resources/AppIcon.icns"
cp "$ROOT_DIR/LICENSE" "$STAGING_BUNDLE/Contents/Resources/LICENSE.txt"
cp "$ROOT_DIR/THIRD_PARTY_NOTICES.txt" "$STAGING_BUNDLE/Contents/Resources/THIRD_PARTY_NOTICES.txt"

# macOS 14.2+ CoreAudio Process Tap ヘルパー（仮想ドライバ不要のシステム音声取得）をコンパイル同梱
echo "  -> パソコンの音を受け取る部品 ScriptMapAudioTap をビルド中…"
(cd "$TAURI_DIR/helpers" && swiftc -O -target "$(uname -m)-apple-macos14.2" system_audio_tap.swift \
  -framework CoreAudio -framework AudioToolbox -framework Foundation \
  -Xlinker -S -Xlinker -x \
  -o "$STAGING_BUNDLE/Contents/MacOS/ScriptMapAudioTap")

echo "=== [4/5] Info.plist 生成・検証 ==="
cat > "$STAGING_BUNDLE/Contents/Info.plist" << 'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>ja</string>
  <key>CFBundleDisplayName</key>
  <string>ScriptMap</string>
  <key>CFBundleExecutable</key>
  <string>ScriptMap</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.ngyoc.scriptmap</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>ScriptMap</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>3.3.0</string>
  <key>CFBundleVersion</key>
  <string>42</string>
  <key>LSMinimumSystemVersion</key>
  <string>14.2</string>
  <key>LSMultipleInstancesProhibited</key>
  <true/>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>Copyright (c) 2026-2027 ngyoc</string>
  <key>NSMicrophoneUsageDescription</key>
  <string>会議や撮影で話した声を文字にするために、マイクを使います。文字起こしはこの Mac の中で行います。</string>
  <key>NSAudioCaptureUsageDescription</key>
  <string>オンライン会議の相手の声を文字にするために、パソコンから出る音を使います。文字起こしはこの Mac の中で行います。</string>
</dict>
</plist>
EOF

if [ "$DEV_BUILD" = true ]; then
  # 開発用は識別子と保存先を分け、普段使いのアプリの記録・許可と混ざらないようにする
  PLIST="$STAGING_BUNDLE/Contents/Info.plist"
  plutil -replace CFBundleIdentifier -string "io.github.ngyoc.scriptmap.dev" "$PLIST"
  plutil -replace CFBundleName -string "ScriptMapDev" "$PLIST"
  plutil -replace CFBundleDisplayName -string "ScriptMapDev" "$PLIST"
  plutil -replace LSEnvironment -json "{\"SCRIPTMAP_DATA_DIR\":\"$DEV_ROOT/data\"}" "$PLIST"
fi

plutil -lint "$STAGING_BUNDLE/Contents/Info.plist"

echo "=== [5/5] アドホック署名 (codesign) ＆ 安全置換 ＆ 中間キャッシュ清掃 ==="
codesign --force --deep --sign - "$STAGING_BUNDLE"
codesign --verify --deep --strict "$STAGING_BUNDLE"

rm -rf "$APP_BUNDLE"
mv "$STAGING_BUNDLE" "$APP_BUNDLE"
touch "$APP_BUNDLE"

if [ "$KEEP_CACHE" = false ]; then
  rm -rf "$CARGO_TARGET_DIR"
  echo "中間ビルドディレクトリを削除しました: $CARGO_TARGET_DIR (残量: 0 MB)"
else
  CACHE_MB=$(du -sm "$CARGO_TARGET_DIR" 2>/dev/null | awk '{print $1}')
  echo "中間ビルドキャッシュを保持しました (--keep-cache): ${CACHE_MB:-0} MB"
fi

APP_SIZE_KB=$(du -sk "$APP_BUNDLE" | awk '{print $1}')
APP_SIZE_MB=$(awk "BEGIN {printf \"%.2f\", $APP_SIZE_KB / 1024}")
echo ""
echo "ビルド完了: $APP_BUNDLE (v3.3.0 / サイズ: ${APP_SIZE_MB} MB)"
