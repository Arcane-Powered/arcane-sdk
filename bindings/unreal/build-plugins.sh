#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Usage: build-plugins.sh [--target <triple>]... [--package-fab <out.zip>] [--dev-overrides]
# --dev-overrides is for a dev or staging Arcane: never ship that build.
# Pass both apple targets for a universal macOS dylib.

set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
plugin_root="$repo_root/bindings/unreal/ArcanePowered"
third_party="$plugin_root/Source/ThirdParty/ArcaneSDK"
targets=()
features=()
fab_zip=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dev-overrides)
      features=(--features dev-overrides)
      shift
      ;;
    --target)
      [[ $# -ge 2 ]] || { echo "error: --target needs a value" >&2; exit 2; }
      targets+=("$2")
      shift 2
      ;;
    --package-fab)
      [[ $# -ge 2 ]] || { echo "error: --package-fab needs an output .zip path" >&2; exit 2; }
      fab_zip="$2"
      shift 2
      ;;
    -h|--help)
      awk 'NR > 2 && /^#/ { sub(/^# ?/, ""); print; next } NR > 2 { exit }' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "error: unknown argument $1" >&2
      exit 2
      ;;
  esac
done

if [[ -n "$fab_zip" && ${#features[@]} -gt 0 ]]; then
  echo "error: --package-fab refuses --dev-overrides" >&2
  exit 2
fi

if [[ ${#targets[@]} -eq 0 ]]; then
  targets=("$(rustc -vV | awk '/^host:/ { print $2 }')")
fi

mkdir -p "$third_party/Include"
cp "$repo_root/include/arcane_sdk.h" "$third_party/Include/arcane_sdk.h"

artifact_for() {
  case "$1" in
    *windows*) echo "arcane_sdk.dll" ;;
    *apple*)   echo "libarcane_sdk.dylib" ;;
    *)         echo "libarcane_sdk.so" ;;
  esac
}

platform_for() {
  case "$1" in
    *windows*) echo "Win64" ;;
    *apple*)   echo "Mac" ;;
    *)         echo "Linux" ;;
  esac
}

built=()
for target in "${targets[@]}"; do
  echo "==> cargo build --release --target $target"
  (cd "$repo_root" && cargo build --release --target "$target" ${features[@]+"${features[@]}"})
  src="$repo_root/target/$target/release/$(artifact_for "$target")"
  [[ -f "$src" ]] || { echo "error: expected $src" >&2; exit 1; }
  built+=("$target|$src")
done

apple_slices=()
for entry in "${built[@]}"; do
  [[ "${entry%%|*}" == *apple* ]] && apple_slices+=("${entry#*|}")
done

if [[ ${#apple_slices[@]} -gt 1 ]]; then
  command -v lipo >/dev/null || { echo "error: lipo is required for universal macOS dylib" >&2; exit 1; }
  mkdir -p "$third_party/Binaries/Mac"
  lipo -create "${apple_slices[@]}" -output "$third_party/Binaries/Mac/libarcane_sdk.dylib"
  echo "    Staged Mac/libarcane_sdk.dylib (universal)"
fi

for entry in "${built[@]}"; do
  target="${entry%%|*}"
  src="${entry#*|}"
  if [[ "$target" == *apple* && ${#apple_slices[@]} -gt 1 ]]; then
    continue
  fi
  plat="$(platform_for "$target")"
  mkdir -p "$third_party/Binaries/$plat"
  cp "$src" "$third_party/Binaries/$plat/"
  echo "    Staged $plat/$(basename "$src")"
done

if [[ -n "$fab_zip" ]]; then
  (cd "$repo_root/bindings/unreal" && zip -r "$fab_zip" ArcanePowered -x 'ArcanePowered/Binaries/*' 'ArcanePowered/Intermediate/*')
  echo "==> Packaged Fab-ready plugin archive: $fab_zip"
fi
