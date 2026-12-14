import SwiftUI

struct VoiceChooser: View {
    let model: AppModel
    let option: TranslationModel
    @State private var presented = false

    var body: some View {
        let name = model.voices[option]?.name ?? "默认"
        VoiceButton(modelTitle: option.title, name: name, presented: $presented)
            .frame(width: 120, height: 18)
            .popover(isPresented: $presented) {
                VoiceList(model: model, option: option)
            }
    }
}

private struct VoiceButton: NSViewRepresentable {
    let modelTitle: String
    let name: String
    @Binding var presented: Bool

    final class Coordinator: NSObject {
        var presented: Binding<Bool>
        init(_ presented: Binding<Bool>) { self.presented = presented }
        @objc func open() { presented.wrappedValue = true }
    }

    func makeCoordinator() -> Coordinator { Coordinator($presented) }

    final class LabeledButton: NSButton {
        var modelTitle = ""
        override func accessibilityRole() -> NSAccessibility.Role? { .button }
        override func isAccessibilityElement() -> Bool { true }
        override func accessibilityLabel() -> String? { "\(modelTitle) 音色" }
        override func accessibilityValue() -> Any? { title }
    }

    func makeNSView(context: Context) -> LabeledButton {
        let button = LabeledButton(title: "", target: context.coordinator, action: #selector(Coordinator.open))
        button.isBordered = false
        button.controlSize = .small
        button.contentTintColor = .controlAccentColor
        button.alignment = .left
        button.image = NSImage(systemSymbolName: "chevron.down", accessibilityDescription: nil)
        button.imagePosition = .imageTrailing
        button.lineBreakMode = .byTruncatingTail
        button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        return button
    }

    func updateNSView(_ button: LabeledButton, context: Context) {
        button.title = "音色 · \(name)"
        button.toolTip = button.title
        button.modelTitle = modelTitle
    }
}

private struct VoiceList: View {
    let model: AppModel
    let option: TranslationModel
    @Environment(\.dismiss) private var dismiss
    @State private var entries: [VoiceEntry] = []
    @State private var message: String?
    @State private var reload = 0
    @State private var playback: Task<Void, Never>?

    private var preview: VoicePreviewController { model.voicePreview }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("\(option.title) 音色").font(.headline)
            Text("更改将在下次启动会话时生效。").foregroundStyle(.secondary)
            selection(nil, hint: "使用模型默认音色")
            Divider()
            if let message {
                Text(message).foregroundStyle(.secondary)
                Button("重试") { reload += 1 }
            } else if entries.isEmpty {
                ProgressView("正在载入音色…").controlSize(.small)
            } else {
                ScrollView {
                    LazyVStack(spacing: 4) {
                        ForEach(entries, id: \.voice) { entry in
                            HStack {
                                selection(entry.voice, hint: entry.hint)
                                previewButton(entry.voice)
                            }
                        }
                    }
                    .padding(.trailing, 8)
                }
            }
            if preview.failed {
                Text("试听失败，请再次点击播放。").foregroundStyle(.red)
            }
            if model.isPTTPressed {
                Text("松开说话快捷键后可试听。").foregroundStyle(.secondary)
            }
        }
        .padding()
        .frame(width: 320, height: 380, alignment: .topLeading)
        .task(id: reload) {
            message = nil
            do {
                let voices = try await model.loadVoices()
                try Task.checkCancellation()
                entries = voices
                if voices.isEmpty { message = "暂时没有可用的预设音色。" }
            } catch VoiceCatalogError.missingKey {
                message = "请先在模型旁的齿轮菜单中添加 Google API 密钥。"
            } catch {
                if !Task.isCancelled { message = "无法载入音色，请检查网络和 Google API 密钥。" }
            }
        }
        .onDisappear {
            playback?.cancel()
            preview.stop()
        }
    }

    private func selection(_ voice: GeminiVoice?, hint: String) -> some View {
        let selected = model.voices[option] == voice
        return Button {
            preview.stop()
            model.setVoice(voice, for: option)
            dismiss()
        } label: {
            HStack {
                Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                    .opacity(selected ? 1 : 0).accessibilityHidden(true)
                Text(voice?.name ?? "默认").lineLimit(1)
                Text(hint).font(.footnote).foregroundStyle(.secondary)
                Spacer()
            }
            .frame(minHeight: 28)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func previewButton(_ voice: GeminiVoice) -> some View {
        let active = preview.active == voice
        return Button {
            playback?.cancel()
            playback = Task {
                guard !Task.isCancelled, !model.isPTTPressed else { return }
                await preview.toggle(voice)
            }
        } label: {
            Image(systemName: active ? "stop.fill" : "play.fill").frame(width: 22, height: 22)
        }
        .buttonStyle(.borderless)
        .disabled(model.isPTTPressed)
        .accessibilityLabel(active ? "停止试听 \(voice.name)" : "试听 \(voice.name)")
    }
}
