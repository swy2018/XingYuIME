#!/usr/bin/env bash
# Builds Apple Universal XCFramework (XingYuCore.xcframework) with 3 proper slices (P0-13):
#   1. iOS Device:     aarch64-apple-ios
#   2. iOS Simulator:  lipo(aarch64-apple-ios-sim + x86_64-apple-ios)
#   3. macOS Universal2: lipo(aarch64-apple-darwin + x86_64-apple-darwin)
# NEVER lipos iOS device arm64 with iOS simulator arm64!

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
APPLE_DIR="${ROOT_DIR}/platforms/apple"
OUT_DIR="${APPLE_DIR}/Frameworks"
HEADERS_DIR="${APPLE_DIR}/.xcframework-headers"
TMP_LIBS="${APPLE_DIR}/.xcframework-libs"

MODE="${1:-all}" # all | macos | ios

cd "${ROOT_DIR}"
mkdir -p "${OUT_DIR}" "${HEADERS_DIR}" "${TMP_LIBS}"

cp "${ROOT_DIR}/core/xingyu-ffi/include/xingyu_core.h" "${HEADERS_DIR}/xingyu_core.h"
cp "${APPLE_DIR}/Shared/module.modulemap" "${HEADERS_DIR}/module.modulemap"

XC_ARGS=()

if [[ "${MODE}" == "all" || "${MODE}" == "macos" ]]; then
  echo "==> Building macOS Universal2 (arm64 + x86_64)..."
  MACOSX_DEPLOYMENT_TARGET=13.0 cargo build -p xingyu-ffi --release --target aarch64-apple-darwin
  MACOSX_DEPLOYMENT_TARGET=13.0 cargo build -p xingyu-ffi --release --target x86_64-apple-darwin
  mkdir -p "${TMP_LIBS}/macos"
  lipo -create \
    "${ROOT_DIR}/target/aarch64-apple-darwin/release/libxingyu_ffi.a" \
    "${ROOT_DIR}/target/x86_64-apple-darwin/release/libxingyu_ffi.a" \
    -output "${TMP_LIBS}/macos/libxingyu_ffi.a"
  XC_ARGS+=(-library "${TMP_LIBS}/macos/libxingyu_ffi.a" -headers "${HEADERS_DIR}")
fi

if [[ "${MODE}" == "all" || "${MODE}" == "ios" ]]; then
  echo "==> Building iOS / iPadOS Device (arm64) & Simulator (arm64 + x86_64)..."
  IPHONEOS_DEPLOYMENT_TARGET=16.0 cargo build -p xingyu-ffi --release --target aarch64-apple-ios
  IPHONEOS_DEPLOYMENT_TARGET=16.0 cargo build -p xingyu-ffi --release --target aarch64-apple-ios-sim
  IPHONEOS_DEPLOYMENT_TARGET=16.0 cargo build -p xingyu-ffi --release --target x86_64-apple-ios

  mkdir -p "${TMP_LIBS}/ios-device" "${TMP_LIBS}/ios-sim"
  cp "${ROOT_DIR}/target/aarch64-apple-ios/release/libxingyu_ffi.a" "${TMP_LIBS}/ios-device/libxingyu_ffi.a"
  lipo -create \
    "${ROOT_DIR}/target/aarch64-apple-ios-sim/release/libxingyu_ffi.a" \
    "${ROOT_DIR}/target/x86_64-apple-ios/release/libxingyu_ffi.a" \
    -output "${TMP_LIBS}/ios-sim/libxingyu_ffi.a"

  XC_ARGS+=(-library "${TMP_LIBS}/ios-device/libxingyu_ffi.a" -headers "${HEADERS_DIR}")
  XC_ARGS+=(-library "${TMP_LIBS}/ios-sim/libxingyu_ffi.a" -headers "${HEADERS_DIR}")
fi

rm -rf "${OUT_DIR}/XingYuCore.xcframework"
xcodebuild -create-xcframework "${XC_ARGS[@]}" -output "${OUT_DIR}/XingYuCore.xcframework"
echo "✅ Generated ${OUT_DIR}/XingYuCore.xcframework"
