# Product design: Local personal voice conversion (X-VC)

- Status: Agreed
- Mode: Builder
- Date: 2026-12-17
- Phase: Voice IA & Native Core ML X-VC Installer (Phase 1 of 2: Voice IA [Agreed]; Phase 2 of 2: Core ML 2-Stage Hybrid X-VC Runtime & Built-in Installer [Agreed])

本次确认已同时锁定 Phase 1（`F5`、`SC6`，已于 `c454ecf` 落地并通过验收）与 Phase 2（`F6`、`SC7`）。基于 `.tmp/xvc-prototype/` 在 Apple M3 Max 上的实证结果，Phase 2 最终采用**零 Python 原生 Core ML 2 段混合精度方案**（`xvc_acoustic_fp32.mlmodelc` `.cpuAndGPU` + `xvc_main_fp16.mlmodelc` `.cpuAndGPU` + 声纹注册 `xvc_eres2net_fp16.mlmodelc` `.cpuAndNeuralEngine`）：外置权重从 6.49 GB 瘦身至 **1.08 GiB 磁盘 / 1.00 GiB zstd 下载**，160 ms 空闲延迟 **25.6 ms**、100% GPU 并发满载 **101.9 ms（Max 106.5 ms，0/40 超时）**，5s 语音 SNR **16.91 dB（Log-Mel L1 0.118，说话人相似度 0.765）**，首次冷启动 **1.63 s**、缓存启动 **0.70 s**。F1 至 F4、SC1 至 SC5 仍以已确认约定为准。[查看音色选择与安装扩展界面稿](voice-settings.html)。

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

在 `f88ad86`，macOS **设置 → 音色选择**存在两类明显的使用障碍。

1. **音色页信息架构混乱。** 打开**音色选择**后，首屏先出现跨页的**默认翻译模型**和折叠的**会议偏好**，用户无法一眼确认当前生效音色。三类音色被拆成三段：无标题卡片里放**默认音色**和被抽离置顶的已选 Gemini 预设，中间插入**我的音色**，底部平铺全部其余 Gemini 预设，点击预设还会跳回页顶。**我的音色**单卡同时混塞运行状态、X-VC 缺失路径、录制入口、模型限制说明、音色列表与转换档位。
2. **X-VC 上手门槛过高。** 未安装本地组件时，页面仅显示目录路径 `~/Library/Application Support/Sonlo/xvc/` 与**复制路径**、**重新检查**。由于 `manifest.rs` 要求完整 `manifest.json`、全量 SHA-256 校验且禁止路径中出现符号链接，普通用户无法自行完成 Python 推理环境与约 7 至 9 GB 模型权重的装配。

**Evidence.** 直接审阅 [VoiceSettingsView.swift](../../apps/macos/Sources/SonloMacCore/UI/Settings/VoiceSettingsView.swift)、[PersonalVoiceSection.swift](../../apps/macos/Sources/SonloMacCore/UI/Settings/PersonalVoiceSection.swift)、[MeetingPreferencesSection.swift](../../apps/macos/Sources/SonloMacCore/UI/Settings/MeetingPreferencesSection.swift) 与 [manifest.rs](../../crates/sonlo-runtime/src/xvc/manifest.rs)（基线 `f88ad86`）确认上述布局结构与校验规则。用户实测 `f88ad86` 测试包后明确反馈音色页信息架构存在明显问题，并要求软件内置 X-VC 安装能力。Inference: 将三类音色收束为统一来源切换并把 X-VC 装配自动化后，用户无需查阅终端文档即可完成首次录制与试听。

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

采用分两阶段连续落地的标准方案，保持 `Sonlo.app` 轻量与 `GPL-3.0-only` 边界不变。

