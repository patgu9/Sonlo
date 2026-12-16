# Personal Voice Phase 2 (Core ML X-VC) Release TODO

> 关联契约：`doc/personal-voice/product-design.md`（`F6` / `SC7`）
> 代码基线：`feat(xvc): add zero-Python Core ML hybrid runtime and built-in F6 installer`（commit `381dd1e`）

---

## 1. 发布 Core ML 权重归档包（上线前必做）

客户端内置安装器当前钉死的配置位于 `apps/macos/Sources/SonloMacCore/Services/XvcRuntimeInstaller.swift`（`XvcArtifactDescriptor.defaultCoreMLV2`）：

| 字段 | 当前钉死值 |
| --- | --- |
| `version` | `coreml-v2-hybrid` |
| `archiveFileName` | `sonlo-xvc-coreml-v2.tar.gz` |
| `archiveSHA256` | `12d1632e7fbd305ee9729c13f9265a0cd017efc92e4ab734601989abc7bf6dc4` |
| `expectedDownloadBytes` | `1,072,303,442`（约 `1.07 GB`） |
| `estimatedDiskBytes` | `1,164,072,168`（约 `1.16 GB`，15 个文件） |
| `officialURL` | `https://huggingface.co/sonlo-app/xvc-coreml-v2/resolve/main/sonlo-xvc-coreml-v2.tar.gz` |
| `mirrorURL` | `https://hf-mirror.com/sonlo-app/xvc-coreml-v2/resolve/main/sonlo-xvc-coreml-v2.tar.gz` |

### 待办清单

- [ ] **准备公开托管仓库并上传归档包**（二选一）：
  - **方案 A（推荐，Hugging Face + HF-Mirror 自动镜像）**：
    1. 在 Hugging Face 创建公开 Model 仓库（例如 `sonlo-app/xvc-coreml-v2` 或 `<your-user>/xvc-coreml-v2`），在仓库 `README.md` 注明上游开源模型与协议（`Jerrister/X-VC`、`zai-org/glm-4-voice-tokenizer`、`ERes2Net`）。
    2. 上传本地已生成的归档包 `.tmp/xvc-prototype/sonlo-xvc-coreml-v2.tar.gz` 至仓库根目录，文件名保持 `sonlo-xvc-coreml-v2.tar.gz`：
       ```bash
       huggingface-cli upload <org-or-user>/xvc-coreml-v2 \
         .tmp/xvc-prototype/sonlo-xvc-coreml-v2.tar.gz \
         sonlo-xvc-coreml-v2.tar.gz --repo-type model
       ```
    3. 确认 HF-Mirror 对应地址可正常返回 HTTP `200` / `206`（支持 `Range` 断点续传）。
  - **方案 B（GitHub Releases / 自有对象存储或 CDN，如 Cloudflare R2 / OSS）**：
    1. 上传 `sonlo-xvc-coreml-v2.tar.gz` 并确认服务端支持 `HTTPS` 与 `HTTP Range`（`206 Partial Content`）。
- [ ] **如实际托管地址与默认 URL 不同，更新客户端描述**：
  - 修改 `apps/macos/Sources/SonloMacCore/Services/XvcRuntimeInstaller.swift` 中 `XvcArtifactDescriptor.defaultCoreMLV2` 的 `officialURL` / `mirrorURL`。
  - 若未来重新导出权重导致归档变化，同步更新 `archiveSHA256`、`expectedDownloadBytes`、`estimatedDiskBytes`。
- [ ] **如需重新离线导出与打包（本机 `.tmp/` 清理后也可完全复现）**：
  ```bash
  python3 scripts/xvc-coreml-export/export_xvc_coreml.py \
    --from-checkpoints \
    --xvc-repo /path/to/X-VC \
    --xvc-config /path/to/xvc.yaml \
    --xvc-ckpt /path/to/xvc.pt \
    --output-dir /tmp/sonlo-xvc-coreml-v2 \
    --archive /tmp/sonlo-xvc-coreml-v2.tar.gz
  ```

---

## 2. 上线前真机在线安装验收

上传权重包并确认 URL 可访问后，在 Apple Silicon Mac 上按顺序实测一次：

- [ ] **官方源在线一键安装**：清空 `~/Library/Application Support/Sonlo/xvc` 与 `.xvc-staging`，通过 **设置 → 音色选择 → 我的音色 → 一键安装 X-VC…** 完成下载、SHA-256 校验、系统 `/usr/bin/tar` 解压与 `sonlo-engine` 校验启用。
- [ ] **断点续传与国内镜像切换**：下载中途点 **取消安装**，确认 `<= 3 s` 停止且界面出现已保留缓存提示；切至 **国内镜像** 点 **重试（续传）** 验证从已下载字节继续。
- [ ] **冷启动缓存可见性与清理**：取消下载后退出并重启 `Sonlo.app`，打开 **我的音色** 确认仍显示断点缓存与 **清理缓存** 入口。
- [ ] **真实个人音色全链路**：录制 20–30 秒语音 → 对比试听（仅耳机/扬声器输出，不进虚拟麦）→ 开启真实 Gemini Live 翻译会话确认低延迟 160 ms 实时转换与 200 ms 稳态切档。
- [ ] **损坏修复与卸载**：手动删除 `xvc/` 下任一权重文件 → 点 **重新校验** 确认显示 **校验失败** 并提供 **修复安装…** 与 **卸载并释放空间…**；执行卸载确认 `voice-profiles/` 加密档案完好且全局选态回退至 **默认音色**。

---

## 3. 本机原型临时目录清理（确认上传或备份后执行）

- [ ] 确认 `.tmp/xvc-prototype/sonlo-xvc-coreml-v2.tar.gz` 已上传托管或另行备份。
- [ ] 清理未纳入 Git 跟踪的 `.tmp/xvc-prototype/`（包含上游 PyTorch 权重、实验脚本与中间导出结果）以回收本地磁盘空间：
  ```bash
  rm -rf .tmp/xvc-prototype
  ```
