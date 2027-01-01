#!/usr/bin/env bash
set -euo pipefail

PLATFORM="${1:-macos}"
case "${PLATFORM}" in
  macos)
    OUT_DIR="${2:-assets/voice_builtin}"
    ;;
  android)
    OUT_DIR="${2:-platforms/android/app/src/main/assets/voice_builtin}"
    ;;
  *)
    echo "ERROR: Unsupported platform '${PLATFORM}'. Expected 'macos' or 'android' (use scripts/stage_voice_builtin.ps1 on Windows)." >&2
    exit 1
    ;;
esac
CACHE_DIR="${3:-${TMPDIR:-/tmp}/xingyu_voice_builtin_cache}"
MACOS_FRAMEWORKS_DIR="${4:-}"

mkdir -p "${OUT_DIR}/models" "${CACHE_DIR}"

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

file_size() {
  if stat -c%s "$1" >/dev/null 2>&1; then
    stat -c%s "$1"
  else
    stat -f%z "$1"
  fi
}

ensure_verified() {
  local fname="$1"
  local url="$2"
  local expected_size="$3"
  local expected_sha="$4"
  local dest="${CACHE_DIR}/${fname}"

  if [[ -f "${dest}" && "$(file_size "${dest}")" == "${expected_size}" && "$(sha256_file "${dest}")" == "${expected_sha}" ]]; then
    echo "[CACHE HIT] ${fname}" >&2
    echo "${dest}"
    return 0
  fi

  local part="${dest}.part"
  for attempt in 1 2 3; do
    echo "[DOWNLOAD ${attempt}/3] ${fname}" >&2
    if curl -fsSL --retry 3 --retry-delay 2 --connect-timeout 20 --max-time 600 -C - -o "${part}" "${url}"; then
      if [[ "$(file_size "${part}")" == "${expected_size}" && "$(sha256_file "${part}")" == "${expected_sha}" ]]; then
        mv -f "${part}" "${dest}"
        echo "[VERIFIED] ${fname}" >&2
        echo "${dest}"
        return 0
      fi
    fi
    rm -f "${part}"
  done
  echo "ERROR: failed to download and verify ${fname}" >&2
  exit 1
}

write_manifest() {
  local dir="$1"
  local archive_sha="$2"
  # AND01: Android AAPT2 strips dotfiles from assets/ by default; use non-hidden xingyu_manifest.sha256 for Android.
  local mf_name="${3:-.xingyu_manifest.sha256}"
  local mf="${dir}/${mf_name}"
  rm -f "${dir}/.xingyu_manifest.sha256" "${dir}/xingyu_manifest.sha256"
  {
    printf "# archive-sha256: %s\n" "${archive_sha}"
    (
      cd "${dir}"
      find . -type f ! -name '.xingyu_manifest.sha256' ! -name 'xingyu_manifest.sha256' | LC_ALL=C sort | while IFS= read -r f; do
        local rel="${f#./}"
        local sz
        sz="$(file_size "${rel}")"
        local sha
        sha="$(sha256_file "${rel}")"
        printf "%s %s %s\n" "${sz}" "${sha}" "${rel}"
      done
    )
  } > "${mf}"
}

extract_clean_with_manifest() {
  local archive="$1"
  local dest="$2"
  local archive_sha="$3"
  local mf_name="${4:-.xingyu_manifest.sha256}"
  local stage="${dest}.stage_$$"
  rm -rf "${stage}"
  mkdir -p "${stage}"
  tar -xjf "${archive}" -C "${stage}"
  write_manifest "${stage}" "${archive_sha}" "${mf_name}"
  rm -rf "${dest}"
  mkdir -p "$(dirname "${dest}")"
  mv "${stage}" "${dest}"
}

BASE_ZH_SHA="6495d4240f66bcdd2bbbbfefaa687c463150d467854001270934e88940b733c1"
BASE_EN_SHA="9ec31b342d8fa3240c3b81b8f82e1cf7e3ac467c93ca5a999b741d5887164f8d"
BASE_JA_SHA="880305c9a6c33572ab269ff9731977ea42ca34c8cffcdd5d99558a9ea2b47cc2"

BASE_ZH_ARC="$(ensure_verified \
  "sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2" \
  "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-base-zh-quantized-2026-02-27.tar.bz2" \
  "99905420" \
  "${BASE_ZH_SHA}")"

BASE_EN_ARC="$(ensure_verified \
  "sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2" \
  "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-en-quantized-2026-02-27.tar.bz2" \
  "29858559" \
  "${BASE_EN_SHA}")"

