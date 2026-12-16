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
  local smoke_tmp smoke_app bundled_manifest bundled_engine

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
    if [[ ! -x "${smoke_app}/Contents/MacOS/sonlo-xvc" ]]; then
      echo "[sonlo-macos] ERROR: Expected executable X-VC helper at ${smoke_app}/Contents/MacOS/sonlo-xvc" >&2
      exit 1
    fi

    cd "${smoke_tmp}"
    env -u SONLO_DEVICE_MANIFEST_PATH python3 - "${bundled_engine}" <<'PYTHON'
import json
import signal
import subprocess
import sys
from pathlib import Path


def timeout(*_):
    raise TimeoutError


def query(helper, identifier, request, tag, seconds):
    signal.alarm(seconds)
    print(json.dumps({"id": identifier, "req": request}), file=helper.stdin, flush=True)
    line = helper.stdout.readline(1_048_578)
    if not line.endswith("\n") or len(line.encode("utf-8")) > 1_048_577:
        raise ValueError
    frame = json.loads(line)
    if set(frame) != {"id", "reply"} or type(frame["id"]) is not int or frame["id"] != identifier:
        raise ValueError
    if set(frame["reply"]) != {tag}:
        raise ValueError
    return frame["reply"][tag]


contents = Path(sys.argv[1]).parent.parent
samples = contents / "Resources" / "voice-samples"
for language in ("en", "ja", "zh"):
    sample = samples / f"{language}.wav"
    if sample.is_symlink() or not sample.is_file() or not sample.stat().st_size:
        sys.exit(f"Missing or invalid voice sample: {sample.name}")
for path in contents.rglob("*"):
    name = path.name.lower()
    if name.endswith((".py", ".pt", ".pth", ".safetensors", ".onnx", ".mlmodelc", ".mlpackage", ".svp", ".svpn", ".intent", ".txn")) or name in ("recording.wav", "python3", "voice-profiles", "names.initialized", ".profile-stage"):
        sys.exit(f"Forbidden bundled voice asset: {path.name}")

signal.signal(signal.SIGALRM, timeout)
with subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                      stderr=subprocess.DEVNULL, encoding="utf-8") as helper:
    try:
        hello = query(helper, 1, {"cmd": "hello", "version": 1}, "hello", 3)
        capabilities = hello["capabilities"]
        if type(hello["version"]) is not int or hello["version"] != 1:
            raise ValueError
        if not isinstance(capabilities, list) or not {"devices", "personal_voice", "personal_voice_names_v1"}.issubset(capabilities):
            raise ValueError
        devices = query(helper, 2, {"cmd": "devices"}, "devices", 10)
        if not isinstance(devices, dict) or devices.get("platform") != "mac_os":
            raise ValueError
        helper.stdin.close()
        if helper.wait(timeout=2):
            raise ValueError
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired):
        sys.exit("packaged sonlo-engine compatibility or devices check failed")
    finally:
        signal.alarm(0)
        if helper.poll() is None:
            helper.kill()
PYTHON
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
XVC_BIN="${SWIFT_BIN_DIR}/sonlo-xvc"
if [[ ! -x "${APP_BIN}" ]]; then
  echo "[sonlo-macos] ERROR: Expected Swift executable at ${APP_BIN}" >&2
  exit 1
fi
if [[ ! -x "${XVC_BIN}" ]]; then
  echo "[sonlo-macos] ERROR: Expected Swift X-VC helper at ${XVC_BIN}" >&2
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
cp -X "${XVC_BIN}" "${MACOS_DIR}/sonlo-xvc"
cp -X "${MANIFEST_SRC}" "${RESOURCES_DIR}/device-manifest.json"
mkdir -p "${RESOURCES_DIR}/voice-samples"
cp -X "${SCRIPT_DIR}/Sources/SonloMacCore/Resources/voice-samples/"{en,ja,zh}.wav "${RESOURCES_DIR}/voice-samples/"
chmod +x "${MACOS_DIR}/Sonlo" "${MACOS_DIR}/sonlo-engine" "${MACOS_DIR}/sonlo-xvc"

echo "[sonlo-macos] 4/5 Ad-hoc signing staged Sonlo.app..."
codesign --force --sign - "${MACOS_DIR}/sonlo-engine"
codesign --force --sign - "${MACOS_DIR}/sonlo-xvc"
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
