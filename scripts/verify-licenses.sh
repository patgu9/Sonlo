#!/usr/bin/env bash
# Enforce unified GPL-3.0-only licensing and keep driver sources out of crates/ and apps/.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

test -f "${ROOT}/LICENSE"
test -f "${ROOT}/drivers/macos-blackhole/LICENSE"
test -f "${ROOT}/drivers/macos-blackhole/NOTICE"
test -f "${ROOT}/drivers/macos-blackhole/generated/device-manifest.json"

if ! grep -q "GNU GENERAL PUBLIC LICENSE" "${ROOT}/LICENSE" || ! grep -q "Version 3, 29 June 2007" "${ROOT}/LICENSE"; then
  echo "[verify-licenses] ERROR: Root LICENSE must contain the verbatim GNU General Public License Version 3 (29 June 2007)." >&2
  exit 1
fi

if grep -qiE "Apache License|Existential Audio" "${ROOT}/LICENSE"; then
  echo "[verify-licenses] ERROR: Root LICENSE must be verbatim FSF GPLv3 without Apache or BlackHole preamble text." >&2
  exit 1
fi

if ! grep -q "GNU GENERAL PUBLIC LICENSE" "${ROOT}/drivers/macos-blackhole/LICENSE"; then
  echo "[verify-licenses] ERROR: drivers/macos-blackhole/LICENSE must contain GNU GENERAL PUBLIC LICENSE." >&2
  exit 1
fi

python3 -c '
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    data = json.load(fh)
if data.get("duplex_fallback_allowed") is not False:
    sys.exit(1)
if data.get("license") != "GPL-3.0-only":
    sys.exit(1)
' "${ROOT}/drivers/macos-blackhole/generated/device-manifest.json"

SCAN_DIRS=("${ROOT}/crates")
if [[ -d "${ROOT}/apps" ]]; then
  SCAN_DIRS+=("${ROOT}/apps")
fi

# With pipefail, an early exit from grep -q can cause the upstream command to fail with SIGPIPE (141).
UNEXPECTED_FILES="$(find "${SCAN_DIRS[@]}" \
  -type d -path "${ROOT}/apps/*" \
    ! -path "${ROOT}/apps/macos/Sources/*" ! -path "${ROOT}/apps/macos/Tests/*" \
    \( -name .build -o -name .swiftpm -o -name dist -o -name build -o -name Generated -o -name Frameworks \) -prune -o \
  \( -iname '*blackhole*' -o -iname '*.c' -o -iname '*.h' -o -iname '*.m' -o -iname '*.mm' -o -iname '*.cpp' \) -print)"
if [[ -n "${UNEXPECTED_FILES}" ]]; then
  echo "[verify-licenses] ERROR: Unexpected C/ObjC/BlackHole driver source found inside crates/ or apps/:" >&2
  echo "${UNEXPECTED_FILES}" >&2
  exit 1
fi

if command -v git >/dev/null 2>&1 && git -C "${ROOT}" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  TRACKED_UPSTREAM="$(git -C "${ROOT}" ls-files "drivers/macos-blackhole/upstream" "*.driver")"
  if [[ -n "${TRACKED_UPSTREAM}" ]]; then
    echo "[verify-licenses] ERROR: Upstream GPLv3 checkout or built .driver bundle must not be committed:" >&2
    echo "${TRACKED_UPSTREAM}" >&2
    exit 1
  fi
fi

echo "[verify-licenses] OK: Unified GPL-3.0-only license and out-of-process driver boundary verified."
