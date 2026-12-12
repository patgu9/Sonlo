# Sonlo macOS Native Shell (`apps/macos/`)

GPL-3.0-only native macOS desktop shell built with **SwiftUI + AppKit**, linked against `crates/sonlo-ffi` (via UniFFI XCFramework).

## Planned Responsibilities

- Menu bar status item and floating PTT / transcript HUD.
- Global push-to-talk hotkey listener (`CGEventTap` / Input Monitoring permission checks).
- macOS lock-screen (`com.apple.screenIsLocked`), sleep, and fast-user-switch observers wired to `NativeAppEngine::on_screen_lock()`.
- macOS Keychain API key storage passed to `NativeAppEngine::start_session(...)` at session launch.
- Coordination with the isolated macOS virtual microphone driver built from `drivers/macos-blackhole/` (never embedded as source inside `apps/`).
