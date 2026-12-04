#!/usr/bin/env bash
# GPLv3 isolated build script for Sonlo Virtual Mic custom HAL driver (Phase 0 P0-4).
# Pins ExistentialAudio/BlackHole commit and emits generated/device-manifest.json.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
UPSTREAM_REPO="https://github.com/ExistentialAudio/BlackHole.git"
UPSTREAM_COMMIT="6008d295ff00c8b57412a23564619963f4ecbeac"

DRIVER_NAME="SonloVirtualMic"
DEVICE_NAME="Sonlo Virtual Mic"
DEVICE2_NAME="Sonlo Virtual Mic Writer"
BUNDLE_ID="dev.sonlo.virtualmic.driver"
MANUFACTURER="Sonlo"
CHANNELS=2
DRIVER_VERSION="0.1.0-p0"

UPSTREAM_DIR="${SCRIPT_DIR}/upstream"
BUILD_DIR="${SCRIPT_DIR}/build"
GENERATED_DIR="${SCRIPT_DIR}/generated"
MANIFEST_PATH="${GENERATED_DIR}/device-manifest.json"
DRIVER_BUNDLE_PATH="${BUILD_DIR}/${DRIVER_NAME}.driver"

MODE="${1:-build}" # "manifest-only" or "build"

mkdir -p "${GENERATED_DIR}"

write_manifest() {
  local binary_sha256="${1:-UNBUILT_SCAFFOLD}"
  cat > "${MANIFEST_PATH}" <<EOF
{
  "schema_version": 1,
  "license": "GPL-3.0-only",
  "upstream_repo": "${UPSTREAM_REPO}",
  "upstream_commit": "${UPSTREAM_COMMIT}",
  "driver_version": "${DRIVER_VERSION}",
  "plugin_bundle_id": "${BUNDLE_ID}",
  "driver_name": "${DRIVER_NAME}",
  "visible_device_name": "${DEVICE_NAME}",
  "hidden_writer_name": "${DEVICE2_NAME}",
  "main_device_uid": "${DRIVER_NAME}_UID",
  "mirror_device_uid": "${DRIVER_NAME}_2_UID",
  "box_uid": "${DRIVER_NAME}_UID",
  "model_uid": "${DRIVER_NAME}_ModelUID",
  "expected_visible_count": 1,
  "channels": ${CHANNELS},
  "isolation_mode": "visible_readonly_mic_plus_hidden_writer",
  "duplex_fallback_allowed": false,
  "binary_sha256": "${binary_sha256}"
}
EOF
  echo "[sonlo-driver] Wrote manifest: ${MANIFEST_PATH}"
}

if [[ "${MODE}" == "manifest-only" ]]; then
  write_manifest "UNBUILT_SCAFFOLD"
  exit 0
fi

# Check Xcode prerequisite (xcodebuild requires full Xcode.app, not just CLT).
if ! xcodebuild -version >/dev/null 2>&1; then
  echo "[sonlo-driver] ERROR: Full Xcode (16.0+) is required to build AudioServerPlugIn .driver." >&2
  echo "[sonlo-driver] Current active developer dir: $(xcode-select -p 2>&1 || true)" >&2
  echo "[sonlo-driver] Install Xcode.app and run: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer" >&2
  echo "[sonlo-driver] Regenerating scaffold manifest only..." >&2
  write_manifest "UNBUILT_REQUIRES_XCODE"
  exit 2
fi

mkdir -p "${BUILD_DIR}"

if [[ ! -d "${UPSTREAM_DIR}/.git" ]]; then
  echo "[sonlo-driver] Cloning upstream BlackHole into ${UPSTREAM_DIR}..."
  git clone --no-checkout "${UPSTREAM_REPO}" "${UPSTREAM_DIR}"
fi

echo "[sonlo-driver] Checking out pinned upstream commit ${UPSTREAM_COMMIT}..."
git -C "${UPSTREAM_DIR}" fetch --depth 1 origin "${UPSTREAM_COMMIT}" || git -C "${UPSTREAM_DIR}" fetch origin
git -C "${UPSTREAM_DIR}" checkout --force "${UPSTREAM_COMMIT}"

ACTUAL_COMMIT="$(git -C "${UPSTREAM_DIR}" rev-parse HEAD)"
if [[ "${ACTUAL_COMMIT}" != "${UPSTREAM_COMMIT}" ]]; then
  echo "[sonlo-driver] ERROR: Commit mismatch: expected ${UPSTREAM_COMMIT}, got ${ACTUAL_COMMIT}" >&2
  exit 1
