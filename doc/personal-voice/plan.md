# Multi-phase plan: Local personal voice conversion (X-VC)

## Top summary

- **Goal.** Integrate local real-time streaming personal voice conversion (X-VC) into Sonlo on `TranslationPipeline::LivePrompt` (`models/gemini-4-live`) while preserving 6-crate one-way dependencies, `GPL-3.0-only` licensing, `#![forbid(unsafe_code)]`, lock-free real-time audio callbacks, synchronous `ScreenLock` muting, and zero X-VC runtime dependency when personal voice is off.
- **Product contract.** [doc/personal-voice/product-design.md](product-design.md) (`- Status: Agreed`, commit `ccadeebb3bed166d7fad2250f45411adfd27880c`, `F1`–`F5`, `SC1`–`SC6`).
- **Top-level architecture decision and `arena` gate status.** `arena: RAN (Chosen base: Candidate A; cross-vendor judge scored A 22/25, B 18/25, C 12/25; grafted 3 concrete mechanisms from Candidate B and applied 5 judge corrections).`
  - **Chosen base.** Candidate A (decoupled streaming `VoiceStage` with `accepted - processed` sample accounting, generation-tagged hardware playback ring for genuine single-turn cancellation through the HAL buffer, `VerifiedRuntime` private-constructor enforcement, binary `SXVC` IPC with per-frame caps, cross-process operation leases for `sonlo-engine` mutual exclusion, non-replaying `.preparingVoice` phase, and standalone M1 CLI verification using in-memory reference features).
  - **Judge verdict.** Cross-vendor judge (`codex:gpt-6.3-astra @ medium`, fallback after `antigravity:claude-opus-5-5` hit third-party quota exhaustion) selected Candidate A (`22/25`) over Candidate B (`18/25`) and Candidate C (`12/25`), identifying 5 required fixes applied below: (1) include `profile_version` and `step_ms` in binary wire configuration payloads, (2) adopt pure-Rust `XChaCha20Poly1305` AEAD, (3) keep `sonlo-engine`'s existing externally tagged event JSON framing, (4) extend `scripts/lint.sh` and `scripts/check-architecture.py` to cover production Python worker files and `profile_key` redaction, and (5) deserialize Base64 `profile_key` into `Zeroizing<String>` before decoding.
  - **Grafted ideas.** From Candidate B: (1) pure-Rust `chacha20poly1305` (`XChaCha20Poly1305`) with 192-bit fresh nonces and `Zeroizing<String>` key deserialization inside Candidate A's authenticated `SVP1` envelope and atomic rename persistence; (2) pure synchronous deterministic `TurnScheduler` with injected clock and explicit output actions while keeping Candidate A's `accepted - processed` accounting and fixing short-turn (`< 240 ms`, including `180 ms` = `4,320` samples) dispatch; (3) Python binary stdout descriptor isolation (`os.dup(1)` + `os.dup2(2, 1)`), Tokio `"process"` feature, and Ruff plus UTF-8 portability coverage for `workers/xvc/`.
  - **Rejected approaches.** Extending the synchronous 250 ms per-packet `VoiceStage`; embedding Python, PyTorch, or CoreML in-process; bundling model weights inside `Sonlo.app`; cancelling faulted turns only in `OrderedTurnAudioQueue` without tagging HAL ring samples; calling global `flush_barge_in()` on a single-turn fault; sending Base64 PCM over `sonlo-engine` JSON Lines; passing profile keys or features via `env` or `argv`; relying on process-local memory locks alone across short-lived helper processes.
  - **Convergence and dropouts.** All 3 design runners (Codex, Gemini, DeepSeek) completed cleanly with zero dropouts. Initial judge arm (`antigravity:claude-opus-5-5`) failed on third-party quota exhaustion and was replaced once with `codex:gpt-6.3-astra @ medium` from `.agents/pangu-models.md`.
  - **Verification status.** Static cross-vendor design synthesis complete; runtime and hardware behavior remains unproven until PR1–PR3 execute TDD and live checks.
