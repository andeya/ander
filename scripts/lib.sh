#!/usr/bin/env bash
# 打包脚本共用的最小工具集；由各脚本 source，不单独执行。
# shellcheck shell=bash

# 仓库根目录（从脚本所在位置反推，脚本都放在 scripts/ 下）。
ander_root() {
  cd "$(dirname "${BASH_SOURCE[1]}")/.." && pwd
}

# 版本号的唯一来源：Cargo.toml 的 `version`。
ander_version() {
  sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$1/Cargo.toml" | head -n 1
}

# 0.1.0 → 100：Android 的 versionCode 从版本号推导，不需要手改清单。
ander_version_code() {
  local major minor patch
  IFS=. read -r major minor patch <<<"$1"
  echo $((10#${major:-0} * 10000 + 10#${minor:-0} * 100 + 10#${patch:-0}))
}
