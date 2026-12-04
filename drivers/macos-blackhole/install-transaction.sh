#!/usr/bin/env bash
# Atomic, rollback-capable installation/uninstall transaction for SonloVirtualMic.driver (TR8).
set -Eeuo pipefail

HAL_DIR="/Library/Audio/Plug-Ins/HAL"
DRIVER_NAME="SonloVirtualMic.driver"
TARGET_PATH="${HAL_DIR}/${DRIVER_NAME}"
BACKUP_PATH="${HAL_DIR}/.${DRIVER_NAME}.bak"
STAGING_PATH=""

usage() {
  echo "Usage:"
  echo "  sudo $0 install <path-to-SonloVirtualMic.driver> <path-to-device-manifest.json> [--expected-team-id TEAMID] [--yes-reload]"
  echo "  sudo $0 uninstall [--yes-reload]"
  exit 1
}

require_root() {
  if [[ "${EUID}" -ne 0 ]]; then
    echo "[sonlo-install] ERROR: Must run with sudo/root privileges." >&2
    exit 1
  fi
}

reload_coreaudiod() {
  local auto_confirm="${1:-false}"
  if [[ "${auto_confirm}" != "true" ]]; then
    echo "[sonlo-install] WARNING: Reloading coreaudiod may briefly interrupt active audio calls in other apps."
    read -r -p "Proceed with coreaudiod reload? [y/N] " reply
    if [[ ! "${reply}" =~ ^[Yy]$ ]]; then
      echo "[sonlo-install] Driver files committed. Please log out/in or reboot macOS to load the driver."
      return 0
    fi
  fi

  echo "[sonlo-install] Reloading com.apple.audio.coreaudiod..."
  if launchctl kickstart -kp system/com.apple.audio.coreaudiod 2>/dev/null; then
    echo "[sonlo-install] coreaudiod reloaded successfully via launchctl."
  elif killall -9 coreaudiod 2>/dev/null; then
    echo "[sonlo-install] coreaudiod reloaded successfully via killall -9 coreaudiod."
  else
    echo "[sonlo-install] WARN: Could not reload coreaudiod under current system policy." >&2
    echo "[sonlo-install] Installed driver has been preserved. Please log out/in or reboot macOS to activate." >&2
  fi
}

rollback() {
  echo "[sonlo-install] Rolling back transaction..." >&2
  if [[ -n "${STAGING_PATH}" && -e "${STAGING_PATH}" ]]; then
    rm -rf "${STAGING_PATH}" 2>/dev/null || true
  fi
  if [[ -d "${BACKUP_PATH}" ]]; then
    rm -rf "${TARGET_PATH}" 2>/dev/null || true
    mv "${BACKUP_PATH}" "${TARGET_PATH}"
    echo "[sonlo-install] Restored previous driver from backup." >&2
  fi
}

ACTION="${1:-}"
[[ -n "${ACTION}" ]] || usage