1. **阶段 1（音色页信息架构重构）。** **音色选择**改为「顶部当前生效音色状态卡 + 中部三选一音色来源切换（**默认音色** / **我的音色** / **Gemini 预设**）」。移除页内重复的**默认翻译模型**选择器（统一归回侧栏**模型**页，顶部状态卡只读显示当前生效模型并提供**前往模型**入口）；将**会议偏好**迁移至**通用**页，与**翻译语言**和**会议开始时提示开启翻译**相邻。**Gemini 预设**改为稳定顺序就地勾选并支持搜索，不再抽离置顶或自动滚回页顶。**我的音色**拆分为「本机音色库」和「本地转换引擎（X-VC）」两个独立分组。
2. **阶段 2（内置 X-VC 安装与全生命周期管理）。** 在**我的音色 → 本地转换引擎（X-VC）**中内置一键在线安装器（固定上游版本与 SHA-256 校验，提供官方源与国内镜像切换，支持断点续传、取消与原子切换）以及次级**导入本地目录**兜底，并提供**重新校验**与**卸载并释放空间**。所有运行时与权重仍安装在外部目录 `~/Library/Application Support/Sonlo/xvc/`，不打入 `Sonlo.app`。

Tradeoff: 移除音色页模型选择器和迁移会议偏好，使习惯在音色页顺手切换模型或配置应用覆盖的用户多点一次侧栏，但消除了概念打架与双入口重复；在线组装依赖上游公开仓库和本地磁盘空间，通过断点续传、镜像源切换与本地目录导入降低网络失败风险。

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

本次修订包含两阶段，覆盖 macOS 设置界面与本地 X-VC 安装管理：

- **阶段 1（音色页 IA 重构）。** 重构**设置 → 音色选择**（`F5`、`SC6`），移除页内**默认翻译模型**选择器，将**会议偏好**迁至**设置 → 通用**。保留录制、命名、对比试听、重命名、确认删除、安全音频路由与 PTT 锁定规则。
- **阶段 2（内置 X-VC 安装器）。** 新增 `F6` 与 `SC7`，提供在线一键组装（固定版本与 SHA-256、官方源/国内镜像切换、磁盘预检、进度、取消、断点续传）、导入本地目录兜底、重新校验与卸载释放空间。
- **Audience.** macOS Sonlo users (and developers testing via `sonlo-cli`) on Apple Silicon Macs who want translated meeting speech rendered in their own voice.
- **Smallest usable outcome (Stage 1, M1).** Decoupled streaming conversion stage, manifest-verified out-of-process X-VC worker, `160 ms` and `200 ms` step tiers, zero-drift short-turn and tail draining, single-turn fault isolation, screen-lock synchronous muting, and passing replay plus live `LivePrompt` meeting verification via `sonlo-cli`.
- **Included features by stage.**
  - Stage 1 (M1): `F1` (Local X-VC runtime discovery and verification) and `F2` (Real-time streaming personal voice conversion and fault isolation).
  - Stage 2 (M2): `F3` (Local encrypted voice profile lifecycle) and `F4` (Engine capability negotiation and async session preparation).
  - Stage 3 (M3) & IA revision (Phase 1): `F5` (macOS voice settings IA, personal voice selection, safe preview, and recovery UI).
  - Installer expansion (Phase 2): `F6` (Built-in X-VC runtime installation and lifecycle management).
- **Relationship to existing contracts.**
  - Supersedes the Voice-page model switcher (`F5-AC1`) in `doc/macos-ui-redesign/product-design.md`; default translation model switching stays on **模型** and the menu bar.
  - Relocates the entry point of `doc/meeting-prefs/product-design.md` from **音色选择** to **通用**, while preserving all storage, single-session override, fallback, and PTT lock rules.
  - Supersedes the in-app X-VC downloader deferral previously listed in this contract, while preserving all `F1`–`F4`, `doc/offline-voice/product-design.md`, and `doc/engine-ipc/product-design.md` rules.
- **Deferred items and non-goals.**
  - Do not bundle PyTorch, Python, `.py` scripts, or model weights inside `Sonlo.app`.
  - Do not support personal voice conversion on the `live-translate` pipeline or on Intel Macs.
  - Do not perform cloud voice cloning, upload reference recordings, or import external audio files as voice recordings.
  - Do not run in-process Rust or CoreML neural inference in v1.
  - Do not auto-switch voices mid-sentence or auto-enable raw microphone passthrough on conversion failure.
  - Do not support per-app binding to a specific personal voice profile in Meeting Preferences.
  - Do not host a Sonlo-managed monolithic 7–8 GB prebuilt binary archive in v1.

### Assumptions and limits

