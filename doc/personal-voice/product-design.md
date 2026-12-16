# Product design: Local personal voice conversion (X-VC)

- Status: Draft
- Mode: Builder
- Date: 2026-12-16
- Phase: Stage 1 of 3

## Glossary

| Term | Definition |
| ---- | ---------- |
| Personal voice | Local real-time voice conversion applied to translated speech so meeting listeners hear the translated language in the speaker's own voice. |
| X-VC runtime | An optional local Python and model-weight directory stored outside `Sonlo.app`, verified by a signed or hashed manifest before launch. |
| Voice profile | Encrypted local speaker features extracted from one authorized reference recording of the user's voice. |
| Step tier | The output step size of the streaming converter: `160 ms` (low latency) or `200 ms` (steady margin under GPU load). |
| Turn | One contiguous translated utterance produced after a push-to-talk (PTT) release until completion or cancellation. |

## Background

### Problem statement

During live multilingual meetings, a Sonlo user speaks in one language and sends Gemini Live translated audio to `Sonlo Virtual Mic`. Listeners hear a generic Gemini preset voice instead of a voice that sounds like the speaker. Trying to run local streaming voice conversion inside the existing per-packet conversion stage fails on every real `models/gemini-4-live` turn because the server delivers an initial 1,200 ms to 1,520 ms burst of audio packets up to 560 ms long, which exceeds the current 250 ms per-packet deadline.

