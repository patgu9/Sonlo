# Sonlo Agent Guide

## 1. Scope, Prerequisites, and Non-Goals

This guide defines the operating workflow, architecture boundaries, and quality gates for agents working in the Sonlo repository.
Sonlo is a macOS application for real-time speech translation.
Sonlo routes push-to-talk (PTT) microphone audio through a pluggable Live AI backend (`sonlo-ai`) to a built-in virtual microphone.

Every agent must meet these toolchain and platform prerequisites before building or testing code:

- Rust toolchain pinned in `rust-toolchain.toml` (`1.100.1`, minimum version `1.85`, dependencies locked in `Cargo.lock`).
- macOS `14.0` or newer as the deployment target.
- Full Xcode (`16.0` or newer) and `XcodeGen` (`2.42` or newer) for `drivers/macos-blackhole` and future `apps/macos` builds.

The items below are non-goals for v1, so agents must not add them to v1 crates:

- Windows installers or Windows driver signing (keep `sonlo-core` platform-neutral, but do not build Windows packages).
- Bidirectional translation, system audio capture, or acoustic echo cancellation.
- Non-Live batch translation backends (keep `RealtimeTranslator` and `sonlo-ai` neutral across Live AI providers).
- Cloud accounts, proxy servers, or disk storage of audio and transcripts.
- Preset voice selection (omit `speechConfig` to keep the default `original` voiceprint) or custom prompt screens.

---

## 2. Authoritative Documents and Mandatory Doc-Sync Workflow

Design documents in `doc/` are the single source of truth for this repository.
Keep `agent.md` focused on operating rules and do not duplicate detailed subsystem designs here.

The table below maps each authoritative document to its status and scope:

| Document | Status | Scope |
|---|---|---|
| `doc/V0.1/product-design.md` | `APPROVED` (v4) | Phase 0 product baseline, user flows, acceptance criteria (`F1`–`F4`), and edge cases (`E1`–`E15`). |
| `doc/V0.1/tech-design.md` | `ACTIVE` (v4) | Phase 0 Rust workspace architecture, subsystem designs, `P0-A`/`P0-B` acceptance, and `TR1`–`TR27` tracking. |
| `doc/V0.1/test-design.md` | `ACTIVE` | Four-tier test architecture, requirement traceability matrix, and test case catalog (`TC-*`). |
| `doc/V1.0/product-design.md` | `DRAFT` (v1) | V1.0 macOS shell, Foreign Function Interface scope, and post-Phase-0 product design. |
| `doc/V1.0/product-design-questions.md` | `ACTIVE` | Open product decisions and hardware or live sign-off gates (`Q7`, `Q8`, `Q9`, `Q15`). |
| `tests/README.md` | `ACTIVE` | Shared test fixtures, suite layout, and common test commands. |
| `drivers/macos-blackhole/README.md` | `ACTIVE` | Custom BlackHole driver build, write-isolation macros, and GPLv3 compliance rules. |

Every agent must follow these four steps for any code change:

1. Read the relevant product, technical, and test documents in the table above before editing code.
2. If a planned change conflicts with an `APPROVED` contract in `doc/V0.1/product-design.md`, ask the user first.
3. Use the sync matrix below to update all affected documents in the same task.
4. Report updated documents in your final summary, or explain why no document needed changes.

Use the sync matrix below to map each code change to its required document updates:

| Code Change Category | Required Document Updates | Governance Rule |
|---|---|---|
| User-visible behavior, flows, copy, acceptance criteria, or scope | `doc/V0.1/product-design.md` (Phase 0) or `doc/V1.0/product-design.md` (V1.0), plus matching `product-design-questions.md` | Ask the user before changing an `APPROVED` product contract; prefix unapproved items with `Open question:`. |
| Architecture, crate APIs, state machine, audio pipeline, AI protocol, command-line interface (CLI) commands, driver, or `TR1`–`TR27` / `P0-A` / `P0-B` status | `doc/V0.1/tech-design.md` (or `doc/V1.0/tech-design.md` once created) and `drivers/macos-blackhole/README.md` if driver rules change | Prefix unverified hardware or live claims with `Not verified:`. |
| Test tiers, suites, fixtures, or requirement-to-test coverage (`TC-*`) | `doc/V0.1/test-design.md` and `tests/README.md` | Keep test case IDs, counts, and suite paths aligned with actual test binaries. |
| Repository layout, invariants, toolchain, or gate commands | `agent.md` | Keep `agent.md` concise; link to `doc/` for detailed specifications. |

---

## 3. Repository Map and Dependency Boundaries

Sonlo isolates Apache 2.0 application code from the GPLv3 virtual microphone driver inside one repository.
`sonlo-core` owns the `AudioBackend` and `RealtimeTranslator` traits, so adapters depend on `sonlo-core` without circular imports.

The table below lists each directory, its license, its status, and its dependency boundary:

