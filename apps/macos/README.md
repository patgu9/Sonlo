# Sonlo macOS Native App (`apps/macos/`)

GPL-3.0-only native macOS menu bar app built with **SwiftPM + SwiftUI + AppKit** (`LSUIElement = true`), coordinating with the local `sonlo-engine` helper binary over UTF-8 JSON lines.

## Highlights

- **Quiet Menu Bar Launch**: Starts in `.accessory` (`LSUIElement`) mode with a template waveform status icon, no Dock icon, and no automatic microphone permission prompts or audio capture on startup.
- **Compact Native Menu**: Live session status, start/stop translation session, target language quick switcher (default `en`, backed by the full canonical BCP-47 catalog from `crates/sonlo-core/src/languages.rs`), `设置…` (`⌘,`), and Quit (`⌘Q`).
- **Standalone Reusable Settings Window**: Single foreground `NSWindow` opened via `openSettings()` (including app reopen) featuring a native sidebar with SF Symbols and grouped rows:
  - **总览**: Live session status, global hold-to-talk shortcut keycaps and preset selector, target language quick picker, and readiness pills.
  - **音频与语言**: Full searchable BCP-47 target language picker, physical microphone selection (with loopback warning), and speaker monitor toggle.
  - **接口与密钥**: macOS Keychain-backed Gemini API key save/delete (never persisted to `UserDefaults` or logged).
  - **权限与设备**: Microphone authorization status/request/System Settings deep-link, `Sonlo Virtual Mic` readiness check, Audio MIDI Setup launcher, and recovery guide.
- **Global Hold-to-Talk & Minimal Floating HUD**: Carbon `RegisterEventHotKey` pressed/released events drive push-to-talk (`down`/`up`), paired with a non-activating floating HUD showing live status and real-time input/output transcripts.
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
