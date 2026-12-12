# Sonlo Native Application Shells (`apps/`)

This directory hosts thin, platform-native desktop shells for macOS and Windows. All shells are licensed under **GPL-3.0-only** and remain architecturally isolated from the out-of-process virtual audio drivers under `drivers/`.

## Layered Architecture

```text
apps/macos (SwiftUI / AppKit)  ──┐
                                  ├──> crates/sonlo-ffi ──> crates/sonlo-runtime
apps/windows (WinUI 3 / C#)   ──┘                               │
                                                                ├──> crates/sonlo-core
                                                                ├──> crates/sonlo-audio
                                                                └──> crates/sonlo-ai
```

## Responsibilities

- **Native shells (`apps/macos/`, `apps/windows/`)**: System tray / menu bar UI, global push-to-talk hotkey registration, OS lock-screen / sleep hooks, native OS keychain / credential vault integration, and live transcript rendering.
- **FFI boundary (`crates/sonlo-ffi`)**: Exposes `NativeAppEngine` (`Send + Sync`) and flat FFI-safe DTOs suitable for Swift via UniFFI and C# / WinUI 3 via UniFFI-cs or C-ABI.
- **Session runtime (`crates/sonlo-runtime`)**: Owns the single-actor turn orchestrator, audio pipeline wiring, and safety-priority screen-lock shutdown.