- **本次已确认方向（2026-12-17）。**
  - **Phase 1（Agreed & Shipped）**：采用清晰标准方案重构**音色选择**信息架构（顶部当前生效状态卡 + 中部三选一来源分段切换 + Gemini 预设稳定排序/搜索/就地勾选 + 我的音色拆分为本机音色库与本地转换引擎卡片），移除页内**默认翻译模型**选择器（统一归回**模型**页），并将**会议偏好**迁至**通用**页。
  - **Phase 2（Agreed）**：采用**零 Python 原生 Core ML 2 段混合精度方案**（`xvc_acoustic_fp32.mlmodelc` `.cpuAndGPU` + `xvc_main_fp16.mlmodelc` `.cpuAndGPU` + `xvc_eres2net_fp16.mlmodelc` `.cpuAndNeuralEngine`，搭配 `Sonlo.app/Contents/MacOS/sonlo-xvc` 轻量签名 Swift 推理子进程与 `Accelerate/vDSP` DSP 管线），外部目录 `~/Library/Application Support/Sonlo/xvc/` 仅存纯数据 `.mlmodelc` 权重与 `manifest.json`（schema v2，约 1.08 GiB，零 Python/PyTorch/可执行脚本）；配套内置一键在线安装器（官方源 + 国内镜像 + 断点续传 + SHA-256 校验 + 本地目录导入 + 卸载）与仓库离线转换打包脚本 `scripts/xvc-coreml-export/`。
- **Phase 2 已确认策略（`F6` 已冻结）。**
  - 安装前检查 Apple Silicon（`arm64`）与目标卷可用磁盘空间 `>= 3 GB`（约 1.08 GiB 解压权重 + 1.00 GiB 压缩包暂存余量）；空间不足时阻止开始并显示当前可用与所需空间。
  - 安装取消或失败时默认保留暂存目录中已下载的压缩包分片缓存，方便点**重试（续传）**使用 HTTP Range 续传，并提供**清理缓存**按钮；安装校验通过并原子切换成功后自动删除暂存目录。
  - 卸载 X-VC 仅删除 `~/Library/Application Support/Sonlo/xvc/` 与安装缓存以释放磁盘空间，保留 `voice-profiles/` 中已加密的个人音色档案（重装后无需重录）；若当前选中了个人音色，则自动改回**默认音色**并在确认框明确告知。
  - 任意翻译会话处于准备中或运行中，或按住说话键时，禁止发起安装、导入、修复或卸载（避免下载与磁盘写入干扰会议）；安装进行中阻止录制、试听、启动个人音色会话与卸载，但允许随时取消（`<= 3 s` 终止）。
- 已确认的既有个人音色交互原则：录制弹窗内命名与对比，选**仅保存**或**使用此音色**；重命名和删除位于更多菜单；新建与旧版无名档案从“我的音色 1”起分配最小可用正整数；去首尾空白后拒绝空名和重复个人音色名。
- **Riskiest assumption and validation plan (Phase 2).** Apple ANE 缺少 FP16 累加会导致 `acoustic_converter`/`acoustic_decoder` 数值塌缩（实测 SNR `-0.07 dB`），且 Core ML 动态 `RangeDim` 会回退 CPU（`202 ms`）。已通过 `.tmp/xvc-prototype/` 实测锁定静态 2 段混合精度 `.cpuAndGPU` 方案（空闲 `25.6 ms`、100% GPU 满载 `101.9 ms` / Max `106.5 ms`、`0/40` 超时、5s 语音 SNR `16.91 dB`、`en/ja/zh` SNR `24.16 dB`）。生产阶段需通过离线 mock HTTP 断流/篡改/取消/空间不足/导入/卸载测试 + 真实 `.mlmodelc` 驱动 `sonlo-xvc` 端到端冒烟测试验证。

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
| SC6 | Pre-ship | macOS **音色选择**以「当前生效状态卡 + 三选一音色来源切换」呈现，不再包含默认翻译模型选择器或会议偏好（**会议偏好**位于**通用**页并保持 `700x460 pt` 可用性）；Gemini 预设稳定排序、就地勾选且支持搜索；**我的音色**分离音色库与 X-VC 本地引擎区，支持无 Google 密钥管理、安全试听路由（永不进入 `Sonlo Virtual Mic`）、自定义命名、PTT 锁定与 Light/Dark `700x460 pt` 布局。 | Automated `swift test`, `./apps/macos/build.sh --smoke-only`, `./scripts/lint.sh`, and live macOS UI verification. |
| SC7 | Pre-ship | 在 Apple Silicon macOS 上，内置 X-VC 安装器可在外部目录完成磁盘预检（`>= 3 GB`）、官方源/镜像源一键下载并解压 2 段 Core ML 权重包（或本地目录导入）、SHA-256 校验与原子切换，安装结果直接通过 Rust `verify_runtime_dir`（schema v2 `coreml`）且 `Sonlo.app` 含签名 `sonlo-xvc` 原生子进程但仍不含 `.py`/`.pt`/`.mlmodelc`/`.mlpackage`/Python；取消、断网续传、校验篡改与卸载均符合原子性与缓存/档案保留约定。 | Automated Rust + Swift offline installer & `sonlo-xvc` worker tests (mock HTTP resume/tamper/cancel/ENOSPC/import/uninstall), real local `.mlmodelc` E2E smoke test, `./apps/macos/build.sh --smoke-only`, and `./scripts/lint.sh`. |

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

