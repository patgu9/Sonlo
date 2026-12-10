# Sonlo Windows Virtual Microphone Driver (`drivers/windows-virtual-mic/`)

Placeholder directory for the Windows virtual audio capture driver (SysVAD / Audio Processing Object / virtual capture endpoint) paired with `crates/sonlo-audio/src/platform/windows/`.

## Isolation & Manifest Contract (TR24 / TR27)

1. Expose a dedicated visible capture endpoint (`Sonlo Virtual Mic`) for conferencing apps (Zoom, Teams, Meet, Discord).
2. Keep the internal audio write path isolated so conferencing apps cannot cause speaker-to-mic loopback (`duplex_fallback_allowed = false`).
3. Never hijack the Windows default communication or system recording device on installation.
4. Emit `drivers/windows-virtual-mic/generated/device-manifest.json` matching `sonlo-core`'s `DeviceManifest` (`schema_version = 1`) so `sonlo-audio` detects and validates the installed driver automatically.
