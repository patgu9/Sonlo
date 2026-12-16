# Multi-phase plan: Local personal voice conversion (X-VC)

## Phase 2：Core ML 2 段混合精度原生运行时与内置安装器（`F6` / `SC7`）

本节以已冻结的产品契约 [doc/personal-voice/product-design.md](product-design.md)（`F6`、`F6-AC1..AC7`、`F6-E1..E9`、`SC7`）为准。基于 `.tmp/xvc-prototype/` 在 M3 Max 上的实测数据（2 段 Core ML `GPU + GPU` 流式空闲 `25.6 ms`、100% GPU 并发 `101.9 ms / Max 106.5 ms`、`0/40` 超时、5s SNR `16.91 dB`、`en/ja/zh` SNR `24.16 dB`、`1.08 GiB` 磁盘 / `1.00 GiB` zstd 下载；ERes2Net 声纹注册走 ANE `cos_sim = 0.9999`），采用**零 Python 原生 Core ML 路线**，零新增 Rust 三方 crate，复用全部既有 `SXVC` v1 二进制协议、断连隔离与安全锁屏路径。

```mermaid
flowchart LR
    UI["PersonalVoiceSection + XvcInstallerSheet"] --> Installer["XvcRuntimeInstaller (URLSession Range + Staging)"]
    Installer -->|verify staged dir| Engine["sonlo-engine (verify_runtime_dir v1/v2)"]
    Installer -->|atomic swap| XvcDir["~/Library/Application Support/Sonlo/xvc/ (.mlmodelc + manifest.json)"]
    Engine -->|SXVC v1 stdin/stdout| Helper["Sonlo.app/Contents/MacOS/sonlo-xvc (Swift CoreML + Accelerate)"]
    Helper -->|GPU FP32| S1["xvc_acoustic_fp32.mlmodelc"]
    Helper -->|GPU FP16| S2["xvc_main_fp16.mlmodelc"]
    Helper -->|ANE FP16| S3["xvc_eres2net_fp16.mlmodelc"]
```

### 模块划分与架构不变式

