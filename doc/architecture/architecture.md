# System Architecture: Sonlo

- Status: APPROVED
- Version: v1
- Approval: v1 | 2026-12-04 | User | Chat approval ("APPROVED")
- Date: 2026-12-04
- Stage: Arch
- Supporting Records: [Questions and History](architecture-questions.md), [Architecture Review](architecture-review.md)

## System Boundary and Non-Goals

Sonlo is a local macOS real-time push-to-talk speech-translation system. It pairs a four-crate Apache-2.0 Rust workspace with an out-of-process GPL-3.0-only driver for the CoreAudio Hardware Abstraction Layer (HAL). External systems outside the boundary include macOS `coreaudiod`, conferencing apps reading `Sonlo Virtual Mic`, and remote live translation WebSocket APIs. One local CLI process hosts Rust 2021 with Tokio, `cpal`, `rubato`, `ringbuf`, and `tokio-tungstenite` (`rustls`). That process runs real-time audio callbacks, a synchronous domain actor, and async WebSocket tasks. The driver runs inside system `coreaudiod` and exchanges data only through CoreAudio HAL streams and a build-time manifest file.

- **Non-Goals:**
  - Native macOS desktop shell (`apps/macos`), UniFFI bindings (`crates/sonlo-ffi`), and standalone runtime crate extraction (deferred per `AQ1`).
  - Disk persistence, database migrations, or cloud history sync for transcripts, audio, or credentials.
  - Voice cloning or `speechConfig` overrides (wire setup preserves the speaker's default voiceprint).
  - Full-duplex virtual microphone fallback (`duplex_fallback_allowed` remains `false`).
  - Linking or copying GPLv3 driver source code into Apache-2.0 crates.

## Core Modules and Dependency Direction

The table lists each architectural module, its allowed dependencies, and its single mutation owner.

| Module / Layer | Responsibility | Allowed Dependencies | Mutation Ownership |
| --- | --- | --- | --- |
| `crates/sonlo-core` | Pure domain state machine, lock-free `SafetyGate`, canonical traits, BCP-47 language registry, transcript store, and usage metrics. | `None` | Owns `CoreStateMachine`, in-memory `TranscriptStore`, and `SafetyGate` semantics (shared atomically with adapters and callers). |
| `crates/sonlo-audio` | `AudioBackend` adapter, pre-roll onset gate, stateful sinc resampling, audio queues, CoreAudio HAL inspection, input device qualification, and output route classification. | `sonlo-core` | Owns `PhysicalMicCapture`, which uses macOS `VoiceProcessingIO` for acoustic echo cancellation (AEC) and ducking, with `cpal` fallback. Owns virtual-mic HAL streams, audio buffers, and the `DownlinkPipeline` and `PassthroughBuffer` rings. |
| `crates/sonlo-ai` | Multi-provider `RealtimeTranslator` adapter layer, provider-scoped credentials, WebSocket framing, and standby policy (`CandidateManager`). | `sonlo-core` | Owns WebSocket connection tasks, standby policy state (`CandidateManager`), and `Zeroizing` key resolution. |
| `crates/sonlo-cli` | Runs Phase 0 probes and push-to-talk via the terminal or signals. Routes `CoreAction` directives to audio and AI adapters and controls physical mic capture via `sonlo-audio::capture`. | `sonlo-core`, `sonlo-audio`, `sonlo-ai` | Owns signal handlers, terminal state, and the client task registry. |
| `drivers/macos-blackhole` | Out-of-process GPL-3.0-only CoreAudio `AudioServerPlugIn` exposing a visible read-only mic and a hidden write-only endpoint. | `None` | Owns the HAL bundle, `drivers/macos-blackhole/generated/device-manifest.json`, and HAL install transactions. |

## Shared Contracts and Integration Boundaries

The table specifies durable cross-module interfaces and external wire boundaries.

| Contract | Producer → Consumer | Boundary Guarantee | Source of Truth |
| --- | --- | --- | --- |
| Capability traits (`AudioBackend`, `RealtimeTranslator`) | `sonlo-core` → `sonlo-audio`, `sonlo-ai` | Traits live only in `sonlo-core`; adapters inject upward without cyclic dependencies. | `crates/sonlo-core/src/traits.rs` |
| Lock-free `SafetyGate` word | `sonlo-cli`, `sonlo-core`, `sonlo-audio` ↔ `SafetyGate` | Single `AtomicU64` `(safety_gen, capture_gen, capture_open, output_mode)` compare-and-swap barrier prevents reopen races across threads. | `crates/sonlo-core/src/safety.rs` |
| `DeviceManifest` JSON (`schema_version = 1`) | `drivers/macos-blackhole` → `sonlo-audio`, `install-transaction.sh` | Data-only boundary: `sonlo-audio` validates `schema_version = 1`, `duplex_fallback_allowed: false`, and distinct IDs and names; `install-transaction.sh` validates `duplex_fallback_allowed: false`, bundle ID, and 64-hex `binary_sha256`. | `drivers/macos-blackhole/generated/device-manifest.json`, `crates/sonlo-core/src/types.rs`, `crates/sonlo-audio/src/manifest.rs`, `drivers/macos-blackhole/install-transaction.sh` |
| Actor events, actions, and transcript deltas | `sonlo-cli` ↔ `sonlo-core` | Monotonic `state_seq`, `conn_gen`, `turn_gen`, and `clear_gen` watermarks keep state and transcripts ordered and fail-closed. | `crates/sonlo-core/src/state_machine.rs`, `crates/sonlo-core/src/transcript.rs` |
| Live AI WebSocket and provider auth | `sonlo-ai` ↔ Remote AI providers | Enforces `wss://` or loopback `ws://`, isolated provider headers, and PCM16 audio (`16 kHz` / `24 kHz`). Gemini Live JSON is active; other providers remain planned (`AQ2`). | `crates/sonlo-ai/src/client.rs`, `crates/sonlo-ai/src/protocol.rs`, `crates/sonlo-ai/src/credentials.rs` |

## Architectural Invariants (`INV-<n>`)

The table maps each system rule to its automated gate or review criterion and prevented failure mode.

| ID | Invariant Rule | Executable Gate | Failure Mode Prevented | Status |
| --- | --- | --- | --- | --- |
| INV-1 | Workspace crates must keep unidirectional dependencies (`sonlo-core` free of I/O, `sonlo-audio` and `sonlo-ai` isolated) and define canonical traits only in `sonlo-core`. | `scripts/check-architecture.py` (`check_cargo_metadata`, `check_traits_and_nongoals`) | Cyclic dependencies and duplicate adapter traits | `ENFORCED` |
| INV-2 | Pure-Rust crates (`sonlo-core`, `sonlo-ai`) must forbid `unsafe` code, and every workspace crate must inherit workspace lints with zero warnings. | `scripts/check-architecture.py`, `./scripts/lint.sh` (`cargo clippy --workspace --all-targets -- -D warnings`) | Memory-safety defects in core or network crates and lint drift | `ENFORCED` |
| INV-3 | Apache-2.0 workspace crates and transitive Cargo dependencies must stay isolated from GPL, LGPL, and AGPL sources, headers, and committed driver bundles. | `./scripts/verify-licenses.sh`, `scripts/check-architecture.py` (`check_cargo_metadata`) | Copyleft license contamination of Apache-2.0 code | `ENFORCED` |
| INV-4 | Non-audio `TransportState` transitions must close `SafetyGate` synchronously. On `SIGHUP`, `SimulateScreenLock` must call `force_release_ptt` and then `set_capture_active(false)` before buffer or connection teardown. | `scripts/check-architecture.py` (`transition_to` and `SimulateScreenLock` guards), `cargo test --workspace safety_gate_`, `cargo test -p sonlo-cli ptt_screen_lock_sighup` | Hot-mic or translated audio leaks after release or screen lock | `ENFORCED` |
| INV-5 | Virtual-mic manifests must reject `duplex_fallback_allowed: true`, and device qualification must exclude self virtual mics and loopback aggregates. | `./scripts/verify-licenses.sh`, `cargo test -p sonlo-audio manifest_loader_`, `cargo test -p sonlo-audio device_manifest_excludes_`, `cargo test -p sonlo-audio device_manifest_serde_deserializer_rejects_duplex_fallback_directly` | Acoustic feedback howling and default-device hijacking | `ENFORCED` |
| INV-6 | Real-time audio callbacks must access single-producer single-consumer rings and atomics without locks, heap allocations, or blocking I/O. | `scripts/check-architecture.py` (`check_rt_audio_callbacks` and the `sonlo-cli` `cpal` ban). Reviewers inspect helper calls for indirect allocations. | Real-time priority inversion, audio dropouts, and callback stalls | `ENFORCED` |
| INV-7 | Production code must wrap keys in `Zeroizing<String>`, isolate provider keys, enforce `wss://` or loopback `ws://`, and redact secrets, URLs, transcripts, and PCM in `Debug`. | `scripts/check-architecture.py`, `cargo test -p sonlo-ai provider_scoped_credentials`, `cargo test -p sonlo-ai endpoint_url_policy`, `cargo test -p sonlo-ai debug_redact`, `cargo test -p sonlo-core debug_redact` | Credential exfiltration, cross-provider key leaks, and personal-data logging | `ENFORCED` |
| INV-8 | Production code must omit `speechConfig` from setup payloads, and `TranscriptStore` must block post-clear resurrection with fail-closed `clear_gen` watermarks. | `scripts/check-architecture.py`, `cargo test -p sonlo-core clear_gen_watermark_`, `cargo test -p sonlo-core transcript_clear_fail_closed_` | Voiceprint override regressions and ghost transcript entries | `ENFORCED` |
| INV-9 | Non-Gemini `AiProviderKind` backends (`MicrosoftSpeech`, `OpenAiRealtime`) must add isolated protocol adapters and mock contract tests before live sessions open. | `crates/sonlo-ai/tests/integration/` (planned per-provider suites; current partial endpoint-default guard: `cargo test -p sonlo-cli cli_non_gemini_provider_refuses_default_google_endpoint_and_cleartext_ws`) | Sending Gemini Live JSON frames to incompatible provider APIs | `PLANNED (target: multi-provider-adapters)` |

## High-Blast-Radius Paths

Reviewers must inspect full diffs on these six path groups because silent defects break safety, privacy, licensing, or build gates.

| Path / Pattern | Risk Reason | Required Safeguard |
| --- | --- | --- |
| `crates/sonlo-core/src/{state_machine.rs,safety.rs,transcript.rs}` | Core state machine, atomic `SafetyGate`, and `clear_gen` barriers; defects leak live audio or resurrect cleared transcripts. | Human diff read, `cargo test -p sonlo-core`, and `scripts/check-architecture.py`. |
| `crates/sonlo-ai/src/{credentials.rs,client.rs,protocol.rs}` | Auth, secret isolation, and external AI wire contracts; defects leak API keys, downgrade TLS, or break handshakes. | Human diff read, `cargo test -p sonlo-ai`, and live probe verification on wire changes. |
| `crates/sonlo-audio/src/{virtual_mic.rs,capture.rs,cutoff.rs,devices.rs,manifest.rs}` | These paths contain `unsafe` CoreAudio calls, lock-free real-time callbacks, and anti-loopback checks. Defects can cause crashes, dropouts, or feedback loops. | Review the diff and check every `unsafe` `SAFETY` comment. Run `cargo test -p sonlo-audio` and run `sonlo-cli p0-4` for HAL edits. |
| `drivers/macos-blackhole/{build-custom-blackhole.sh,install-transaction.sh,generated/device-manifest.json}` | Root install and rollback transactions for HAL, manifest schema (`schema_version`), and GPLv3 isolation (replaces database migrations in v1). | Human diff read, rollback path verification, and `./scripts/verify-licenses.sh`. |
| `crates/sonlo-cli/src/ptt.rs` | Runtime orchestration for `SIGHUP` release order, `unsafe` `libc::termios` terminal calls, per-turn client pool, and capture stream. | Human diff read (verify `unsafe` `SAFETY` comments) and `cargo test -p sonlo-cli ptt_`. |
| `scripts/`, `.github/workflows/ci.yml`, `Cargo.toml` | CI, workspace lints, lockfile checks, and executable architecture gates; weakening rules disables automated invariant checks. | Human diff read, `./scripts/lint.sh`, and default plus `--no-default-features` workspace tests. |

## Architecture Decision Records

The table links the immutable decision records backing this v1 baseline.

| ADR | Decision Summary | Status |
| --- | --- | --- |
| [ADR-001](adr/ADR-001-crate-boundaries-and-gplv3-driver-isolation.md) | Isolate four Apache-2.0 Rust crates unidirectionally from an out-of-process GPLv3 CoreAudio HAL virtual mic driver. | `APPROVED` |
| [ADR-002](adr/ADR-002-single-actor-state-machine-and-lockfree-safety-gate.md) | Pair a synchronous single-actor seven-state machine with a lock-free `AtomicU64` `SafetyGate` barrier. | `APPROVED` |
| [ADR-003](adr/ADR-003-live-ws-session-and-pipelined-turn-isolation.md) | Use a multi-provider WebSocket adapter layer with single-standby `goAway` prewarm, pipelined tail drain, and passthrough fallback. | `APPROVED` |
