import SwiftUI

struct MeetingPreferencesSection: View {
    let model: AppModel
    private var defaultVoiceTitle: String { MeetingPreference.defaultVoiceTitle(for: model.selectedVoiceSource) }
    @State private var expanded = false
    @State private var draft: Draft?
    @State private var invalidID = false

    private struct Draft {
        var bundleID = ""
        var language = LanguageCatalog.defaultCode
        var voice: GeminiVoice?
        var editing = false
    }

    var body: some View {
        Group {
            Button {
                expanded.toggle()
                draft = nil
                invalidID = false
            } label: {
                HStack {
                    Label("会议偏好", systemImage: expanded ? "chevron.down" : "chevron.right")
                    Spacer()
                    if let id = model.pendingMeetingAppID {
                        Text("下次使用：\(id)").foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .settingsControlLabel("会议偏好")

            if expanded {
                if let binding = Binding($draft) {
                    editor(binding)
                } else {
                    ForEach(model.meetingPreferences.keys.sorted(), id: \.self) { id in
                        if let preference = model.meetingPreferences[id] {
                            savedRow(id, preference)
                        }
                    }
                    HStack {
                        Button("添加应用") {
                            model.voicePage.loadCatalogIfNeeded(model)
                            draft = Draft(language: model.targetLanguage)
                        }
                        Spacer()
                        if !model.meetingPreferences.isEmpty {
                            Button("全部清除", role: .destructive) { model.clearMeetingPreferences() }
                        }
                    }
                    .buttonStyle(.borderless)
                    Text("手动选择后仅在下次启动时使用。运行中无法改选应用。")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
    }

    private func savedRow(_ id: String, _ preference: MeetingPreference) -> some View {
        let selected = model.pendingMeetingAppID == id
        let action = selected ? "取消选择" : "下次使用"
        let language = LanguageCatalog.language(for: preference.targetLanguage)?.shortDisplayName ?? preference.targetLanguage
        return HStack {
            VStack(alignment: .leading) {
                Text(id).lineLimit(1).truncationMode(.middle).help(id)
                Text("\(language) · \(preference.voiceName ?? defaultVoiceTitle)")
                    .font(.footnote).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Button(action) { model.selectMeetingApps(selected ? [] : [id]) }
                .settingsControlLabel("\(action) \(id)")
                .disabled(model.isSessionRunning || model.isPTTPressed)
            Button("编辑") {
                model.voicePage.loadCatalogIfNeeded(model)
                draft = Draft(bundleID: id, language: preference.targetLanguage,
                              voice: preference.voiceName.flatMap(GeminiVoice.init), editing: true)
            }
            .settingsControlLabel("编辑 \(id)")
            Button("删除", role: .destructive) { model.removeMeetingPreference(bundleID: id) }
                .settingsControlLabel("删除 \(id)")
        }
        .buttonStyle(.borderless)
    }

    @ViewBuilder
    private func editor(_ form: Binding<Draft>) -> some View {
        let value = form.wrappedValue
        TextField("Bundle ID", text: form.bundleID, prompt: Text("例如 us.zoom.xos"))
            .disabled(value.editing)
        if invalidID {
            Text("请输入有效的应用 Bundle ID，例如 com.microsoft.teams2。")
                .font(.footnote).foregroundStyle(.red)
        }
        Picker("会议目标语言", selection: form.language) {
            ForEach(LanguageCatalog.all) { Text($0.menuDisplayTitle).tag($0.code) }
        }
        Picker("会议音色", selection: form.voice) {
            ForEach(VoiceListOrdering.rows(catalog: model.voicePage.entries, selected: value.voice)) { row in
                Text(row.id?.name ?? defaultVoiceTitle).tag(row.id)
            }
        }
        if model.voicePage.state == .loading {
            ProgressView("正在载入预设音色…").controlSize(.small)
        } else if model.voicePage.state == .failed {
            HStack {
                Text("无法载入预设音色，仍可保留默认音色。")
                    .font(.footnote).foregroundStyle(.secondary)
                Spacer()
                Button("重试") { model.voicePage.loadCatalogIfNeeded(model) }
                    .buttonStyle(.borderless)
                    .settingsControlLabel("重试载入会议音色")
            }
        }
        HStack {
            Button("取消") {
                draft = nil
                invalidID = false
            }
            Spacer()
            Button(value.editing ? "保存更新" : "保存") {
                if model.saveMeetingPreference(bundleID: value.bundleID, language: value.language, voice: value.voice) {
                    draft = nil
                    invalidID = false
                } else {
                    invalidID = true
                }
            }
            .settingsControlLabel("保存会议偏好")
        }
        .buttonStyle(.borderless)
    }
}