- **PR IDs in merge order.** `PR1` (M1: Core streaming engine, tagged playback cancellation, isolated worker, and CLI verification) -> `PR2` (M2: Encrypted profile store, recording QC, async `PreparingVoice`, and `sonlo-engine` protocol) -> `PR3` (M3: macOS **音色选择** UI, safe physical preview, Keychain key management, and packaging).
- **Dependency graph.**
  - `PR1` branches off `origin/main` (`9d2b084`). **Explicit user checkpoint after `PR1` live meeting verification before starting `PR2`.**
  - `PR2` stacks on `PR1` (depends on `VerifiedRuntime`, `VoiceStage`, `SXVC` protocol, and `workers/xvc/`).
  - `PR3` stacks on `PR2` (depends on `sonlo-engine` `"personal_voice"` capability, async `PreparingVoice`, and short-lived profile and preview commands). **Marked for human review before merge (user-interaction PR).**

---

## PR1 (M1): Core streaming engine, tagged playback cancellation, isolated worker, and CLI verification

Covers `F1`, `F2`, `SC1`, `SC2`, `SC3`.

### Dependencies and exact files

- [ ] Base branch: `origin/main` (`9d2b084`), carrying agreed `doc/personal-voice/product-design.md` and `doc/personal-voice/plan.md`.
- [ ] Workspace and architecture guards:
  - `Cargo.toml`, `Cargo.lock` (enable `"process"` feature on `tokio`; add `sha2 = "0.10"` for pure-Rust streaming SHA256).
  - `scripts/lint.sh`, `scripts/check-architecture.py` (include `workers/xvc/` in Ruff and UTF-8 portability checks).
- [ ] `sonlo-audio` (lock-free generation-tagged playback cancellation through the HAL ring and explicit backpressure on follower turns):
  - `crates/sonlo-audio/src/lib.rs`
  - `crates/sonlo-audio/src/cutoff.rs`
  - `crates/sonlo-audio/src/playback.rs`
  - `crates/sonlo-audio/src/playback/tagged.rs` (new)
  - `crates/sonlo-audio/src/virtual_mic.rs`
  - `crates/sonlo-audio/src/platform/mod.rs`
  - `crates/sonlo-audio/src/platform/unsupported.rs`
  - `crates/sonlo-audio/src/platform/macos/virtual_mic_hal.rs`
- [ ] `sonlo-runtime` (manifest verifier, binary IPC, isolated supervisor, deterministic streaming `VoiceStage`, and session wiring):
  - `crates/sonlo-runtime/Cargo.toml`
  - `crates/sonlo-runtime/src/lib.rs`
  - `crates/sonlo-runtime/src/voice_stage.rs`
  - `crates/sonlo-runtime/src/voice_stage/limits.rs` (new)
  - `crates/sonlo-runtime/src/voice_stage/scheduler.rs` (new)
  - `crates/sonlo-runtime/src/voice_stage/turn.rs` (new)
  - `crates/sonlo-runtime/src/voice_stage/tests.rs`
  - `crates/sonlo-runtime/src/xvc.rs` (new)
  - `crates/sonlo-runtime/src/xvc/manifest.rs` (new)
  - `crates/sonlo-runtime/src/xvc/protocol.rs` (new)
  - `crates/sonlo-runtime/src/xvc/supervisor.rs` (new)
  - `crates/sonlo-runtime/src/xvc/prepare.rs` (new)
  - `crates/sonlo-runtime/src/session.rs`
  - `crates/sonlo-runtime/src/session/audio.rs`
  - `crates/sonlo-runtime/src/session/turns.rs`
  - `crates/sonlo-runtime/src/session/connection.rs`
  - `crates/sonlo-runtime/src/session/tests.rs`
  - `crates/sonlo-runtime/src/devices.rs`
- [ ] `sonlo-ffi` (exhaustive `SessionEvent` match only; no new public IPC protocol yet):
  - `crates/sonlo-ffi/src/lib.rs`
- [ ] `sonlo-cli` (CLI verification entry with explicit runtime override, step tier, and in-memory dev reference features):
  - `crates/sonlo-cli/src/main.rs`
  - `crates/sonlo-cli/src/ptt.rs`