1. 打开**设置 → 音色选择**。顶部「当前生效」状态卡直接显示下次启动将使用的音色、来源标签和生效翻译模型（右侧提供**前往模型**入口）。若会话正在准备或运行，或**通用 → 会议偏好**已指定一次性应用覆盖，在同一顶部卡片内并列呈现**本次会话**、**下次启动**及取消/停止/故障恢复操作。见 F5-AC1、F5-AC8、F5-AC13、SC6。
2. 中部使用三选一来源分段切换浏览**默认音色**、**我的音色**或**Gemini 预设**。切换分段只切换浏览内容，不自动改动已保存的全局选择；当前生效来源在分段上保持标记。见 F5-AC1、F5-AC13、SC6。
3. 在**默认音色**面板可一键选用默认音色。在**Gemini 预设**面板可搜索并就地勾选预设或试听，列表顺序保持稳定不跳动、不滚回页顶；未配置 Google 密钥时该面板显示**前往模型**引导，不影响本地个人音色。见 F5-AC1、F5-AC2、F5-AC13、SC6。
4. 在**我的音色**面板，上方为**本机音色库**（录制、选择、对比试听、重命名与删除），下方为独立的**本地转换引擎（X-VC）**卡片（未安装时引导一键安装或本地导入；已安装时收纳引擎状态、转换档位、重新校验与卸载）。见 F5-AC2、F5-AC4、F5-AC6、F5-AC13、F6、SC6、SC7。
5. 录制与对比沿用弹窗流程：点**录制我的音色**前先检查本地组件（未装时直接打开 X-VC 安装引导，不弹麦克风授权）；组件就绪后确认声音授权并录满 20 至 30 秒，在原弹窗内命名并对比内置样音的**转换前**与**转换后**，点**仅保存**或**使用此音色**返回列表。见 F5-AC3、F5-AC7、F5-AC11、F5-AC12、SC6。
6. **会议偏好**统一放在**设置 → 通用**（紧邻**翻译语言**与**会议开始时提示开启翻译**），保存应用的目标语言和音色并手动指定单次覆盖。见 F5-AC13、SC6。

#### Rules

