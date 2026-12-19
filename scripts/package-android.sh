#!/usr/bin/env bash
# 构建可直接安装的 Android APK（无 Gradle）。
#
# 依赖：Rust + 已安装的 Android 目标、Android SDK（build-tools ≥ 35、platforms）、
#      Android NDK、kotlinc、JDK（keytool）。
#
# 用法：scripts/package-android.sh [--abi arm64-v8a|x86_64|armeabi-v7a] [--release] [--out DIR]
# 版本号取自 Cargo.toml；VERSION=0.2.0 可临时覆盖（versionCode 由版本号推导）。
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
. "$ROOT/scripts/lib.sh"

VERSION_NAME="${VERSION:-$(ander_version "$ROOT")}"
VERSION_CODE="$(ander_version_code "$VERSION_NAME")"

ABI="arm64-v8a"
PROFILE="debug"
CARGO_ARGS=()
OUT_DIR="$ROOT/dist"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --abi) ABI="$2"; shift 2 ;;
    --abi=*) ABI="${1#--abi=}"; shift ;;
    --release) PROFILE="release"; CARGO_ARGS=(--release); shift ;;
    --out) OUT_DIR="$2"; shift 2 ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

case "$ABI" in
  arm64-v8a)            TARGET="aarch64-linux-android";   CLANG_PREFIX="aarch64-linux-android" ;;
  x86_64)               TARGET="x86_64-linux-android";    CLANG_PREFIX="x86_64-linux-android" ;;
  armeabi-v7a)          TARGET="armv7-linux-androideabi"; CLANG_PREFIX="armv7a-linux-androideabi" ;;
  *) echo "unsupported --abi: $ABI" >&2; exit 2 ;;
esac
MIN_API=26

: "${ANDROID_HOME:?ANDROID_HOME 未设置（Android SDK 根目录）}"

# --- 定位 NDK / build-tools / android.jar ---------------------------------------
NDK_DIR="${ANDROID_NDK_HOME:-}"
if [ -z "$NDK_DIR" ]; then
  NDK_DIR="$(ls -d "$ANDROID_HOME"/ndk/*/ 2>/dev/null | sort -V | tail -1)"
  NDK_DIR="${NDK_DIR%/}"
fi
[ -n "$NDK_DIR" ] && [ -d "$NDK_DIR" ] || { echo "找不到 NDK（设 ANDROID_NDK_HOME）" >&2; exit 1; }
NDK_BIN="$NDK_DIR/toolchains/llvm/prebuilt/$(ls "$NDK_DIR/toolchains/llvm/prebuilt" | head -1)/bin"

BUILD_TOOLS="$(ls -d "$ANDROID_HOME"/build-tools/*/ 2>/dev/null | sort -V | tail -1)"
BUILD_TOOLS="${BUILD_TOOLS%/}"
ANDROID_JAR="$(ls -d "$ANDROID_HOME"/platforms/android-*/ 2>/dev/null | sort -V | tail -1)android.jar"
[ -f "$ANDROID_JAR" ] || { echo "找不到 android.jar（装一个 platform）" >&2; exit 1; }

CC_BIN="$NDK_BIN/${CLANG_PREFIX}${MIN_API}-clang"
[ -x "$CC_BIN" ] || CC_BIN="$(ls "$NDK_BIN/${CLANG_PREFIX}"*-clang 2>/dev/null | sort -V | tail -1)"
[ -x "$CC_BIN" ] || { echo "找不到 NDK clang: $CLANG_PREFIX" >&2; exit 1; }

# kotlinc 决定成败，放到原生编译之前检查，免得白等十几分钟。
# Android Studio 自带的 kotlinc 没有可执行位，用 sh 调；KOTLIN_HOME 由它定位 stdlib。
KOTLIN_RUN=()
KOTLINC_PATH="$(command -v kotlinc || true)"
if [ -n "$KOTLINC_PATH" ]; then
  KOTLIN_RUN=("$KOTLINC_PATH")
else
  for candidate in "/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc/bin/kotlinc" \
                   "$HOME/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc/bin/kotlinc"; do
    if [ -f "$candidate" ]; then KOTLINC_PATH="$candidate"; KOTLIN_RUN=(sh "$candidate"); break; fi
  done
fi
[ -n "$KOTLINC_PATH" ] || {
  echo "找不到 kotlinc：装命令行 Kotlin（brew install kotlin），或把 Android Studio 的 kotlinc 加进 PATH" >&2
  exit 1
}

# --- 1. 原生库 ----------------------------------------------------------------
TARGET_ENV="${TARGET//-/_}"
TARGET_UPPER="$(printf '%s' "$TARGET_ENV" | tr '[:lower:]' '[:upper:]')"
export "CC_${TARGET_ENV}=$CC_BIN"
export "AR_${TARGET_ENV}=$NDK_BIN/llvm-ar"
export "CARGO_TARGET_${TARGET_UPPER}_LINKER=$CC_BIN"

echo "==> cargo build --target $TARGET --lib ($PROFILE)"
cargo build --target "$TARGET" --lib ${CARGO_ARGS[@]+"${CARGO_ARGS[@]}"}