- [ ] Production Python X-VC worker and offline tests:
  - `workers/xvc/protocol.py` (new)
  - `workers/xvc/dsp.py` (new)
  - `workers/xvc/model_adapter.py` (new)
  - `workers/xvc/worker.py` (new)
  - `workers/xvc/build_manifest.py` (new)
  - `tests/xvc/test_worker_protocol.py` (new)
  - `tests/fixtures/personal-voice/bursts.json` (new)
  - `tests/fixtures/personal-voice/fake_worker.py` (new)
  - `crates/sonlo-runtime/tests/integration/main.rs`
  - `crates/sonlo-runtime/tests/integration/voice_stage.rs`
  - `crates/sonlo-runtime/tests/integration/xvc.rs` (new)

### Core architecture shape and observable result

- [ ] Complete PR1 `architect` handoff before coding (`arena: EXEMPT (Earlier settled arena)`).
- [ ] `VerifiedRuntime` has a private constructor; `WorkerSupervisor::spawn` accepts only `VerifiedRuntime`. Manifest verification checks schema version, protocol version, model version, path confinement (rejecting `..`, absolute paths, symlinks, non-regular files), interpreter and worker script inclusion, file sizes, and streaming SHA256. Default sessions without personal voice perform zero manifest checks and spawn zero workers.
- [ ] Binary `SXVC` v1 wire protocol uses a fixed 52-byte little-endian header plus per-kind payload limits (`4 KiB` control, `64 KiB` PCM step, `4 MiB` features), carrying `worker_epoch`, `session_epoch`, `turn_gen`, `seq`, `real_samples`, `flags`, and configuration payloads validating `profile_version` and `step_ms` (`160` default, `200` steady) before accepting conversion frames.
- [ ] `TurnScheduler` is a pure synchronous state machine with an injected clock and `unprocessed = accepted - processed` accounting: `<= 84,000` samples (`3,500 ms`) buffer cap, `5,760` (`240 ms`) first window, `< 700 ms` per-step watchdog, sustained overload at `> 60,000` samples (`2,500 ms`) plus `3` consecutive steps `> active step_ms`, zero-drift drain for any turn including `< 240 ms` (`180 ms` = `4,320` samples), and single-turn fault escalation (`CancelTurn` within grace before escalating wedged worker to `WorkerUnresponsive`).
- [ ] `sonlo-audio` adds lock-free `TaggedPlaybackRing` (`PlaybackBlock` with fixed `[f32; 512]` array and atomic slot generation table; zero locks, heap allocations, or logging in RT callbacks) so cancelling a faulted turn drops its already-pushed unplayed HAL blocks without clipping a preceding turn's tail or clearing a following turn.
- [ ] `SessionCommand::ScreenLock` and `Stop` synchronously release PTT, mute capture, invalidate all voice turns via epoch bump, and flush playback before asynchronously shutting down or killing the worker within teardown bounds.
- [ ] `workers/xvc/worker.py` duplicates fd 1 for binary output and redirects fd 1 to drained stderr (`os.dup(1)` + `os.dup2(2, 1)`), isolates per-turn stateful HPF, causal RMS AGC, and streaming `soxr` 24k/16k resamplers, runs real warm-up steps until 3 consecutive steps finish `< step_ms` within `< 30 s`, and enforces zero sample drift verified independently by Rust.

### Mandatory TDD tests

- [ ] **L0 pure unit tests (`manifest`, `protocol`, `scheduler`, `tagged`):**
  - Manifest valid dir, missing dir or manifest, unsupported schema or model version, 1-byte weight tamper, `..` or symlink traversal, missing interpreter or worker entry, non-executable Python (`F1-E1`–`F1-E4`).
  - Binary codec round-trip, bad magic, oversized frame rejection before allocation, odd PCM byte length, missing or mismatched `profile_version` or `step_ms`, stale epoch rejection.
  - Exact scheduler boundaries: `3,500 ms` accepted vs `3,510 ms` rejected (`F2-E2`); `699 ms` pass vs `700 ms` fault (`F2-E3`); `2,500 ms` vs `2,510 ms` plus 2 vs 3 slow steps and reset on `== tier` (`F2-E7`); warm-up `29.9 s` vs `30.0 s` and slow step reset (`F4-E3`); short-turn zero-drift lengths `0, 1, 3839, 3840, 4320, 4800, 5759, 5760` (`F2-E4`).
  - `TaggedPlaybackRing` lock-free unit tests: cancelling a turn after its blocks entered the ring drops only that turn's unplayed blocks, preserves preceding tail and following turn audio, handles slot generation reuse without aliasing, and keeps `JitterPlaybackGate` draining intact.