- **F5-AC1.** On **音色选择**, the user maintains exactly one saved global voice across **默认音色**, **我的音色**, and **Gemini 预设**. Switching the three-way source tab changes only the visible panel and never mutates the saved global choice. Internally, Sonlo preserves the selected Gemini preset separately from the selected personal voice profile ID and version. Switching voice while PTT is held is blocked; switching voice during an active idle session saves immediately and takes effect at the next session start.
- **F5-AC2.** **我的音色** appears as a dedicated source tab on **音色选择** that lets the user inspect X-VC runtime status and create, preview, select, rename, or delete local profiles even when no Google API key is configured.
- **F5-AC3.** Built-in multilingual sample comparison (original translated voice vs personal-voice converted output) routes audio strictly to the user's headphones or system speakers and never writes to `Sonlo Virtual Mic`. Preview is blocked while PTT is held or while a translation session is active, and stops immediately on page exit, window close, voice switch, PTT press, or safety events (`ScreenLock`, sleep, quit).
- **F5-AC4.** **我的音色** isolates X-VC runtime status (**未检查** / **未安装** / **已就绪** / **校验失败**), step-tier selection (`160 ms` 低延迟 default, `200 ms` 稳态), and engine path/recheck controls inside the **本地转换引擎（X-VC）** card (leaving a clean slot for Phase 2 `F6` installer actions without dead placeholder buttons in Phase 1); active session states (**准备中**, **已就绪**, **故障**) and session recovery actions (**重试**, **切换至 200 ms 稳态档**, **改用默认音色**, **停止会话**) appear in the top current-voice summary card.
- **F5-AC5.** All controls on **音色选择** and relocated **会议偏好** on **通用** fit cleanly without clipping or horizontal overflow at both default (`820x600 pt`) and minimum (`700x460 pt`) Settings window sizes and expose descriptive Chinese accessibility labels for VoiceOver.
- **F5-AC6.** 仅浏览**默认音色**或**Gemini 预设**时，不启动 X-VC 检查。打开**音色选择**只读取本地档案列表，不触发重量级 SHA-256 校验。用户主动点**录制我的音色**、**对比试听**、选用个人音色或**重新校验**时，才检查所需组件。Phase 1 中组件缺失或校验失败时，在**本地转换引擎（X-VC）**卡片内给出原因、实际目录、**复制路径**与**重新校验**（Phase 2 `F6` 落地后再接入一键安装与导入入口）。禁止开始录制或转换，也不弹麦克风授权。已有档案和全局勾选保持不变。启动会话仍按 F1 独立校验。
- **F5-AC7.** 按 F3 授权和录制。提供可选朗读稿、计时和 20 秒标记。录满 20 秒可点**完成录制**，到 30 秒自动结束。提取成功后保存档案，保留原勾选。在原弹窗内切到对比页。首次试听和返回列表遵循下表。已有档案可从对应行重新对比，点名称即可选用。转换档位位于**本地转换引擎（X-VC）**卡片内（仅在组件已就绪时显示）。档位数值表示处理步长，不承诺端到端延迟。
- **F5-AC8.** **音色选择**页不再提供默认翻译模型选择器，顶部状态卡只读显示当前生效模型并提供**前往模型**链接；默认模型与备用模型继续在**模型**页与菜单栏管理，保持原有重启规则。选用个人音色时，**我的音色**分组提示“使用我的音色时，翻译由 Gemini Live 完成，备用模型暂停使用。”不改写默认或备用模型。下次已指定应用且其预设有效时，在顶部状态卡明确显示应用、预设和**取消本次偏好**。该预设仅覆盖这一次启动。跟随我的音色时沿用全局个人档案。会话期间只用已确认的运行配置显示**本次会话**。音色、模型或档位有差异时再显示**下次启动**。个人音色显示对应档案的名称。准备中禁止说话，停止后不补发按键。
- **F5-AC9.** 故障提示说明受影响的是录制、试听、安装、单句还是整个会话。试听失败可重新试听，准备失败可重试启动。单句过载不自动重启。160 ms 过载时可选稳态或默认音色，200 ms 过载时不再推荐同一档。更改只影响下次启动。会话中若恢复操作会重启，按钮明确写**重启会话**。按住说话键时禁止改选、切档、删除、安装、卸载和重启，松开后不补执行。
- **F5-AC10.** 在档案的**更多**菜单内提供**删除**。确认框标明完整音色名称、删除后需重录，以及删除已选音色时将改用默认音色。取消或失败保留原选择。按 F3 保护本次会话正在使用的档案。删除成功后停止该档案的试听，按 F3-AC5 清理选择。已记住的预设不自动启用。
- **F5-AC11.** 在录制弹窗的对比页提供**音色名称**输入框。切换样音、语种或重试试听时保留输入。点**仅保存**或**使用此音色**都保存名称。已有音色可从对应行的**更多 → 重命名**修改。名称只在本机加密保存，随档案删除。改名无需重新录制、重新提取或配置 Google 密钥。改名成功后，顶部状态卡、列表、试听、准备提示、本次会话、下次启动、删除确认和 VoiceOver 都使用新名称。宽度不足时允许截断，悬停及 VoiceOver 可读完整名称。改名不改变勾选、档位或会话。改名失败保留原名和输入，允许重试。
- **F5-AC12.** 对新建和旧版无名档案，从“我的音色 1”开始取未占用的最小正整数，补名后保持稳定。去掉首尾空白后，拒绝空名称和与其他个人音色完全相同的名称。保留输入并在输入框下说明原因，修正后才可提交。取消重命名保留原名。新建结果页按 Esc 保留预填名称，放弃未提交的改名。名称与预设相同时，在同一处可能混淆的提示中标明“个人音色”或“Gemini 预设”。
- **F5-AC13.** **音色选择**采用「顶部当前生效状态卡 + 中部三选一来源切换（**默认音色** / **我的音色** / **Gemini 预设**）」。打开**音色选择**默认定位到当前生效音色所属的来源分段。**Gemini 预设**按目录稳定顺序展示并就地高亮已选项，提供按名称或风格关键词的即时搜索（不区分大小写，无匹配时显示清空搜索提示），点击预设不改变列表顺序、不强制滚动页顶。**会议偏好**从**音色选择**迁至**设置 → 通用**，位于**翻译语言**与**会议开始时提示开启翻译**区域，保留全部应用增删改与单次覆盖能力。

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
| F5-E22: 来源切换不改选 | F5-AC1, F5-AC13 | 当前生效为 Gemini 预设 `Kore` | 打开**音色选择**，切到**我的音色**查看组件，再切回**Gemini 预设** | 打开时默认停在**Gemini 预设**；切到**我的音色**后顶部状态卡仍为 `Kore`，全局选择不变；切回**Gemini 预设**时 `Kore` 仍在原位置就地打勾。 |
| F5-E23: 预设搜索与无跳动选择 | F5-AC13 | 已载入 30 个 Gemini 预设，当前选中 `Aoede` | 搜索“kor”并点击 `Kore`，再清空搜索 | 搜索仅显示匹配项；点 `Kore` 后顶部状态卡更新为 `Kore`，列表顺序不变、不跳回页顶；清空搜索后 `Kore` 在原序位置打勾。 |
| F5-E24: 会议偏好迁至通用页 | F5-AC5, F5-AC8, F5-AC13 | 在 `700x460 pt` 下打开**通用**与**音色选择** | 在**通用 → 会议偏好**添加 `us.zoom.xos`（日语 + `Kore`）并点**下次使用**，再切到**音色选择** | **音色选择**无模型选择器也无会议偏好编辑表单，但顶部状态卡清晰显示一次性 `us.zoom.xos · Kore` 覆盖及**取消本次偏好**。 |

