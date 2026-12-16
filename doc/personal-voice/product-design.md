# Product design: Local personal voice conversion (X-VC)

- Status: Draft
- Mode: Builder
- Date: 2026-12-16
- Phase: Stage 3 of 3, macOS UI revision

本次草案只重开 F5 和 SC6 的界面验收。F1 至 F4、SC1 至 SC5 仍以 `ccadeeb` 的已确认约定为准。[查看音色选择界面稿](voice-settings.html)。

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

假设用户平时用 Kore 开会，今天想先听听自己的日语译音。在 `634d5fc`，录制成功会直接改掉下次会话的选择。用户要先换回 Kore，才能保留原来的选择。若会议偏好另选了预设，全局勾选也不能说明下一场实际会用哪个声音。

**Evidence.** [现有录制与会话测试](../../apps/macos/Tests/SonloMacTests/PersonalVoiceTests.swift)覆盖录完即选、个人音色使用 Gemini Live，以及指定会议预设的一次性覆盖。[现有面板](../../apps/macos/Sources/SonloMacCore/UI/Settings/PersonalVoiceSection.swift)用编号和版本区分录音，试听对象取记住的档案或第一条。用户已选定先试听再决定是否使用的方向。Inference: 用户可能误以为刚试听的声音就是会议里别人会听到的声音，尚无用户实测。

#### Original streaming constraints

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

在原有**音色选择**页保留一个全局勾选。录制成功后，在同一弹窗内为音色命名，对比转换前后的样音。点**仅保存**保留原勾选，点**使用此音色**改选新音色。两者都返回列表。会话中改选时，页面同时显示本次实际声音和下次启动的声音。代价是首次录制后要多点一次。

#### Original integration stages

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

本次仅调整 macOS **音色选择**页和录制弹窗。保留设置侧栏、共享的默认模型、会议偏好及菜单栏当前配置。移除录完即选、未选个人音色时的档位选择器、列表中的技术版本和直接删除按钮。沿用全部验收编号。支持新音色命名和已有音色重命名。暂不做导入录音、按应用绑定某个个人档案或下载组件。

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

- 已确认的界面方向为重排现有页、三类音色共用一个勾选、在录制弹窗内对比，再选**仅保存**或**使用此音色**，并区分本次和下次会话。
- 用户确认用自定义名称区分个人音色。草案把重命名和删除放入更多菜单。最大的不确定性是用户能否区分已保存的选择和单次会议覆盖。按 F5-E10 与 F5-E11，让用户在启动前说出下一场和再下一场的声音，核对实际配置。

- Proposed default (TBD): 为新音色和旧版无名音色预填可修改的“我的音色 1”等名称。去掉首尾空白后，名称不能为空，也不能与其他个人音色完全相同。允许沿用预填名称，避免强制命名打断试听。结果页按 Esc 保留已生成的音色和预填名称，放弃未提交的改名。

- **Confirmed user decisions.**
  - Delivery plan: unified three-stage contract, implement and verify Stage 1 (M1) first, report Stage 1 results, then proceed to Stage 2 (M2) and Stage 3 (M3).
  - Runtime distribution: independent local data directory (`~/Library/Application Support/Sonlo/xvc/`, with explicit CLI and development path override) checked by manifest and SHA256; not bundled in `Sonlo.app`; in-app downloader UI deferred past v1.
  - Step tiers: support both `160 ms` (low latency, default) and `200 ms` (steady); on overload, stop only the affected turn and prompt the user to switch to `200 ms` or default voice without mid-sentence voice switching or raw microphone passthrough.
  - Raw reference recording retention: delete the temporary reference recording immediately after extracting the local voice profile (or on extraction failure or cancellation), requiring re-recording if a future model version is incompatible.
  - Reference recording and clip bounds: require 20 s to 30 s inclusive of single-speaker reference audio and extract one clean 10 s segment for profile creation.
  - Per-turn buffered unprocessed audio cap: cap buffered unprocessed audio per turn at 3,500 ms inclusive (trip turn overload immediately above 3,500 ms).
  - Single-step watchdog and sustained overload: set single conversion step watchdog to `< 700 ms` (`>= 700 ms` faults the turn) and trip sustained-overload protection when buffered audio exceeds `2,500 ms` while `3` consecutive steps each exceed the active step duration (`> 160 ms` or `> 200 ms`).
  - Worker warm-up convergence and preparation timeout: consider warm-up converged after `3` consecutive warm-up steps each finish below the active step duration, and fail session preparation if startup plus warm-up reaches `30 s`.
  - Active-session exclusivity: reject local profile creation, extraction, deletion of the active profile, and local voice preview while a translation session is preparing or running.
