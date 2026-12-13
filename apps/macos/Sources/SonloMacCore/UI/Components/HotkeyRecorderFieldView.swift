import SwiftUI

struct HotkeyRecorderFieldView: View {
    let model: AppModel
    @State private var monitor = HotkeyRecorderMonitor()

    @ViewBuilder
    private var chord: some View {
        if !model.isRecordingHotkey {
            Text(model.hotkeyBinding.compactHint)
                .foregroundStyle(model.isPTTPressed ? Color.white : Color.primary)
        } else if case let .listening(symbols) = model.hotkeyRecordingStatus, !symbols.isEmpty {
            Text(symbols.joined(separator: " ")).bold()
        } else {
            Text("按下快捷键…").foregroundStyle(.secondary)
        }
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 7, style: .continuous)
        let recording = model.isRecordingHotkey
        Button(action: model.beginHotkeyRecording) {
            chord
                .font(.callout.weight(.semibold))
                .padding(.horizontal, recording ? 28 : 10)
                .frame(minWidth: 168)
                .frame(height: 28)
                .background(shape.fill(model.isPTTPressed ? Color.green : Color.primary.opacity(0.14)))
                .overlay {
                    shape.strokeBorder(recording ? Color.accentColor : Color.primary.opacity(0.12),
                                       lineWidth: recording ? 1.5 : 0.5)
                }
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(recording ? "正在录制按住说话快捷键，请按下快捷键" : "录制按住说话快捷键，当前为 \(model.hotkeyBinding.displayName)")
        .overlay(alignment: .trailing) {
            if recording {
                Button(action: model.cancelHotkeyRecording) {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.secondary)
                        .frame(width: 28, height: 28)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("取消录制快捷键")
            }
        }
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