- [ ] **L1 runtime integration tests:**
  - Replay all 9 representative `LivePrompt` synthetic burst traces (up to `1,520 ms` burst lead, `560 ms` max packet, `180 ms` short turn, pause, long monologue) with `0` sample drift (`F2-E1`, `F2-E4`).
  - Neighboring turns where Turn 1 faults after partially entering the HAL ring: Turn 1 stops and unplayed Turn 1 audio cancels while Turn 0 tail and Turn 2 audio play intact with zero raw mic passthrough (`F2-E5`).
  - Worker crash cancels all dependent unfinished turns and discards late buffered frames (`F2-E8`).
  - `ScreenLock` with a permanently wedged worker synchronously releases PTT, mutes capture, and clears playback before async kill completes (`F2-E6`).
  - Default and Gemini preset sessions execute zero verifier calls and spawn zero workers (`F1-E1`).
- [ ] **L2 real-subprocess and Python tests:**
  - Real `fake_worker.py` subprocess confirms `GEMINI_API_KEY` and unlisted env vars are absent (`F1-E5`), stray stdout prints cannot corrupt binary frames, stderr flood does not deadlock, and wedged child is terminated and reaped on `ScreenLock`.
  - `pytest` or `unittest` on `workers/xvc/`: stateful HPF/AGC/soxr continuity, per-turn state isolation, and exact 0-drift flush.
- [ ] **Repo gates:** `./scripts/lint.sh`, `cargo test --workspace --locked`, `cargo test --workspace --no-default-features --locked`, `./scripts/verify-licenses.sh`, `python3 scripts/check-architecture.py`.

### Live verification and performance gates (M1 checkpoint before M2)

- [ ] **Trunk baseline measured first:** Record baseline `LivePrompt` first-audio latency, playback underruns, and peak RSS via `sonlo-cli ptt --pipeline live-prompt` without personal voice before measuring personal voice overhead.
- [ ] **Live channel verification:** Run `sonlo-cli ptt --pipeline live-prompt --personal-voice-reference <authorized-wav> --xvc-runtime <verified-runtime-dir> --voice-step-ms 160` (and `200`) against live `models/gemini-4-live` into `Sonlo Virtual Mic` (requires setting up a clean local verified X-VC runtime directory after `.tmp/` cleanup).
- [ ] **Performance probe and failing thresholds (30-minute meeting run with macOS screen sharing active on Apple Silicon):**
  - Metrics recorded for both `160 ms` and `200 ms`: added first-chunk latency, step time P50 / P95 / max, peak queue depth, sample drift, playback underruns, turn faults, worker teardown latency, and peak RSS.
  - Pass predicate: `0` sample drift on every completed turn; `0` silent hangs or wedged-worker leaks on `ScreenLock`; steady P95 step time `< active step_ms` on at least the `200 ms` tier under screen sharing (and documented exact margin for `160 ms`); clean overload recovery without mid-sentence voice switch or mic passthrough when forced under contention.
- [ ] **Human checkpoint:** Present M1 verification report and measured 30-minute meeting metrics to the user before starting `PR2`.

---

## PR2 (M2): Encrypted voice profile store, recording QC, async `PreparingVoice`, and `sonlo-engine` protocol

Covers `F3`, `F4`, `SC3`, `SC4`, `SC5`.

### Dependencies and exact files

- [ ] Depends on `PR1` merged or stacked cleanly on `PR1` head.
- [ ] Workspace and architecture guards:
  - `Cargo.toml`, `Cargo.lock` (add `chacha20poly1305 = "0.10"`, `getrandom = "0.2"` to `sonlo-runtime`, plus cross-process file lock strategy verified GPLv3-compatible and `#![forbid(unsafe_code)]`).
  - `scripts/check-architecture.py` (add explicit `profile_key` / `profile_key_secret` secret-redaction check).
