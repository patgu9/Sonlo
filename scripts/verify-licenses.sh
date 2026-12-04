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
grep -q '"duplex_fallback_allowed": false' "${ROOT}/drivers/macos-blackhole/generated/device-manifest.json"

# Ensure no GPLv3 BlackHole C/ObjC source files or GPL headers were accidentally copied into Rust crates.
if find "${ROOT}/crates" \( -name '*BlackHole*' -o -name '*.c' -o -name '*.h' -o -name '*.m' -o -name '*.mm' -o -name '*.cpp' \) | grep -q .; then
  echo "[verify-licenses] ERROR: Unexpected C/ObjC/BlackHole source found inside crates/!" >&2
  exit 1
fi
if grep -rnE "GNU GENERAL PUBLIC LICENSE|SPDX-License-Identifier:[[:space:]]*GPL|GPLv3" "${ROOT}/crates" | grep -q .; then
  echo "[verify-licenses] ERROR: Unexpected GPL license header found inside crates/!" >&2
  exit 1
fi

echo "[verify-licenses] OK: Apache 2.0 core and GPLv3 driver directory are strictly isolated."
