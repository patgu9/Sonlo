# Sonlo macOS Native App (`apps/macos/`)

GPL-3.0-only native macOS menu bar app built with **SwiftPM + SwiftUI + AppKit** (`LSUIElement = true`), coordinating with the local `sonlo-engine` helper binary over UTF-8 JSON lines.

## Highlights

- **Quiet Menu Bar Launch**: Starts in `.accessory` (`LSUIElement`) mode with a template waveform status icon (`waveform` idle, `waveform.circle.fill` active, `waveform.badge.mic` live speaking), no Dock icon, and no automatic microphone permission prompts or audio capture on startup.
- **Menu Bar Control Center Popover**: Single left-click transient popover for daily meeting control:
  - Live session status, start/stop toggle, and inline readiness checklist routing missing prerequisites directly to the matching Settings tab (`音频` → `API 密钥` → `通用`).
  - Non-blocking audio output advisory when neither `Sonlo Virtual Mic` nor speaker monitoring is active.
  - Quick target language switcher (default `en`, backed by the canonical BCP-47 catalog from `crates/sonlo-core/src/languages.rs`), active push-to-talk keycaps, speaker monitor toggle, hide-HUD-when-idle toggle, inline session restart prompt when audio changes mid-session, wrapped dismissible alerts, and footer **设置…** / **退出 Sonlo** actions.
- **Compact Three-Tab Native Settings Window**: Single reusable foreground `NSWindow` (`540×460`, min `500×440`) using a macOS `.preference` top toolbar and native grouped `Form` sections:
  - **通用**: Global push-to-talk hotkey preset & keycap preview, searchable full BCP-47 language picker sheet (with native empty-search state), and idle HUD visibility toggle.
  - **音频**: Microphone authorization status/request/System Settings deep-link, physical microphone selection (preserving exact device names verbatim with loopback warning), speaker monitor toggle, output route & AEC capability, and `Sonlo Virtual Mic` readiness check with collapsible setup guide and Audio MIDI Setup launcher.
  - **API 密钥**: macOS Keychain-backed Gemini API key save/delete (never persisted to `UserDefaults` or logged, with unsaved draft cleared automatically when closing the window).
- **Hybrid Adaptive Floating HUD**: Single reusable non-activating `NSPanel` that stays a slim single-row compact pill when idle (`<= 44pt`, optionally hidden when idle), expands dynamically (`<= 420pt` wide) to fit multi-line live bilingual captions and degraded-network warnings without clipping, lingers for 6 seconds post-turn, and preserves user-dragged bottom-center positioning.
- **Safety Lifecycle Hooks**: Automatically sends `{"cmd":"lock"}` and releases PTT on screen lock (`com.apple.screenIsLocked`), system sleep, fast user switch, and app quit.

## Helper JSON Lines Protocol

One `Process` per session (plus a short-lived process for device discovery), communicating over UTF-8 JSON lines on `stdin`/`stdout`:

- Device query: write `{"cmd":"devices"}\n`, close `stdin`, read `{"devices": FfiDeviceSnapshot}` (or `{"failure":"safe_code"}`).
- Session start: write `{"cmd":"start","api_key":"...","target_lang":"en","input_device":null,"monitor_speakers":false}\n`.
- Session control: `{"cmd":"down"}`, `{"cmd":"up"}`, `{"cmd":"lock"}`, `{"cmd":"stop"}`.
- Events: externally tagged `FfiAppEvent` JSON objects or `{"failure":"safe_code"}`. Partial UTF-8 chunks are buffered without loss, and stale events from superseded sessions or turns are ignored.

## Build, Test, and Package

Run unit & UI lifecycle tests (isolated from real Keychain, microphone, and permission prompts):

```bash
cd apps/macos
swift test --scratch-path ../../target/swift-macos
```

Build the release Swift executable:

```bash
cd apps/macos
swift build -c release --scratch-path ../../target/swift-macos
```

Build `sonlo-engine`, build the release Swift app, bundle `drivers/macos-blackhole/generated/device-manifest.json` into `Contents/Resources/device-manifest.json`, ad-hoc sign `apps/macos/dist/Sonlo.app`, and run the relocated packaged smoke check:

```bash
./apps/macos/build.sh
```

Run only the packaged smoke check against an existing bundle (verifying manifest equality, code signature, and relocated `devices` query):

```bash
./apps/macos/build.sh --smoke-only apps/macos/dist/Sonlo.app
```