- **Riskiest assumption and validation plan.** On macOS under real meeting load with screen sharing enabled, `160 ms` step execution on Apple Silicon MPS had only ~24% latency margin in prior tests (131.1 ms P95) and rose to 155 ms to 165 ms under concurrent GPU load. Validate during Stage 1 with synthetic burst and contention replay tests plus a 30-minute real `LivePrompt` meeting run with screen sharing enabled, measuring P50, P95, queue depth, underruns, and peak memory for both `160 ms` and `200 ms`.

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| -- | ------------ | ---------------------------------- | ------------------------------ |
| SC1 | Pre-ship | Normal sessions without personal voice start zero X-VC workers and require zero local model files. Personal voice sessions reject missing, tampered, or incompatible runtimes before launch and pass zero API keys to the worker. | Automated offline Rust and Python unit and integration tests plus environment and pipe inspection. |
| SC2 | Pre-ship | All 9 representative `LivePrompt` burst, short-utterance (`< 240 ms`), pause, and long-monologue traces complete with zero sample drift. Single-turn timeout or overload cancels only the affected turn without clearing other valid turns or switching voices mid-sentence. | Automated deterministic replay test suite plus live `sonlo-cli` verification against `models/gemini-4-live`. |
| SC3 | Pre-ship | Screen lock and session stop release PTT and mute audio synchronously before asynchronous worker teardown, and late worker frames cannot play. A wedged or crashed worker is terminated within its teardown bound and cancels only dependent unfinished turns. | Automated runtime state-machine, fault-injection, and subprocess kill tests. |
| SC4 | Pre-ship | Voice profiles are encrypted at rest with a Keychain-stored key, plain settings hold only profile ID and version, temporary recordings follow the confirmed retention rule, and active-session exclusivity blocks concurrent extraction or preview. | Automated storage, secret-redaction, Keychain mock, and concurrency integration tests plus `scripts/check-architecture.py`. |
| SC5 | Pre-ship | Engine `hello` handshake rejects incompatible engines before sending secrets, session startup enters non-blocking `Preparing` state until warm-up converges, and `speechConfig` stays unset when personal voice is active. | Automated `sonlo-ffi` and `sonlo-engine` IPC integration tests plus `scripts/check-architecture.py`. |
| SC6 | Pre-ship | macOS **音色选择** manages local personal voices without an API key, routes preview audio strictly to headphones or speakers (never `Sonlo Virtual Mic`), honors PTT-hold locks and minimum `700x460 pt` layout, preserves custom names across relaunch and the previous choice until explicit selection, shows the effective voice for each launch, and passes a 30-minute live meeting validation with screen sharing. | Automated `swift test`, `./apps/macos/build.sh --smoke-only`, `./scripts/lint.sh`, and live macOS meeting validation report. |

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