fi

# Compile-time macros enforcing TR11 & TR24 via a generated prefix header
# (immune to xcodebuild whitespace/quote splitting for names containing spaces):
# - Visible read-only virtual microphone (kDevice_HasInput=true, kDevice_HasOutput=false, kDevice_IsHidden=false)
# - Hidden write endpoint (kDevice2_HasInput=false, kDevice2_HasOutput=true, kDevice2_IsHidden=true)
# - Cannot be selected as default system output/input accidentally
CONFIG_HEADER="${BUILD_DIR}/sonlo_driver_config.h"
cat > "${CONFIG_HEADER}" <<EOF
#define kDriver_Name "${DRIVER_NAME}"
#define kHas_Driver_Name_Format false
#define kPlugIn_BundleID "${BUNDLE_ID}"
#define kDevice_Name "${DEVICE_NAME}"
#define kDevice2_Name "${DEVICE2_NAME}"
#define kManufacturer_Name "${MANUFACTURER}"
#define kNumber_Of_Channels ${CHANNELS}
#define kDevice_IsHidden false
#define kDevice_HasInput true
#define kDevice_HasOutput false
#define kDevice2_IsHidden true
#define kDevice2_HasInput false
#define kDevice2_HasOutput true
#define kCanBeDefaultDevice false
#define kCanBeDefaultSystemDevice false
EOF

echo "[sonlo-driver] Building ${DRIVER_NAME}.driver (Universal arm64 + x86_64)..."
rm -rf "${DRIVER_BUNDLE_PATH}"
xcodebuild \
  -project "${UPSTREAM_DIR}/BlackHole.xcodeproj" \
  -scheme BlackHole \
  -configuration Release \
  -derivedDataPath "${BUILD_DIR}/DerivedData" \
  PRODUCT_NAME="${DRIVER_NAME}" \
  PRODUCT_BUNDLE_IDENTIFIER="${BUNDLE_ID}" \
  ARCHS="arm64 x86_64" \
  ONLY_ACTIVE_ARCH=NO \
  CODE_SIGN_STYLE=Manual \
  DEVELOPMENT_TEAM="" \
  CODE_SIGN_IDENTITY="-" \
  OTHER_CFLAGS="\$(inherited) -include \"${CONFIG_HEADER}\"" \
  CONFIGURATION_BUILD_DIR="${BUILD_DIR}"

if [[ ! -d "${DRIVER_BUNDLE_PATH}" ]]; then
  echo "[sonlo-driver] ERROR: Expected built driver bundle at ${DRIVER_BUNDLE_PATH}" >&2
  exit 1
fi

# Optional Developer ID signing if SIGN_IDENTITY is set.
if [[ -n "${SIGN_IDENTITY:-}" ]]; then
  echo "[sonlo-driver] Signing ${DRIVER_BUNDLE_PATH} with identity: ${SIGN_IDENTITY}"
  codesign --force --deep --options runtime --timestamp --sign "${SIGN_IDENTITY}" "${DRIVER_BUNDLE_PATH}"
  codesign --verify --deep --strict --verbose=2 "${DRIVER_BUNDLE_PATH}"
fi

BINARY_PATH="${DRIVER_BUNDLE_PATH}/Contents/MacOS/${DRIVER_NAME}"
BINARY_SHA256="$(shasum -a 256 "${BINARY_PATH}" | awk '{print $1}')"
write_manifest "${BINARY_SHA256}"

# Optional .pkg packaging if INSTALLER_SIGN_IDENTITY is provided.
if [[ -n "${INSTALLER_SIGN_IDENTITY:-}" ]]; then
  mkdir -p "${SCRIPT_DIR}/dist"
  PKG_PATH="${SCRIPT_DIR}/dist/SonloVirtualMic-${DRIVER_VERSION}.pkg"
  pkgbuild \
    --component "${DRIVER_BUNDLE_PATH}" \
    --install-location "/Library/Audio/Plug-Ins/HAL" \
    --identifier "${BUNDLE_ID}.pkg" \
    --version "${DRIVER_VERSION}" \
    --sign "${INSTALLER_SIGN_IDENTITY}" \
    "${PKG_PATH}"
  echo "[sonlo-driver] Built signed installer package: ${PKG_PATH}"
fi

echo "[sonlo-driver] Build complete."