| 层 / 文件 | 职责与安全不变式 |
| --- | --- |
| `crates/sonlo-runtime/src/xvc/{manifest.rs,supervisor.rs}` | 扩展 `RuntimeManifest` 兼容 schema `v1`（Python 既有测试与开发回退）与 schema `v2`（`runtime_kind: "coreml"`，强制校验 `models.{acoustic,main,speaker}` 目录内全部常规文件大小与 SHA-256、零符号链接、禁止 unlisted 文件）。`VerifiedRuntime` 改为内部枚举 `VerifiedBackend::{Python, CoreML}`。`WorkerSupervisor::spawn` 对 `CoreML` 仅拉起 `current_exe()` 同级签名可执行文件 `sonlo-xvc`（传 `--model-dir <verified_root>`，严禁从 `PATH` 或未验证环境变量解析），清空环境变量仅保留 `PATH`/`TMPDIR`/`HOME`（供 Core ML 缓存编译计划，零 API key / profile key）。 |
| `apps/macos/Sources/SonloXVCCore/` & `Sources/SonloXVC/` | 新增纯 Swift 库 `SonloXVCCore` 与可执行目标 `sonlo-xvc`（仅链接 Apple `CoreML`、`Accelerate`、`Foundation`，零三方依赖）。实现：1) `SXVC` v1 52 字节小端帧编解码与 `dup(STDOUT_FILENO)` stdout 隔离；2) `Accelerate/vDSP` 24k↔16k 有状态重采样、`Conditioner`（40 Hz HPF + 因果 RMS AGC）、`StreamState`（`HISTORY=6400 + WINDOW=3840 = 10240`，余弦交叉淡化 + 精确 0 漂移 drain）；3) 注册期 `speaker_consistency`、128-bin Slaney Mel（静态 `[1,128,253]`）与 80-bin Kaldi FBank + `xvc_eres2net_fp16.mlmodelc`（`.cpuAndNeuralEngine`）特征提取与 `XVCF` 序列化；4) 2 段 Core ML（`.cpuAndGPU` + `.cpuAndGPU`）流式转换。 |
| `apps/macos/build.sh` | 同步构建、拷贝并 ad-hoc 签名 `Sonlo.app/Contents/MacOS/sonlo-xvc`；冒烟检查新增验证 `sonlo-xvc` 存在可执行且 `Sonlo.app` 内**禁止**出现 `.mlmodelc` / `.mlpackage`（延续禁止 `.py`/`.pt`/`.safetensors`/`python3`）。 |
| `apps/macos/Sources/SonloMacCore/Services/XvcRuntimeInstaller.swift` | 负责 `F6` 全生命周期：Apple Silicon（`arm64`）与 `>= 3 GB` 目标卷空间预检；可注入 `XvcDownloadTransport`（默认 `URLSession` 支持官方源 / 国内镜像切换、HTTP `Range` 断点续传、实时字节与速率进度、`<= 3 s` 取消、零 API/档案密钥）；安全解压（仅允许普通文件/目录，拒绝符号链接、硬链接和 `..` 路径穿越）；调用 `PersonalVoiceClient.checkRuntime(at: stagedDir)`（经 Rust `verify_runtime_dir`）通过后原子替换 `xvc/` 并自动清理暂存；失败/取消保留分片缓存并提供**清理缓存**；支持**导入本地目录…**与**卸载并释放空间…**（保留加密 `voice-profiles/`）。 |
| `apps/macos/Sources/SonloMacCore/Model/{AppModel.swift,PersonalVoiceState.swift}` & `UI/Settings/{PersonalVoiceSection.swift,XvcInstallerSheet.swift}` | 在 `PersonalVoiceSection` 预留的 Phase 2 槽位接入：**一键安装 X-VC…**、**导入本地目录…**、安装确认弹窗（设备/空间预检、下载源切换、开源许可说明）、安装中进度与**取消安装**、失败续传/切源/清理缓存、已就绪磁盘占用/**打开目录**/**修复安装…**/**卸载并释放空间…**；全程遵守会话/PTT 互斥锁（`F6-AC1`/`F6-AC7`）与 `700x460 pt` 浅/深色布局。 |
| `scripts/xvc-coreml-export/export_xvc_coreml.py` | 仓库内置可复现离线转换打包脚本：从上游 `xvc.pt` 裁剪冗余态、导出 3 个 `.mlmodelc`（`xvc_acoustic_fp32`、`xvc_main_fp16`、`xvc_eres2net_fp16` 显式输出 `spk_emb`）、生成 schema v2 `manifest.json`（全量 SHA-256）并打包 `.tar.zst` + 校验和清单（通过 `ruff` 与 UTF-8 可移植性门禁）。 |

### 强制 TDD 测试边界

1. Rust (`crates/sonlo-runtime/tests/integration/xvc.rs`)：schema v2 `coreml` 清单有效/缺模型/篡改 1 字节/符号链接/未列文件拒绝、`WorkerSupervisor::spawn` 环境变量隔离（零 `GEMINI_API_KEY`）。
2. Swift `SonloXVCCore` (`Tests/SonloMacTests/SonloXVCTests.swift`)：`SXVC` v1 帧往返与坏魔数/超长帧拒绝、`StreamState` 0 样本漂移（含短句 `< 240 ms`、`160 ms`、`200 ms`）、`Conditioner` 与 `speaker_consistency`、128-bin Mel & 80-bin Kaldi FBank 形状与有限性、`XVCF` 特征序列化与校验。
3. Swift `XvcRuntimeInstaller` & UI (`Tests/SonloMacTests/XvcInstallerTests.swift`)：`2.9 GB` 拒绝 vs `3.0 GB` 通过（`F6-E1`）、`x86_64` 拒绝（`F6-E2`）、在线下载→SHA-256→解压→`verify_runtime_dir`→原子激活与零密钥（`F6-E3`）、1 字节篡改不污染已有 `xvc/`（`F6-E4`）、取消 `<= 3 s` + HTTP Range 续传 + 清理缓存（`F6-E5`）、本地目录导入有效 vs 符号链接/缺失（`F6-E6`）、卸载释放 `xvc/` 且保留加密档案并回退默认音色（`F6-E7`）、会话中/按住 PTT 阻断安装与卸载（`F6-E8`）、`700x460 pt` 安装弹窗与引擎卡布局。
4. 实机端到端冒烟：用 `.tmp/xvc-prototype/` 已导出的真实 2 段 Core ML `.mlmodelc` 启动编译后的 `sonlo-xvc`，跑通真实 `HELLO -> LOAD_MODEL -> EXTRACT -> LOAD_FEATURES -> WARMUP_STEP -> BEGIN_TURN -> STEP -> DRAIN -> SHUTDOWN`，验证 0 漂移与真实延迟。

---

## Phase 1：音色选择信息架构重构（Voice IA Redesign）

本节以已确认的产品契约 [doc/personal-voice/product-design.md](product-design.md)（commit `9fea66a3a6d982716936c05808374ab6fb8e5c8a`，`product-design: REUSE`，覆盖 `F5`、`F5-AC1..AC13`、`F5-E1..E24`、`SC6`）与界面稿 [voice-settings.html](voice-settings.html) 为准。仅涉及 `apps/macos` Swift 层，不改动 Rust crate、本机引擎协议或持久化偏好键；Phase 2（`F6` 内置 X-VC 安装器）不在本阶段实现。

```mermaid
flowchart TD
    Root["SettingsRootView"] --> General["GeneralSettingsView (通用)"]
    Root --> Voice["VoiceSettingsView (音色选择)"]
    General --> Meeting["MeetingPreferencesSection (会议偏好迁入)"]
    Meeting -. "打开编辑器按需拉取目录" .-> PageState["VoicePageState"]
    Voice --> Card["顶部当前生效状态卡 (只读模型 + 前往模型 + 会话/覆盖/恢复)"]
    Voice --> Seg["三选一来源分段 (默认音色 / 我的音色 / Gemini 预设)"]
    Seg -->|仅切换浏览面板| PageState
    Seg --> DefaultPane["默认音色面板"]
    Seg --> PersonalPane["PersonalVoiceSection"]
    PersonalPane --> Library["本机音色库 (录制/选用/对比/重命名/删除)"]
    PersonalPane --> Engine["本地转换引擎 (X-VC 状态/就绪档位/路径/复制/重新校验 + Phase 2 槽位)"]
    Seg --> GeminiPane["Gemini 预设面板 (即时搜索 + 稳定序就地勾选 + 试听)"]
```

### 状态归属与纯函数边界

| 组件 / 文件 | 职责与不变式 |
| --- | --- |
| `Model/VoicePageState.swift` | 新增 `VoiceSourceTab`（`.defaultVoice` / `.personal` / `.gemini`）与 `selectedTab`、`searchQuery` 两个非持久化浏览态。仅在进入 `.voice` 页面时按 `model.selectedVoiceSource` 初始化 `selectedTab` 并清空 `searchQuery`；页内切分段或 `retry` 不改写 `model.selectedVoiceSource` 也不触发 X-VC 检查。提供 `loadCatalogIfNeeded(_ model:)` 供通用页会议偏好编辑器按需加载目录（普通浏览零网络/零 X-VC 检查）。重构 `VoiceListOrdering` 为稳定目录序（不再抽离置顶），新增 `geminiRows(catalog:selected:query:)` 支持不区分大小写的名称/风格关键词过滤。 |
| `Model/AppModel.swift` | 新增只读派生展示属性 `effectiveVoiceName`、`effectiveVoiceSourceLabel`、`effectiveModelSummary`（复用 `resolveVoice(nil)` 保持与启动/预告单一事实源一致），以及 `PersonalVoiceRuntimeDisplayState`（`未检查` / `已就绪` / `未安装` / `校验失败`）和 `isPersonalVoiceEngineReadyForTier`（仅在运行时校验就绪或当前个人音色会话已确认就绪/准备中/过载且无运行时缺失故障时显示转换档位）。 |
| `UI/Settings/VoiceSettingsView.swift` | 顶部状态卡统一收敛当前生效音色/来源/只读模型/**前往模型**、准备中/**本次会话**/**下次启动**/**停止会话**、一次性会议覆盖与**取消本次偏好**、会话级故障恢复（**重试** / **重启会话** / **切换至 200 ms 稳态档** / **改用默认音色**）。移除页内「默认翻译模型」Picker 与 `MeetingPreferencesSection`。中部渲染带当前生效来源圆点标记的三选一分段；**Gemini 预设**提供即时搜索框、无匹配清空按钮与稳定序就地勾选（点击不滚回页顶）。`PersonalVoiceRecordingSheet` 挂载在页面根部，保存后自动切到 `.personal` 并滚动到 `focusID`。 |
| `UI/Settings/PersonalVoiceSection.swift` | 拆分为两个独立分组：**本机音色库**（无 Google 密钥可用，录制/选择/对比试听/重命名/删除）与**本地转换引擎（X-VC）**（展示 4 态组件状态、就绪时展示**转换档位**、缺失/校验失败时展示原因、实际路径、**复制路径**与**重新校验**，Phase 1 不放无后端假安装按钮，留出干净槽位给 Phase 2）。 |
| `UI/Settings/GeneralSettingsView.swift` & `MeetingPreferencesSection.swift` | 将 `MeetingPreferencesSection` 迁至**通用**页紧邻**翻译语言**与**会议开始时提示开启翻译**；在点击**添加应用**/**编辑**时调用 `model.voicePage.loadCatalogIfNeeded(model)`；保留全部增删改、单次覆盖、PTT 锁定与 `700x460 pt` 可用性。 |