- **F2-AC1.** Streaming conversion supports two selectable step tiers: `160 ms` (default) and `200 ms`. Input submission for a turn is non-blocking and buffers incoming 24 kHz PCM bursts up to a per-turn unprocessed audio cap of `<= 3,500 ms`. Submitting audio that would push a turn's buffered duration `> 3,500 ms` trips turn overload immediately instead of blocking the session loop.
- **F2-AC2.** Conversion runs one step at a time per scheduled turn with a per-step watchdog limit of `< 700 ms`. If a single step reaches `>= 700 ms`, or if buffered audio exceeds `2,500 ms` while 3 consecutive steps each exceed the active step duration (`> 160 ms` for the `160 ms` tier, `> 200 ms` for the `200 ms` tier), Sonlo faults that turn.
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
- **F3-AC2.** Reference recording accepts single-speaker audio between `20 s` and `30 s` inclusive. Recordings shorter than `20 s`, longer than `30 s`, or failing quality checks (excessive background noise, audio clipping, insufficient active speech, or overlapping speakers) are rejected with a specific reason telling the user why to re-record.
- **F3-AC3.** From a passing recording, Sonlo selects one clean `10 s` segment, extracts speaker features locally, and writes the profile encrypted with authenticated encryption (AEAD) using a master key stored only in macOS Keychain. Plain preferences store only the profile ID and profile format version.
- **F3-AC4.** Immediately after feature extraction succeeds (or fails or cancels), Sonlo deletes the temporary raw reference recording from disk.
- **F3-AC5.** Deleting a voice profile removes its encrypted files and cached artifacts, clears any active selection referencing that profile (reverting to **默认音色** for future sessions), and prevents future sessions from loading it.
- **F3-AC6.** Profile creation, feature extraction, local voice preview, and deletion of the active profile are rejected while a translation session is running or preparing.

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
- **F4-AC3.** Upon accepting a personal-voice `Start` command, `sonlo-engine` acknowledges launch immediately and enters `PreparingVoice` while verifying the runtime, loading the profile, and warming up the worker until 3 consecutive warm-up steps finish below the active step duration (`< 160 ms` or `< 200 ms`), with an overall preparation limit of `< 30 s`. During `PreparingVoice`, personal-voice speaking stays disabled, and `Stop` or `ScreenLock` cancels preparation immediately.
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
> I want one shared voice list, local comparison on headphones or speakers, and a clear choice before the next meeting.

- **Related success criteria.** `SC5`, `SC6`
- **Boundaries and dependencies.** Stage 3. Preserves `700x460 pt` minimum Settings layout width, Light and Dark appearance support, VoiceOver labels, and PTT-hold lock rules in `doc/macos-ui-redesign/product-design.md`.

#### How it works

1. 打开**设置 → 音色选择**。先看默认翻译模型和折叠的会议偏好。列表首行始终是**默认音色**。如已选 Gemini 预设，将它移到第二行。接着是**我的音色**和其余 **Gemini 预设**。全页只有一个勾。见 F5-AC1、SC6。
2. 点**录制我的音色**。先检查本地组件。通过后再进入授权和录制。没有 Google 密钥也能完成这些步骤。见 F5-AC2、F5-AC6、SC6。
3. 录完后，弹窗从录制切到**听听你的译音**。在**音色名称**里输入“工作会议”。选英语、日语或中文，对比同一句内置样音的**转换前**与**转换后**。点**仅保存**或**使用此音色**后回到列表。见 F5-AC3、F5-AC7、F5-AC11、SC6。
4. 启动前核对会议偏好。实际使用个人音色时，Sonlo 用 Gemini Live 翻译，再在本机转换音色。等到**已就绪**再按住说话键。见 F5-AC8、SC5、SC6。
5. 如果一句话转换中断，按提示分段重说。切换档位或音色时，先确认下次启动将使用的配置。见 F5-AC4、F5-AC9、SC6。

#### Rules

