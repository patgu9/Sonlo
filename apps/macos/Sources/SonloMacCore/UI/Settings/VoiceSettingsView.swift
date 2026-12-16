import SwiftUI

struct VoiceSettingsView: View {
    let model: AppModel
    private var page: VoicePageState { model.voicePage }

    func selectVoice(_ voice: GeminiVoice?, scrollToModel: () -> Void) {
        guard !model.voiceChangesBlocked else { return }
        model.setVoice(voice)
        scrollToModel()
    }

    var body: some View {
        ScrollViewReader { scroll in
            Form {
                if let name = model.preparingName {
                    Section {
                        Text("正在准备「\(name)」… 就绪后按住说话键即可发言。").lineLimit(2).help(name)
                        Button("停止会话") { model.stopSession() }
                    }
                }
                if let current = model.currentVoiceTitle {
                    Section {
                        LabeledContent("本次会话") { Text(current).lineLimit(2).help(current) }
                        if model.showNextVoice {
                            LabeledContent("下次启动") { Text(model.nextVoiceTitle).lineLimit(2).help(model.nextVoiceTitle) }
                        }
                    }
                }
                Section {
                    if let current = model.defaultModel, page.state != .needsSetup {
                        Picker("默认翻译模型", selection: Binding(
                            get: { model.defaultModel ?? current }, set: { model.setDefaultModel($0) }
                        )) {
                            ForEach(TranslationModel.allCases.filter(model.enabledModels.contains), id: \.self) {
                                Text($0.title).tag($0)
                            }
                        }
                        .disabled(model.voiceChangesBlocked)
                    } else {
                        LabeledContent("默认翻译模型") {
                            Button("前往模型") { model.selectedSection = .apiKey }
                                .settingsControlLabel("前往模型")
                        }
                    }
                } footer: {
                    Text("音色在下次启动会话时生效。试听仅供参考，实际语音可能不同。")
                }
                .id("model")

                MeetingPreferencesSection(model: model)

                Section {
                    if let id = model.pendingMeetingAppID {
                        Text("下次启动使用 \(id) 的 \(model.nextVoiceTitle)，仅此一次。")
                            .lineLimit(2).help(id + " · " + model.nextVoiceTitle)
                        Button("取消本次偏好") { model.selectMeetingApps([]) }.disabled(model.voiceChangesBlocked)
                    }
                    ForEach(rows.filter { $0.id == nil || $0.selected }) { row in
                        presetRow(row, scroll: scroll)
                    }
                }
                PersonalVoiceSection(model: model)

                Section("Gemini 预设") {
                    if model.isPTTPressed {
                        Text("松开说话快捷键后可试听或切换模型。").foregroundStyle(.secondary)
                    } else if page.preview.failed {
                        Text("试听失败，请再次点击试听。").foregroundStyle(.red)
                    }
                    ForEach(rows.filter { $0.id != nil && !$0.selected }) { row in
                        presetRow(row, scroll: scroll)
                    }
                    switch page.state {
                    case .loading:
                        ProgressView("正在载入音色…").controlSize(.small)
                    case .empty, .failed:
                        LabeledContent(page.state == .empty ? "暂无可用音色" : "无法载入音色，请检查网络和密钥。") {
                            Button("重试") { page.retry(model) }
                        }
                    case .needsSetup:
                        Text("添加 Google 密钥后可载入预设并开始翻译。")
                    case .idle, .loaded:
                        EmptyView()
                    }
                }
            }
            .onChange(of: model.personalVoice.focusID) { _, id in
                guard let id else { return }
                scroll.scrollTo(id, anchor: .center)
                model.personalVoice.focusID = nil
            }
        }
    }

    private var rows: [VoiceListOrdering.Row] {
        VoiceListOrdering.rows(catalog: page.entries, selected: model.selectedGeminiVoiceForCheckmark,
                               isDefaultSelected: model.selectedVoiceSource == .defaultVoice)
    }

    private func presetRow(_ row: VoiceListOrdering.Row, scroll: ScrollViewProxy) -> some View {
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
            .disabled(model.voiceChangesBlocked)
            .settingsControlLabel(row.id?.name ?? "默认音色")
            .accessibilityValue(row.hint)
            .accessibilityAddTraits(row.selected ? .isSelected : [])
            if let voice = row.id, case .loaded = page.state {
                previewButton(voice)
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
        .disabled(model.voiceChangesBlocked)
        .settingsControlLabel(active ? "停止试听 \(voice.name)" : "试听 \(voice.name)")
    }
}