### 测试覆盖与验证门禁（TDD 先行）

1. `VoiceTests.swift`：验证 `VoiceListOrdering` 稳定目录序、就地勾选不置顶、大小写不敏感的名称/风格搜索与离线已选回退（`F5-AC13`、`F5-E23`）。
2. `OfflineVoiceTests.swift`：更新 `VoiceSettingsView.selectVoice` 断言（保持 PTT 阻塞与释放后生效，无强滚页顶）。
3. `PersonalVoiceLayoutTests.swift`：在 `700x460` / `820x600`、浅色/深色模式下验证顶部状态卡、三选一分段、本机音色库与 X-VC 引擎卡分离（就绪显示**转换档位**、缺失/失败显示原因/路径/**复制路径**/**重新校验**且隐藏档位）、移除模型选择器与会议偏好编辑器、零横向溢出、零控件重叠及长名称截断（`F5-AC4..AC8`、`F5-E5`、`F5-E6`、`SC6`）。
4. `UILifecycleTests.swift`：
   - 更新 `MeetingPreferenceEntryAtMinimumWidth` 在**通用**页验证会议偏好并跨页验证**音色选择**顶部状态卡的一次性覆盖与**取消本次偏好**（`F5-E24`）。
   - 更新 `sharedVoiceScrollChangesOnlyOnSelection` 为稳定序无跳动勾选 + 即时搜索/清空搜索 + 来源分段切换不改选（`F5-E22`、`F5-E23`）。
   - 保持 `settingsWindowKeepsSizesAfterLayoutAcrossSections`、`settingsSidebarClickMovesFocusFromGeneral`、`sharedVoiceSetupRetryAndReopen`、`sharedVoiceModelLayoutAndKeyReplacement`、`fnPermissionHintKeepsRecorderAlignedAtMinimumWidth` 与菜单栏测试全绿。
5. 门禁：`swift test --package-path apps/macos --scratch-path target/swift-macos --no-parallel`、`./apps/macos/build.sh --smoke-only`、`./scripts/lint.sh` 与独立跨厂商 `verify`。

---

## macOS 个人音色架构修订

本节以 [已确认的产品设计](product-design.md) `5b38cc6` 为准，覆盖 F5-AC1 至 F5-AC12、F5-E1 至 F5-E21 和 SC6。保留 F1 至 F4、SC1 至 SC5。下文 PR1 至 PR3 记录原始接入过程。若旧 PR3 的交互说明与本节冲突，以本节为准。本文指定后续实现，不表示应用已具备这些行为。

```mermaid
flowchart LR
    Sheet["录制与对比弹窗"] -->|名称草稿与保存方式| App["AppModel"]
    App -->|列档案、改名、删除| Client["PersonalVoiceClient"]
    Client -->|本机 JSON Lines| Helper["sonlo-engine"]
    Helper --> Store["ProfileStore"]
    Store --> Files["原 SVP1 特征与加密名称目录"]
    App -->|全局选择与一次性会议偏好| Route["VoiceResolver"]
    Route --> Next["下次启动预告"]
    Route -->|启动参数不含自定义名称| Session["翻译会话"]
    Session -->|实际配置| Now["本次会话"]
    Sheet -->|指定档案和样音| Player["物理耳机或扬声器"]
```

### 调用链和需要改变的行为

| 入口 | 代码基线 `634d5fc` | 设计约束 |
| --- | --- | --- |
| 打开音色选择 | [VoicePageState.refresh](../../apps/macos/Sources/SonloMacCore/Model/VoicePageState.swift) 调用 [AppModel.refreshPersonalVoice](../../apps/macos/Sources/SonloMacCore/Model/AppModel.swift)，先校验 X-VC，再列档案 | 打开页面只读取档案和名称。Google 目录独立按需加载，普通浏览不做 X-VC 文件检查。 |
| 录制完成 | [录制弹窗](../../apps/macos/Sources/SonloMacCore/UI/Settings/PersonalVoiceRecordingSheet.swift) 收到成功就关闭。AppModel 提取成功后立即选用 | 先在原弹窗内对比。音色档案、名称输入和全局选择具有不同的提交时机。 |
| 试听 | [个人音色区域](../../apps/macos/Sources/SonloMacCore/UI/Settings/PersonalVoiceSection.swift) 使用记住的档案或列表首项 | 由用户打开的具体档案决定试听对象。另一行被勾选也不能改变试听对象。 |
| 会话启动 | [AppModel.launchAttempt](../../apps/macos/Sources/SonloMacCore/Model/AppModel.swift) 先解析会议偏好，再设置个人音色对应的模型、预设和备用模型 | 预告和实际启动共用同一解析逻辑。本次会话只展示引擎确认的配置。 |
| 改名与删除 | [ProfileSummary](../../crates/sonlo-runtime/src/profile/store.rs) 只有编号、版本及创建时间，既有索引拒绝未知字段。删除先移除特征文件再更新索引 | 名称与音色身份分离。删除有部分完成的可能，错误返回本身不能证明原档案完整。 |