if [[ "${ACTION}" == "install" ]]; then
  require_root
  SRC_DRIVER="${2:-}"
  MANIFEST="${3:-}"
  [[ -d "${SRC_DRIVER}" && ! -L "${SRC_DRIVER}" && -f "${MANIFEST}" && ! -L "${MANIFEST}" ]] || usage
  shift 3

  EXPECTED_TEAM_ID=""
  AUTO_RELOAD="false"
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --expected-team-id)
        [[ $# -ge 2 && -n "$2" ]] || usage
        EXPECTED_TEAM_ID="$2"
        shift 2
        ;;
      --yes-reload)
        AUTO_RELOAD="true"
        shift
        ;;
      *)
        usage
        ;;
    esac
  done

  if [[ -n "$(find "${SRC_DRIVER}" -type l 2>/dev/null)" ]]; then
    echo "[sonlo-install] ERROR: Source driver bundle must not contain symlinks." >&2
    exit 1
  fi

  # 1. Stage into root-owned 0700 directory on the target volume BEFORE verification (prevents TOCTOU).
  trap rollback ERR INT TERM
  rm -rf "${BACKUP_PATH}"
  STAGING_PATH="$(mktemp -d "${HAL_DIR}/.${DRIVER_NAME}.staging.XXXXXX")"
  chmod 700 "${STAGING_PATH}"
  cp -RP "${SRC_DRIVER}/." "${STAGING_PATH}/"
  chown -R root:wheel "${STAGING_PATH}"
  chmod -R u=rwX,go=rX "${STAGING_PATH}"

  # 2. Verify TR24 duplex ban, Bundle ID, manifest SHA-256, and code signature strictly on STAGING_PATH.
  DUPLEX_FALLBACK="$(python3 -c 'import json,sys; print(str(json.load(open(sys.argv[1])).get("duplex_fallback_allowed", True)).lower())' "${MANIFEST}")"
  if [[ "${DUPLEX_FALLBACK}" != "false" ]]; then
    echo "[sonlo-install] ERROR: Manifest violates TR24 (duplex_fallback_allowed must be false, got ${DUPLEX_FALLBACK})." >&2
    exit 1
  fi
  EXPECTED_BUNDLE_ID="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["plugin_bundle_id"])' "${MANIFEST}")"
  EXPECTED_SHA="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["binary_sha256"])' "${MANIFEST}")"
  if [[ ! "${EXPECTED_SHA}" =~ ^[0-9a-fA-F]{64}$ ]]; then
    echo "[sonlo-install] ERROR: Manifest binary_sha256 must be a valid 64-hex SHA-256 digest (got '${EXPECTED_SHA}')." >&2
    exit 1
  fi

  ACTUAL_BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "${STAGING_PATH}/Contents/Info.plist")"
  if [[ "${ACTUAL_BUNDLE_ID}" != "${EXPECTED_BUNDLE_ID}" ]]; then
    echo "[sonlo-install] ERROR: Bundle ID mismatch: expected ${EXPECTED_BUNDLE_ID}, got ${ACTUAL_BUNDLE_ID}" >&2
    exit 1
  fi

  BIN_NAME="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "${STAGING_PATH}/Contents/Info.plist")"
  if [[ ! "${BIN_NAME}" =~ ^[A-Za-z0-9._-]+$ || "${BIN_NAME}" == "." || "${BIN_NAME}" == ".." ]]; then
    echo "[sonlo-install] ERROR: Unsafe CFBundleExecutable value: '${BIN_NAME}'." >&2
    exit 1
  fi
  BIN_PATH="${STAGING_PATH}/Contents/MacOS/${BIN_NAME}"
  if [[ ! -f "${BIN_PATH}" || -L "${BIN_PATH}" ]]; then
    echo "[sonlo-install] ERROR: Driver executable missing or invalid: ${BIN_PATH}" >&2
    exit 1
  fi

  ACTUAL_SHA="$(shasum -a 256 "${BIN_PATH}" | awk '{print $1}')"
  if [[ "${ACTUAL_SHA}" != "${EXPECTED_SHA}" ]]; then
    echo "[sonlo-install] ERROR: Binary SHA-256 mismatch against device-manifest.json" >&2
    exit 1
  fi

  if [[ -n "${EXPECTED_TEAM_ID}" ]]; then
    if [[ ! "${EXPECTED_TEAM_ID}" =~ ^[A-Za-z0-9]{10}$ ]]; then
      echo "[sonlo-install] ERROR: Invalid --expected-team-id format: '${EXPECTED_TEAM_ID}'." >&2
      exit 1
    fi
    codesign --verify --deep --strict \
      -R "anchor apple generic and certificate leaf[subject.OU] = \"${EXPECTED_TEAM_ID}\"" \
      "${STAGING_PATH}"
    ACTUAL_TEAM_ID="$(codesign -dvv "${STAGING_PATH}" 2>&1 | awk -F= '/^TeamIdentifier=/{print $2}')"
    if [[ "${ACTUAL_TEAM_ID}" != "${EXPECTED_TEAM_ID}" ]]; then
      echo "[sonlo-install] ERROR: Team ID mismatch: expected ${EXPECTED_TEAM_ID}, got ${ACTUAL_TEAM_ID}" >&2
      exit 1
    fi
  fi

  # 3. Atomic swap + commit, then disarm rollback trap BEFORE cleaning backup.
  chmod 755 "${STAGING_PATH}"
  if [[ -d "${TARGET_PATH}" ]]; then
    mv "${TARGET_PATH}" "${BACKUP_PATH}"
  fi

  mv "${STAGING_PATH}" "${TARGET_PATH}"
  STAGING_PATH=""
  trap - ERR INT TERM
  rm -rf "${BACKUP_PATH}" 2>/dev/null || true

  echo "[sonlo-install] Atomically installed ${TARGET_PATH}."
  reload_coreaudiod "${AUTO_RELOAD}"
  echo "[sonlo-install] Next: run 'sonlo-cli p0-4' to confirm non-zero loopback self-test."

elif [[ "${ACTION}" == "uninstall" ]]; then
  require_root
  shift 1
  AUTO_RELOAD="false"
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --yes-reload)
        AUTO_RELOAD="true"
        shift
        ;;
      *)
        usage
        ;;
    esac
  done

  if [[ -d "${TARGET_PATH}" ]]; then
    rm -rf "${TARGET_PATH}"
    echo "[sonlo-install] Removed ${TARGET_PATH}."
  else
    echo "[sonlo-install] ${TARGET_PATH} is not installed."
  fi
  rm -rf "${BACKUP_PATH}" 2>/dev/null || true
  reload_coreaudiod "${AUTO_RELOAD}"
else
  usage
fi
