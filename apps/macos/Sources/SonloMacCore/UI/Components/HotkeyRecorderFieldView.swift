import SwiftUI

struct HotkeyRecorderFieldView: View {
    let model: AppModel
    @State private var monitor = HotkeyRecorderMonitor()

    var body: some View {
        HStack {
            Button(action: model.beginHotkeyRecording) {
                HStack(spacing: 6) {
                    if model.isRecordingHotkey {
                        Image(systemName: "record.circle")
                            .foregroundStyle(Color.accentColor)
                        if case let .listening(symbols) = model.hotkeyRecordingStatus, !symbols.isEmpty {
                            KeycapChordView(symbols: symbols, highlighted: true)
                        } else {
                            Text("请按下组合键…")
                        }
                    } else {
                        KeycapChordView(symbols: model.hotkeyBinding.keycapSymbols, highlighted: model.isPTTPressed)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(.quaternary, in: Capsule())
                .overlay {
                    if model.isRecordingHotkey { Capsule().strokeBorder(Color.accentColor, lineWidth: 2) }
                }
            }
            .buttonStyle(.plain)
            .accessibilityLabel(model.isRecordingHotkey ? "正在录制，请按下组合键" : "录制快捷键，当前为 \(model.hotkeyBinding.displayName)")
            if model.isRecordingHotkey {
                Button("取消", action: model.cancelHotkeyRecording)
                    .accessibilityLabel("取消录制快捷键")
            } else {
                Button("录制", action: model.beginHotkeyRecording)
                    .accessibilityLabel("录制新的按住说话快捷键")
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