### 方案比较和裁决

`product-design: RUN`，Builder / interactive，合同已确认，无待定默认项。新增持久化名称、跨进程命令和并发恢复，原三阶段评审未覆盖这些变化。`arena: RAN`，两份只读候选均完成。

| 候选 | 归属和接口 | 取舍 |
| --- | --- | --- |
| A，采用 | Rust `ProfileStore` 将全部名称加密为一张表，提供 catalog、rename、save_named、delete_named | 现有索引锁可保护补名和查重。改名只写一份小文件。代价是改名要重写整表，目录损坏会同时影响所有显示名称。 |
| B，未采用 | 每个档案一个加密 `<id>.name`，由 `list_named` 和 `set_name` 管理 | 单档损坏影响范围小。全局查重需要读取多份文件。候选要求改名也拿本地任务或删除租约，会阻止 F5-E19 的会中改名。 |

- **评审。** 依次按产品覆盖、隐私与兼容、并发恢复、状态归属、可测试性评分，每项 5 分。独立评审给 A 5/5/4/5/5，B 3/4/4/4/4。主线程复核给 A 4/4/3/5/4，B 2/3/2/3/3。两边都低估了取消和多文件写入的中断窗口。首选 Claude Opus 5.5 配额耗尽，改由 DeepSeek V4 Pro 评审。评审与 B 同模型系列，主线程按代码及 F5-E19 复核，不沿用其分数。
- **合并与修正。** 采用 B 的独立名称值校验和删后不复现的测试思路。保留 A 的先写名称后发布索引，避免新档案已可见却缺预填名。通过意图记录恢复，不接受先发布再补名。去掉两份提案自行添加的 64 字符限制。仅保留既有传输边界。两案都不将名称写入 SVP1 或明文索引。
- **验证范围。** 本次为架构审查。用内存模型复现旧库与名称文件丢失无法区分的问题，已补迁移标记。模型核对了 8 种初始化组合和 8 个创建、删除中断点，每个中断点连续恢复两次。这些结果不证明文件系统和实际进程的行为。

### 加密名称目录

名称由 Rust `ProfileStore` 管理。Swift 只持有可丢弃的显示快照和未提交输入。保留 [原索引的三个字段](../../crates/sonlo-runtime/tests/integration/profile.rs)、`<id>.svp` 的 SVP1 格式和现有偏好键。名称更新不重写生物特征，不读取模型文件，实时回调不接触目录。

```rust
struct NamedProfile { summary: ProfileSummary, display_name: ProfileName }
struct ProfileName(Zeroizing<String>); // 非空、已去首尾空白
struct CatalogRevision([u8; 32]);
struct NamedCatalog { revision: CatalogRevision, rows: Vec<NamedProfile> }

// ProfileStore 的目标操作
fn catalog(&self, key: &ProfileKey) -> Result<NamedCatalog, ProfileError>;
fn save_named(&self, model_hash: &[u8; 32], feature_version: u16,
              features: &[u8], key: &ProfileKey, commit: &CommitGate)
              -> Result<NamedProfile, ProfileError>;
fn rename(&self, id: ProfileId, expected: CatalogRevision,
          input: &str, key: &ProfileKey) -> Result<NamedProfile, ProfileError>;
fn delete_named(&self, id: ProfileId, expected: CatalogRevision,
                key: &ProfileKey) -> Result<(), ProfileError>;
```

- 新文件 `voice-profiles/names.svpn` 包含魔数 `SVN1`、随机 24 字节 nonce 及带认证标签的密文。使用现有 XChaCha20Poly1305、系统随机源及 Keychain 中的 ProfileKey。每次重写使用新 nonce。将固定用途 `Sonlo/voice-profiles/names` 和魔数作为认证附加数据，隔离 SVP1。加密内容为按合法 ID 排序的映射，ID 和名称同时受认证。拒绝未知版本、重复键、空值和认证失败，绝不把无法解密解释成空目录。密钥和明文缓冲区沿用 Zeroizing，名称类型、请求与回复禁止自动打印明文。
- 名称按 Rust `str::trim` 去除首尾空白。保留内部空白、大小写和原始 Unicode 序列，按去空白后的 UTF-8 字节完全相等查重，排除自身。Swift 的 String 相等可能合并不同的 Unicode 序列，前端提示不能替代 Rust 最终判断。无额外 64 字符上限。名称相同的 Gemini 预设不参与查重，由来源标签区分。
- 首次补名时先读取已有名称，按 `(created_at_unix, id)` 遍历未命名档案，逐个占用最小可用正整数。一次提交整张表。删除或重命名后已有编号不重排。并发创建共享此分配器。目录版本取原始索引和密文文件的带长度前缀 SHA-256 摘要，不散列裸名称。改名与删除传入打开编辑器或确认框时的版本。冲突时刷新并保留输入，禁止旧窗口覆盖新名称。
- 所有目录读改写持有同一个 `.index.lock`。拆分内部 `list_locked` 与公开入口，防止二次加锁。需要租约时先取现有操作租约，再在短暂的存储阶段取索引锁。禁止持锁等待录音、模型推理、Keychain、IPC 回调或用户确认。改名只取索引锁。[现有租约](../../crates/sonlo-runtime/src/profile/lease.rs) 的 local 和 delete 都会拒绝正在使用的音色，不能用于改名。目录由单独的短生命周期 helper 操作，不能阻塞会话命令循环。

### 首次迁移和目录缺失

单独保存只含格式标识 `SVN1` 的 `names.initialized`，不包含身份或名称。与名称文件同目录、同权限、同锁。新库在首次写入前先原子创建空索引。旧库保持原索引不变。先写入并同步认证过的名称目录，再原子创建并同步标记，最后才报告迁移成功或允许用户改名。即使删完最后一个档案也保留空的加密目录和标记。普通空库浏览不需要解密。后续首次写入前须校验已存在的空目录，禁止盲目换密钥。