---

### Feature 6: Built-in Core ML X-VC runtime installation and lifecycle management [Agreed]

#### User story

> To start using my own voice in Sonlo without manually configuring Python environments, PyTorch, or model weights,
> as a macOS Sonlo user on Apple Silicon,
> I want Sonlo to install, verify, repair, import, and uninstall the external ~1.1 GB Core ML X-VC weight pack from Settings with clear progress and safe recovery.

- **Related success criteria.** `SC1`, `SC6`, `SC7`
- **Boundaries and dependencies.** Phase 2. Installs strictly pure-data Core ML bundles (`xvc_acoustic_fp32.mlmodelc`, `xvc_main_fp16.mlmodelc`, `xvc_eres2net_fp16.mlmodelc`) and `manifest.json` (schema v2 `coreml`) into external directory `~/Library/Application Support/Sonlo/xvc/` (zero `.py`, Python, `.pt`, `.mlmodelc`, or `.mlpackage` bundled inside `Sonlo.app`). Inference runs in the bundled signed native Swift helper `Sonlo.app/Contents/MacOS/sonlo-xvc` speaking `SXVC` v1 over stdin/stdout with zero API keys. Installed output must pass `F1-AC2` (`verify_runtime_dir` with full SHA-256 and zero symlinks). Requires Apple Silicon (`arm64`) macOS 14+.

