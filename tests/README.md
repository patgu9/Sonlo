# Sonlo 测试体系与资产目录（`tests/`）

本目录管理仓库级共享测试资产（多语种 TTS WAV 语料及生成脚本），并汇总全工作区 `L0`–`L3` 测试架构与运行命令。
完整的 V0.1 需求追溯矩阵与用例清册见 [doc/V0.1/test-design.md](../doc/V0.1/test-design.md)，工程强约束见 [agent.md](../agent.md) §6。

---

## 1. 四层测试分层总览

| 层级 | 类型 | 存放位置 | 目标二进制 / 范围 | 默认 CI |
|---|---|---|---|---|
| **L0** | 单元测试（Unit） | `crates/*/src/*.rs` 内 `#[cfg(test)] mod tests` | 各 Crate lib/bin 内置单测 | 是 |
| **L1** | 组件集成测试（Integration） | `crates/sonlo-core/tests/integration/`、`crates/sonlo-audio/tests/{dsp_pipeline,tts_functional}/`、`crates/sonlo-ai/tests/integration/` | 每个 `<suite>/main.rs` 编译为 1 个二进制 | 是 |
| **L2** | 离线端到端测试（E2E Offline） | `crates/sonlo-cli/tests/e2e_offline/` | 编译后的 `sonlo-cli` 二进制 + `--mock-local` + `tests/fixtures/tts/` | 是 |
| **L3** | 实网与硬件测试（Live & Hardware） | `crates/sonlo-cli/tests/e2e_live/` | 全部 `#[ignore]`，调用真实 Live AI API | 否（手动/夜间） |

---

## 2. 常用运行命令

如果 `cargo` 不在默认 `PATH` 中，请先执行 `export PATH="$HOME/.cargo/bin:$PATH"`。

```bash
# 全工作区离线门禁（L0 + L1 + L2，使用 mock-manifest）
cargo test --workspace

# 全工作区离线门禁（实读 drivers/macos-blackhole/generated/device-manifest.json）
cargo test --workspace --no-default-features

# 仅运行 L0 单元测试（毫秒级反馈）
cargo test --workspace --lib

# 按 Crate / 套件精准运行
cargo test -p sonlo-core --test integration
cargo test -p sonlo-audio --test dsp_pipeline
cargo test -p sonlo-audio --test tts_functional
cargo test -p sonlo-ai --test integration
cargo test -p sonlo-cli --test e2e_offline

# 运行 L3 实网 Gemini Live 翻译质量验收（需要 .env 或环境变量中的 GEMINI_API_KEY）
cargo test -p sonlo-cli --test e2e_live -- --ignored --nocapture --test-threads=1

# 统一静态检查、格式、文档与许可隔离门禁（支持 --fix 自动格式化）
./scripts/lint.sh
./scripts/lint.sh --fix
```

---

## 3. 共享测试语料（`tests/fixtures/tts/`）

`tests/fixtures/tts/` 包含 12 条多语种及声学边界 WAV 语料，元数据锁定在 [manifest.json](fixtures/tts/manifest.json) 中，由 `sonlo-audio` (`tts_functional`) 与 `sonlo-cli` (`e2e_offline`, `e2e_live`) 共享消费。

如需重新生成全部 TTS 语料并刷新 `manifest.json`，运行：

```bash
python3 tests/generate-tts-fixtures.py
```

---

## 4. 新增测试检查清单

提交任何新增或修改的测试前，确认满足以下 5 项条件：

1. 纯函数、校验器、编解码与错误枚举写在 `src/*.rs`（L0）；跨模块契约写在对应子域模块（L1/L2）；真实外网或硬件测试仅写在 `e2e_live/` 并加 `#[ignore]`（L3）。
2. 函数名采用 `<subject>_<scenario>_<expected_outcome>`，并在上方 doc-comment 标注 `[TC-XXX-NNN]` 与对应 `F?-AC?` / `TR?`。
3. 共享构造器、波形生成、进程驱动与临时目录 RAII 清理统一放进 `common/mod.rs`，不跨文件复制粘贴。
4. 离线测试（L0–L2）禁止依赖外部网络、真实 `.env` 或本机物理麦/驱动。
5. 凭证相关测试必须断言 `stdout`、`stderr`、JSON 与 `Debug` 输出不含模拟密钥明文。