| 标记 | 名称文件 | 处理 |
| --- | --- | --- |
| 无 | 无 | 只有完整旧库走认证和补名。全新空库在首次创建时初始化。 |
| 无 | 有 | 可能中断在写标记前。先认证并核对 ID，保留已有值，完成标记。认证失败时不写入。 |
| 有 | 有 | 认证后按正常流程读取。仅对随后由旧客户端新增的未命名档案补名。 |
| 有 | 无 | 返回 `catalog_unreadable`，保留选择，禁止补名、改名和任何覆盖写入。提示恢复完整目录后重试。 |

标记损坏或索引缺失但仍有既有文件时也停止写入。先判定文件状态，再处理空库快速路径。旧版 SVP1 的认证只验证原有头部、身份和密文，不依赖外置模型。加载会话仍独立执行原有模型兼容检查。标记只用于区别单个文件丢失和旧库，不能证明整套文件没有被一起回滚或删除。

### 提交、取消和恢复

以 `index.json` 为档案可见性的唯一依据。目录内私有文件使用 0600，目录使用 0700。每次替换使用同目录独占临时文件，写完同步文件，原子替换后同步父目录。拒绝符号链接和异常文件类型。单次 rename 只保证单文件替换，需要按下面的顺序保证多文件操作可恢复。

| 操作 | 提交点 | 中断与恢复 |
| --- | --- | --- |
| 初次补名、改名 | 校验版本和重复名称后替换名称密文 | 写入前失败，旧名称有效。提交后丢回执，重读目录确认。相同档案已是目标名时可确认完成。 |
| 创建 | 先完成提取并关闭 worker。写新 SVP1 和包含预填名的目录，最后替换索引 | 索引提交前取消或失败，清理本次新文件和多余名称。索引提交后档案存在，回执丢失也只刷新，不重提取或自动改选。 |
| 删除 | 先取得按 ID 的删除租约，确认可读、版本匹配及未被占用。准备去掉目标的名称密文和索引，先提交索引使 ID 失效 | 提交前失败不改选择。提交后删除 SVP1、目标试听缓存并替换名称密文。清理失败进入待清理状态，阻止加载已失效 ID，不把部分完成报告成“删除失败且档案完整”。 |

在锁内先落盘一条私有意图记录，只有操作种类、随机档案 ID 和受控临时文件后缀，不写姓名、路径或密钥。创建或删除结束并确认清理完毕后移除记录。进程退出后，下一个存储入口先检查记录和索引。新 ID 尚未入索引或删除 ID 已出索引时，只清理记录指向的残留文件和密文行。反向情况保留已提交档案，丢弃暂存文件。恢复步骤可重复。索引缺失且存在既有数据、索引损坏、密钥不可用或目录认证失败时停止写入，保留恢复材料。不能根据一次失败的列表请求清空偏好。旧客户端删除的孤立名称只在验证过的完整目录下移除。仅用新建或删除记录清理对应 ID，禁止通过扫描差集删除不相关的特征文件。旧版已写入的无名档案走同一补名路径。

[现有 load](../../crates/sonlo-runtime/src/profile/store.rs) 直接打开 SVP1。改为在同一索引锁内先验证 ID 和格式版本仍在索引，再打开文件。读者不能绕过已提交的删除。已有删除入口必须统一走受保护的流程，存在名称目录时不允许无密钥的删除路径静默绕过清理。保留无名旧库兼容。成功删除后只清除指向该 ID 的记忆和勾选，不自动激活记住的预设。

[现有提取](../../crates/sonlo-ffi/src/voice_operations.rs) 在 save 之前只检查一次取消，之后重新 list 寻找结果。改为 `save_named` 直接返回本次生成的摘要，在最终发布前将取消和提交仲裁为一次不可分割的状态转换。每个提取任务有独立的 `Pending → Cancelled | Committing → Committed | Failed`，由 helper 处理取消和写入方共享。取消先赢则禁止发布。提交先赢则按索引判定结果。取消指令的 ok 只表明收到了指令。Swift 不把 task 取消等同于存储回滚，不以时间或列表差集猜测新 ID。断连或超时后重新同步，仅对匹配 task ID 的成功结果打开比较页。

### 本机引擎协议

沿用 JSON Lines v1 的请求 ID、外层 reply、错误白名单和任务事件。新增能力 `personal_voice_names_v1`。只有 hello 同时具备 `personal_voice` 和新能力才发送下表操作。保留原无名列表命令及普通会话能力。旧 helper 缺能力时提示更新应用，禁止把名称塞进旧命令、自动切声音或发送相关密钥。打包验证必须检查新能力。同步更新 PackagingSmokeTests 中的成功和缺能力样例。禁止把 names.svpn、names.initialized、事务记录或整个 voice-profiles 目录打入应用包。

| 命令 | 参数与返回 |
| --- | --- |
| `personal_voice_catalog` | 可选 `profile_dir`、`profile_key` 和 `cursor`。先无密钥探测。空库直接返回空页，非空或需要恢复则返回 `profile_key_required`。Swift 在后台用 `loadProfileKey()` 读取后重发。回复 `personal_voice_catalog` 含 `revision`、`rows`、可空 `next_cursor`。行在旧摘要外增加 `display_name`。 |
| `personal_voice_rename` | `profile_id`、`expected_revision`、`display_name`、`profile_key` 和可选 `profile_dir`。成功返回 `ok`，随后刷新。相同名称可跳过写入，但选用前必须确认目标仍存在。 |
| `personal_voice_delete_named` | 同改名，去掉 `display_name`。确认框绑定 ID 和版本，成功返回 `ok`。无回执时先查目录，避免重复执行不确定的删除。 |
| `personal_voice_extract` | 保留原 task ID、accepted 和结果事件。新客户端要求新能力。写入时分配预填名，结果仍只带原摘要。客户端按返回的 ID 关联目录，刷新失败只重试目录，不能再次提取同一 WAV。 |