| Path | License | Status | Purpose and Allowed Dependencies | Forbidden Contents |
|---|---|---|---|---|
| `crates/sonlo-core` | Apache 2.0 | Implemented | Pure Rust 7-state engine, `SafetyGate`, core traits, language registry, and `TranscriptStore` (`serde`, `thiserror`, `tracing`). | `cpal`, `tokio`, WebSocket clients, operating system APIs, and user interface (UI) logic. |
| `crates/sonlo-audio` | Apache 2.0 | Implemented | `AudioBackend` adapter, `300 ms` pre-roll, resampler, first-in, first-out turn queue, cutoff, passthrough, and device qualification (`sonlo-core`, `cpal`, Core Audio, `ringbuf`, `rubato`). | WebSocket clients, AI API keys, and UI state. |
| `crates/sonlo-ai` | Apache 2.0 | Implemented | Provider-neutral `RealtimeTranslator` adapter (`AiLiveClient`, default Gemini Live `models/gemini-4-live-translate`), usage metrics, heartbeat, and standby (`sonlo-core`, `tokio`, `tokio-tungstenite`, `rustls`, `zeroize`). | Audio hardware access and UI callbacks. |
| `crates/sonlo-cli` | Apache 2.0 | Implemented | Probe runner (`p0-1`..`p0-6`, `devices`, `providers`) and PTT simulator (`ptt`, offline `--mock-local` and live) (`sonlo-core`, `sonlo-audio`, `sonlo-ai`, `clap`). | Swift or AppKit dependencies. |
| `drivers/macos-blackhole` | GPLv3 | Built locally | Pinned upstream BlackHole scripts, `generated/device-manifest.json`, atomic install transaction, and GPLv3 notices. | Any Apache 2.0 application logic. |
| `scripts/verify-licenses.sh` | Apache 2.0 | Implemented | Automated verification that Apache 2.0 crates contain zero GPLv3 source files. | None. |
| `scripts/lint.sh` | Apache 2.0 | Implemented | Unified lint gate (`rustfmt`, `clippy` default & `--no-default-features`, `rustdoc`, shell/Python lint, and license isolation; supports `--fix`). | None. |
| `.githooks/pre-commit`, `.github/workflows/ci.yml` | Apache 2.0 | Implemented | Opt-in local pre-commit hook (`git config core.hooksPath .githooks`) and macOS CI running `./scripts/lint.sh` and offline workspace tests. | None. |
| `crates/sonlo-ffi` | Apache 2.0 | Planned (V1.0) | UniFFI bridge exporting a Universal static library and Swift bindings. | Plaintext API keys in `uniffi::Record` structs (`TR26`). |
| `apps/macos` | Apache 2.0 | Planned (V1.0) | SwiftUI and AppKit shell: menu bar, non-activating `NSPanel`, `.listenOnly` `CGEventTap`, and Data Protection Keychain. | GPLv3 driver code or blocking `sonlo-ffi` re-entry (`TR13`). |

---

## 4. Non-Negotiable Architectural Invariants

Every code change must preserve all seven architectural invariants below:

1. **Zero silent audio leaks (`F3-AC3`, `TR19`):** Virtual microphone output must stay silent outside `Translating`, `Tail`, and `PassthroughLive`. `SafetyGate` must close synchronously on the caller thread before async tasks react.
2. **Unidirectional crate dependencies:** Keep `AudioBackend` and `RealtimeTranslator` traits only in `sonlo-core`. Never introduce circular crate imports.
3. **Non-interrupting turns and strict safety cutoff (`F3-AC4`, `TR20`):** When the user presses PTT during `Tail`, `CoreStateMachine` must detach the previous turn to drain in order. Safety events (`force_release_ptt`, `stop_session`) must still hard-abort all active and draining turns by resetting resamplers and incrementing `flush_epoch`.
4. **No mid-turn standby takeover (`TR22`):** `CoreStateMachine` must never switch an active speaking turn to a clean standby connection. On mid-turn disconnect, degrade to passthrough instead.
5. **No plaintext secrets or user content leaks (`TR26`):** Code must load API keys only from Keychain, `--api-key-file`, or environment variables into `Zeroizing<String>`. Code must never log API keys, transcripts, or raw audio bytes.
6. **Strict Apache 2.0 vs. GPLv3 isolation (`TR9`):** Keep all BlackHole sources, patches, and build scripts inside `drivers/macos-blackhole`. Run `./scripts/verify-licenses.sh` after any driver or crate layout change.
7. **No unverified duplex driver fallback (`TR24`):** Keep `"duplex_fallback_allowed": false` in `generated/device-manifest.json`. Fail the manifest loader if that flag is `true`.

Before building V1.0 `sonlo-ffi` or `apps/macos`, obey the locked contracts in `doc/V1.0/product-design.md` and `doc/V0.1/tech-design.md` §7.
`Not verified:` Live and clean-machine Phase 0 evidence (`P0-1`–`P0-6`, `P0-4b`) stays gated in `doc/V1.0/product-design-questions.md`.

