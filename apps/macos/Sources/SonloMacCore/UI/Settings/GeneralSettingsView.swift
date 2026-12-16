import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct GeneralSettingsView: View {
    @Bindable var model: AppModel
    @State private var monitor = HotkeyRecorderMonitor()
    @State private var isShowingLanguagePicker = false

    var body: some View {
        Form {
            Section("快捷键") {
                LabeledContent("按住说话快捷键") {
                    HStack(spacing: 8) {
                        if !model.fnAuthorized {
                            Text("使用 Fn 需授权")
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: true, vertical: false)
                            Button("去授权", action: model.openHotkeyPermissionSettings).buttonStyle(.link)
                        }
                        HotkeyRecorderFieldView(model: model, monitor: monitor)
                        if model.hotkeyBinding != .defaultBinding {
                            Button("恢复默认 Fn", action: model.resetHotkeyToDefault).buttonStyle(.link)
                        }
                    }
                    .font(.footnote)
                    .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] }
                }
                hotkeyStatus.font(.footnote)
            }

            Section {
                LabeledContent("目标翻译语言") {
                    HStack(spacing: 10) {
                        Text(LanguageCatalog.displayName(for: model.targetLanguage))
                            .foregroundStyle(.secondary)
                        Button("选择语言…", action: openLanguagePicker)
                    }
                }
            } header: {
                Text("翻译语言")
            } footer: {
                Text("支持全部 \(LanguageCatalog.all.count) 种 BCP-47 语言；在待机状态下切换语言将自动应用到当前会话。")
            }

            Section {
                Toggle("会议开始时提示开启翻译", isOn: $model.meetingPromptEnabled)
                MeetingPreferencesSection(model: model)
            } header: {
                Text("会议场景")
            } footer: {
                Text("检测到 Zoom 或 Teams 持续使用麦克风和扬声器时提醒你。Sonlo 不读取会议内容，也不会自动开启翻译。")
            }

            Section {
                Toggle("待机时隐藏悬浮窗", isOn: $model.hideHUDWhenIdleBinding)
            } header: {
                Text("悬浮字幕窗")
            } footer: {
                Text("开启后，会话待机时不显示胶囊提示条；开始说话、收到字幕或网络不稳定时仍会自动显示。")
            }

            Section {
                HStack {
                    Button("导出诊断…", action: exportDiagnostics)
                        .disabled(!model.canExportDiagnostics)
                    switch model.diagnosticExport {
                    case .choosing, .finished(.cancelled): EmptyView()
                    case .writing: Text("正在保存…").foregroundStyle(.secondary)
                    case .finished(.saved): Text("已保存").foregroundStyle(.secondary)
                    case .finished(.failed): Text("保存失败，请换个位置重试。").foregroundStyle(.red)
                    }
                }
            } header: {
                Text("引擎诊断")
            } footer: {
                Text("仅保存本次运行的分类计数，不含音频、字幕、密钥或设备信息。不会自动上传，退出后计数清零。")
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .onAppear(perform: model.refreshFnPermission)
        .alert("使用 Fn 需要授权", isPresented: $model.showFnPermissionAlert) {
            Button("去授权", action: model.openHotkeyPermissionSettings)
            Button("取消", role: .cancel) {}
        } message: {
            Text("Sonlo 需要辅助功能权限才能在其他应用中检测 Fn 键。请在系统设置 → 隐私与安全性 → 辅助功能中启用 Sonlo。")
        }
        .sheet(isPresented: $isShowingLanguagePicker) {
            LanguagePickerSheetView(model: model)
        }
    }

    @ViewBuilder
    private var hotkeyStatus: some View {
        switch model.hotkeyRecordingStatus {
        case .listening, .validationError:
            EmptyView()
        case let .blockingConflict(candidate, conflict):
            Label("\(candidate.compactHint) · \(conflict.message)", systemImage: "xmark.octagon.fill")
                .foregroundStyle(.red)
        case let .pendingWarningConfirmation(candidate, conflict):
            VStack(alignment: .leading) {
                Label("\(candidate.compactHint) · \(conflict.message)", systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
                HStack {
                    Button("仍要使用", action: model.confirmPendingHotkeyWarning)
                    Button("重新录制", action: model.retryHotkeyRecording)
                }
                .background(RecorderHitRegion { monitor.warningActions = $0 }.allowsHitTesting(false))
            }
        case .idle:
            if let conflict = model.hotkeyConflict, conflict.kind != .permissionRequired {
                HStack {
                    Label(conflict.message, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button("重新检测", action: model.recheckAndRebindHotkey)
                }
            }
        }
    }

    private func exportDiagnostics() {
        guard model.beginDiagnosticExport() else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "Sonlo-diagnostics.json"
        panel.begin { [model] response in
            model.finishDiagnosticPanel(to: response == .OK ? panel.url : nil)
        }
    }

    private func openLanguagePicker() {
        isShowingLanguagePicker = true
    }
}
