#!/usr/bin/env bash
# Build and package the Sonlo macOS menu bar app bundle (dist/Sonlo.app)
# with the embedded sonlo-engine helper binary and ad-hoc code signature.
set -euo pipefail

export PATH="${HOME}/.cargo/bin:${PATH}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

echo "[sonlo-macos] 1/4 Building Rust helper binary (sonlo-engine)..."
(
  cd "${REPO_ROOT}"
  cargo build -p sonlo-ffi --bin sonlo-engine --release --locked
)

ENGINE_BIN="${REPO_ROOT}/target/release/sonlo-engine"
if [[ ! -x "${ENGINE_BIN}" ]]; then
  echo "[sonlo-macos] ERROR: Expected helper binary at ${ENGINE_BIN}" >&2
  exit 1
fi

SWIFT_SCRATCH_DIR="${REPO_ROOT}/target/swift-macos"

echo "[sonlo-macos] 2/4 Building Swift macOS app (release)..."
(
  cd "${SCRIPT_DIR}"
  swift build -c release --scratch-path "${SWIFT_SCRATCH_DIR}"
)

SWIFT_BIN_DIR="$(cd "${SCRIPT_DIR}" && swift build -c release --scratch-path "${SWIFT_SCRATCH_DIR}" --show-bin-path)"
APP_BIN="${SWIFT_BIN_DIR}/Sonlo"
if [[ ! -x "${APP_BIN}" ]]; then
  echo "[sonlo-macos] ERROR: Expected Swift executable at ${APP_BIN}" >&2
  exit 1
fi

echo "[sonlo-macos] 3/4 Packaging dist/Sonlo.app..."
DIST_DIR="${SCRIPT_DIR}/dist"
APP_BUNDLE="${DIST_DIR}/Sonlo.app"
CONTENTS_DIR="${APP_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"

rm -rf "${APP_BUNDLE}"
mkdir -p "${MACOS_DIR}"

cp "${SCRIPT_DIR}/Info.plist" "${CONTENTS_DIR}/Info.plist"
cp "${APP_BIN}" "${MACOS_DIR}/Sonlo"
cp "${ENGINE_BIN}" "${MACOS_DIR}/sonlo-engine"
chmod +x "${MACOS_DIR}/Sonlo" "${MACOS_DIR}/sonlo-engine"

echo "[sonlo-macos] 4/4 Ad-hoc signing dist/Sonlo.app..."
codesign --force --sign - "${MACOS_DIR}/sonlo-engine"
codesign --force --sign - "${MACOS_DIR}/Sonlo"
codesign --force --deep --sign - "${APP_BUNDLE}"
codesign --verify --deep --strict "${APP_BUNDLE}"

echo "[sonlo-macos] OK: Packaged ${APP_BUNDLE}"
