import SwiftUI

struct RecorderHitRegion: NSViewRepresentable {
    let attach: (NSView) -> Void

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        attach(view)
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {}
}

struct HotkeyRecorderFieldView: View {
    let model: AppModel
    let monitor: HotkeyRecorderMonitor

    private var fieldText: String {
        switch model.hotkeyRecordingStatus {
        case .idle: model.hotkeyBinding.compactHint
        case let .validationError(message): message
        case let .listening(symbols): symbols.isEmpty ? "按下快捷键…" : symbols.joined(separator: " ")
        case let .blockingConflict(candidate, _), let .pendingWarningConfirmation(candidate, _):
            candidate.compactHint
        }
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        let recording = model.isRecordingHotkey
        Button(action: model.beginHotkeyRecording) {
            Text(fieldText)
                .font(.callout.weight(.semibold))
                .lineLimit(1)
                .padding(.horizontal, 10)
                .frame(minWidth: 104)
                .frame(height: 28)
                .background(shape.fill(Color.primary.opacity(0.08)))
                .overlay {
                    shape.strokeBorder(recording ? Color.accentColor : Color.primary.opacity(0.12),
                                       lineWidth: recording ? 1.5 : 0.5)
                }
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .background(RecorderHitRegion { monitor.field = $0 }.allowsHitTesting(false))
        .accessibilityLabel(recording ? "正在录制按住说话快捷键" : "录制按住说话快捷键")
        .accessibilityValue(fieldText)
        .onChange(of: model.isRecordingHotkey, initial: true) { _, recording in
            if recording {
                monitor.start(
                    onKeyDown: model.handleRecordedKeyCandidate,
                    onModifiers: model.updateRecordingModifierSymbols,
                    onCancel: model.cancelHotkeyRecording
                )
            } else {
                monitor.stop()
            }
        }
        .onDisappear {
            monitor.stop()
            model.cancelHotkeyRecording()
        }
    }
}