- 版本以 64 个小写十六进制字符表示 32 字节摘要。游标为含 revision 和 offset 的对象，分别表示目录版本和下一个行的非负整数偏移，按稳定顺序分页。每页校验版本、游标进展和 ID 唯一性。版本变化丢弃部分页并重新读取，不能用半页判定档案被删除。仅在完整快照到达后发布。延续 [Rust 命令帧](../../crates/sonlo-ffi/src/bin/sonlo-engine.rs) 的 65,536 字节上限和 [Swift 回复帧](../../apps/macos/Sources/SonloMacCore/Engine/EngineExchange.swift) 的 1,048,576 字节上限，均按实际编码后的整行计算，不含 LF。分页按回复大小切分。改名命令超出传输上限时本机拒绝发送、保留输入并提示缩短，不截断存储。
- 新增稳定错误码 `profile_key_required`、`name_empty`、`name_duplicate`、`catalog_changed`、`catalog_unreadable`、`cleanup_pending`。同步 Rust reply 和 Swift 解码白名单、错误映射及测试。钥匙串失败沿用 `invalid_key`，会话占用沿用 `session_active`。删除清理待完成时明确提示并重读，不能误报已删档案仍可用。不可读目录不单凭错误就清空缓存或生成替代密钥。
- 钥匙串读写经 `ProfileKeyStoring` 注入。只有确认全新空库且首次提取需要密钥时才允许创建。不能以吞掉错误的 hasProfileKey() 代替可抛错的读取。既有档案缺密钥时禁止用新密钥覆盖。旧版无名档案首次补名前，须用既有密钥认证原 SVP1，无需模型文件。新格式必须验证名称目录密文。读取有错时保留可重试路径，其他来源仍可用。
- 名称仅在 App 与捆绑 helper 的本机管道中传输。Swift 请求、结果、输入草稿和 Rust DTO 的调试输出脱敏。不得复制到 `UserDefaults`、明文索引、文件名、日志、诊断导出、命令行参数、环境变量、Python worker、Gemini 或 `speechConfig`。沿用原会话协议、签名方式、包内样音和外置 X-VC 目录，保持六个 crate 的依赖方向。

### Swift 状态和接口

以下签名描述目标边界，应用代码仍在原基线。名称、正在试听的对象和保存的声音分开传递。新类型只在 SonloMacCore 内使用。

```swift
struct VoiceRef: Hashable, Sendable {
    let id: String
    let version: UInt16
    init(validating id: String, version: UInt16) throws
}
struct NamedVoice: Identifiable, Sendable {
    let ref: VoiceRef
    let name: String
    var id: String { ref.id }
}
enum VoiceUse: Equatable {
    case standard(model: TranslationModel?, backup: TranslationModel?, preset: GeminiVoice?)
    case personal(VoiceRef, PersonalVoiceStepTier)
}
enum VoiceIntent { case record, compare(VoiceRef), use(VoiceRef), recheck }
enum SaveChoice { case saveOnly, use }
enum RecordingStep {
    case consent, capturing(String), extracting(String)
    case comparing(ComparisonDraft), submitting(ComparisonDraft, SaveChoice)
    case rejected(String)
}
struct ComparisonDraft {
    let target: VoiceRef
    let expected: CatalogRevision
    var input: String
    var sample: PersonalVoicePreviewSample
}
enum VoiceResolver {
    static func resolve(source: VoiceSourceSelection, tier: PersonalVoiceStepTier,
                        model: TranslationModel?, backup: TranslationModel?,
                        meeting: MeetingPreference?, available: [VoiceEntry]?) throws -> VoiceUse
}
```

- `VoiceRef` 在协议或偏好边界校验 32 位小写十六进制 ID 和正版本。使用已有 ID 校验。显示名称永远不作为字典身份、路径、Gemini 预设或档案版本。按 ID 构造有序列表和查询表，拒绝重复 ID 与不匹配的版本。预设保留原 `VoiceListOrdering` 顺序规则，在已选预设与剩余预设间插入个人分区。列表仅按 `selectedVoiceSource` 打勾。
- `@MainActor AppModel` 继续拥有选择、会话和安全事件。将 `sessionVoice(for:)` 与 `launchAttempt` 中的声音分支合并到 `VoiceResolver.resolve`。设置和菜单只读取同一份派生展示值，不在 View 中重新判断会议覆盖。保留 `VoiceSourceSelection` 现有持久化表示，改名不进入 `LaunchSelection` 的相等性判断。
- `@MainActor PersonalVoiceState` 持有本地目录快照、组件检查结果和有作用域的故障。用 `RecordingStep` 驱动一个弹窗，取代由多个布尔值和时长猜测提取完成的做法。录音器提供真实时长及终止结果。计时与手动结束竞争时，每个 task ID 只进入一次提取。提取成功后只保留档案引用和对比草稿，取消和退出继续清除临时 WAV。
- `VoicePageState` 负责页面可见性和云端目录请求。将原有 `refreshPersonalVoice()` 拆成 `refreshProfiles() async` 和 `perform(_ intent: VoiceIntent) async`。页面打开只列档案，未配置 Google 密钥不阻断本地路径。显式录制、对比、选用、重新检查才调用 `PersonalVoiceClient.checkRuntime()`。失败时保留勾选和目录，展示实际路径、复制和重查。录制必须先通过组件检查，再由用户主动授权麦克风并确认声音使用权。会话启动和提取仍独立做真实校验。
- `PhysicalPreviewPlayer` 继续独占已验证的物理输出，沿用共享播放器协调和设备变化监听。比较对象显式绑定 `VoiceRef` 和同一个 sample。原版只读内置样音，转换版只用目标档案。合并关闭、切换档案、换语种、按键、停止、离页和安全事件的取消路径。保留 generation 校验和迟到文件清理。试听失败只更新对应对比区，不清空名称草稿，不覆盖会话故障。

