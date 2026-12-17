#!/usr/bin/env bash
# Unified lint, format, rustdoc, script, and GPL-3.0-only license compliance gate for Sonlo.
# Usage:
#   ./scripts/lint.sh         # Check mode (CI / pre-commit / verification gate)
#   ./scripts/lint.sh --fix   # Auto-format Rust & Python, then run all checks
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="${HOME}/.cargo/bin:${HOME}/.local/bin:${PATH}"

FIX_MODE=false
for arg in "$@"; do
  case "${arg}" in
    --fix)
      FIX_MODE=true
      ;;
    -h|--help)
      sed -n '2,5p' "$0"
      exit 0
      ;;
    *)
      echo "[lint] ERROR: Unknown argument: ${arg}" >&2
      exit 2
      ;;
  esac
done

cd "${ROOT}"

echo "[lint] 1/8 Rust formatting (rustfmt)..."
if [[ "${FIX_MODE}" == "true" ]]; then
  cargo fmt --all
fi
cargo fmt --all -- --check

echo "[lint] 2/8 Rust static analysis (clippy, default features)..."
cargo clippy --workspace --all-targets -- -D warnings

echo "[lint] 3/8 Rust static analysis (clippy, --no-default-features)..."
cargo clippy --workspace --all-targets --no-default-features -- -D warnings

echo "[lint] 4/8 Rust documentation links & warnings (rustdoc)..."
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --quiet

echo "[lint] 5/8 Shell & Python scripts..."
SHELL_SCRIPTS=(
  "scripts/lint.sh"
  "scripts/verify-licenses.sh"
  "apps/macos/build.sh"
  "drivers/macos-blackhole/build-custom-blackhole.sh"
  "drivers/macos-blackhole/install-transaction.sh"
)
if [[ -f ".githooks/pre-commit" ]]; then
  SHELL_SCRIPTS+=(".githooks/pre-commit")
fi

for script in "${SHELL_SCRIPTS[@]}"; do
  bash -n "${script}"
done

if command -v shellcheck >/dev/null 2>&1; then
  shellcheck "${SHELL_SCRIPTS[@]}"
else
  if [[ "${CI:-}" == "true" ]]; then
    echo "[lint] ERROR: shellcheck is required in CI." >&2
    exit 1
  fi
  echo "[lint]   note: shellcheck not found; ran bash -n syntax checks only."
fi

PYTHON_FILES=("tests/generate-tts-fixtures.py" "scripts/check-architecture.py" "scripts/xvc-coreml-export" "workers/xvc" "tests/xvc" "tests/fixtures/personal-voice")
if command -v ruff >/dev/null 2>&1; then
  if [[ "${FIX_MODE}" == "true" ]]; then
    ruff check --fix "${PYTHON_FILES[@]}"
    ruff format "${PYTHON_FILES[@]}"
  fi
  ruff check "${PYTHON_FILES[@]}"
  ruff format --check "${PYTHON_FILES[@]}"
else
  if [[ "${CI:-}" == "true" ]]; then
    echo "[lint] ERROR: ruff is required in CI." >&2
    exit 1
  fi
  echo "[lint]   note: ruff not found; skipping Python lint."
fi

echo "[lint] 6/8 GPL-3.0-only license compliance and driver boundary..."
./scripts/verify-licenses.sh

echo "[lint] 7/8 Workspace architecture, crate boundaries, and test hygiene..."
python3 scripts/check-architecture.py

echo "[lint] 8/8 macOS Swift build (including tests)..."
if [[ "$(uname -s)" != Darwin ]]; then
  echo "[lint]   note: skipping Swift build check (macOS only)."
elif [[ -f apps/macos/Package.swift ]]; then
  swift build --package-path apps/macos --build-tests --scratch-path "${ROOT}/target/swift-macos" -Xswiftc -warnings-as-errors
fi

echo "[lint] OK: All lint, formatting, rustdoc, script, license, and architecture gates passed."
