# Product design: 启动时的备用翻译模型

- Status: Assumed (unattended)
- Mode: Builder
- Date: 2026-12-15

## Background

### Problem statement

假设用户开会前启动翻译，默认模型暂时不可用。手动切换会改掉下次启动的默认选择。

**Evidence.** 任务 16 要求保留主模型偏好和音色。现有[模型与音色约定](../macos-ui-redesign/product-design.md)的 F2-AC7、F2-AC8 和 F5 继续生效。本补充只规定备用选择与启动恢复。

## Solution design

### Recommendation

用户在「模型」页明确选择备用。Sonlo 只在新会话首次连接时尝试备用。两个模型共用 Google 密钥和音色选择。用户可关闭备用。

### How it works

1. 用户启用另一个模型，再将它选为备用。单独启用不代表同意自动使用它（F1，SC1）。
2. 新会话先连接默认模型。仅在连接失败或服务明确暂时不可用时，尝试一次备用（F2，SC2）。
3. 备用成功后，本次会话继续用它。若失败，报告启动失败。用户可重新启动，仍先连接原默认模型（F2，SC2）。

### Scope

仅覆盖 macOS 已有的两个 Gemini 模型。保留原声直通、计费提示、权限、密钥存储及同模型的语言兼容处理。排除跨供应商、后台换模型、转发已录语音和真实服务测试。

### Assumptions and limits

- Assumed default (TBD): 备用默认关闭，最多选择一个，停用、改为默认或删除密钥时清除。防止旧选择意外恢复。
- Assumed default (TBD): 备用配置在会话停止时编辑，防止已启动的连接继续使用失效的选择。
- Assumed default (TBD): 每次启动最多一次备用尝试。首次就绪或按下说话键后关闭切换机会，避免重复发送语音。
- Assumed default (TBD): 错误含义不明时停止启动。只有明确的连接故障、超时或暂时不可用信号才允许备用。
- 最大风险是把额度或鉴权失败当作临时故障。用本地假服务分别返回拒绝与临时故障，检查连接记录。

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| --- | --- | --- | --- |
| SC1 | Pre-ship | 只传递明确选择且仍启用的备用。默认模型和共享音色不变。 | 隔离偏好设置，检查重新加载和启动请求。 |
| SC2 | Pre-ship | 允许时备用尝试恰好一次。禁止时为零。没有整句重放。 | 用离线假服务检查请求、音频、取消及失败结果。 |

## Requirements

### Feature 1: 显式选择备用

#### User story

> To 保留默认选择，as a macOS 用户，I want to 单独指定备用模型。

- **Related success criteria.** SC1

#### Rules

- **F1-AC1.** 只允许选择零个或一个已启用的非默认模型。清除失效选择。
- **F1-AC2.** 会话期间不得修改备用或停用已指定的备用。按住说话时继续禁止切换模型。

#### Key examples

| Example | Related rule | Given | When | Then |
| --- | --- | --- | --- | --- |
| F1-E1 | F1-AC1 | 两模型均启用 | 升级后启动 | 无备用。 |
| F1-E2 | F1-AC1 | 默认 Live | 选择 Live Translate 备用，重开应用 | 保留选择。关闭备用后只用 Live。 |
| F1-E3 | F1-AC1 | 已选备用 | 停用它、设为默认、删除密钥或读到非法选择 | 清空备用，重新启用也不自动恢复。 |
| F1-E4 | F1-AC2 | 会话运行中 | 尝试改备用，按住时改默认 | 两项不变。停止后可编辑。 |

### Feature 2: 有限启动恢复

#### User story

> To 在模型暂时不可用时继续翻译，as a 发言人，I want to 在发言前完成连接恢复。

- **Related success criteria.** SC2

#### Rules

- **F2-AC1.** 主模型首次连接失败、超时或服务明确暂时不可用时，最多尝试一次有效备用。沿用目标语言和音色，保留默认偏好。
- **F2-AC2.** 鉴权、额度、配置、未知拒绝、取消、锁屏或已按下说话键均禁止切换。取消待完成的备用时不得进入就绪。
- **F2-AC3.** 首次就绪后不再切换。不得重放语音。

#### Key examples

| Example | Related rule | Given | When | Then |
| --- | --- | --- | --- | --- |
| F2-E1 | F2-AC1 | 已选备用和音色 | 主服务返回 503，备用成功 | 使用同一音色。下次仍先连主模型。 |
| F2-E2 | F2-AC1 | 两个服务均暂不可用 | 备用失败 | 本次启动失败，无第三次模型尝试。 |
| F2-E3 | F2-AC1 | 未选备用或主模型成功 | 启动 | 备用连接为零。 |
| F2-E4 | F2-AC2 | 已选备用 | 返回 401、403、429、额度或未知拒绝 | 启动失败，无备用请求。 |
| F2-E5 | F2-AC2 | 主连接等待中 | 先按下、停止或锁屏，随后主连接失败 | 无备用请求。 |
| F2-E6 | F2-AC2 | 备用等待中 | 取消或锁屏 | 不再就绪，不发送音频。 |
| F2-E7 | F2-AC3 | 主模型已就绪 | 在首个音频前或出声后断线 | 不换模型，不重发整句。 |