- [ ] `sonlo-runtime`:
  - `crates/sonlo-runtime/Cargo.toml`
  - `crates/sonlo-runtime/src/lib.rs`
  - `crates/sonlo-runtime/src/profile.rs` (new)
  - `crates/sonlo-runtime/src/profile/envelope.rs` (new)
  - `crates/sonlo-runtime/src/profile/store.rs` (new)
  - `crates/sonlo-runtime/src/profile/quality.rs` (new)
  - `crates/sonlo-runtime/src/profile/lease.rs` (new)
  - `crates/sonlo-runtime/src/xvc/protocol.rs` (add `Extract` message)
  - `crates/sonlo-runtime/src/xvc/prepare.rs`
  - `crates/sonlo-runtime/src/session.rs` (async `PreparingVoice` lifecycle before connecting Gemini Live)
- [ ] `sonlo-ffi` and `sonlo-engine`:
  - `crates/sonlo-ffi/Cargo.toml`
  - `crates/sonlo-ffi/src/dto.rs`
  - `crates/sonlo-ffi/src/lib.rs`
  - `crates/sonlo-ffi/src/voice_operations.rs` (new)
  - `crates/sonlo-ffi/src/bin/sonlo-engine.rs`
  - `crates/sonlo-ffi/tests/integration/main.rs`
  - `crates/sonlo-ffi/tests/integration/personal_voice.rs` (new)
  - `crates/sonlo-runtime/tests/integration/profile.rs` (new)
  - `tests/fixtures/engine-ipc/personal-voice.json` (new)
- [ ] `workers/xvc/`:
  - `workers/xvc/worker.py`, `workers/xvc/model_adapter.py`, `workers/xvc/quality.py` (new), `tests/xvc/test_quality.py` (new).
- [ ] macOS Keychain master key adapter (tested in M2, wired to UI in M3):
  - `apps/macos/Sources/SonloMacCore/Services/KeychainStore.swift`
  - `apps/macos/Sources/SonloMacCore/Services/ProfileKeyStore.swift` (new)
  - `apps/macos/Tests/SonloMacTests/ProfileKeyStoreTests.swift` (new)

### Core architecture shape and observable result

- [ ] Complete PR2 `architect` handoff before coding (`arena: EXEMPT (Earlier settled arena)`).
- [ ] Pure-Rust `XChaCha20Poly1305` AEAD encrypts speaker features in `SVP1` envelopes (fixed binary header authenticated as AAD, fresh 192-bit nonce per write, `0600` temp file + fsync + atomic rename). Plain index stores only `profile_id` and `format_version`. `ProfileKey(Zeroizing<[u8; 32]>)` and `StartSecrets` redact all debug output and deserialize Base64 keys via `Zeroizing<String>`.
- [ ] Recording QC enforces explicit consent, `20.0 s` to `30.0 s` inclusive duration, clipping, noise floor, active speech, and overlapping-speaker rejection, selecting one continuous clean `10 s` window. Managed `0700` task directories (`TempRecordingGuard` `Drop` cleanup + unlink on open + startup orphan sweep) guarantee raw recordings are deleted immediately on success, failure, or cancellation without accepting arbitrary file paths over IPC.
- [ ] `sonlo-engine` advertises `"personal_voice"` in `hello` capabilities (without touching X-VC files on default sessions), preserves externally tagged JSON event framing (`{"PreparingVoice":...}`), returns `Started {}` immediately while warming up asynchronously within `< 30 s` (cancellable immediately by `Stop` or `Lock`), enforces `voice_name == None` and `LivePrompt` only (including blocking `LiveTranslate` as `backup_pipeline`), and executes short-lived profile and preview commands via `accepted` reply plus async terminal event guarded by cross-process operation leases (`F3-AC6`).

### Mandatory TDD tests

