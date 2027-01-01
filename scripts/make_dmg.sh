#!/bin/bash
# dist/ScriptMap.app から、作者（ngyoc）が配布する dmg を作る。先に scripts/build_app.sh を動かしておく
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT_DIR/dist/ScriptMap.app"
[ -d "$APP" ] || { echo "$APP がありません。先に scripts/build_app.sh を動かしてください" >&2; exit 1; }
codesign --verify --deep --strict "$APP"

VERSION=$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")
DMG="$ROOT_DIR/dist/ScriptMap-$VERSION-arm64.dmg"
STAGE="$ROOT_DIR/dist/.stage"
rm -rf "$STAGE" "$DMG"
mkdir -p "$STAGE"
ditto "$APP" "$STAGE/ScriptMap.app"
ln -s /Applications "$STAGE/Applications"
cp "$ROOT_DIR/docs/INSTALL.md" "$STAGE/はじめにお読みください.txt"
cp "$ROOT_DIR/LICENSE" "$STAGE/利用条件.txt"
cp "$ROOT_DIR/THIRD_PARTY_NOTICES.txt" "$STAGE/外部の部品のライセンス.txt"
hdiutil create -volname "ScriptMap $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null
rm -rf "$STAGE"
hdiutil verify "$DMG" >/dev/null 2>&1
(cd "$ROOT_DIR/dist" && shasum -a 256 "$(basename "$DMG")" | tee "$(basename "$DMG").sha256")
