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
            if model.isSessionRunning || model.isPreparingVoice {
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
                Text(displayState.title)
                    .font(.caption)
                    .fontWeight(.medium)
                    .foregroundStyle(statusColor(displayState))
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(statusColor(displayState).opacity(0.14), in: Capsule())
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(displayState.title)
                    .accessibilityValue(displayState.title)
            }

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
                }
            } else {
                VStack(alignment: .leading, spacing: 6) {
                    Text(displayState == .ready
                         ? "组件校验通过（SHA-256），安装于应用外部目录。"
                         : "尚未校验本地 X-VC 组件，录制、对比试听或选用个人音色时将自动校验。")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if displayState == .unchecked {
                        Text(path)
                            .font(.system(.footnote, design: .monospaced))
                            .lineLimit(2)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .help(path)
                    }
                    HStack(spacing: 8) {
                        if displayState == .unchecked {
                            Button("复制路径") { copyToPasteboard(path) }
                                .settingsControlLabel("复制路径")
                        }
                        Button("重新校验") { Task { await model.perform(.recheck) } }
                            .disabled(model.voiceChangesBlocked)
                            .settingsControlLabel("重新校验")
                    }
                    .buttonStyle(.borderless)
                }
            }
            // Phase 2 (F6) installer lifecycle controls slot cleanly here once finalized.
        } header: {
            Text("本地转换引擎（X-VC）")
        } footer: {
            if model.isPersonalVoiceEngineReadyForTier {
                Text("档位数值表示处理步长，不承诺端到端延迟。高负载时可改用 200 ms 稳态。")
            }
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
