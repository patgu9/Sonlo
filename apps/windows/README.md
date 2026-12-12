# Sonlo Windows Native Shell (`apps/windows/`)

GPL-3.0-only native Windows 11 desktop shell built with **WinUI 3 (Windows App SDK / C#)**, linked against `crates/sonlo-ffi` (via UniFFI-cs / native DLL).

## Planned Responsibilities

- System tray icon, settings panel, and low-latency floating PTT / transcript overlay.
- Global push-to-talk hotkey hook (`RegisterHotKey` / low-level keyboard hook) and focus/lock observers (`WTSRegisterSessionNotification` -> `WTS_SESSION_LOCK` wired to `NativeAppEngine::on_screen_lock()`).
- Windows Credential Manager (`PasswordVault` / DPAPI) API key storage passed to `NativeAppEngine::start_session(...)`.
- Coordination with the isolated Windows virtual microphone driver under `drivers/windows-virtual-mic/`.