SO="$ROOT/target/$TARGET/$PROFILE/libander.so"
[ -f "$SO" ] || { echo "未生成 $SO" >&2; exit 1; }

# --- 2. Kotlin 宿主：从 rune crate 源码里取 ------------------------------------
RUNE_MANIFEST="$(cargo metadata --format-version 1 2>/dev/null \
  | tr ',' '\n' | grep -o '"[^"]*/crates/rune/Cargo.toml"' | head -1 | tr -d '"')"
[ -n "$RUNE_MANIFEST" ] || { echo "无法定位 rune crate（先 cargo fetch）" >&2; exit 1; }
KOTLIN_SRC="$(dirname "$RUNE_MANIFEST")/android/src/main/java/dev/rune"

STAGE="$ROOT/target/android/$ABI"
rm -rf "$STAGE"
mkdir -p "$STAGE"/{classes,dex,apk/lib/$ABI}
cp "$ROOT/packaging/android/AndroidManifest.xml" "$STAGE/AndroidManifest.xml"

# 打包用 .so：去掉调试符号；未裁剪的副本留在 target/ 里给 ndk-stack 用。
"$NDK_BIN/llvm-strip" --strip-debug -o "$STAGE/apk/lib/$ABI/libander.so" "$SO" 2>/dev/null \
  || cp "$SO" "$STAGE/apk/lib/$ABI/libander.so"

# --- 3. 资源与清单 -------------------------------------------------------------
echo "==> aapt2 compile/link ($VERSION_NAME / $VERSION_CODE)"
"$BUILD_TOOLS/aapt2" compile --dir "$ROOT/packaging/android/res" -o "$STAGE/res.zip"
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$STAGE/AndroidManifest.xml" \
  --replace-version --version-name "$VERSION_NAME" --version-code "$VERSION_CODE" \
  -o "$STAGE/unaligned.apk" "$STAGE/res.zip"

# --- 4. Kotlin -> dex ----------------------------------------------------------
echo "==> kotlinc"
KOTLIN_HOME="$(cd "$(dirname "$KOTLINC_PATH")/.." && pwd)"
KOTLIN_STDLIB=""
for candidate in "$KOTLIN_HOME/lib/kotlin-stdlib.jar" "$KOTLIN_HOME/libexec/lib/kotlin-stdlib.jar"; do
  [ -f "$candidate" ] && KOTLIN_STDLIB="$candidate" && break
done
"${KOTLIN_RUN[@]}" -cp "$ANDROID_JAR" -jvm-target 11 -d "$STAGE/classes.jar" "$KOTLIN_SRC"/*.kt

D8_INPUTS=("$STAGE/classes.jar")
[ -n "$KOTLIN_STDLIB" ] && D8_INPUTS+=("$KOTLIN_STDLIB")
if [ -x "$BUILD_TOOLS/d8" ]; then
  "$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --min-api "$MIN_API" --output "$STAGE/dex" "${D8_INPUTS[@]}"
else
  java -cp "$BUILD_TOOLS/lib/d8.jar" com.android.tools.r8.D8 \
    --lib "$ANDROID_JAR" --min-api "$MIN_API" --output "$STAGE/dex" "${D8_INPUTS[@]}"
fi

# --- 5. 组包、对齐、签名 -------------------------------------------------------
echo "==> zip / zipalign / apksigner"
(
  cd "$STAGE/apk"
  cp "$STAGE"/dex/classes*.dex .
  zip -q "$STAGE/unaligned.apk" classes*.dex
  zip -q -0 "$STAGE/unaligned.apk" "lib/$ABI/libander.so"
)
# 16 KiB 页对齐（Android 15+ 的 16 KiB page 设备要求）。
"$BUILD_TOOLS/zipalign" -f -P 16 4 "$STAGE/unaligned.apk" "$STAGE/aligned.apk"

KEYSTORE="${ANDROID_KEYSTORE:-$STAGE/debug.keystore}"
if [ -n "${ANDROID_KEYSTORE:-}" ]; then
  KS_ARGS=(--ks "$KEYSTORE")
  [ -n "${ANDROID_KEYSTORE_PASS:-}" ] && KS_ARGS+=(--ks-pass "pass:$ANDROID_KEYSTORE_PASS")
  [ -n "${ANDROID_KEY_ALIAS:-}" ] && KS_ARGS+=(--ks-key-alias "$ANDROID_KEY_ALIAS")
  [ -n "${ANDROID_KEY_PASS:-}" ] && KS_ARGS+=(--key-pass "pass:$ANDROID_KEY_PASS")
else
  keytool -genkeypair -noprompt -keystore "$KEYSTORE" -storepass android -keypass android \
    -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=Ander Debug,O=Ander,C=CN" >/dev/null 2>&1
  KS_ARGS=(--ks "$KEYSTORE" --ks-pass pass:android --key-pass pass:android)
fi

mkdir -p "$OUT_DIR"
APK="$OUT_DIR/ander-$ABI.apk"
"$BUILD_TOOLS/apksigner" sign "${KS_ARGS[@]}" --out "$APK" "$STAGE/aligned.apk"
"$BUILD_TOOLS/zipalign" -c -P 16 4 "$APK"
echo "==> $APK"
