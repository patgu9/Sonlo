# Sonlo Virtual Mic Driver (`drivers/macos-blackhole`) — Phase 0 `P0-4` Scaffold

> **License Warning:** This directory is strictly isolated under **GPLv3** (see [`LICENSE`](./LICENSE) and [`NOTICE`](./NOTICE)). Do **not** place any Apache 2.0 Sonlo application business logic in this directory.

## Pinned Upstream Source

- Repository: `https://github.com/ExistentialAudio/BlackHole.git`
- Pinned Commit: `6008d295ff00c8b57412a23564619963f4ecbeac`

## Priority Isolation Configuration (`TR11`, `TR24`)

This build configures BlackHole compile-time macros to produce:
1. **Visible Read-Only Virtual Microphone (`Sonlo Virtual Mic`)**:
   - `kDevice_IsHidden=false`
   - `kDevice_HasInput=true`
   - `kDevice_HasOutput=false`
   - `kCanBeDefaultDevice=false`, `kCanBeDefaultSystemDevice=false`
2. **Hidden Write Endpoint (`Sonlo Virtual Mic Writer`)**:
   - `kDevice2_IsHidden=true`
   - `kDevice2_HasInput=false`
   - `kDevice2_HasOutput=true`

> **Hard Rule (`TR24`):** If macOS Core Audio prevents opening the hidden write endpoint or if third-party competitive writes leak into the virtual microphone input stream, **standard duplex mode is FORBIDDEN as a passing fallback**. Reopen `ADR-1` / `Q8` (evaluate MIT-licensed `libASPL` unidirectional driver or external driver path).

## Prerequisites for Running `P0-4` Locally

1. Full **Xcode 16.0+** installed (Command Line Tools alone cannot run `xcodebuild` for `.driver` targets).
2. For signed `.pkg` & clean-machine verification: `Developer ID Application` + `Developer ID Installer` certificates (or local ad-hoc signing for initial lab verification).
3. Administrator (`sudo`) privileges for installing into `/Library/Audio/Plug-Ins/HAL/` and reloading `coreaudiod`.

## Commands

```bash
# 1. Build custom driver + regenerate generated/device-manifest.json
./drivers/macos-blackhole/build-custom-blackhole.sh

# 2. Verify license isolation
./scripts/verify-licenses.sh

# 3. Atomic staged install/upgrade with rollback (requires sudo & user confirmation)
sudo ./drivers/macos-blackhole/install-transaction.sh install \
  drivers/macos-blackhole/build/SonloVirtualMic.driver \
  drivers/macos-blackhole/generated/device-manifest.json
```
