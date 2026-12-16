import SwiftUI

struct VoiceSettingsView: View {
    let model: AppModel
    private var page: VoicePageState { model.voicePage }

    func selectVoice(_ voice: GeminiVoice?, scrollToModel: () -> Void) {
        guard !model.isPTTPressed, !model.hotkeyHeld else { return }
        model.setVoice(voice)
        scrollToModel()
    }

    var body: some View {
        ScrollViewReader { scroll in
            Form {
                Section {
                    if let current = model.defaultModel, page.state != .needsSetup {
                        Picker("当前翻译模型", selection: Binding(
                            get: { model.defaultModel ?? current }, set: { model.setDefaultModel($0) }
                        )) {
                            ForEach(TranslationModel.allCases.filter(model.enabledModels.contains), id: \.self) {
                                Text($0.title).tag($0)
                            }
                        }
                        .disabled(model.hotkeyHeld)
                    } else {
                        LabeledContent("当前翻译模型") {
                            Button("前往模型") { model.selectedSection = .apiKey }
                                .settingsControlLabel("前往模型")
                        }
                    }
                } footer: {
                    Text("音色在下次启动会话时生效。试听仅供参考，实际语音可能不同。")
                }
                .id("model")

                MeetingPreferencesSection(model: model)

                PersonalVoiceSection(model: model)

                Section("可用音色") {
                    if model.isPTTPressed {
                        Text("松开说话快捷键后可试听或切换模型。").foregroundStyle(.secondary)
                    } else if page.preview.failed {
                        Text("试听失败，请再次点击试听。").foregroundStyle(.red)
                    }
                    ForEach(VoiceListOrdering.rows(
                        catalog: page.entries, selected: model.selectedGeminiVoiceForCheckmark,
                        isDefaultSelected: model.selectedVoiceSource == .defaultVoice
                    )) { row in
                        HStack {
                            Button {
                                selectVoice(row.id) {
                                    scroll.scrollTo("model", anchor: .center)
                                }
                            } label: {
                                HStack {
                                    Image(systemName: "checkmark")
                                        .foregroundStyle(Color.accentColor)
                                        .opacity(row.selected ? 1 : 0)
                                        .accessibilityHidden(true)
                                    Text(row.id?.name ?? "默认音色")
                                    if !row.hint.isEmpty {
                                        Text(row.hint).font(.footnote).foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(model.isPTTPressed || model.hotkeyHeld)
                            .settingsControlLabel(row.id?.name ?? "默认音色")
                            .accessibilityValue(row.hint)
                            .accessibilityAddTraits(row.selected ? .isSelected : [])
                            if let voice = row.id, case .loaded = page.state {
                                previewButton(voice)
                            }
                        }
                    }
                    switch page.state {
                    case .loading:
                        ProgressView("正在载入音色…").controlSize(.small)
                    case .empty, .failed:
                        LabeledContent(page.state == .empty ? "暂无可用音色" : "无法载入音色，请检查网络和密钥。") {
                            Button("重试") { page.retry(model) }
                        }
                    case .idle, .needsSetup, .loaded:
                        EmptyView()
                    }
                }
            }
        }
    }

    private func previewButton(_ voice: GeminiVoice) -> some View {
        let active = page.preview.active == voice
        return Button {
            page.toggle(voice, model: model)
        } label: {
            Label(active ? "停止" : "试听", systemImage: active ? "stop.fill" : "play.fill")
        }
        .buttonStyle(.borderless)
        .disabled(model.isPTTPressed || model.hotkeyHeld)
        .settingsControlLabel(active ? "停止试听 \(voice.name)" : "试听 \(voice.name)")
    }
}