---

## 5. Verification Gates and Key Commands

Run all mandatory workspace gates before finishing any code change.
Workspace lint rules are centralized in `[workspace.lints]` (`Cargo.toml`), `clippy.toml`, `rustfmt.toml`, `ruff.toml`, and `.editorconfig`.
Every new crate must inherit workspace lints via `[lints] workspace = true` (and `#![forbid(unsafe_code)]` for pure-Rust crates without FFI).
If `cargo` is not on your `PATH`, prepend `$HOME/.cargo/bin` first.

The commands below run the mandatory offline gates and optional live or driver tasks:

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# Mandatory workspace gates (must pass with zero warnings)
./scripts/lint.sh
cargo test --workspace
cargo test --workspace --no-default-features

# Auto-format Rust & Python, then re-run all lint checks
./scripts/lint.sh --fix

# Enable local pre-commit hook (optional, one-time per clone)
git config core.hooksPath .githooks

# Optional L3 live test (requires provider API key in .env or env)
cargo test -p sonlo-cli --test e2e_live -- --ignored --nocapture --test-threads=1

# Optional driver rebuild (requires full Xcode)
./drivers/macos-blackhole/build-custom-blackhole.sh
```

`./scripts/lint.sh` runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo clippy --workspace --all-targets --no-default-features -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, shell syntax / `shellcheck`, `ruff check` + `ruff format --check`, and `./scripts/verify-licenses.sh`.

For full probe, simulator, and per-suite test commands, inspect `tests/README.md` or run `cargo run -q -p sonlo-cli -- --help`.

---

## 6. Test Architecture and Hygiene Rules

Sonlo uses a four-tier test pyramid (`L0`–`L3`) to keep offline tests fast and deterministic.
Full traceability and test cases live in `doc/V0.1/test-design.md` and `tests/README.md`.

The table below defines the scope, location, and isolation boundary for each tier:

| Tier | Scope | Location | Default `cargo test --workspace` | Isolation Rule |
|---|---|---|---|---|
| **L0 (Unit)** | Pure functions, parsers, codecs, and private helpers | Inline `#[cfg(test)] mod tests` in `crates/*/src/*.rs` | Yes | Zero network, zero hardware, zero `.env` or global env mutation. |
| **L1 (Integration)** | Public crate contracts, state transitions, audio pipelines, mock WebSocket, and WAV fixtures | `crates/<crate>/tests/<suite>/main.rs` + domain submodules + shared `common` | Yes | Zero external network or physical devices; one binary per suite directory. |
| **L2 (Offline End-to-End)** | Compiled `sonlo-cli` probes, `--mock-local` `ptt`, and WAV fixture runs | `crates/sonlo-cli/tests/e2e_offline/main.rs` | Yes | Strip real provider env vars; clean temp dirs with a `Drop` guard. |
| **L3 (Live & Hardware)** | Real Live AI provider quality and real Core Audio driver tests | `crates/sonlo-cli/tests/e2e_live/main.rs` | No (`#[ignore]`) | Keep in a separate binary from `L0`–`L2`; run manually with `-- --ignored --nocapture --test-threads=1`. |

Every agent must follow all six test hygiene rules when adding or editing tests:

1. **No monolithic flat test files:** Group integration suites under `tests/<suite>/main.rs` with focused submodules (`≤ 350` lines recommended) and shared `common/mod.rs`. Do not add catch-all `*_tdd.rs` or `*_functional.rs` files.
2. **Strict tier placement:** Place every test in its matching tier from the table above. Keep live and hardware tests exclusively in `L3`.
3. **Behavioral naming and traceability:** Name tests `<subject>_<scenario>_<expected_outcome>` and add requirement tags in doc comments (for example, `/// [TC-CORE-006] [F3-AC3] [TR19]`).
4. **Deterministic isolation and cleanup:** Never rely on execution order or `.env` files in `L0`–`L2`. Wrap every temporary directory in a `Drop` guard.
5. **Secret redaction assertions:** Every credential or CLI diagnostic test must verify that mock API keys never appear in `stdout`, `stderr`, JSON output, or `Debug` formatting.
6. **V1.0 test layout:** `crates/sonlo-ffi` must use `L0` plus `tests/integration/main.rs`. `apps/macos` must separate `UnitTests` (`L0`), `UITests` (`L2`), and `HardwareSmokeTests` (`L3`).

---

## 7. Completion Checklist

Verify every item below before ending a task:

1. Verify that code obeys the dependency rules in §3 and all seven invariants in §4.
2. Add or update tests for changed behavior and obey all rules in §6.
3. Run all mandatory workspace gates in §5 (`./scripts/lint.sh`, `cargo test --workspace`, `cargo test --workspace --no-default-features`) and verify zero warnings.
4. Update all affected documents in §2 in the same task, or state why no document needed changes.
5. Prefix unverified claims with `Not verified:` and open product decisions with `Open question:`.