#### Rules

- **F6-AC1.** Before starting an online installation, Sonlo checks hardware architecture (`arm64` Apple Silicon required), active-session/PTT lock (reject start while any translation session is preparing or running, or while PTT is held), and target volume free disk space (`>= 3 GB` required; `< 3 GB` blocks start and reports available vs required GB). The confirmation sheet displays estimated footprint (~1.1 GB disk / ~1.0 GB download), target path, third-party model/license notice (`Jerrister/X-VC`, `GLM-4-Voice-Tokenizer`, `ERes2Net`), and a download source selector (**官方源** default, or **国内镜像**).
- **F6-AC2.** Online installation downloads the pinned pre-converted 2-stage Core ML archive (`.tar.zst` / `.tar.gz` built by `scripts/xvc-coreml-export/`) into an isolated staging directory outside `xvc/`, verifies archive SHA-256, extracts strictly regular files and directories (rejecting symlinks, hardlinks, and path traversal), runs authoritative Rust `verify_runtime_dir` (schema v2 `coreml`, full per-file size + SHA-256 + zero symlinks) via `sonlo-engine`, and only then atomically activates it into `~/Library/Application Support/Sonlo/xvc/`. Any checksum mismatch, symlink violation, or verification failure aborts activation and leaves any previously installed runtime untouched.
- **F6-AC3.** During installation, the UI shows the current stage (`检查环境` / `下载权重包` / `解压与组装` / `校验与启用`), byte-level download progress, and a **取消安装** control. Cancelling terminates active transfers and extraction tasks within `<= 3 s` and leaves any existing `xvc/` runtime intact. Downloaded partial archive caches in the staging directory are preserved on cancel or failure so **重试（续传）** resumes via HTTP Range without re-downloading completed bytes, and a **清理缓存** action removes partial downloads on demand; on successful activation, temporary staging files are removed automatically.
- **F6-AC4.** Sonlo passes zero Google API keys and zero Keychain profile encryption keys to any installer request or worker subprocess, and redacts any sensitive values from installer logs and errors.
- **F6-AC5.** As a secondary fallback, **导入本地目录…** lets the user select a local directory containing a complete X-VC runtime (schema v2 Core ML or v1 Python). Sonlo copies into isolated staging while rejecting symlinks/traversal, validates via authoritative `verify_runtime_dir` (`sonlo-engine`), and atomically swaps into `~/Library/Application Support/Sonlo/xvc/`. Invalid or tampered directories are rejected with a specific reason without altering the existing runtime or source folder.
- **F6-AC6.** Once installed, the **本地转换引擎（X-VC）** card displays ready state and disk usage, exposes **转换档位** (`160 ms` / `200 ms`), **重新校验** (running full `verify_runtime_dir` on demand and offering **修复安装…** if damaged), **打开目录**, and **卸载并释放空间…**. Uninstallation requires explicit confirmation naming the freed space and profile impact, deletes `~/Library/Application Support/Sonlo/xvc/` and installer staging cache, preserves encrypted `voice-profiles/`, and reverts an active personal-voice selection to **默认音色**.
- **F6-AC7.** While installation, import, or uninstallation is running, personal-voice recording, preview, profile extraction, and personal-voice session launch are blocked with an in-progress notice; starting a non-personal-voice session remains unaffected (and once any session starts, new install/import/uninstall actions stay blocked until stopped per F6-AC1).

#### Installer state transitions