BASE_JA_ARC="$(ensure_verified \
  "sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2" \
  "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-tiny-ja-quantized-2026-02-27.tar.bz2" \
  "47889565" \
  "${BASE_JA_SHA}")"

if [[ "${PLATFORM}" == "macos" ]]; then
  # CI03: Store verified model-only .tar.bz2 archives (zero Mach-O binaries!) under Resources/voice_builtin/models/archives/
  # so extracted XingYuIME.app stays under 250 MiB (preserving seamless v1.4.0 -> v1.4.5 in-app self-updates!).
  rm -rf "${OUT_DIR}/models" "${OUT_DIR}/runtime"
  mkdir -p "${OUT_DIR}/models/archives"
  cp -f "${BASE_ZH_ARC}" "${OUT_DIR}/models/archives/"
  cp -f "${BASE_EN_ARC}" "${OUT_DIR}/models/archives/"
  cp -f "${BASE_JA_ARC}" "${OUT_DIR}/models/archives/"

  # B02: Extract macOS universal2 sherpa-onnx .dylibs directly into Contents/Frameworks/ (NEVER bundle an unsigned
  # .tar.bz2 containing Mach-O dylibs inside Resources/ which Apple notarytool rejects!).
  if [[ -z "${MACOS_FRAMEWORKS_DIR}" ]]; then
    MACOS_FRAMEWORKS_DIR="$(cd "${OUT_DIR}/../.." && pwd)/Frameworks"
  fi
  MAC_RT_ARC="$(ensure_verified \
    "sherpa-onnx-v2.0.4-osx-universal2-shared-no-tts-lib.tar.bz2" \
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-universal2-shared-no-tts-lib.tar.bz2" \
    "20060312" \
    "0f39ddf8f652b8753547c54e649190fdb406feb700e6c65df3ce0b19b30ebaa0")"
  TMP_RT="${CACHE_DIR}/mac_rt_extract_$$"
  rm -rf "${TMP_RT}"
  mkdir -p "${TMP_RT}" "${MACOS_FRAMEWORKS_DIR}"
  tar -xjf "${MAC_RT_ARC}" -C "${TMP_RT}"
  C_API_LIB="$(find "${TMP_RT}" -type f -name 'libsherpa-onnx-c-api.dylib' | head -n 1)"
  ORT_LIB="$(find "${TMP_RT}" -type f \( -name 'libonnxruntime.dylib' -o -name 'libonnxruntime.*.dylib' \) | head -n 1)"
  if [[ -z "${C_API_LIB}" || -z "${ORT_LIB}" ]]; then
    echo "ERROR: missing sherpa-onnx macOS dylibs in verified archive" >&2
    rm -rf "${TMP_RT}"
    exit 1
  fi
  # Copy regular dylib files (use symlink for unversioned alias to avoid duplicating ~30 MiB universal2 dylib)
  cp -fL "${C_API_LIB}" "${MACOS_FRAMEWORKS_DIR}/libsherpa-onnx-c-api.dylib"
  ORT_NAME="$(basename "${ORT_LIB}")"
  cp -fL "${ORT_LIB}" "${MACOS_FRAMEWORKS_DIR}/${ORT_NAME}"
  chmod 755 "${MACOS_FRAMEWORKS_DIR}/libsherpa-onnx-c-api.dylib" "${MACOS_FRAMEWORKS_DIR}/${ORT_NAME}"
  if [[ "${ORT_NAME}" != "libonnxruntime.dylib" ]]; then
    ln -sf "${ORT_NAME}" "${MACOS_FRAMEWORKS_DIR}/libonnxruntime.dylib"
  fi
  rm -rf "${TMP_RT}"
  echo "=== PASS: macOS Track A model archives staged at ${OUT_DIR}/models/archives and dylibs at ${MACOS_FRAMEWORKS_DIR} ==="
else
  extract_clean_with_manifest "${BASE_ZH_ARC}" "${OUT_DIR}/models/base_zh" "${BASE_ZH_SHA}" "xingyu_manifest.sha256"
  extract_clean_with_manifest "${BASE_EN_ARC}" "${OUT_DIR}/models/base_en" "${BASE_EN_SHA}" "xingyu_manifest.sha256"
  extract_clean_with_manifest "${BASE_JA_ARC}" "${OUT_DIR}/models/base_ja" "${BASE_JA_SHA}" "xingyu_manifest.sha256"
  echo "=== PASS: Built-in Track A voice bundle staged for ${PLATFORM} at ${OUT_DIR} ==="
fi