- **F5-AC1.** On **音色选择**, the user picks exactly one voice across **默认音色**, Gemini preset voices, and **我的音色**. Internally, Sonlo preserves the selected Gemini preset separately from the selected personal voice profile ID and version. Switching voice while PTT is held is blocked; switching voice during an active idle session saves immediately and takes effect at the next session start.
- **F5-AC2.** **我的音色** appears as an independent local section on **音色选择** that lets the user create, preview, select, or delete local profiles even when no Google API key is configured.
- **F5-AC3.** Built-in multilingual sample comparison (original translated voice vs personal-voice converted output) routes audio strictly to the user's headphones or system speakers and never writes to `Sonlo Virtual Mic`. Preview is blocked while PTT is held or while a translation session is active, and stops immediately on page exit, window close, voice switch, PTT press, or safety events (`ScreenLock`, sleep, quit).
- **F5-AC4.** **音色选择** displays clear step-tier selection (`160 ms` 低延迟 default, `200 ms` 稳态), distinguishes **已选择**, **准备中**, **已就绪**, and **故障** states, and provides direct recovery actions when the local X-VC runtime is missing, warm-up fails, or GPU overload occurs (**重试**, **切换至 200 ms 稳态档**, **改用默认音色**).
- **F5-AC5.** All new controls fit cleanly without clipping or horizontal overflow at both default (`820x600 pt`) and minimum (`700x460 pt`) Settings window sizes and expose descriptive Chinese accessibility labels for VoiceOver.
- **F5-AC6.** 仅浏览默认或预设音色时，不启动 X-VC 检查。主动使用个人音色工具只授权本次本地操作，不改变会议选择。读取本地档案列表与检查组件分开。用户主动录制、对比、选用个人音色或重新检查时，才检查所需组件。组件缺失或校验失败时，在**我的音色**内给出原因、实际目录、**复制路径**和**重新检查**。禁止开始录制或转换，也不弹麦克风授权。已有档案和全局勾选保持不变。启动会话仍按 F1 独立校验。
- **F5-AC7.** 按 F3 授权和录制。提供可选朗读稿、计时和 20 秒标记。录满 20 秒可点**完成录制**，到 30 秒自动结束。提取成功后保存档案，保留原勾选。在原弹窗内切到对比页。首次试听和返回列表遵循下表。已有档案可从对应行重新对比，点名称即可选用。选中后在个人区显示档位。档位数值表示处理步长，不承诺端到端延迟。
- **F5-AC8.** 将模型选择器标为**默认翻译模型**，保留主动改模型的原有重启规则。选用个人音色前说明“使用我的音色时，翻译由 Gemini Live 完成，备用模型暂停使用。”不改写默认或备用模型。下次已指定应用且其预设有效时，明确显示应用、预设和**取消本次偏好**。该预设仅覆盖这一次启动。跟随我的音色时沿用全局个人档案。会话期间只用已确认的运行配置显示**本次会话**。音色、模型或档位有差异时再显示**下次启动**。个人音色显示对应档案的名称。准备中禁止说话，停止后不补发按键。
- **F5-AC9.** 故障提示说明受影响的是录制、试听、单句还是整个会话。试听失败可重新试听，准备失败可重试启动。单句过载不自动重启。160 ms 过载时可选稳态或默认音色，200 ms 过载时不再推荐同一档。更改只影响下次启动。会话中若恢复操作会重启，按钮明确写**重启会话**。按住说话键时禁止改选、切档、删除和重启，松开后不补执行。
- **F5-AC10.** 在档案的**更多**菜单内提供**删除**。确认框标明完整音色名称、删除后需重录，以及删除已选音色时将改用默认音色。取消或失败保留原选择。按 F3 保护本次会话正在使用的档案。删除成功后停止该档案的试听，按 F3-AC5 清理选择。已记住的预设不自动启用。
- **F5-AC11.** 在录制弹窗的对比页提供**音色名称**输入框。切换样音、语种或重试试听时保留输入。点**仅保存**或**使用此音色**都保存名称。已有音色可从对应行的**更多 → 重命名**修改。名称只在本机加密保存，随档案删除。改名无需重新录制、重新提取或配置 Google 密钥。改名成功后，列表、试听、准备提示、本次会话、下次启动、删除确认和 VoiceOver 都使用新名称。宽度不足时允许截断，悬停及 VoiceOver 可读完整名称。改名不改变勾选、档位或会话。改名失败保留原名和输入，允许重试。
- **F5-AC12.** Proposed default (TBD): 对新建和旧版无名档案，从“我的音色 1”开始取未占用的最小正整数，补名后保持稳定。去掉首尾空白后，拒绝空名称和与其他个人音色完全相同的名称。保留输入并在输入框下说明原因，修正后才可提交。取消重命名保留原名。新建结果页按 Esc 保留预填名称，放弃未提交的改名。名称与预设相同时，在同一处可能混淆的提示中标明“个人音色”或“Gemini 预设”。