| Current state | Trigger event | Guard condition | Next state | Observable outcome |
| ------------- | ------------- | --------------- | ---------- | ------------------ |
| `NotInstalled` | User clicks **一键安装 X-VC…** and confirms | Apple Silicon, no active session, free space `>= 3 GB` | `Installing` | Enters staged download/extract/verify with progress; existing selection unchanged. |
| `NotInstalled` or `Damaged` | User clicks **一键安装 X-VC…** | Intel Mac or free space `< 3 GB` or session active | Unchanged | Blocked before download with concrete hardware, space, or session reason. |
| `NotInstalled` or `Damaged` | User selects folder via **导入本地目录…** | Directory passes full verification | `Ready` | Copied atomically to `xvc/`; card updates to **已就绪** with disk size. |
| `Installing` | Archive verified & `verify_runtime_dir` passes | Staging valid | `Ready` | Atomically activates `xvc/`; staging cleaned; user can immediately record. |
| `Installing` | Network drop, HTTP error, or checksum mismatch | Staging fails | `Failed` | Existing `xvc/` untouched; error shows stage, **重试（续传）**, **切换下载源**, **清理缓存**. |
| `Installing` | User clicks **取消安装** or app quits | Active transfer/extract | `NotInstalled` (or prior `Ready`) | Stops `<= 3 s`; existing runtime intact; partial cache kept for resume. |
| `Ready` | User clicks **重新校验** and tamper detected | `verify_runtime_dir` fails | `Damaged` | Reports exact failure reason; offers **修复安装…** and **卸载并释放空间…**. |
| `Ready` or `Damaged` | User confirms **卸载并释放空间…** | No active session and PTT not held | `NotInstalled` | Deletes `xvc/` and staging cache; preserves encrypted profiles; reverts selected personal voice to **默认音色**. |

#### Key examples

| Example | Related rule | Given: context and input | When: action or event | Then: expected outcome |
| ------- | ------------ | ------------------------ | --------------------- | ---------------------- |
| F6-E1: Disk space boundary accepted and rejected | F6-AC1 | Target volume has `2.9 GB` free vs `3.0 GB` free | User starts online install | `2.9 GB` blocks before downloading and shows required vs available GB; `3.0 GB` proceeds to installation. |
| F6-E2: Unsupported architecture blocked | F6-AC1 | App runs on Intel (`x86_64`) Mac | User opens **一键安装 X-VC…** | Blocked upfront with an Apple Silicon requirement notice; zero bytes downloaded. |
| F6-E3: Staged online install activates cleanly | F6-AC2, F6-AC4 | Apple Silicon, `>= 3 GB` free, valid upstream/mirror archive | User runs **一键安装 X-VC…** | Staging downloads, verifies archive SHA-256, extracts regular files only, passes `verify_runtime_dir`, atomically activates `xvc/`, clears staging, and sends zero API or profile keys. |
| F6-E4: Tampered artifact rejected atomically | F6-AC2 | Existing valid `xvc/` (or empty dir); mock server returns 1-byte tampered archive or manifest | User runs install/repair | Checksum mismatch aborts activation; previous `xvc/` remains valid (or stays uninstalled) with zero partial files inside `xvc/`. |
| F6-E5: Cancel & resume preserves download progress | F6-AC3 | Download reaches 60% of weight archive | User cancels, then clicks **重试（续传）** (or switches to **国内镜像** and retries) | Cancel stops transfer within `<= 3 s`; retry sends HTTP `Range` from cached offset instead of restarting from 0 bytes; **清理缓存** deletes cached partials. |
| F6-E6: Local directory import valid vs tampered | F6-AC5 | Local folder A has valid `manifest.json` + hashes; folder B has a symlink or missing weight | User imports A vs B via **导入本地目录…** | B is rejected with concrete reason and leaves `xvc/` unchanged; A is copied atomically to `xvc/`, passes `verify_runtime_dir`, and reaches **已就绪**. |
| F6-E7: Uninstall frees runtime and preserves profiles | F6-AC6 | X-VC is **已就绪**; personal voice “工作会议” is saved and selected; no session running | User confirms **卸载并释放空间…** | `xvc/` and staging cache are deleted; encrypted “工作会议” profile stays intact; global voice reverts to **默认音色**. |
| F6-E8: Session active blocks install and uninstall | F6-AC1, F6-AC7 | Translation session is running or PTT is held | User attempts install, import, or uninstall | Action is blocked with an active-session notice; live meeting audio is unaffected. |
| F6-E9: Packaging stays clean | F6-AC2, SC7 | Built `Sonlo.app` after Phase 2 | Run `./apps/macos/build.sh --smoke-only` | `Sonlo.app` contains signed `sonlo-engine` + `sonlo-xvc`, passes strict signing, and contains zero `.py`, `.pt`, `.pth`, `.safetensors`, `.onnx`, `.mlmodelc`, `.mlpackage`, or `python3` files. |
