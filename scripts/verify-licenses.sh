#!/usr/bin/env bash
# Verify Apache 2.0 (main app/crates) vs GPLv3 (drivers/macos-blackhole) license isolation (TR9).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

test -f "${ROOT}/LICENSE"
test -f "${ROOT}/drivers/macos-blackhole/LICENSE"
test -f "${ROOT}/drivers/macos-blackhole/NOTICE"
test -f "${ROOT}/drivers/macos-blackhole/generated/device-manifest.json"

grep -q "Apache License" "${ROOT}/LICENSE"
grep -q "GNU GENERAL PUBLIC LICENSE" "${ROOT}/drivers/macos-blackhole/LICENSE"
python3 -c '
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
if data.get("duplex_fallback_allowed") is not False:
    sys.exit(1)
' "${ROOT}/drivers/macos-blackhole/generated/device-manifest.json"

SCAN_DIRS=("${ROOT}/crates")
if [[ -d "${ROOT}/apps" ]]; then
  SCAN_DIRS+=("${ROOT}/apps")
fi

# Ensure no GPLv3 BlackHole C/ObjC source files or GPL headers were accidentally copied into Apache-2.0 dirs.
# Capture output / use grep -rq instead of piping into `grep -q .` (avoids SIGPIPE 141 under pipefail!).
UNEXPECTED_FILES="$(find "${SCAN_DIRS[@]}" \( -iname '*blackhole*' -o -iname '*.c' -o -iname '*.h' -o -iname '*.m' -o -iname '*.mm' -o -iname '*.cpp' \) -print)"
if [[ -n "${UNEXPECTED_FILES}" ]]; then
  echo "[verify-licenses] ERROR: Unexpected C/ObjC/BlackHole source found inside Apache-2.0 dirs:" >&2
  echo "${UNEXPECTED_FILES}" >&2
  exit 1
fi

if grep -rqiE "GNU (Lesser |Affero )?General Public License|SPDX-License-Identifier:[[:space:]]*(A|L)?GPL|published by the Free Software Foundation|GPLv[23]" "${SCAN_DIRS[@]}"; then
  echo "[verify-licenses] ERROR: Unexpected GPL/LGPL/AGPL license header found inside Apache-2.0 dirs!" >&2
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

echo "[verify-licenses] OK: Apache 2.0 core and GPLv3 driver directory are strictly isolated."