- [ ] Consent gate blocks unconfirmed capture (`F3-E1`); duration boundaries `19.9 s`, `20.0 s`, `30.0 s`, `30.1 s` (`F3-E2`); clipping, silence, noise, and overlapping-speaker defects return specific rejection codes (`F3-E3`).
- [ ] AEAD round-trip, tamper on AAD/nonce/ciphertext/tag, wrong key preserves file without overwriting, plain index contains zero biometrics or keys, `TempRecordingGuard` removes raw WAV on success/failure/cancel (`F3-E4`), profile deletion revokes future loads (`F3-E5`).
- [ ] Cross-process lease rejects extraction, local preview, and active-profile deletion across two concurrent `sonlo-engine` processes while a session is `PreparingVoice` or `Ready` (`F3-E6`).
- [ ] `sonlo-engine` IPC integration: `"personal_voice"` in `hello`; `Start` rejects `voice_name` + `personal_voice` and rejects `live-translate`; `speechConfig` omitted on initial connect, language switch, and reconnect (`F4-E2`); `PreparingVoice` warm-up convergence `29.9 s` vs `30.0 s` (`F4-E3`); `Stop` and `Lock` abort `PreparingVoice` immediately (`F4-E4`); `Debug` redaction verified on all secret DTOs.
- [ ] Repo gates: `./scripts/lint.sh`, `cargo test --workspace --locked`, `cargo test --workspace --no-default-features --locked`, `swift test --package-path apps/macos --scratch-path target/swift-macos --no-parallel`, `./apps/macos/build.sh --smoke-only`.

### Live verification

- [ ] End-to-end `sonlo-engine` stdin/stdout pipe test on macOS extracting a real authorized 25 s clip into an encrypted `.svp` profile (verifying raw WAV deleted), warming up the verified local X-VC runtime, and completing live `LivePrompt` turns with zero `speechConfig` emission.

---

## PR3 (M3): macOS **音色选择** UI, safe physical preview, and end-to-end packaging

Covers `F5`, `SC5`, `SC6`. **Marked for human review before merge (user-interaction PR).**

### Dependencies and exact files

- [ ] Depends on `PR2` merged or stacked cleanly on `PR2` head.
- [ ] macOS Swift sources and resources (relative to `apps/macos/`):
  - `Package.swift`, `build.sh`
  - `Sources/Sonlo/SonloAppMain.swift`
  - `Sources/SonloMacCore/Engine/EngineProtocol.swift`
  - `Sources/SonloMacCore/Engine/EngineExchange.swift`
  - `Sources/SonloMacCore/Engine/EngineProcessClient.swift`
  - `Sources/SonloMacCore/Model/AppModel.swift`
  - `Sources/SonloMacCore/Model/SettingsStore.swift`
  - `Sources/SonloMacCore/Model/VoicePageState.swift`
  - `Sources/SonloMacCore/Model/MeetingPreference.swift`
  - `Sources/SonloMacCore/Model/SessionFailureMapper.swift`
  - `Sources/SonloMacCore/Model/PersonalVoiceState.swift` (new)
  - `Sources/SonloMacCore/Services/VoicePreviewController.swift`
  - `Sources/SonloMacCore/Services/PersonalVoiceRecorder.swift` (new)
  - `Sources/SonloMacCore/Services/PersonalVoiceClient.swift` (new)
  - `Sources/SonloMacCore/Services/PhysicalPreviewPlayer.swift` (new)
  - `Sources/SonloMacCore/UI/Settings/VoiceSettingsView.swift`
  - `Sources/SonloMacCore/UI/Settings/MeetingPreferencesSection.swift`
  - `Sources/SonloMacCore/UI/Settings/PersonalVoiceSection.swift` (new)
  - `Sources/SonloMacCore/UI/Settings/PersonalVoiceRecordingSheet.swift` (new)
  - `Sources/SonloMacCore/Resources/VoiceSamples/{en,ja,zh}.wav` (new, redistributable license verified)
- [ ] macOS Swift tests (under `apps/macos/Tests/SonloMacTests/`):
  - `VoiceTests.swift`, `SettingsPersistenceTests.swift`, `EngineExchangeTests.swift`, `EngineProtocolTests.swift`, `PackagingSmokeTests.swift`, `TestDoubles.swift`
  - `PersonalVoiceTests.swift` (new), `PersonalVoiceLayoutTests.swift` (new), `PhysicalPreviewTests.swift` (new).
- [ ] Update non-goal cross-reference in `doc/macos-ui-redesign/product-design.md` once M3 enables local personal voice.

### Core architecture shape and observable result