Swift 的 `PersonalVoiceClient` actor 提供 `catalog() async throws -> VoiceCatalogSnapshot`、`rename(_ ref: VoiceRef, input: String, expected: CatalogRevision) async throws`、`delete(_ ref: VoiceRef, expected: CatalogRevision) async throws`。快照包含版本、有序行及按 ID 的只读投影。引擎传输隔离在 `EngineClientControlling` 实现中。用同一版本值而非显示名称做乐观并发控制。

### 事件提交顺序

1. 进入录制前检查会话、PTT 和组件。20 秒起允许完成，30 秒自动结束。最终按 WAV 的 PCM 数据字节数校验时长，再执行既有质量检查。提取返回具体档案，移除提取路径中的 `selectPersonalVoice`。原弹窗进入 comparing，默认不播放，旧勾选不变。
2. `finishComparison(_ draft: ComparisonDraft, choice: SaveChoice) async` 冻结提交对象。使用前再次检查组件。按目标 ID 提交名称，成功才发布新目录。仅保存保持选择。使用时再次核对同一操作、目标 ID 和档案格式版本、按键和会话条件，再调用唯一的 `changeVoice`。提交中防止双击。名称已写入但已禁止切换时保留名称和原选择，不在松键后补执行。输入冲突或写入错误回到原草稿。若目录版本冲突，重新获取目标当前名称，保留用户输入，重新确认后再绑定新版本提交。不得自动覆盖其他窗口的修改。Esc 在对比页丢弃尚未提交的改名。已发送的写入以实际提交结果为准。
3. 建立独立的目录刷新代次和交互令牌。启动写操作时废止旧读结果，结束后重读权威快照。写操作串行，禁止旧查询、旧视图任务、关闭页面后的检查结果重新选用或弹窗。Actor 在 await 时可重入，不能单靠 actor 保证跨调用顺序。待用选择变更或用户主动选了其他行时废止旧选用令牌。
4. 语音相关操作在入口和异步提交前共享按键判定。覆盖 `hotkeyState` 的 held、awaitingRelease 和已发送的 down，不能只看 `isPTTPressed`。当前 `hotkeyState` 标有 `@ObservationIgnored`，应让原枚举参与观察，派生只读的 `voiceChangesBlocked` 供视图和命令共用。不要另存同步布尔值。准备或会话运行时禁用录制、提取和个人试听。只保护实际启动中或已确认的档案免于删除，同时保留 Rust 删除租约。改名无需占用音频设备或重启会话。
5. 区分组件、录制、试听、会话准备、单句过载和 worker 故障。重查组件只查组件，重试试听只重试原目标。仅 160 ms 单句过载推荐 200 ms，切档或改默认音色只影响下次。会中会执行重启的按钮明确写“重启会话”。不自动转原声。停止或锁屏先执行现有同步静音路径，撤销交互令牌，不等待文件锁或 helper 完成。

### 会话解析和状态归属

以“全局选工作会议，下一场指定 Kore”为例。全局勾选始终指向工作会议。启动前预告显示一次性的 Kore。首场启动带 Kore，使用配置的翻译模型与备用策略。收到引擎确认后，**本次会话**据实展示 Kore，**下次启动**展示工作会议和 Gemini Live。改名只替换按 ID 查到的文字。结束后再次启动，个人音色才进入翻译链。

| 事实 | 唯一来源 | 不能代替它的值 |
| --- | --- | --- |
| 全局勾选 | `AppModel.selectedVoiceSource`，由 `SettingsStore` 持久化 | 正在试听的档案、记住的 Gemini 预设和上次个人档案 |
| 本次采用的声音、模型和步长 | 当前 session ID 对应的 `confirmedSession.configuration` | 设置值、名称、正在准备的请求 |
| 准备期间的占用 | 已提交的会话启动请求，直到停止或本次确认 | 刚改选的下次档案 |
| 下次启动 | 最新全局选择、已启用模型、待用会议偏好和目录可用性 | 本次已消费的会议偏好 |
| 录制和试听对象 | 当前弹窗或音色行明确绑定的档案 | 勾选、首行和上次记住的 ID |

解析规则沿用 [MeetingPreference.resolvedVoice](../../apps/macos/Sources/SonloMacCore/Model/MeetingPreference.swift)。区分目录未知与成功加载但为空。前者沿用有效的已存预设，后者不能用已知失效的预设。有效的会议预设只覆盖下一次，取消偏好立即重算。没有指定预设且全局为个人音色时跟随该档案。保留既有的非个人音色逻辑，包括会议明确使用默认音色时不强套全局 Gemini 预设。会话重试沿用现有 activeMeeting 规则，只有实际启动消费待用偏好，绘制页面没有副作用。

启动与预告使用相同的纯函数。个人分支只生成 LivePrompt、档案引用和步长，预设和备用均为空。普通分支沿用默认模型与备用策略，不携带个人密钥。仅在引擎适配处装配密钥并沿用 hello 能力检查。不要把名称目录的读取作为启动翻译或处理锁屏的同步前置条件。设置中的默认模型和备用模型不变。切换模型继续执行原来的重启规则。切换声音和档位只写下次配置。

准备中展示目标名称并禁用说话。未收到配置时使用已有“配置未知”语义，缺少实际步长时不能拿新设置补齐。按实际模型、声音来源与身份、适用步长比较两次配置，只有不同时显示下次配置。名称解析是最后一步。保留 `needsSessionRestart` 对输入和监听等设置的既有判断，不能用它代替声音差异比较。重名时给出来源，截断只在显示层发生。

### 文件范围和实施顺序

