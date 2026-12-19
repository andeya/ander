#!/usr/bin/env bash
# 打包成 macOS .app（以及可选的 dmg）。
#
# 用法：scripts/package-macos.sh [--release] [--dmg]
# 环境变量：
#   CODESIGN_IDENTITY  Developer ID Application: ...（默认 "-" = ad-hoc 签名）
#   VERSION            覆盖 Cargo.toml 里的版本号（默认取 Cargo.toml）
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
. "$ROOT/scripts/lib.sh"

VERSION_NAME="${VERSION:-$(ander_version "$ROOT")}"
VERSION_CODE="$(ander_version_code "$VERSION_NAME")"

PROFILE="debug"
CARGO_ARGS=()
MAKE_DMG=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --release) PROFILE="release"; CARGO_ARGS=(--release); shift ;;
    --dmg) MAKE_DMG=1; shift ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

APP="$ROOT/dist/Ander.app"
BIN="$ROOT/target/$PROFILE/ander"

echo "==> cargo build ($PROFILE)"
cargo build ${CARGO_ARGS[@]+"${CARGO_ARGS[@]}"}
[ -f "$BIN" ] || { echo "未生成 $BIN" >&2; exit 1; }

echo "==> 组装 $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/Ander"
cp "$ROOT/packaging/macos/Info.plist" "$APP/Contents/Info.plist"
cp "$ROOT/packaging/macos/AppIcon.icns" "$APP/Contents/Resources/AppIcon.icns"
printf 'APPL????' > "$APP/Contents/PkgInfo"
/usr/libexec/PlistBuddy \
  -c "Set :CFBundleShortVersionString $VERSION_NAME" \
  -c "Set :CFBundleVersion $VERSION_CODE" \
  "$APP/Contents/Info.plist"

echo "==> codesign (${CODESIGN_IDENTITY:--})"
codesign --force --deep --options runtime --timestamp=none \
  --sign "${CODESIGN_IDENTITY:--}" "$APP"
codesign --verify --strict "$APP"

if [ "$MAKE_DMG" -eq 1 ]; then
  DMG="$ROOT/dist/Ander-$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist").dmg"
  rm -f "$DMG"
  hdiutil create -quiet -volname "Ander" -srcfolder "$APP" -ov -format UDZO "$DMG"
  echo "==> $DMG"
fi

echo "==> $APP"