- [ ] Complete PR3 `architect` handoff before coding (`arena: EXEMPT (Earlier settled arena)`).
- [ ] Zero new `@unchecked Sendable` or `nonisolated(unsafe)` entries; generalize existing `ProcessEngineSessionHandle` query result enum while new coordinators use `@MainActor @Observable`, Swift `actor`, and `Sendable` value types.
- [ ] `EngineExchange` verifies `"personal_voice"` in `hello` before loading or sending any API key or `profileKeySecret` (`F4-E1`), adds a dedicated `.preparingVoice` phase that keeps PTT disabled and never buffers or replays presses made during preparation, and cancels cleanly on `Stop` or `ScreenLock`.
- [ ] `SettingsStore` keeps `geminiVoice` intact alongside `selectedVoiceSource`, `personalVoiceProfileID`, `personalVoiceProfileVersion`, and `personalVoiceTier` (`160 ms` default, `200 ms` steady) with zero secrets in `UserDefaults`.
- [ ] **音色选择** shows one unified checkmark across **默认音色**, Gemini presets, and **我的音色**; **我的音色** works without a Google API key (`F5-E1`); PTT hold blocks voice, model, and tier changes; idle mid-session changes save for next session start (`F5-E4`); clear **已选择**, **准备中**, **已就绪**, **故障** states and recovery actions (**重试**, **切换至 200 ms 稳态档**, **改用默认音色**) (`F5-E5`).
- [ ] `PhysicalPreviewPlayer` binds strictly to a verified physical headphone or speaker output device, refuses virtual, aggregate, or `Sonlo Virtual Mic` routes (`F5-E2`), shares one playback owner with Gemini sample preview, blocks preview while PTT is held or a session is active, and stops immediately on page exit, window close, voice switch, route change, PTT, or safety events (`F5-E3`).
- [ ] Explicit `Binding(get:set:)` closures for Xcode 16 compatibility, Chinese VoiceOver labels, and zero clipping at `700x460 pt` and `820x600 pt` in Light and Dark appearances (`F5-E6`).

### Mandatory TDD tests

- [ ] `EngineProtocolTests` and `EngineExchangeTests`: incompatible helper rejected before key send (`F4-E1`), `debugDescriptionsRedactAPIKey` extended to `profileKeySecret`, `.preparingVoice` never replays buffered PTT presses, late prepare/preview/extract replies ignored.
- [ ] `PersonalVoiceTests`: offline management without Google key (`F5-E1`), preserved `Kore` preset when switching to personal voice and back, PTT-hold rejection vs idle next-session save (`F5-E4`), overload and missing-runtime recovery actions (`F5-E5`).
- [ ] `PhysicalPreviewTests`: rejects virtual output routes (`F5-E2`), stops immediately on route change, page exit, window close, PTT, and `ScreenLock` (`F5-E3`), guarantees `0` frames to `Sonlo Virtual Mic`.
- [ ] `PersonalVoiceLayoutTests`: `700x460 pt` and `820x600 pt` Light and Dark layout without clipping or horizontal overflow, minimum window size preserved, sidebar focus preserved, Chinese VoiceOver labels verified (`F5-E6`).
- [ ] `PackagingSmokeTests` and `./apps/macos/build.sh --smoke-only`: signed helper advertises `"personal_voice"`, bundle includes tiny sample WAVs and excludes Python, PyTorch, model weights, and user recordings.
- [ ] Full repo gates: `./scripts/lint.sh`, `cargo test --workspace --locked`, `cargo test --workspace --no-default-features --locked`, `swift test --package-path apps/macos --scratch-path target/swift-macos --no-parallel`, `./apps/macos/build.sh --smoke-only`.

### Live verification and human review

- [ ] **Live channel verification:** Packaged `Sonlo.app` end-to-end test on macOS covering quiet launch, consent + 25 s voice recording + QC + 10 s extraction, headphone-only comparison preview (confirming `Sonlo Virtual Mic` receives zero audio), `PreparingVoice` warm-up UI, `160 ms` to `200 ms` overload recovery, `ScreenLock` instant mute, and a 30-minute real meeting soak test with screen sharing enabled.
- [ ] **Human review gate:** Required before merge for visual craft, Light/Dark layout, Chinese UI copy, and live audio quality sign-off.