1. 存储层先固定旧库兼容、并发和故障注入用例。改动 `crates/sonlo-runtime/src/profile.rs`、`profile/{store,envelope,names}.rs` 和 `crates/sonlo-runtime/tests/integration/profile.rs`。新增 names 模块。复用 `profile/lease.rs`，无需改动调度器或实时音频回调。注入私有文件提交故障点，覆盖每个提交点前后和两次连续恢复。
2. 再接通 Rust helper 和 Swift 协议。范围为 `crates/sonlo-ffi/src/{voice_operations.rs,dto.rs,bin/sonlo-engine.rs}`、`crates/sonlo-ffi/tests/integration/personal_voice.rs`、`apps/macos/Sources/SonloMacCore/Engine/{EngineProtocol,EngineExchange,EngineProcessClient}.swift` 与 `apps/macos/build.sh`。测试同一组 v1 帧、能力缺失、错误码、超长帧、分页变化和密钥脱敏。抽取任务提交仲裁限于本地操作，不改变实时会话取消机制。
3. 再接通 Swift 状态和视图。以下路径相对 `apps/macos/Sources/SonloMacCore/`。改动 `Services/PersonalVoiceClient.swift`、`UI/MenuBar/MenuBarPresentation.swift`、`Model/{AppModel,PersonalVoiceState,VoicePageState,MeetingPreference,SessionFailureMapper,VoiceResolver}.swift`、`UI/Settings/{VoiceSettingsView,PersonalVoiceSection,PersonalVoiceRecordingSheet,MeetingPreferencesSection}.swift`。新增 VoiceResolver。沿用菜单栏配置标题及已确认配置来源，仅按确认的 ID 查名称，不添加独立音色管理入口。若未打开过音色页，个人会话准备时按需加载名称。名称未到前显示“我的音色”，不得猜测具体名称。保留 `SettingsStore` 偏好布局、`PersonalVoiceRecorder` 录音约束和 `PhysicalPreviewPlayer` 输出边界。
4. 测试相对 `apps/macos/Tests/SonloMacTests/`，涉及 `{TestDoubles,PersonalVoiceTests,PersonalVoiceLayoutTests,VoiceTests,PhysicalPreviewTests,MeetingPreferenceTests,ConfirmedSessionTests,SettingsPersistenceTests,ProfileKeyStoreTests,EngineExchangeTests,EngineProtocolTests,PackagingSmokeTests}.swift`。用 `EngineClientControlling`、`ProfileKeyStoring`、`PersonalVoiceAudioCapturing` 和输出路由替身控制回执顺序。先冻结 Rust 与 Swift 的共享帧和测试样例，再接业务状态，最后改界面。

### 测试边界和交付证据

实现时先在原基线上固定以下行为。按层运行失败用例，再补实现，保留原有个人音色、会议偏好和安全测试的其他断言。用临时目录、内存密钥、可控挂起点和假引擎测试，不读取用户现有录音或钥匙串。

| 验收项 | 必须证明的结果 |
| --- | --- |
| SC1、SC6，E1、E7 | 无 Google API 密钥可列出并管理本地音色。打开页面、普通重试云目录、改名和启动预设会话时，运行时检查及 worker 启动均为 0。组件缺失时麦克风权限请求数为 0。旧检查晚到不能打开录制弹窗。 |
| SC4、SC6，E8、E9、E16、E17 | 修改 `offlineManagementKeepsCloudSetupAndDeletesRecording` 中“提取即选”的旧断言。19.9、20、30、30.1 秒分别拒绝、接受、接受、拒绝。原选 Kore，记住 A，新录 B。取消、Esc、仅保存、使用 B 四条路径分测。对比只传 B，同一语种用同一内置样音，原始 WAV 被清除。 |
| SC4、SC6，E13、E18 至 E21 | 用两个独立写入者竞争同名、补名、改名及删除。打断写入后重开，检查稳定编号、冲突提示和旧选择。覆盖迁移标记和密文的四种组合，包括删除最后一条后重开。错误密钥、已迁移目录缺失或损坏密文不得触发覆盖。用包含中文的唯一测试名称检查普通偏好、索引、临时文件、诊断、日志、启动参数和云请求均无明文。 |
| SC3、SC6，E2、E3、E15 | 录制拒绝给出具体重录原因。转换试听中切语言、拔耳机、换页、关窗、PTT、睡眠或锁屏。分别在渲染前后注入迟到成功，断言不再播放且临时文件清除。实机同时采集虚拟麦克风，试听贡献 0 帧。 |
| SC5、SC6，E4、E10、E11、E19 | 表驱动比较预告、发出的启动参数和确认后的展示，覆盖会议覆盖、未加载目录、已知失效、无配置回报及同名来源。改名期间会话启动次数不变。仅明确切换默认模型按原有规则重启。 |
| SC2、SC3、SC5、SC6，E5、E12、E14 | 准备时按键不补发。停止或锁屏不等待存储，旧会话就绪不复活。160 ms 单句故障后改 200 ms，本次仍为 160 ms，下一次为 200 ms。未显式重启时不重播、不透传、不自动启用预设。 |
| SC6，E6、E18 至 E21 | 在 700×460 和 820×600 pt、浅色和深色下验证单勾选、焦点、长名称、重名提示、中文 VoiceOver、确认框和按钮可见性。允许纵向滚动。保留菜单跟踪时麦克风子项身份不变。 |

**录音边界复核。** [VoiceWAV.pcm 和 finish](../../apps/macos/Sources/SonloMacCore/Services/PersonalVoiceRecorder.swift) 使用去掉 WAV 头的 Data，count 的单位是字节。[测试录音器](../../apps/macos/Tests/SonloMacTests/PhysicalPreviewTests.swift) 也按字节追加数据。24,000 采样点/秒 × 单声道 × 2 字节/采样点 = 48,000 字节/秒。时长条件为 `960_000 <= pcm.count <= 1_440_000`。用内置样音的格式头和合成 PCM 复跑 Swift 解析与时长判断，955,200 和 1,444,800 字节被拒绝，两端点均通过。该探针只验证格式和时长，不覆盖麦克风采集或语音质量。

完整验收按 [AGENTS.md](../../AGENTS.md) 串行执行。Rust 命令先设置 `export PATH="$HOME/.cargo/bin:$PATH"`。运行两组锁定的 workspace 测试、Python 3.12 离线 X-VC 测试、`swift test --package-path apps/macos --scratch-path target/swift-macos --no-parallel`、`./scripts/lint.sh` 和 `./apps/macos/build.sh --smoke-only`。实机用已校验的外置组件、获授权录音和耳机，复核准备、试听隔离、锁屏、故障恢复和共享屏幕的 30 分钟会议。记录构建提交、环境及结果。HTML 设计稿检查不能代替原生验收。

---

## 原三阶段接入记录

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