- **Evidence.** Direct inspection of `crates/sonlo-runtime/src/voice_stage.rs` at commit `9d2b084` confirms a 250 ms synchronous per-packet timeout. Prior live capture and replay experiments on 9 real `models/gemini-4-live` (`live-prompt`) utterances recorded in [X-VC 生产接入（\$pangu）](t3-thread://v2/3d030568-ed8c-43b1-b055-b94a74d70538/mcp:launch:ce11c7d24472ddaed495d0bf2aeeb739c12c83577d965d943d5bb797ceea389c) measured 9 of 9 failures under the 250 ms synchronous model, 9 of 9 passes with zero sample drift under a decoupled streaming model, 121.8 ms mean step time (131.1 ms P95) at `160 ms` on an Apple M3 Max (48 GB), and 271 ms to 391 ms first-chunk latency overhead. The local `.tmp/` experiment files were removed in [Live 音频包与 X-VC](t3-thread://v2/3d030568-ed8c-43b1-b055-b94a74d70538/befe4ee0-ebc2-4c89-90f6-19d5092934d1).
- **Constraints.**
  - Keep `GPL-3.0-only` licensing across the Sonlo workspace and keep third-party Python and model weights in an optional out-of-process local directory outside `Sonlo.app`.
  - Keep personal voice conversion on the `LivePrompt` pipeline and never write personal voice identifiers into Gemini `speechConfig`.
  - Keep real-time audio callbacks free of locks, allocations, IPC, and blocking I/O.
  - Keep screen-lock and stop muting synchronous before terminating any local conversion process.
  - Preserve all offline microphone passthrough authorization rules in `doc/offline-voice/product-design.md` and engine handshake checks in `doc/engine-ipc/product-design.md`.

### Value over alternatives

Compared with using Gemini preset voices alone, local personal voice conversion lets one speaker use one local voice profile across every target language without uploading voice samples to a cloud voice-cloning service. Compared with bundling gigabytes of model weights inside `Sonlo.app`, keeping the X-VC runtime in an optional local directory preserves a small app bundle and imposes zero disk, memory, or startup cost on users who stay with default or preset voices.

## Solution design

### Recommendation

Adopt a three-stage production integration governed by one product contract:

1. **Stage 1 (Core streaming engine and CLI verification).** Replace the 250 ms synchronous voice conversion contract with a decoupled streaming stage backed by an isolated local X-VC worker process, manifest and SHA256 runtime verification, `160 ms` (default) and `200 ms` step tiers, zero-drift tail flushing, single-turn fault isolation, and `sonlo-cli` verification against real `LivePrompt` meetings.
2. **Stage 2 (Encrypted voice profiles and local engine protocol).** Add local AEAD-encrypted voice profile storage backed by a macOS Keychain key, `hello` capability negotiation, asynchronous session warm-up states, and short-lived local profile extraction and preview commands that remain mutually exclusive with active sessions.
3. **Stage 3 (macOS voice settings and end-to-end packaging).** Extend **音色选择** so users can pick **默认音色**, a Gemini preset voice, or **我的音色** from one unified control, record and verify a personal voice locally without an API key, preview built-in target-language samples strictly on headphones or speakers, and recover cleanly from missing runtimes, warm-up failures, or GPU overload.

Tradeoff: isolating X-VC in a local out-of-process runtime adds process supervision, binary IPC framing, and a manual runtime setup step in v1 (until an in-app downloader lands after v1), in exchange for crash containment, clean GPL-3.0-only boundaries, a lightweight `Sonlo.app`, and zero impact on sessions that do not use personal voice.

### How it works

1. **Runtime discovery and check.** When a user enables personal voice, Sonlo checks the local X-VC runtime directory against its manifest and SHA256 digests (`F1`, `SC1`). If personal voice is off, Sonlo skips all runtime checks and starts no local conversion process.
2. **Profile creation and safe preview (Stage 2 and Stage 3).** In **音色选择**, the user confirms voice-use consent, records a reference clip, and passes local quality checks for noise, clipping, silence, and overlapping speakers (`F3`, `F5`, `SC4`, `SC6`). Sonlo extracts speaker features from a clean 10 s segment, encrypts the profile with a key stored in macOS Keychain, and lets the user compare built-in target-language samples on headphones or speakers without ever routing preview audio to `Sonlo Virtual Mic`.
3. **Session start and asynchronous warm-up.** When a session starts with personal voice selected, the macOS app verifies that the local engine advertises personal voice capability before sending credentials (`F4`, `SC5`). The engine enters an asynchronous preparation state, launches the isolated worker without API keys, loads the decrypted profile, warms up until step latency stabilizes, and transitions to ready (`F1`, `F4`, `SC3`). Stopping or locking the screen during preparation cancels startup immediately.
4. **Live streaming conversion.** While the user holds PTT and speaks, `LivePrompt` streams translated 24 kHz PCM bursts into the bounded per-turn conversion queue (`F2`, `SC2`). The worker converts audio step by step at the selected tier (`160 ms` default or `200 ms` steady). When a turn completes (including utterances shorter than 240 ms), the worker pads, converts, trims back to exact input sample count, and drains the tail before marking the turn complete.
5. **Fault isolation and safety teardown.** If one turn times out or trips GPU overload, Sonlo cancels only that turn's unplayed audio, keeps other valid turns intact, and prompts the user to switch to the `200 ms` steady tier or to **默认音色** (`F2`, `F5`, `SC2`, `SC6`). Sonlo never switches voices mid-sentence and never falls back to raw microphone passthrough. On worker crash, Sonlo cancels all unfinished turns tied to that worker and reports the failure. On screen lock or stop, Sonlo synchronously releases PTT and mutes audio first, invalidates late converted chunks, and then cancels or terminates the worker asynchronously (`F2`, `SC3`).

### Scope

- **Audience.** macOS Sonlo users (and developers testing via `sonlo-cli`) on Apple Silicon Macs who want translated meeting speech rendered in their own voice.
- **Smallest usable outcome (Stage 1, M1).** Decoupled streaming conversion stage, manifest-verified out-of-process X-VC worker, `160 ms` and `200 ms` step tiers, zero-drift short-turn and tail draining, single-turn fault isolation, screen-lock synchronous muting, and passing replay plus live `LivePrompt` meeting verification via `sonlo-cli`.
- **Included features by stage.**
  - Stage 1 (M1): `F1` (Local X-VC runtime discovery and verification) and `F2` (Real-time streaming personal voice conversion and fault isolation).
  - Stage 2 (M2): `F3` (Local encrypted voice profile lifecycle) and `F4` (Engine capability negotiation and async session preparation).
  - Stage 3 (M3): `F5` (macOS personal voice selection, safe preview, and recovery UI).
- **Relationship to existing contracts.** Supersedes only the local voice conversion deferral item in `doc/macos-ui-redesign/product-design.md` once Stage 3 lands. Preserves all other rules in `doc/macos-ui-redesign/product-design.md`, `doc/offline-voice/product-design.md`, and `doc/engine-ipc/product-design.md`.
- **Deferred items and non-goals.**
  - Defer in-app model-pack downloader UI (download progress, resume, mirror management) until after Stage 3.
  - Do not bundle PyTorch or model weights inside `Sonlo.app`.
  - Do not support personal voice conversion on the `live-translate` pipeline (prior live evaluation showed high misrecognition).
  - Do not perform cloud voice cloning or upload reference recordings to external services.
  - Do not run in-process Rust or CoreML neural inference in v1.
  - Do not auto-switch voices mid-sentence or auto-enable raw microphone passthrough on conversion failure.

### Assumptions and limits

- **Confirmed user decisions.**
  - Delivery plan: unified three-stage contract, implement and verify Stage 1 (M1) first, report Stage 1 results, then proceed to Stage 2 (M2) and Stage 3 (M3).
  - Runtime distribution: independent local data directory (`~/Library/Application Support/Sonlo/xvc/`, with explicit CLI and development path override) checked by manifest and SHA256; not bundled in `Sonlo.app`; in-app downloader UI deferred past v1.
  - Step tiers: support both `160 ms` (low latency, default) and `200 ms` (steady); on overload, stop only the affected turn and prompt the user to switch to `200 ms` or default voice without mid-sentence voice switching or raw microphone passthrough.
- **Proposed defaults requiring confirmation.**
  - Proposed default (TBD): delete the temporary reference recording immediately after extracting the local voice profile, requiring re-recording if a future model version is incompatible. Reason: minimizes stored raw biometric audio on disk while keeping profile extraction reproducible by the user.
  - Proposed default (TBD): require 20 s to 30 s inclusive of single-speaker reference audio and extract one clean 10 s segment for profile creation. Reason: matches the prior X-VC architecture guideline and avoids short noisy clips.
  - Proposed default (TBD): cap buffered unprocessed audio per turn at 3,500 ms inclusive (reject or trip turn overload above 3,500 ms). Reason: accommodates the measured 1,200 ms to 1,520 ms `LivePrompt` initial burst lead with headroom while preventing unbounded latency growth.
  - Proposed default (TBD): set the single conversion step watchdog timeout to 700 ms (steps strictly below 700 ms pass; 700 ms or longer fail the turn) and trip sustained-overload protection when queued audio exceeds 2,500 ms while 3 consecutive steps each exceed the active step duration (`> 160 ms` or `> 200 ms`). Reason: isolates wedged or heavily contended GPU steps without falsely failing normal burst arrival.
  - Proposed default (TBD): consider worker warm-up converged after 3 consecutive warm-up steps each complete below the active step duration, and fail session preparation if startup plus warm-up reaches 30 s. Reason: prior measurements showed 3 fixed warm-up steps were insufficient because early steps still jittered.
  - Proposed default (TBD): reject local profile creation, extraction, deletion of the active profile, and local voice preview while a translation session is active. Reason: avoids loading a second ~7.3 GiB model instance or contending with live meeting GPU inference.
- **Riskiest assumption and validation plan.** On macOS under real meeting load with screen sharing enabled, `160 ms` step execution on Apple Silicon MPS had only ~24% latency margin in prior tests (131.1 ms P95) and rose to 155 ms to 165 ms under concurrent GPU load. Validate during Stage 1 with synthetic burst and contention replay tests plus a 30-minute real `LivePrompt` meeting run with screen sharing enabled, measuring P50, P95, queue depth, underruns, and peak memory for both `160 ms` and `200 ms`.

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Pre-ship | Normal sessions without personal voice start zero X-VC workers and require zero local model files. Personal voice sessions reject missing, tampered, or incompatible runtimes before launch and pass zero API keys to the worker. | Automated offline Rust and Python unit and integration tests plus environment and pipe inspection. |
| SC2 | Pre-ship | All 9 representative `LivePrompt` burst, short-utterance (`< 240 ms`), pause, and long-monologue traces complete with zero sample drift. Single-turn timeout or overload cancels only the affected turn without clearing other valid turns or switching voices mid-sentence. | Automated deterministic replay test suite plus live `sonlo-cli` verification against `models/gemini-4-live`. |
| SC3 | Pre-ship | Screen lock and session stop release PTT and mute audio synchronously before asynchronous worker teardown, and late worker frames cannot play. A wedged or crashed worker is terminated within its teardown bound and cancels only dependent unfinished turns. | Automated runtime state-machine, fault-injection, and subprocess kill tests. |
| SC4 | Pre-ship | Voice profiles are encrypted at rest with a Keychain-stored key, plain settings hold only profile ID and version, temporary recordings follow the confirmed retention rule, and active-session exclusivity blocks concurrent extraction or preview. | Automated storage, secret-redaction, Keychain mock, and concurrency integration tests plus `scripts/check-architecture.py`. |
| SC5 | Pre-ship | Engine `hello` handshake rejects incompatible engines before sending secrets, session startup enters non-blocking `Preparing` state until warm-up converges, and `speechConfig` stays unset when personal voice is active. | Automated `sonlo-ffi` and `sonlo-engine` IPC integration tests plus `scripts/check-architecture.py`. |
| SC6 | Pre-ship | macOS **音色选择** manages local personal voices without an API key, routes preview audio strictly to headphones or speakers (never `Sonlo Virtual Mic`), honors PTT-hold locks and minimum `700x460 pt` layout, and passes a 30-minute live meeting validation with screen sharing. | Automated `swift test`, `./apps/macos/build.sh --smoke-only`, `./scripts/lint.sh`, and live macOS meeting validation report. |

## Requirements

### Feature 1: Local X-VC runtime discovery and verification

#### User story

> To use local personal voice safely without bloating Sonlo or leaking credentials,
> as a Sonlo user,
> I want Sonlo to verify an optional local X-VC runtime directory before starting conversion and leave non-personal-voice sessions untouched.

- **Related success criteria.** `SC1`
- **Boundaries and dependencies.** Applies to Stage 1 (`sonlo-runtime` and `sonlo-cli`) and carries into Stage 2 (`sonlo-engine`) and Stage 3 (`apps/macos`).

#### Rules

- **F1-AC1.** When personal voice is not selected, Sonlo starts zero X-VC worker processes and performs zero X-VC runtime file checks.
- **F1-AC2.** When personal voice is selected, Sonlo resolves the X-VC runtime from an explicit CLI or development override path if provided, and otherwise from `~/Library/Application Support/Sonlo/xvc/`. Before launching the worker, Sonlo verifies that the manifest exists, matches the supported schema and model version, and every listed file matches its SHA256 digest. Any missing file, unreadable manifest, version mismatch, or digest mismatch blocks launch and returns a structured setup error.
- **F1-AC3.** When launching the local X-VC worker, Sonlo clears inherited process environment variables except an explicit minimal allowlist required to run the local interpreter and passes zero API keys, zero session secrets, and zero unrelated file handles.

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F1-E1: Default voice skips runtime | F1-AC1 | Personal voice disabled; X-VC runtime directory does not exist | User starts a translation session | Session starts normally with zero X-VC checks and zero worker processes. |
| F1-E2: Valid runtime passes verification | F1-AC2 | Valid manifest and files with matching SHA256 digests at default or override path | Personal voice session starts | Verification succeeds and the worker launches. |
| F1-E3: Tampered weight file rejected | F1-AC2 | One listed weight file has a 1-byte modification | Personal voice session starts | Launch fails before worker execution with a checksum mismatch error; session does not start. |
| F1-E4: Missing or incompatible manifest rejected | F1-AC2 | Manifest missing or declares an unsupported schema version | Personal voice session starts | Launch fails before worker execution with a runtime setup or version error. |
| F1-E5: Worker environment strips secrets | F1-AC3 | Parent environment contains `GEMINI_API_KEY` and arbitrary custom variables | Worker process launches | Worker environment omits `GEMINI_API_KEY` and unlisted variables; only allowlisted runtime variables exist. |

---

### Feature 2: Real-time streaming personal voice conversion and fault isolation

#### User story

> To speak naturally in live multilingual meetings using my own voice even when translation bursts arrive or GPU load spikes,
> as a meeting speaker,
> I want streaming voice conversion to absorb live bursts, flush short utterances cleanly, and isolate turn faults without breaking other turns or muting safety.

- **Related success criteria.** `SC2`, `SC3`
- **Boundaries and dependencies.** Applies to `LivePrompt` 24 kHz mono PCM output. Never falls back to raw microphone passthrough.

#### Rules

- **F2-AC1.** Streaming conversion supports two selectable step tiers: `160 ms` (default) and `200 ms`. Input submission for a turn is non-blocking and buffers incoming 24 kHz PCM bursts up to a per-turn unprocessed audio cap of `<= 3,500 ms` (Proposed default (TBD): 3,500 ms). Submitting audio that would push a turn's buffered duration `> 3,500 ms` trips turn overload immediately instead of blocking the session loop.
- **F2-AC2.** Conversion runs one step at a time per scheduled turn with a per-step watchdog limit of `< 700 ms` (Proposed default (TBD): 700 ms). If a single step reaches `>= 700 ms`, or if buffered audio exceeds `2,500 ms` while 3 consecutive steps each exceed the active step duration (`> 160 ms` for the `160 ms` tier, `> 200 ms` for the `200 ms` tier) (Proposed default (TBD): 2,500 ms and 3 consecutive steps), Sonlo faults that turn.
- **F2-AC3.** When a turn finishes (including turns shorter than 240 ms), Sonlo flushes remaining buffered input by padding to a valid step, trimming output to the exact input sample count (0 sample drift), draining resampler state, and completing the turn only after the final converted chunk enters the ordered playback queue.
- **F2-AC4.** A single-turn timeout or overload cancels only that turn's unplayed output, stops emitting further chunks for that turn, keeps all other active or queued turns intact, and emits a structured turn-fault notice recommending the `200 ms` tier or **默认音色**. Sonlo never switches voices mid-sentence and never outputs raw microphone audio on a conversion fault.
- **F2-AC5.** If the shared worker exits unexpectedly or fails a fatal protocol frame check, Sonlo cancels all unfinished turns tied to that worker instance, emits a worker-failure notice, and refuses late output from that worker.
- **F2-AC6.** On `ScreenLock` or session stop, Sonlo synchronously releases PTT, mutes capture, invalidates all active and draining voice turns, and clears queued playback before asynchronously cancelling and terminating the worker. Any converted audio arriving after invalidation is discarded.

#### Conversion turn state transitions

| Current state | Trigger event | Guard condition | Next state | Observable outcome |
| ------------- | ------------- | --------------- | ---------- | ------------------ |
| `Idle` | First 24 kHz PCM packet arrives | Buffered audio `<= 3,500 ms` | `Buffering` | Packet accepted without blocking session loop. |
| `Buffering` | Buffered audio reaches first-window threshold (`>= 240 ms`) | Turn not cancelled | `Streaming` | Worker runs first conversion step and emits converted PCM. |
| `Buffering` | `TurnComplete` arrives before `240 ms` | Input samples `> 0` | `Draining` | Worker pads, converts, trims to exact input sample count, and emits final chunk. |
| `Streaming` | Next step completes within watchdog (`< 700 ms`) | No sustained overload | `Streaming` | Converted PCM enters ordered turn playback queue. |
| `Streaming` | `TurnComplete` arrives | Turn healthy | `Draining` | Remaining audio pads, converts, trims to 0 drift, and flushes resampler. |
| `Draining` | Final chunk enqueued | Turn not cancelled | `Completed` | Turn marked complete in playback order. |
| `Buffering` or `Streaming` or `Draining` | Buffer exceeds `3,500 ms`, step reaches `>= 700 ms`, or sustained overload trips | Single-turn fault | `Faulted` | Only this turn's unplayed audio cancels; other turns continue; overload notice emitted. |
| `Buffering` or `Streaming` or `Draining` | Worker exits, protocol fails, or `ScreenLock` or stop arrives | Shared teardown or safety event | `Cancelled` | Synchronous mute and queue clear (on safety event); dependent turns invalidated; late chunks ignored. |

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F2-E1: Initial Live burst accepted | F2-AC1 | `160 ms` tier active; burst arrives totaling `1,520 ms` with max packet `560 ms` | Packets submitted in sequence | All packets buffer without blocking; buffered duration stays `<= 3,500 ms`; turn converts and plays cleanly. |
| F2-E2: Buffer cap boundary accepted and rejected | F2-AC1 | Turn holds `3,500 ms` buffered audio vs turn receiving an additional `10 ms` (`3,510 ms`) | Packets submitted | `3,500 ms` stays healthy; `3,510 ms` trips turn overload immediately without blocking the session. |
| F2-E3: Step watchdog boundary | F2-AC2 | One step completes in `699 ms` vs one step stalls to `700 ms` | Step timer checked | `699 ms` succeeds; `700 ms` faults only that turn. |
| F2-E4: Short utterance zero-drift flush | F2-AC3 | Turn receives `180 ms` (`4,320` samples at 24 kHz) then `TurnComplete` | Turn finishes | Output contains exactly `4,320` samples (`0` sample drift) and completes in playback order. |
| F2-E5: Single-turn fault preserves neighboring turn | F2-AC4 | Turn 1 and Turn 2 queued; Turn 1 trips overload | Overload occurs on Turn 1 | Turn 1 unplayed audio cancels and Turn 1 stops; Turn 2 continues converting and plays normally; no raw mic audio plays. |
| F2-E6: Screen lock synchronous mute with wedged worker | F2-AC6 | Worker hangs mid-step while Turn 1 is active | `ScreenLock` triggers | PTT releases, capture mutes, and playback clears immediately before worker kill finishes; any late chunk from the worker is discarded. |
| F2-E7: Sustained overload boundary | F2-AC2 | `160 ms` tier active; queued audio at `2,510 ms`; 2 consecutive steps take `170 ms` then 3rd takes `150 ms` vs 3rd takes `170 ms` | Step timings evaluated | First case stays healthy; second case trips overload for that turn only. |
| F2-E8: Unexpected worker crash cancels dependent turns | F2-AC5 | Turn 1 and Turn 2 depend on the shared worker | Worker exits mid-stream and a stale buffered frame arrives | Both unfinished turns cancel, a worker-failure notice is emitted, no mid-sentence voice switch occurs, and stale frames are discarded. |

---

### Feature 3: Local encrypted voice profile lifecycle

#### User story

> To create and manage my personal voice locally without exposing biometric recordings,
> as a Sonlo user,
> I want explicit authorization, recording quality checks, encrypted local storage, and clean deletion.

- **Related success criteria.** `SC4`
- **Boundaries and dependencies.** Stage 2 (`sonlo-runtime` and `sonlo-ffi` storage and task orchestration). Uses macOS Keychain for the master encryption key.

#### Rules

- **F3-AC1.** Profile creation requires an explicit user confirmation that the voice belongs to the user or is explicitly authorized for this use. Without confirmation, recording and extraction cannot proceed.
- **F3-AC2.** Reference recording accepts single-speaker audio between `20 s` and `30 s` inclusive (Proposed default (TBD): 20 s to 30 s). Recordings shorter than `20 s`, longer than `30 s`, or failing quality checks (excessive background noise, audio clipping, insufficient active speech, or overlapping speakers) are rejected with a specific reason telling the user why to re-record.
- **F3-AC3.** From a passing recording, Sonlo selects one clean `10 s` segment (Proposed default (TBD): 10 s), extracts speaker features locally, and writes the profile encrypted with authenticated encryption (AEAD) using a master key stored only in macOS Keychain. Plain preferences store only the profile ID and profile format version.
- **F3-AC4.** Immediately after feature extraction succeeds (or fails or cancels), Sonlo deletes the temporary raw reference recording from disk (Proposed default (TBD): immediate deletion after extraction).
- **F3-AC5.** Deleting a voice profile removes its encrypted files and cached artifacts, clears any active selection referencing that profile (reverting to **默认音色** for future sessions), and prevents future sessions from loading it.
- **F3-AC6.** Profile creation, feature extraction, local voice preview, and deletion of the active profile are rejected while a translation session is running or preparing (Proposed default (TBD): mutually exclusive with active sessions).

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F3-E1: Consent gate blocks unconfirmed capture | F3-AC1 | Consent checkbox unchecked | User triggers recording or extraction | Action is blocked; no recording or profile is created. |
| F3-E2: Duration boundary accepted and rejected | F3-AC2 | Clean single-speaker clips of `19.9 s`, `20.0 s`, `30.0 s`, and `30.1 s` | Quality check runs | `20.0 s` and `30.0 s` pass; `19.9 s` and `30.1 s` are rejected with a duration reason and no profile is saved. |
| F3-E3: Clipping or silence rejected | F3-AC2 | `24 s` recording containing heavy clipping or mostly silence | Quality check runs | Rejected with the specific defect reason; existing profiles stay unchanged. |
| F3-E4: Encrypted at rest and raw audio removed | F3-AC3, F3-AC4 | Valid `25 s` recording passes quality check | Extraction completes | Encrypted profile file is written; key exists only in Keychain; plain config contains only profile ID and version; temporary WAV file no longer exists on disk. |
| F3-E5: Delete selected profile | F3-AC5 | Profile `p1` is selected; no session running | User deletes `p1` | Encrypted profile files are deleted; selected voice reverts to **默认音色**; starting a session with `p1` fails cleanly. |
| F3-E6: Active session blocks profile extraction | F3-AC6 | Translation session is `Ready` or `Preparing` | User invokes profile extraction or local preview | Request is rejected with an active-session-busy error; active meeting audio is unaffected. |

---

### Feature 4: Engine capability negotiation and async session preparation

#### User story

> To start a personal-voice session reliably without hanging the app or sending keys to an incompatible helper,
> as a macOS Sonlo user,
> I want the local engine to negotiate personal-voice support upfront and warm up the worker asynchronously while keeping stop and lock responsive.

- **Related success criteria.** `SC3`, `SC4`, `SC5`
- **Boundaries and dependencies.** Extends `doc/engine-ipc/product-design.md`. Stage 2.

#### Rules

- **F4-AC1.** During the `hello` handshake, `sonlo-engine` advertises a `personal_voice` capability. If personal voice is requested and the peer lacks `personal_voice`, the client rejects launch before sending any API key or profile decryption key and tells the user to update or reinstall a matching app bundle.
- **F4-AC2.** When starting a session with a personal voice profile, the client passes the profile ID, profile version, step tier, and decryption key via zeroized secret handling, and omits Gemini `speechConfig` (sending no prebuilt voice name to Gemini while keeping any previously saved prebuilt voice in app settings for switching back).
- **F4-AC3.** Upon accepting a personal-voice `Start` command, `sonlo-engine` acknowledges launch immediately and enters `PreparingVoice` while verifying the runtime, loading the profile, and warming up the worker until 3 consecutive warm-up steps finish below the active step duration (`< 160 ms` or `< 200 ms`), with an overall preparation limit of `< 30 s` (Proposed default (TBD): 3 consecutive steps and 30 s timeout). During `PreparingVoice`, personal-voice speaking stays disabled, and `Stop` or `ScreenLock` cancels preparation immediately.
- **F4-AC4.** If preparation succeeds, the session transitions to `Ready`. If runtime verification, profile decryption, version compatibility, or warm-up fails (or reaches `>= 30 s`), `sonlo-engine` tears down the worker and emits a structured preparation error so the user can retry or switch to **默认音色**.

#### Session preparation state transitions

| Current state | Trigger event | Guard condition | Next state | Observable outcome |
| ------------- | ------------- | --------------- | ---------- | ------------------ |
| `Stopped` | User starts session with personal voice | Handshake pending | `CheckingCapability` | `hello` checked before any key leaves client. |
| `CheckingCapability` | `hello` includes `personal_voice` | Version matches | `PreparingVoice` | Engine acknowledges start; UI displays `准备中`; PTT speech remains disabled. |
| `CheckingCapability` | `hello` omits `personal_voice` or fails | Incompatible peer | `Stopped` | Zero keys sent; incompatibility notice shown. |
| `PreparingVoice` | Runtime check, profile load, and warm-up converge | Elapsed `< 30 s` | `Ready` | Session opens live translation with personal voice enabled. |
| `PreparingVoice` | Check fails, profile incompatible, or elapsed `>= 30 s` | Any failure | `PreparationFailed` | Worker terminated; error offers retry or switch to **默认音色**. |
| `PreparingVoice` | `Stop` or `ScreenLock` arrives | Any | `Stopping` then `Stopped` | Launch cancelled immediately without waiting for GPU warm-up. |

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F4-E1: Older engine rejected without leaking keys | F4-AC1 | Helper responds to `hello` without `personal_voice` | User starts personal-voice session | Launch stops before `Start` is sent; zero API keys or profile keys cross the pipe; incompatibility error shown. |
| F4-E2: Personal voice keeps Gemini speechConfig unset | F4-AC2 | Saved Gemini preset was `Kore`; user selects personal voice `p1` | Session starts | Live setup omits `speechConfig`; saved `Kore` remains available when user switches back to Gemini presets. |
| F4-E3: Warm-up convergence boundary | F4-AC3, F4-AC4 | Warm-up finishes 3 consecutive steps `< 160 ms` at `29.9 s` vs hits `30.0 s` without converging | Preparation runs | `29.9 s` transitions to `Ready`; `30.0 s` fails cleanly, terminates the worker, and shows retry or default-voice actions. |
| F4-E4: Screen lock during preparation | F4-AC3 | Session is in `PreparingVoice` while model loads | `ScreenLock` arrives | Preparation aborts immediately, worker terminates, and session returns to `Stopped`. |

---

### Feature 5: macOS personal voice selection, safe preview, and recovery UI

#### User story

> To create, compare, select, and troubleshoot my personal voice inside Settings without risking accidental broadcast into a meeting,
> as a macOS Sonlo user,
> I want one unified voice picker with an offline-capable personal voice list, headphone-only preview, and clear recovery actions.

- **Related success criteria.** `SC5`, `SC6`
- **Boundaries and dependencies.** Stage 3. Preserves `700x460 pt` minimum Settings layout width, Light and Dark appearance support, VoiceOver labels, and PTT-hold lock rules in `doc/macos-ui-redesign/product-design.md`.

#### Rules

- **F5-AC1.** On **音色选择**, the user picks exactly one voice across **默认音色**, Gemini preset voices, and **我的音色**. Internally, Sonlo preserves the selected Gemini preset separately from the selected personal voice profile ID and version. Switching voice while PTT is held is blocked; switching voice during an active idle session saves immediately and takes effect at the next session start.
- **F5-AC2.** **我的音色** appears as an independent local section on **音色选择** that lets the user create, preview, select, or delete local profiles even when no Google API key is configured.
- **F5-AC3.** Built-in multilingual sample comparison (original translated voice vs personal-voice converted output) routes audio strictly to the user's headphones or system speakers and never writes to `Sonlo Virtual Mic`. Preview is blocked while PTT is held or while a translation session is active, and stops immediately on page exit, window close, voice switch, PTT press, or safety events (`ScreenLock`, sleep, quit).
- **F5-AC4.** **音色选择** displays clear step-tier selection (`160 ms` 低延迟 default, `200 ms` 稳态), distinguishes **已选择**, **准备中**, **已就绪**, and **故障** states, and provides direct recovery actions when the local X-VC runtime is missing, warm-up fails, or GPU overload occurs (**重试**, **切换至 200 ms 稳态档**, **改用默认音色**).
- **F5-AC5.** All new controls fit cleanly without clipping or horizontal overflow at both default (`820x600 pt`) and minimum (`700x460 pt`) Settings window sizes and expose descriptive Chinese accessibility labels for VoiceOver.

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F5-E1: Manage personal voice without Google key | F5-AC2 | No Google API key saved; valid local X-VC runtime present | User opens **音色选择** | Gemini catalog section shows **前往模型**, while **我的音色** allows creating, previewing, selecting, and deleting a local profile. |
| F5-E2: Safe preview never hits virtual mic | F5-AC3 | Profile `p1` ready; `Sonlo Virtual Mic` installed and active in system devices | User plays comparison preview | Audio plays only on headphones or speakers; `Sonlo Virtual Mic` receives zero frames. |
| F5-E3: Preview stops on safety or PTT event | F5-AC3 | Personal voice sample is playing | User presses PTT, closes Settings, or locks screen | Preview stops immediately; late preview audio is discarded. |
| F5-E4: Voice switch during active session vs PTT hold | F5-AC1 | Session running with **默认音色** | User tries selecting `p1` while holding PTT, then releases PTT and selects `p1` | First attempt keeps **默认音色**; second attempt saves `p1` without interrupting the current session and applies `p1` on the next session start. |
| F5-E5: Overload and missing-runtime recovery | F5-AC4 | Runtime missing, or live session reports `160 ms` GPU overload | User views status banner | Missing runtime explains local setup path and offers **改用默认音色**; overload offers **切换至 200 ms 稳态档** and **改用默认音色**. |
| F5-E6: Minimum width layout check | F5-AC5 | **音色选择** open with **我的音色**, step-tier picker, and status notice | Window resized to `700x460 pt` in Light and Dark modes | All labels, step-tier controls, and action buttons remain readable without clipping or overlap, and VoiceOver announces each control in Chinese. |