#### Recording sheet and comparison

对比页显示新音色已保存在本机，并写明原来选中的声音。**转换前**播放内置译音样本，**转换后**用新档案转换同一句。均不播放用户原始录音。样音只作参考，实际译音可能不同。试听由用户发起，可以跳过。切换语种、切换样音或关闭弹窗时停止播放并丢弃迟到结果。

| 操作 | 回到列表后的勾选 | 新音色 |
| --- | --- | --- |
| **仅保存** | 保留原勾选 | 列表定位到新档案，可再次对比 |
| **使用此音色** | 只有新音色打勾 | 列表定位到新档案并显示档位 |
| 在提取成功后按 Esc 或关闭窗口 | 保留原勾选 | 按 F5-AC12 保留预填名称，可稍后改名 |
| 在录制或提取完成前取消 | 保留原勾选 | 不生成新档案，删除临时录音 |

#### UI state transitions

| 当前状态 | 用户操作或事件 | 页面结果 | 保持不变的内容 |
| --- | --- | --- | --- |
| 尚未录制 | 点录制，组件未通过检查 | 给出目录和重新检查入口 | 麦克风关闭，其他音色可用 |
| 录制准备 | 组件通过，确认声音授权并允许麦克风 | 可点开始录制 | 不自动开麦 |
| 录制中 | 完成或达到 30 秒 | 停止录制，显示“正在本机提取音色…” | 原勾选 |
| 录制或提取中 | 取消、锁屏或失败 | 删除临时录音。失败时说明原因并可重录 | 旧档案和选择 |
| 提取成功 | 录制弹窗切到对比页 | 显示音色名称、转换前后、仅保存和使用此音色 | 原勾选，不自动播放 |
| 对比中 | 试听失败 | 留在弹窗，可重试或直接完成选择 | 已保存的新档案和原勾选 |
| 已选择 | 启动个人音色会话 | 显示准备中和停止入口 | 按键不排队 |
| 准备中 | 成功、失败或停止 | 分别显示已就绪、故障或返回已选择 | 失败不切换声音 |
| 已就绪 | 松开说话键后改选 | 分开显示本次和下次 | 本次会话音频 |
| 单句故障 | 选择稳态档 | 下次启动显示稳态 | 不重播，不透传原声 |

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F5-E1: Manage personal voice without Google key | F5-AC2 | No Google API key saved; valid local X-VC runtime present | User opens **音色选择** | Gemini catalog section shows **前往模型**, while **我的音色** allows creating, previewing, selecting, and deleting a local profile. |
| F5-E2: Safe preview never hits virtual mic | F5-AC3 | Profile `p1` ready; `Sonlo Virtual Mic` installed and active in system devices | User plays comparison preview | Audio plays only on headphones or speakers; `Sonlo Virtual Mic` receives zero frames. |
| F5-E3: Preview stops on safety or PTT event | F5-AC3 | Personal voice sample is playing | User presses PTT, closes Settings, or locks screen | Preview stops immediately; late preview audio is discarded. |
| F5-E4: Voice switch during active session vs PTT hold | F5-AC1 | Session running with **默认音色** | User tries selecting `p1` while holding PTT, then releases PTT and selects `p1` | First attempt keeps **默认音色**; second attempt saves `p1` without interrupting the current session and applies `p1` on the next session start. |
| F5-E5: Overload and missing-runtime recovery | F5-AC4 | Runtime missing, or live session reports `160 ms` GPU overload | User views status banner | Missing runtime shows the setup path and **重新检查**. If personal voice is selected, it also offers **改用默认音色**. Overload offers **切换至 200 ms 稳态档** and **改用默认音色**. |
| F5-E6: Minimum width layout check | F5-AC5 | **音色选择** open with **我的音色**, step-tier picker, and status notice | Window resized to `700x460 pt` in Light and Dark modes | All labels, step-tier controls, and action buttons remain readable without clipping or overlap, and VoiceOver announces each control in Chinese. |
| F5-E7 | F5-AC2, F5-AC6 | 无密钥，默认音色已选，未安装组件 | 打开页面，再点录制 | 打开页面不检查组件。点录制后显示安装路径，不请求麦克风。手动安装后点重新检查可继续。 |
| F5-E8 | F5-AC6, F5-AC7 | Kore 已选，组件正常 | 未授权时尝试录制，再授权录制 | 未授权不开麦。19.9 秒不能完成，20 秒可以完成，30 秒自动结束。超时输入按 F3-E2 拒绝。成功后仍勾选 Kore。 |
| F5-E9 | F5-AC3, F5-AC7 | 刚录好 B，之前记住 A，Kore 已选 | 在录制弹窗中对比 B 的日语样音，改中文后点仅保存 | 两段日语样音内容相同，转换后用 B。迟到的日语结果不播放。回列表定位 B，仍勾选 Kore。重开仍可对比 B。 |
| F5-E10 | F5-AC1, F5-AC8 | 本次使用 Live Translate 和 Kore | 松开说话键后选 B，再重启 | 重启前本次为 Kore，下次为 B 和 Gemini Live。重启后使用 B，无备用模型。原默认和备用模型设置不变。 |
| F5-E11 | F5-AC8 | 全局选 B，会议应用指定有效 Kore | 选择这场会议，再连续启动两场 | 启动前显示一次性 Kore，勾选仍为 B。第一场用 Kore，第二场用 B。若启动前取消偏好，第一场也用 B。 |
| F5-E12 | F5-AC4, F5-AC9 | 低延迟档发生单句过载 | 松开说话键，选稳态档 | 当前仍为 160 ms，下次为 200 ms。没有重启或原声透传。若在 200 ms 再过载，只提示分段重说或改用默认音色。 |
| F5-E13 | F5-AC10 | 本次使用 A，下次选 B | 尝试删除 A，停止后删除 B | 使用中无法删除 A。取消删除 B 保留勾选，确认删除 B 后仅默认音色打勾。 |
| F5-E14 | F5-AC4, F5-AC8, F5-AC9 | 个人音色准备中 | 按说话键，再停止或等待准备失败 | 不发音。停止后迟到的成功消息无效。准备失败时可重试启动或改用默认音色。 |
| F5-E15 | F5-AC3, F5-AC7, F5-AC9 | 录音爆音，或试听输出变为虚拟设备 | 分别完成录制或开始试听 | 前者提示远离麦克风重录并清理临时录音。后者停止播放并提示连接耳机或扬声器。两者均不改选。 |
| F5-E16 | F5-AC1, F5-AC7 | Kore 已选，录完 B | 在原弹窗跳过试听，点使用此音色 | 提取完成前后没有跳回列表。点选后回到 B，只有 B 打勾，显示档位。 |
| F5-E17 | F5-AC3, F5-AC7 | Kore 已选，正在提取 B | 分别在提取完成前、完成后按 Esc | 前者取消且无 B，后者保留 B 并停止试听。两次都保留 Kore，迟到结果不再播放。 |
| F5-E18 | F5-AC7, F5-AC11 | Kore 已选，新音色已提取 | 输入“工作会议”，切换到日语，分别测试仅保存和使用此音色 | 两次重开都能看到“工作会议”。前者仍选 Kore，后者选“工作会议”。 |
| F5-E19 | F5-AC8, F5-AC10, F5-AC11 | 本次使用“工作会议”，下次选择“日常聊天” | 将“工作会议”改名为“客户演示” | 本次名称更新，未重启。下次仍为“日常聊天”。停止后打开删除确认，显示“客户演示”。 |
| F5-E20 | F5-AC11, F5-AC12 | 已有“日常聊天” | 将另一条改为空格或“ 日常聊天 ”，再改为“ 客户演示 ” | 前两次无法提交，保留输入。最后保存为“客户演示”。写入失败可重试，取消则保留原名。 |
| F5-E21 | F5-AC12 | 已有“我的音色 1”和一条旧版无名音色 | 升级后重开，再录制一条并在结果页输入新名称后按 Esc | 旧音色稳定显示“我的音色 2”，无需重录。新音色保留“我的音色 3”。原勾选不变。 |
