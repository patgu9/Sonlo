# 按会议应用保存翻译偏好

- Status: Assumed (unattended)
- Mode: Builder
- Date: 2026-12-15

## Background

### Problem statement

假设用户在甲应用开日语会议，在乙应用开英语会议。每次改全局语言和共享音色，下一场会议都可能沿用上一场的设置。

**Evidence.** 任务 20 要求按应用记忆。基线 `212b156` 的 [F5](../macos-ui-redesign/product-design.md) 规定两个 Gemini 模型共用音色，启动会话时应用选择。该场景尚未做用户访谈。

## Solution design

### Recommendation

在现有**音色选择**页提供会议偏好入口。用户单独保存应用的目标语言和音色，手动指定下一场会议的应用。默认不选应用。

### How it works

1. 输入应用的 Bundle ID，选择语言和共享目录中的音色或默认音色，保存到本机。可更新、逐条删除或全部清除。见 F1、SC1。
2. 会话停止时，选择一条记录供下次使用，或取消选择。只有用户按原流程启动会话，偏好才生效。见 F2、SC2。
3. 检查当前目标语言。若音色失效，重新选择可用音色。会话结束后恢复全局设置。见 F2、SC3。

### Scope

仅限 macOS。两个 Gemini 模型使用同一份应用偏好。保留原来的全局选择、模型、密钥、权限、启动和按住说话流程。应用识别另做。本项不读取窗口、日历、会议内容或使用历史，不记录音频、字幕或密钥，不新增联网请求，不发送应用标识，不自动启动或开麦。

### Assumptions and limits

- Assumed default (TBD): 显式保存即为该应用启用记忆。仅手动选择一次有效，避免重启后误用。清除记录同时取消对应选择。
- Assumed default (TBD): 忽略标识外围空白和大小写。多个不同候选、无匹配或无效输入均回到全局，避免猜测。相同标识重新保存时更新原记录。
- Assumed default (TBD): 仅在已成功加载的共享目录排除该音色或名称格式错误时判定失效。保留应用语言并使用全局音色，若全局音色也已知失效则用模型默认。目录未知时沿用格式有效的已存名称，避免发起请求。
- Assumed default (TBD): 运行中禁止改选应用。显式停止、启动失败或重启会话都结束本次覆盖。最易出错的是引擎回报语言后改写全局设置，用事件回放和重新加载验证。

### Success criteria

| ID | Check window | Desired outcome and pass condition | Measurement context and method |
| --- | --- | --- | --- |
| SC1 | Pre-ship | 保存、重开、更新、逐条和全部清除后，本机仅保留预期记录，原全局偏好不变。 | 用隔离的本机存储执行 F1，检查设置入口。 |
| SC2 | Pre-ship | 两个模型均按唯一标识取值。未知、冲突、失效和默认音色符合 F2。 | 检查离线引擎收到的启动参数和请求次数。 |
| SC3 | Pre-ship | 选择不启动会话或开麦。PTT 期间不切换。会话之间无残留。 | 注入按键、失败和迟到的引擎事件后检查命令、界面状态及持久值。 |

## Requirements

### Feature 1 本机记录

> To reuse a meeting setup, as a Mac user, I want to save and clear preferences for an app.

- **Related success criteria.** SC1
- **F1-AC1.** 只保存用户明确提交的应用标识、有效目标语言和音色。拒绝空标识、路径、网址和无效语言。保存时不修改全局值。
- **F1-AC2.** 同一标识仅有一条。重开后可查看和删除。清除后不能恢复旧记录。

| Example | Related rule | Given | When | Then |
| --- | --- | --- | --- | --- |
| F1-E1 | F1-AC1 | 全局 en 和 Aoede | 保存 com.example.a、ja 和 Kore 后重开 | 记录可见。全局仍为 en 和 Aoede，未选应用。 |
| F1-E2 | F1-AC1 | 已有 A | 提交空白、网址、路径或无效语言 | 拒绝，记录不变。 |
| F1-E3 | F1-AC2 | 已有 A 和 B | 用不同大小写更新 A，删除 A，重开 | 仅剩 B。全部清除再重开为空。 |

### Feature 2 单次应用

> To keep meetings separate, as a Mac user, I want to choose a saved app for one session.

- **Related success criteria.** SC2、SC3
- **F2-AC1.** 恰有一个明确有效的应用标识且命中时使用其偏好。其余情况取消待用选择。显式默认音色随模型，已知失效按上述规则回退。
- **F2-AC2.** 选择、取消、保存和清除均不发启动或说话命令。运行中不改选应用，按住 PTT 时拒绝切换且松开后不补执行。
- **F2-AC3.** 应用会话的语言回报只影响当前显示。清除待用记录、会话停止、失败或重启后，无新选择则使用全局值。忽略过期事件。

| Example | Related rule | Given | When | Then |
| --- | --- | --- | --- | --- |
| F2-E1 | F2-AC1 | A 为 ja 和 Kore | 分别对两个模型选择 A 并手动启动 | 两次均发 ja 和 Kore。选择默认音色后不发指定音色。 |
| F2-E2 | F2-AC1 | 待用 A | 输入零个标识、未知标识、A 和 B，或取消 | 各次后手动启动均用全局。重复 A 仍只算一个。 |
| F2-E3 | F2-AC1 | 目录含 Aoede，缺 Kore | 选择 A 后启动 | 发 ja 和全局 Aoede。若 Aoede 也失效则用模型默认。 |
| F2-E4 | F2-AC2 | 已选 A，尚未启动 | 等待，再手动启动并按住 PTT，尝试切 B 后松开 | 只有手动启动和真实按键产生对应命令。仍为 A。 |
| F2-E5 | F2-AC3 | A 已启动 | 注入就绪、状态和语言事件，保存无关设置，停止，启动 B，注入 A 的迟到事件 | B 保持自身语言，重读全局仍为 en 和 Aoede。 |
| F2-E6 | F2-AC3 | 待用 A | 分别清除 A、启动失败后重试、停止后再启动 | 未再次选择时均用全局。 |
