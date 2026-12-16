import AppKit
import SwiftUI

struct XvcInstallerSheet: View {
    let model: AppModel
    private var state: PersonalVoiceState { model.personalVoice }

    var body: some View {
        let preflight = state.preflight ?? model.xvcInstaller.preflight()
        VStack(alignment: .leading, spacing: 14) {
            Text("安装本地 X-VC 组件")
                .font(.headline)
            Text("下载并校验 2 段混合精度 Core ML 语音转换权重，安装于应用外部目录，不增大 Sonlo.app 体积，无需 Python 环境。")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            VStack(spacing: 6) {
                infoRow(
                    "运行设备",
                    value: preflight.isAppleSilicon ? "Apple Silicon (arm64) · 支持" : "Intel Mac · 不支持",
                    tint: preflight.isAppleSilicon ? .green : .red
                )
                Divider()
                infoRow(
                    "预计下载体积",
                    value: downloadSummary(preflight),
                    tint: .primary
                )
                .settingsControlLabel("预计下载体积")
                Divider()
                infoRow(
                    "预估占用 / 可用空间",
                    value: diskSummary(preflight),
                    tint: preflight.hasEnoughSpace ? .primary : .red
                )
                Divider()
                HStack(alignment: .top) {
                    Text("安装目录")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(preflight.installPath)
                        .font(.system(.caption, design: .monospaced))
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .multilineTextAlignment(.trailing)
                        .help(preflight.installPath)
                }
            }
            .padding(10)
            .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 8))

            VStack(alignment: .leading, spacing: 6) {
                Text("选择下载源")
                    .font(.subheadline)
                    .fontWeight(.medium)
                ForEach(XvcDownloadSource.allCases) { source in
                    let selected = state.downloadSource == source
                    Button {
                        state.downloadSource = source
                    } label: {
                        HStack(alignment: .top, spacing: 8) {
                            Image(systemName: selected ? "largecircle.fill.circle" : "circle")
                                .foregroundStyle(selected ? Color.accentColor : .secondary)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(source.title)
                                    .fontWeight(selected ? .medium : .regular)
                                Text(source.subtitle)
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        .padding(8)
                        .background(
                            RoundedRectangle(cornerRadius: 8)
                                .fill(selected ? Color.accentColor.opacity(0.10) : Color.clear)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 8)
                                .strokeBorder(selected ? Color.accentColor : Color.secondary.opacity(0.25), lineWidth: 1)
                        )
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .settingsControlLabel(source.shortTitle)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                }
            }

            if !preflight.isAppleSilicon {
                Text(XvcInstallerError.unsupportedArchitecture.chineseMessage)
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            } else if !preflight.hasEnoughSpace {
                Text(XvcInstallerError.insufficientDiskSpace(
                    available: preflight.availableBytes ?? 0,
                    required: preflight.requiredBytes
                ).chineseMessage)
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Text("包含开源模型与权重（Jerrister/X-VC、GLM-4-Voice-Tokenizer、ERes2Net），均受各自开源条款约束，全程 SHA-256 校验且不发送任何 API 密钥或个人音色密钥。")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                Button("取消") { state.showInstallSheet = false }
                    .keyboardShortcut(.cancelAction)
                    .settingsControlLabel("取消安装弹窗")
                Spacer()
                Button("导入本地目录…") { chooseLocalDirectory() }
                    .disabled(model.xvcLifecycleBlocked)
                    .settingsControlLabel("弹窗导入本地目录")
                Button("开始安装") { _ = model.startXvcOnlineInstall() }
                    .buttonStyle(.borderedProminent)
                    .disabled(!preflight.canInstall || model.xvcLifecycleBlocked)
                    .settingsControlLabel("开始安装")
            }
        }
        .padding(20)
        .frame(width: 460)
    }

    private func infoRow(_ label: String, value: String, tint: Color) -> some View {
        HStack {
            Text(label)
                .font(.footnote)
                .foregroundStyle(.secondary)
            Spacer()
            Text(value)
                .font(.footnote)
                .fontWeight(.medium)
                .foregroundStyle(tint)
        }
    }

    private func downloadSummary(_ preflight: XvcPreflightSnapshot) -> String {
        let dlGB = Double(preflight.estimatedDownloadBytes) / 1_000_000_000.0
        return String(format: "约 %.2f GB（.tar.gz 断点续传）", dlGB)
    }

    private func diskSummary(_ preflight: XvcPreflightSnapshot) -> String {
        let estGB = Double(preflight.estimatedDiskBytes) / 1_000_000_000.0
        let reqGB = Double(preflight.requiredBytes) / 1_000_000_000.0
        if let avail = preflight.availableBytes {
            let availGB = Double(avail) / 1_000_000_000.0
            let mark = preflight.hasEnoughSpace ? "✓" : "不足"
            return String(format: "约 %.1f GB（需 >= %.0f GB）/ 可用 %.1f GB %@", estGB, reqGB, availGB, mark)
        }
        return String(format: "约 %.1f GB（需 >= %.0f GB）/ 可用空间未知", estGB, reqGB)
    }

    private func chooseLocalDirectory() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.prompt = "导入"
        panel.message = "选择包含 manifest.json 与 Core ML 权重的本地 X-VC 目录"
        if panel.runModal() == .OK, let url = panel.url {
            _ = model.importXvcLocalDirectory(url)
        }
    }
}
