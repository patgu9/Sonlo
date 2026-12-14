# Sonlo Agent Rules

- Before running Rust checks locally, ensure Cargo is on `PATH`: `export PATH="$HOME/.cargo/bin:$PATH"`.
- Keep this file concise: pair each Level 2/3 rule with its exact enforcing command or test, keep `judgment call` entries minimal, and drop a rule once Level 1 architecture or types make the mistake impossible.

## Rule Table

| Rule | Enforced by |
| --- | --- |
| Pass Rust formatting, host & Windows MSVC (`x86_64-pc-windows-msvc`) Clippy (`-D warnings`, default & `--no-default-features`), rustdoc, shell/Python lint (including `apps/macos/build.sh`), macOS Swift build with `-warnings-as-errors`, GPL-3.0-only license compliance, and architecture checks. | `./scripts/lint.sh` |
| Pass locked workspace tests (`L0`–`L2`, excluding `#[ignore]` live tests) with default features and with `--no-default-features`. | `cargo test --workspace --locked`, `cargo test --workspace --no-default-features --locked` |
| Pass offline macOS tests and verify the packaged app. | `swift test --package-path apps/macos --scratch-path target/swift-macos`, `./apps/macos/build.sh --smoke-only` |
| Keep workspace crates unified under `GPL-3.0-only` with GPLv3-compatible dependencies and keep drivers isolated under `drivers/macos-blackhole/`. | `./scripts/verify-licenses.sh`, `python3 scripts/check-architecture.py --check metadata` |
| Keep 6-crate dependencies strictly one-way (`sonlo-core` → `sonlo-audio`/`sonlo-ai` → `sonlo-runtime` → `sonlo-ffi`/`sonlo-cli`), inherit `[lints] workspace = true`, and `#![forbid(unsafe_code)]` in `sonlo-core`, `sonlo-ai`, `sonlo-runtime`, and `sonlo-ffi`. | `python3 scripts/check-architecture.py --check metadata` |
| Define `AudioBackend` and `RealtimeTranslator` only in `crates/sonlo-core/src/traits.rs`, emit `"speechConfig"` only for an explicit prebuilt voice on Gemini Live or Gemini Live Translate, pass API keys as `Zeroizing<String>`/`&str`, and enforce synchronous `SessionCommand::ScreenLock` release & mute before teardown in `crates/sonlo-runtime/src/session.rs`. | `python3 scripts/check-architecture.py --check traits` |
| Keep production lint suppressions within the expiring allowlist in `scripts/check-architecture.py` (`ALLOWED_PROD_SUPPRESSIONS`); fix underlying signatures instead of adding `#[allow]`. | `python3 scripts/check-architecture.py --check suppressions` |
| Keep locks, heap allocations, blocking I/O, and logging out of real-time audio callbacks. | `python3 scripts/check-architecture.py --check rt_callbacks` |
| Route every `cpal` host creation/query through `crate::platform::with_cpal_host` in `crates/sonlo-audio/src/platform/mod.rs` so Windows WASAPI stays pinned to the persistent STA thread. | `python3 scripts/check-architecture.py --check cpal_host`, `cargo test -p sonlo-audio --test dsp_pipeline device_enumeration_across_exited_and_concurrent_threads_stays_safe --locked` |
| Pass explicit `encoding="utf-8"` for Python text subprocess/file I/O (no `subprocess.getoutput`), and keep `.gitattributes` `eol=lf` aligned with `rustfmt.toml` `newline_style = "Unix"`. | `python3 scripts/check-architecture.py --check portability` |
| Redact secrets in manual Rust `fmt::Debug` and Swift `CustomDebugStringConvertible` implementations. Store API keys only in Keychain. | `python3 scripts/check-architecture.py --check secrets`, `cargo test -p sonlo-cli --bin sonlo-cli ptt_cli_options_debug_redacts_endpoint_url --locked`, `cargo test -p sonlo-ffi --test integration --locked`, `swift test --package-path apps/macos --scratch-path target/swift-macos --filter debugDescriptionsRedactAPIKey` |
| Limit `@unchecked Sendable` and `nonisolated(unsafe)` to expiring entries in `ALLOWED_SWIFT_UNCHECKED_SENDABLE`. | `python3 scripts/check-architecture.py --check macos_concurrency` |
| Match Swift language codes, English names and pipeline values to Rust. Keep quick-menu codes valid and unique. | `python3 scripts/check-architecture.py --check macos_contracts` |
| Use the bundled helper, staged and signed packaging, silent launch and permission checks, safe menu updates and macOS 14 SwiftUI APIs. | `python3 scripts/check-architecture.py --check macos_safety` |
| Follow test pyramid hygiene (`/// [TC-...]`, behavioral `<subject>_<scenario>_<outcome>` names, `#[ignore]` only on `e2e_live`, `Drop` temp-dir guards, scoped tracing subscribers). | `python3 scripts/check-architecture.py --check test_hygiene` |
| Inspect audio helpers, cross-thread FFI lifecycles (`NativeAppEngine`), and non-struct secret holders for indirect violations that static checks cannot detect. | judgment call |
| Check live windows for `NSWindow.minSize` after first layout, sidebar focus sync, open-submenu item identity and wrapping at the 700 pt minimum width. | judgment call |
