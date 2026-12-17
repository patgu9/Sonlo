import AppKit
import SwiftUI

struct PersonalVoiceSection: View {
    let model: AppModel
    private var state: PersonalVoiceState { model.personalVoice }

    private var isPersonalSelected: Bool {
        if case .personal = model.selectedVoiceSource { return true }
        return false
    }

    var body: some View {
        localLibrarySection
        localEngineSection
    }

    private var localLibrarySection: some View {
        Section {
            if let code = state.catalogError {
                Text(SessionFailureMapper.chineseMessage(forSafeCode: code))
                    .foregroundStyle(.red)
                Button("重新读取音色") { Task { await model.refreshProfiles() } }
            }
            if state.profiles.isEmpty {
                Text("录制 20–30 秒单人语音，生成仅存本机的加密个人音色，无需 Google 密钥。")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if model.isXvcInstallerBusy {
                Text("本地 X-VC 组件正在处理中，完成后即可录制或对比试听。")
                    .foregroundStyle(.secondary)
            } else if model.isSessionRunning || model.isPreparingVoice {
                Text("停止会话后可录制或试听我的音色。")
                    .foregroundStyle(.secondary)
            } else {
                let title = state.profiles.isEmpty ? "录制我的音色" : "录制新音色"
                Button(title) { Task { await model.perform(.record) } }
                    .settingsControlLabel(title)
                    .disabled(model.voiceAudioBusy)
            }
            ForEach(state.snapshot?.rows ?? []) { row in
                profileRow(row).id(row.id)
            }
        } header: {
            Text("本机音色库")
        } footer: {
            if !state.profiles.isEmpty {
                Text("使用我的音色时，翻译由 Gemini Live 完成，备用模型暂停使用。")
            }
        }
    }

    private var localEngineSection: some View {
        let displayState = model.xvcRuntimeDisplayState
        let fault = model.effectiveXvcRuntimeFault
        let path: String = {
            if let fault, case .runtimeMissing(let expected) = fault.kind {
                return expected
            }
            return model.defaultXvcRuntimeDir
        }()

        return Section {
            LabeledContent("组件状态") {
                engineStatusBadge(displayState)
            }

            switch state.installerStatus {
            case .running(let progress):
                installingView(progress)
            case .failed(let failure):
                installFailedView(failure)
            case .idle:
                if model.isPersonalVoiceEngineReadyForTier {
                    Picker("转换档位", selection: Binding(
                        get: { model.personalVoiceTier },
                        set: { model.setPersonalVoiceTier($0) }
                    )) {
                        ForEach(PersonalVoiceStepTier.allCases, id: \.self) { Text($0.label).tag($0) }
                    }
                    .disabled(model.voiceChangesBlocked)
                    .settingsControlLabel("转换档位")
                }

                if let fault {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(fault.message)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(path)
                            .font(.system(.footnote, design: .monospaced))
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .help(path)
                        HStack(spacing: 8) {
                            let installTitle = displayState == .verificationFailed ? "修复安装…" : "一键安装 X-VC…"
                            Button(installTitle) { model.openXvcInstallSheet() }
                                .disabled(model.xvcLifecycleBlocked)
                                .settingsControlLabel(installTitle)
                            Button("导入本地目录…") { chooseLocalImportFolder() }
                                .disabled(model.xvcLifecycleBlocked)
                                .settingsControlLabel("导入本地目录")
                            if displayState == .verificationFailed || state.installedDiskBytes != nil {
                                Button("卸载并释放空间…", role: .destructive) {
                                    model.refreshXvcInstallerMetadata()
                                    state.showUninstallConfirm = true
                                }
                                .disabled(model.xvcLifecycleBlocked)
                                .settingsControlLabel("卸载并释放空间")
                            }
                        }
                        .buttonStyle(.borderless)
                        HStack(spacing: 8) {
                            Button("复制路径") { copyToPasteboard(path) }
                                .settingsControlLabel("复制路径")
                            Button("重新校验") { Task { await model.perform(.recheck) } }
                                .disabled(model.voiceChangesBlocked)
                                .settingsControlLabel("重新校验")
                            if isPersonalSelected && fault.offersDefaultVoiceFallback && model.activePersonalVoiceSessionFault == nil {
                                Button("改用默认音色") { model.fallbackToDefaultVoice() }
                                    .disabled(model.voiceChangesBlocked)
                                    .settingsControlLabel("改用默认音色")
                            }
                        }
                        .buttonStyle(.borderless)
                        idleCacheBanner
                    }
                } else if displayState == .ready {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(readyDetailText)
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        HStack(spacing: 8) {
                            Button("重新校验") { Task { await model.perform(.recheck) } }
                                .disabled(model.voiceChangesBlocked)
                                .settingsControlLabel("重新校验")
                            Button("打开目录") { model.openXvcDirectoryInFinder() }
                                .settingsControlLabel("打开目录")
                            Button("卸载并释放空间…", role: .destructive) {
                                model.refreshXvcInstallerMetadata()
                                state.showUninstallConfirm = true
                            }
                            .disabled(model.xvcLifecycleBlocked)
                            .settingsControlLabel("卸载并释放空间")
                        }
                        .buttonStyle(.borderless)
                        idleCacheBanner
                    }
                } else {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("尚未校验本地 X-VC 组件（约 1.1 GB 原生 Core ML 权重，无需 Python）。可一键安装或导入本地目录。")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(path)
                            .font(.system(.footnote, design: .monospaced))
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .help(path)
                        HStack(spacing: 8) {
                            Button("一键安装 X-VC…") { model.openXvcInstallSheet() }
                                .disabled(model.xvcLifecycleBlocked)
                                .settingsControlLabel("一键安装 X-VC…")
                            Button("导入本地目录…") { chooseLocalImportFolder() }
                                .disabled(model.xvcLifecycleBlocked)
                                .settingsControlLabel("导入本地目录")
                            Button("复制路径") { copyToPasteboard(path) }
                                .settingsControlLabel("复制路径")
                            Button("重新校验") { Task { await model.perform(.recheck) } }
                                .disabled(model.voiceChangesBlocked)
                                .settingsControlLabel("重新校验")
                        }
                        .buttonStyle(.borderless)
                        idleCacheBanner
                    }
                }
            }
        } header: {
            Text("本地转换引擎（X-VC）")
        } footer: {
            if model.isPersonalVoiceEngineReadyForTier && !model.isXvcInstallerBusy {
                Text("档位数值表示处理步长，不承诺端到端延迟。高负载时可改用 200 ms 稳态。")
            }
        }
        .onAppear {
            model.refreshXvcCacheMetadata()
        }
    }

    private var readyDetailText: String {
        if let bytes = state.installedDiskBytes, bytes > 0 {
            return String(format: "组件校验通过（SHA-256），外部目录占用 %.2f GB。", Double(bytes) / 1_000_000_000.0)
        }
        return "组件校验通过（SHA-256），安装于应用外部目录。"
    }

    @ViewBuilder
    private var idleCacheBanner: some View {
        if state.cachedDownloadBytes > 0 {
            HStack(spacing: 8) {
                Text(String(format: "已保留 %.2f GB 断点缓存，可继续续传或清理。", Double(state.cachedDownloadBytes) / 1_000_000_000.0))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                Spacer()
                Button("重试（续传）") { _ = model.startXvcOnlineInstall() }
                    .disabled(model.xvcLifecycleBlocked)
                    .settingsControlLabel("重试（续传）")
                Button("清理缓存", role: .destructive) { Task { await model.clearXvcInstallCache() } }
                    .disabled(model.isXvcInstallerBusy)
                    .settingsControlLabel("清理缓存")
            }
            .buttonStyle(.borderless)
        }
    }

    @ViewBuilder
    private func engineStatusBadge(_ displayState: PersonalVoiceRuntimeDisplayState) -> some View {
        let (title, tint): (String, Color) = {
            switch state.installerStatus {
            case .running(let progress):
                return (progress.stage.title, .accentColor)
            case .failed:
                return ("安装未完成", .red)
            case .idle:
                return (displayState.title, statusColor(displayState))
            }
        }()
        Text(title)
            .font(.caption)
            .fontWeight(.medium)
            .foregroundStyle(tint)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(tint.opacity(0.14), in: Capsule())
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(title)
            .accessibilityValue(title)
    }

    private func installingView(_ progress: XvcInstallProgress) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(progress.stage.title)
                    .fontWeight(.medium)
                Spacer()
                if progress.totalBytes > 0 {
                    Text(byteProgressText(progress))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
            }
            if let fraction = progress.fractionCompleted {
                ProgressView(value: fraction)
            } else {
                ProgressView()
                    .controlSize(.small)
            }
            HStack {
                Text(progress.source.map { "来源：\($0.shortTitle) · 暂存目录原子安装" } ?? "暂存目录原子处理中")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                Spacer()
                if progress.bytesPerSecond > 1024 {
                    Text(String(format: "%.1f MB/s", progress.bytesPerSecond / 1_000_000.0))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
            }
            HStack {
                if progress.stage == .uninstalling {
                    Text("正在删除外部 X-VC 目录与暂存缓存，本机加密个人音色不受影响。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else if progress.stage == .cancelling {
                    Text("正在安全停止并清理临时目录，请稍候…")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    Text("取消时保留已下载缓存，下次可继续断点续传。")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("取消安装", role: .destructive) { model.cancelXvcInstallation() }
                        .buttonStyle(.borderless)
                        .settingsControlLabel("取消安装")
                }
            }
        }
    }

    private func installFailedView(_ failure: XvcInstallFailure) -> some View {
        let otherSource: XvcDownloadSource = state.downloadSource == .official ? .chinaMirror : .official
        return VStack(alignment: .leading, spacing: 6) {
            Text("\(failure.stage.title)失败：\(failure.message)")
                .foregroundStyle(.red)
                .fixedSize(horizontal: false, vertical: true)
            if failure.cachedBytes > 0 && failure.stage != .importing && failure.stage != .uninstalling {
                Text(String(format: "已保留 %.2f GB 断点缓存，未改动已有运行环境。", Double(failure.cachedBytes) / 1_000_000_000.0))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
            HStack(spacing: 8) {
                switch failure.stage {
                case .importing:
                    Button("重新选择本地目录…") { chooseLocalImportFolder() }
                        .disabled(model.xvcLifecycleBlocked)
                        .settingsControlLabel("重新选择本地目录")
                    Button("一键安装 X-VC…") { model.openXvcInstallSheet() }
                        .disabled(model.xvcLifecycleBlocked)
                        .settingsControlLabel("一键安装 X-VC…")
                case .uninstalling:
                    Button("重试卸载…", role: .destructive) {
                        model.refreshXvcInstallerMetadata()
                        state.showUninstallConfirm = true
                    }
                    .disabled(model.xvcLifecycleBlocked)
                    .settingsControlLabel("重试卸载")
                    Button("打开目录") { model.openXvcDirectoryInFinder() }
                        .settingsControlLabel("打开目录")
                case .checking, .downloading, .extracting, .verifying, .cancelling:
                    Button("重试（续传）") { _ = model.startXvcOnlineInstall() }
                        .disabled(model.xvcLifecycleBlocked)
                        .settingsControlLabel("重试（续传）")
                    Button("切换为\(otherSource.shortTitle)") { _ = model.startXvcOnlineInstall(source: otherSource) }
                        .disabled(model.xvcLifecycleBlocked)
                        .settingsControlLabel("切换下载源")
                    Button("导入本地目录…") { chooseLocalImportFolder() }
                        .disabled(model.xvcLifecycleBlocked)
                        .settingsControlLabel("导入本地目录")
                    if failure.cachedBytes > 0 {
                        Button("清理缓存", role: .destructive) { Task { await model.clearXvcInstallCache() } }
                            .disabled(model.isXvcInstallerBusy)
                            .settingsControlLabel("清理缓存")
                    }
                }
                Button("关闭提示") { model.dismissXvcInstallFailure() }
                    .settingsControlLabel("关闭提示")
            }
            .buttonStyle(.borderless)
        }
    }

    private func byteProgressText(_ progress: XvcInstallProgress) -> String {
        let doneGB = Double(progress.completedBytes) / 1_000_000_000.0
        let totalGB = Double(progress.totalBytes) / 1_000_000_000.0
        let pct = Int(((progress.fractionCompleted ?? 0) * 100).rounded())
        return String(format: "%.2f / %.2f GB · %d%%", doneGB, totalGB, pct)
    }

    private func chooseLocalImportFolder() {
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

    private func profileRow(_ voice: NamedVoice) -> some View {
        let checked = model.selectedVoiceSource == .personal(profileID: voice.id, version: voice.summary.formatVersion)
        return HStack {
            Button { Task { await model.perform(.use(voice)) } } label: {
                HStack {
                    Image(systemName: "checkmark")
                        .foregroundStyle(Color.accentColor)
                        .opacity(checked ? 1 : 0)
                        .accessibilityHidden(true)
                    Text(voice.name)
                        .fontWeight(checked ? .medium : .regular)
                        .lineLimit(1)
                        .help(voice.name)
                    Spacer()
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(model.voiceChangesBlocked)
            .settingsControlLabel(voice.name)
            .accessibilityAddTraits(checked ? .isSelected : [])
            .accessibilityValue(checked ? "已选择" : "未选择")
            if !model.isSessionRunning && !model.isPreparingVoice {
                Button("对比试听") { Task { await model.perform(.compare(voice)) } }
                    .settingsControlLabel("对比试听 " + voice.name)
                    .disabled(model.voiceAudioBusy)
                    .fixedSize()
            }
            Menu {
                Button("重命名") { model.editVoice(voice, as: .rename) }
                Button("删除", role: .destructive) { model.editVoice(voice, as: .delete) }
                    .disabled(model.deletionBlocked(voice.id))
            } label: { Image(systemName: "ellipsis") }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .settingsControlLabel("更多 " + voice.name)
        }
        .buttonStyle(.borderless)
    }

    private func statusColor(_ state: PersonalVoiceRuntimeDisplayState) -> Color {
        switch state {
        case .unchecked: .secondary
        case .ready: .green
        case .notInstalled: .orange
        case .verificationFailed: .red
        }
    }

    private func copyToPasteboard(_ path: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(path, forType: .string)
    }
}
