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

echo "[lint] 1/9 Rust formatting (rustfmt)..."
if [[ "${FIX_MODE}" == "true" ]]; then
  cargo fmt --all
fi
cargo fmt --all -- --check

echo "[lint] 2/9 Rust static analysis (clippy, default features)..."
cargo clippy --workspace --all-targets -- -D warnings

echo "[lint] 3/9 Rust static analysis (clippy, --no-default-features)..."
cargo clippy --workspace --all-targets --no-default-features -- -D warnings

echo "[lint] 4/9 Rust cross-target static analysis (clippy, x86_64-pc-windows-msvc)..."
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    echo "[lint]   note: running on Windows host; host Clippy steps 2/9 and 3/9 already checked Windows."
    ;;
  *)
    INSTALLED_TARGETS=""
    if command -v rustup >/dev/null 2>&1; then
      INSTALLED_TARGETS="$(rustup target list --installed)"
    fi
    if grep -q '^x86_64-pc-windows-msvc$' <<< "${INSTALLED_TARGETS}"; then
      WIN_CC=""
      if [[ -n "${CC_x86_64_pc_windows_msvc:-}" && ! -d "${CC_x86_64_pc_windows_msvc}" ]]; then
        if [[ -x "${CC_x86_64_pc_windows_msvc}" ]]; then
          WIN_CC="${CC_x86_64_pc_windows_msvc}"
        elif command -v "${CC_x86_64_pc_windows_msvc}" >/dev/null 2>&1; then
          WIN_CC="$(command -v "${CC_x86_64_pc_windows_msvc}")"
        fi
      fi
      if [[ -z "${WIN_CC}" ]]; then
        if command -v x86_64-w64-mingw32-clang >/dev/null 2>&1; then
          WIN_CC="$(command -v x86_64-w64-mingw32-clang)"
        elif [[ -x "/opt/homebrew/opt/llvm-mingw/bin/x86_64-w64-mingw32-clang" ]]; then
          WIN_CC="/opt/homebrew/opt/llvm-mingw/bin/x86_64-w64-mingw32-clang"
        elif command -v x86_64-w64-mingw32-gcc >/dev/null 2>&1; then
          WIN_CC="$(command -v x86_64-w64-mingw32-gcc)"
        fi
      fi

      if [[ -n "${WIN_CC}" ]]; then
        WIN_CC_DIR="$(dirname "${WIN_CC}")"
        WIN_AR=""
        if [[ -n "${AR_x86_64_pc_windows_msvc:-}" && ! -d "${AR_x86_64_pc_windows_msvc}" ]]; then
          if [[ -x "${AR_x86_64_pc_windows_msvc}" ]]; then
            WIN_AR="${AR_x86_64_pc_windows_msvc}"
          elif command -v "${AR_x86_64_pc_windows_msvc}" >/dev/null 2>&1; then
            WIN_AR="$(command -v "${AR_x86_64_pc_windows_msvc}")"
          fi
        fi
        if [[ -z "${WIN_AR}" ]]; then
          if [[ -x "${WIN_CC_DIR}/llvm-lib" ]]; then
            WIN_AR="${WIN_CC_DIR}/llvm-lib"
          elif [[ -x "${WIN_CC_DIR}/x86_64-w64-mingw32-ar" ]]; then
            WIN_AR="${WIN_CC_DIR}/x86_64-w64-mingw32-ar"
          elif [[ -x "${WIN_CC_DIR}/llvm-ar" ]]; then
            WIN_AR="${WIN_CC_DIR}/llvm-ar"
          elif command -v llvm-lib >/dev/null 2>&1; then
            WIN_AR="$(command -v llvm-lib)"
          elif [[ -x "/opt/homebrew/opt/llvm-mingw/bin/llvm-lib" ]]; then
            WIN_AR="/opt/homebrew/opt/llvm-mingw/bin/llvm-lib"
          elif command -v x86_64-w64-mingw32-ar >/dev/null 2>&1; then
            WIN_AR="$(command -v x86_64-w64-mingw32-ar)"
          elif command -v llvm-ar >/dev/null 2>&1; then
            WIN_AR="$(command -v llvm-ar)"
          fi
        fi

        if [[ -n "${WIN_AR}" ]]; then
          CC_x86_64_pc_windows_msvc="${WIN_CC}" AR_x86_64_pc_windows_msvc="${WIN_AR}" \
            cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
          CC_x86_64_pc_windows_msvc="${WIN_CC}" AR_x86_64_pc_windows_msvc="${WIN_AR}" \
            cargo clippy --workspace --all-targets --no-default-features --target x86_64-pc-windows-msvc -- -D warnings
        else
          CC_x86_64_pc_windows_msvc="${WIN_CC}" \
            cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc -- -D warnings
          CC_x86_64_pc_windows_msvc="${WIN_CC}" \
            cargo clippy --workspace --all-targets --no-default-features --target x86_64-pc-windows-msvc -- -D warnings
        fi
      elif [[ "${SONLO_REQUIRE_WINDOWS_CROSS_CLIPPY:-0}" == "1" ]]; then
        echo "[lint] ERROR: Windows cross-target Clippy requires a Windows C cross-compiler; set CC_x86_64_pc_windows_msvc or install llvm-mingw (x86_64-w64-mingw32-clang)." >&2
        exit 1
      else
        cargo clippy -p sonlo-core -p sonlo-audio --all-targets --target x86_64-pc-windows-msvc -- -D warnings
        cargo clippy -p sonlo-core -p sonlo-audio --all-targets --no-default-features --target x86_64-pc-windows-msvc -- -D warnings
        echo "[lint]   note: no Windows C cross-compiler found; checked non-ring crates (sonlo-core, sonlo-audio) only. Set CC_x86_64_pc_windows_msvc or install llvm-mingw (x86_64-w64-mingw32-clang) for full-workspace Windows Clippy."
      fi
    else
      if [[ "${SONLO_REQUIRE_WINDOWS_CROSS_CLIPPY:-0}" == "1" ]]; then
        echo "[lint] ERROR: rustup target x86_64-pc-windows-msvc is required; run 'rustup target add x86_64-pc-windows-msvc'." >&2
        exit 1
      fi
      echo "[lint]   note: rustup target x86_64-pc-windows-msvc not installed; run 'rustup target add x86_64-pc-windows-msvc' to enable local Windows Clippy checks."
    fi
    ;;
esac

echo "[lint] 5/9 Rust documentation links & warnings (rustdoc)..."
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --quiet

echo "[lint] 6/9 Shell & Python scripts..."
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

PYTHON_FILES=("tests/generate-tts-fixtures.py" "scripts/check-architecture.py")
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

echo "[lint] 7/9 GPL-3.0-only license compliance and driver boundary..."
./scripts/verify-licenses.sh

echo "[lint] 8/9 Workspace architecture, crate boundaries, and test hygiene..."
python3 scripts/check-architecture.py

echo "[lint] 9/9 macOS Swift build (including tests)..."
if [[ "$(uname -s)" != Darwin ]]; then
  echo "[lint]   note: skipping Swift build check (macOS only)."
elif [[ -f apps/macos/Package.swift ]]; then
  swift build --package-path apps/macos --build-tests --scratch-path "${ROOT}/target/swift-macos" -Xswiftc -warnings-as-errors
fi

echo "[lint] OK: All lint, formatting, rustdoc, script, license, and architecture gates passed."
