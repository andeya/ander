#!/usr/bin/env bash
# 产出 iOS 链接产物：设备与模拟器静态库 + Xcode 模板（Info.plist、AppIcon、AnderView.swift）。
#
# 依赖：rustup target add aarch64-apple-ios aarch64-apple-ios-sim；macOS 上建议装 Xcode。
#
# 用法：scripts/package-ios.sh [--release] [--out DIR] [--dry-run]
# 版本号取自 Cargo.toml；VERSION=0.2.0 可临时覆盖。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
. "$ROOT/scripts/lib.sh"

VERSION_NAME="${VERSION:-$(ander_version "$ROOT")}"
VERSION_CODE="$(ander_version_code "$VERSION_NAME")"

PROFILE="debug"
CARGO_ARGS=()
OUT_DIR="$ROOT/dist"
DRY_RUN=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --release) PROFILE="release"; CARGO_ARGS=(--release); shift ;;
    --out) OUT_DIR="$2"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

TARGETS=(aarch64-apple-ios aarch64-apple-ios-sim)
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-16.0}"
export CARGO_TARGET_AARCH64_APPLE_IOS_SIM_SDKROOT="${CARGO_TARGET_AARCH64_APPLE_IOS_SIM_SDKROOT:-iphonesimulator}"

for t in "${TARGETS[@]}"; do
  rustup target list --installed | grep -qx "$t" || {
    echo "缺少 Rust 目标 $t：rustup target add $t" >&2
    exit 1
  }
done
for f in packaging/ios/Info.plist packaging/ios/AnderView.swift \
         packaging/ios/AppIcon.appiconset/Contents.json \
         packaging/ios/AppIcon.appiconset/icon-1024.png; do
  [ -f "$f" ] || { echo "缺少模板 $f" >&2; exit 1; }
done

if [ "$DRY_RUN" -eq 1 ]; then
  echo "版本：${VERSION_NAME}（${VERSION_CODE}），profile：${PROFILE}"
  echo "构建：cargo build --target aarch64-apple-ios --target-dir target/ios-device ${CARGO_ARGS[*]:-}"
  echo "构建：cargo build --target aarch64-apple-ios-sim --target-dir target/ios-sim ${CARGO_ARGS[*]:-}"
  echo "产物：$OUT_DIR/ios/Ander.xcframework（无 xcodebuild 时为 $OUT_DIR/ios/lib/<sdk>/）"
  exit 0
fi

echo "==> cargo build（设备 / 模拟器，${PROFILE}）"
cargo build --target aarch64-apple-ios --lib --target-dir target/ios-device ${CARGO_ARGS[@]+"${CARGO_ARGS[@]}"}
cargo build --target aarch64-apple-ios-sim --lib --target-dir target/ios-sim ${CARGO_ARGS[@]+"${CARGO_ARGS[@]}"}

DEVICE_LIB="$ROOT/target/ios-device/aarch64-apple-ios/$PROFILE/libander.a"
SIM_LIB="$ROOT/target/ios-sim/aarch64-apple-ios-sim/$PROFILE/libander.a"
for lib in "$DEVICE_LIB" "$SIM_LIB"; do
  [ -f "$lib" ] || { echo "未生成 $lib" >&2; exit 1; }
done

STAGE="$OUT_DIR/ios"
rm -rf "$STAGE"
mkdir -p "$STAGE/Template/AppIcon.appiconset"
cp packaging/ios/Info.plist packaging/ios/AnderView.swift "$STAGE/Template/"
cp packaging/ios/AppIcon.appiconset/Contents.json packaging/ios/AppIcon.appiconset/icon-1024.png \
  "$STAGE/Template/AppIcon.appiconset/"
printf '版本：%s（%s）\n' "$VERSION_NAME" "$VERSION_CODE" > "$STAGE/VERSION.txt"

if command -v xcodebuild >/dev/null 2>&1; then
  echo "==> xcodebuild -create-xcframework"
  rm -rf "$STAGE/Ander.xcframework"
  xcodebuild -create-xcframework \
    -library "$DEVICE_LIB" \
    -library "$SIM_LIB" \
    -output "$STAGE/Ander.xcframework" >/dev/null
else
  echo "==> 没有 xcodebuild：拷贝两份静态库"
  mkdir -p "$STAGE/lib/iphoneos" "$STAGE/lib/iphonesimulator"
  cp "$DEVICE_LIB" "$STAGE/lib/iphoneos/libander.a"
  cp "$SIM_LIB" "$STAGE/lib/iphonesimulator/libander.a"
fi

echo "==> $STAGE"
