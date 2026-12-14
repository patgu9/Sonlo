# Windows desktop shell

Windows is unsupported. This directory contains documentation only. There is no Windows app, dedicated audio backend, build job, or release package.

## Previous design constraints

The proposed Windows 11 shell used WinUI 3 and C# for a tray icon, settings, a push-to-talk (PTT) hotkey, and a transcript overlay. The proposed native bridge used UniFFI-cs or a C ABI. The [macOS shell](../README.md) uses JSON Lines with the bundled `sonlo-engine` helper.

CPAL 0.15.3 cached a process-wide WASAPI `IMMDeviceEnumerator` in the first calling thread's COM single-threaded apartment (STA). When that thread exited, COM could tear down the apartment while the cached enumerator remained. The previous backend routed all host queries through one persistent STA worker. WASAPI echo cancellation (AEC) was never implemented.

## Restoring support

1. Select a supported Windows toolchain and an engine transport. Restore the host and device contracts in the engine and client together. Verify snapshot decoding and preflight errors for absent devices and a missing [virtual microphone](../../drivers/windows-virtual-mic/README.md).
2. Recheck COM ownership with the selected CPAL version. If the lifetime constraint remains, route every host query through a persistent STA and enforce that boundary in CI. Enumerate devices after the first caller exits and from concurrent threads. Verify no crash or hang. Reject ambiguous names and test unplugging the selected microphone.
3. Report AEC as unavailable until verified on hardware. Confirm required AEC fails clearly, automatic mode can use ordinary capture, and disabled mode bypasses AEC.
4. Register a global PTT hotkey and handle conflicts and key release. Subscribe to session lock notifications and suspend events. Lock or suspend while holding PTT and verify release and capture mute complete before teardown. Unlock must leave capture idle.
5. Store API keys in Windows Credential Manager or equivalent OS-protected storage. Verify save, retry, and delete. Inspect logs, crash diagnostics, arguments, and preferences for plaintext keys.
6. Restore native Windows CI for both Rust feature sets, Clippy, offline tests, and shell builds. Verify a signed package on a clean machine through install, launch, upgrade, and uninstall. Test driver installation and removal separately.
