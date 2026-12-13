#!/usr/bin/env bash
# Build and package the Sonlo macOS menu bar app bundle (dist/Sonlo.app)
# with the embedded sonlo-engine helper binary, device-manifest.json,
# ad-hoc code signature, and relocated packaged smoke check.
#
# Usage:
#   ./apps/macos/build.sh                         # Build, package, sign, and smoke-check dist/Sonlo.app
#   ./apps/macos/build.sh --smoke-only [APP_PATH] # Smoke-check an existing packaged .app bundle
set -euo pipefail

export PATH="${HOME}/.cargo/bin:${PATH}"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
MANIFEST_SRC="${REPO_ROOT}/drivers/macos-blackhole/generated/device-manifest.json"
DIST_DIR="${SCRIPT_DIR}/dist"
DEFAULT_APP_BUNDLE="${DIST_DIR}/Sonlo.app"

smoke_check_bundle() {
  local bundle_path="$1"
  local manifest_src="$2"
  local smoke_tmp smoke_app bundled_manifest bundled_engine devices_out

  if [[ ! -d "${bundle_path}" ]]; then
    echo "[sonlo-macos] ERROR: Packaged bundle not found at ${bundle_path}" >&2
    return 1
  fi
  if [[ ! -f "${manifest_src}" ]]; then
    echo "[sonlo-macos] ERROR: Expected source manifest at ${manifest_src}" >&2
    return 1
  fi

  smoke_tmp="$(mktemp -d "${TMPDIR:-/tmp}/sonlo-smoke.XXXXXX")"
  (
    trap 'rm -rf "${smoke_tmp}"' EXIT
    smoke_app="${smoke_tmp}/Sonlo.app"
    ditto --noextattr --norsrc "${bundle_path}" "${smoke_app}"

    bundled_manifest="${smoke_app}/Contents/Resources/device-manifest.json"
    if [[ ! -f "${bundled_manifest}" ]]; then
      echo "[sonlo-macos] ERROR: Missing bundled device-manifest.json at ${bundled_manifest}" >&2
      exit 1
    fi
    if ! cmp -s "${manifest_src}" "${bundled_manifest}"; then
      echo "[sonlo-macos] ERROR: Bundled device-manifest.json does not match ${manifest_src}" >&2
      exit 1
    fi

    codesign --verify --deep --strict "${smoke_app}"

    bundled_engine="${smoke_app}/Contents/MacOS/sonlo-engine"
    if [[ ! -x "${bundled_engine}" ]]; then
      echo "[sonlo-macos] ERROR: Expected executable helper at ${bundled_engine}" >&2
      exit 1
    fi

    devices_out="$(
      cd "${smoke_tmp}" && \
      printf '{"cmd":"devices"}\n' | env -u SONLO_DEVICE_MANIFEST_PATH "${bundled_engine}"
    )"
    python3 -c '
import json, sys

lines = [line for line in sys.stdin.read().splitlines() if line.strip()]
if not lines:
    sys.exit("empty output from packaged sonlo-engine devices query")
payload = json.loads(lines[0])
devices = payload.get("devices")
if not isinstance(devices, dict) or devices.get("platform") != "mac_os":
    sys.exit(f"unexpected devices payload: {payload!r}")
' <<< "${devices_out}"
  )
}

if [[ "${1:-}" == "--smoke-only" ]]; then
  if [[ "$#" -gt 2 ]]; then
    echo "[sonlo-macos] ERROR: Usage: $0 --smoke-only [APP_PATH]" >&2
    exit 2
  fi
  TARGET_BUNDLE="${2:-${DEFAULT_APP_BUNDLE}}"
  echo "[sonlo-macos] Running packaged smoke check on ${TARGET_BUNDLE}..."
  smoke_check_bundle "${TARGET_BUNDLE}" "${MANIFEST_SRC}"
  echo "[sonlo-macos] OK: Smoke check passed for ${TARGET_BUNDLE}"
  exit 0
elif [[ "$#" -gt 0 ]]; then
  echo "[sonlo-macos] ERROR: Unknown argument: $1" >&2
  exit 2
fi

if [[ ! -f "${MANIFEST_SRC}" ]]; then
  echo "[sonlo-macos] ERROR: Expected driver manifest at ${MANIFEST_SRC}" >&2
  exit 1
fi

echo "[sonlo-macos] 1/5 Building Rust helper binary (sonlo-engine)..."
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

echo "[sonlo-macos] 2/5 Building Swift macOS app (release)..."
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

echo "[sonlo-macos] 3/5 Packaging staged Sonlo.app..."
STAGE_TMP="$(mktemp -d "${TMPDIR:-/tmp}/sonlo-stage.XXXXXX")"
trap 'rm -rf "${STAGE_TMP:-}"' EXIT

STAGE_BUNDLE="${STAGE_TMP}/Sonlo.app"
CONTENTS_DIR="${STAGE_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

cp -X "${SCRIPT_DIR}/Info.plist" "${CONTENTS_DIR}/Info.plist"
cp -X "${APP_BIN}" "${MACOS_DIR}/Sonlo"
cp -X "${ENGINE_BIN}" "${MACOS_DIR}/sonlo-engine"
cp -X "${MANIFEST_SRC}" "${RESOURCES_DIR}/device-manifest.json"
chmod +x "${MACOS_DIR}/Sonlo" "${MACOS_DIR}/sonlo-engine"

echo "[sonlo-macos] 4/5 Ad-hoc signing staged Sonlo.app..."
codesign --force --sign - "${MACOS_DIR}/sonlo-engine"
codesign --force --sign - "${MACOS_DIR}/Sonlo"
codesign --force --deep --sign - "${STAGE_BUNDLE}"
codesign --verify --deep --strict "${STAGE_BUNDLE}"

APP_BUNDLE="${DEFAULT_APP_BUNDLE}"
mkdir -p "${DIST_DIR}"
rm -rf "${APP_BUNDLE}"
ditto --noextattr --norsrc "${STAGE_BUNDLE}" "${APP_BUNDLE}"

echo "[sonlo-macos] 5/5 Running relocated packaged smoke check..."
smoke_check_bundle "${APP_BUNDLE}" "${MANIFEST_SRC}"

echo "[sonlo-macos] OK: Packaged and smoke-checked ${APP_BUNDLE}"
