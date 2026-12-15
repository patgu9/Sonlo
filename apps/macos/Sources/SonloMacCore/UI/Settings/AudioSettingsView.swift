import SwiftUI

struct AudioSettingsView: View {
    @Bindable var model: AppModel
    @State private var isSetupGuideExpanded = false

    private var permissionColor: Color {
        model.microphonePermission == .authorized ? .green : .orange
    }

    private var permissionDescription: String {
        switch model.microphonePermission {
        case .authorized:
            return "已授权。启动会话后会打开麦克风，按住快捷键时采集语音。"
        case .notDetermined:
            return "尚未授权。点击「请求权限」并在系统弹窗中允许 Sonlo 使用麦克风。"
        case .denied:
            return "麦克风权限未开启，请前往「系统设置 → 隐私与安全性 → 麦克风」允许 Sonlo。"
        case .restricted:
            return "当前账户受系统策略限制，无法启用麦克风访问。"
        }
    }

    private var virtualMicStatusText: String {
        guard let snapshot = model.deviceSnapshot else {
            return "待检测"
        }
        return snapshot.virtualMicReady ? "已就绪" : "未就绪"
    }

    private var virtualMicDetailText: String {
        guard let snapshot = model.deviceSnapshot else {
            return "点击「刷新检测」查看当前麦克风与虚拟麦克风状态。"
        }
        if snapshot.virtualMicReady {
            return "已检测到 \(snapshot.physicalMics.count) 个物理麦克风"
        }
        return "未检测到驱动。可先开启扬声器监听，或安装驱动后点击「刷新检测」。"
    }

    var body: some View {
        Form {
            Section {
                LabeledContent("麦克风权限") {
                    HStack(spacing: 8) {
                        Label(
                            model.microphonePermission.chineseLabel,
                            systemImage: model.microphonePermission == .authorized
                                ? "checkmark.circle.fill"
                                : "exclamationmark.circle.fill"
                        )
                        .foregroundStyle(permissionColor)

                        if model.microphonePermission == .notDetermined {
                            Button("请求权限", action: requestMicrophonePermission)
                                .buttonStyle(.borderedProminent)
                        } else if model.microphonePermission != .authorized {
                            Button("打开系统设置", action: openSystemSettings)
                        }

                        Button(
                            "刷新麦克风权限状态",
                            systemImage: "arrow.clockwise",
                            action: refreshPermission
                        )
                        .labelStyle(.iconOnly)
                        .help("刷新麦克风权限状态")
                    }
                }
            } header: {
                Text("系统权限")
            } footer: {
                Text(permissionDescription)
            }

            Section {
                Toggle("断线后允许原声直通", isOn: Binding(
                    get: { model.allowOfflinePassthrough },
                    set: { model.setAllowOfflinePassthrough($0) }
                ))
                .disabled(model.isSessionRunning)
            } footer: {
                Text("默认静音。开启后，断线时松开再按，对方会听到你未经翻译的真实声音。请在会话停止后修改。")
            }

            Section {
                HStack(spacing: 8) {
                    Picker("输入麦克风", selection: $model.selectedInputDeviceSelection) {
                        ForEach(MenuBarMicrophoneOption.rows(for: model)) { option in
                            Text(verbatim: option.title).tag(option.id).disabled(!option.selectable)
                        }
                    }
                    .disabled(model.isPTTPressed)

                    if model.isRefreshingDevices {
                        ProgressView()
                            .controlSize(.small)
                            .accessibilityLabel("正在刷新设备列表")
                    } else {
                        Button(
                            "刷新设备列表",
                            systemImage: "arrow.clockwise",
                            action: refreshDevices
                        )
                        .labelStyle(.iconOnly)
                        .help("刷新麦克风与虚拟麦克风列表")
                    }
                }

                if model.deviceSnapshot?.defaultMicLoopback == true {
                    Label(
                        "当前系统默认输入是虚拟环回设备，容易产生回声，请选择真实的物理麦克风。",
                        systemImage: "exclamationmark.triangle.fill"
                    )
                    .font(.footnote)
                    .foregroundStyle(.orange)
                }

                Toggle("扬声器监听", isOn: $model.monitorSpeakersBinding)

                if let snapshot = model.deviceSnapshot {
                    LabeledContent("输出通道", value: snapshot.outputRoute.chineseLabel)
                    LabeledContent("回声消除", value: snapshot.aecCapability.chineseLabel)
                }

                if model.needsSessionRestartForAudioChange {
                    LabeledContent("生效方式") {
                        Button("重启会话以生效", action: restartSession)
                            .buttonStyle(.borderedProminent)
                    }
                }
            } header: {
                Text("麦克风与监听")
            } footer: {
                Text("开启扬声器监听可在本机直接收听译音（未安装虚拟麦克风时也可用），建议佩戴耳机以免回声。")
            }

            Section {
                LabeledContent("Sonlo Virtual Mic") {
                    HStack(spacing: 8) {
                        Label(
                            virtualMicStatusText,
                            systemImage: model.virtualMicReady
                                ? "checkmark.circle.fill"
                                : "exclamationmark.triangle.fill"
                        )
                        .foregroundStyle(model.virtualMicReady ? .green : .orange)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel(Text(virtualMicStatusText))

                        Button("刷新检测", action: refreshDevices)
                            .disabled(model.isRefreshingDevices)
                    }
                    .accessibilityElement(children: .contain)
                }

                Text("会议麦克风未知。请在会议应用的音频设置中核对麦克风。发送译音请选择「Sonlo Virtual Mic」。")
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)

                LabeledContent("系统音频工具") {
                    Button("打开音频 MIDI 设置", action: openAudioMIDISetup)
                }

                if model.deviceSnapshot != nil && !model.virtualMicReady {
                    DisclosureGroup("虚拟麦克风安装与使用指引", isExpanded: $isSetupGuideExpanded) {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("1. 未安装驱动也可先开启上方「扬声器监听」在本机收听翻译语音（建议佩戴耳机）。")
                            Text("2. 如需向 Zoom、Google Meet、Teams 输出译音，请安装 Sonlo 虚拟麦克风驱动后点击「刷新检测」。")
                        }
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .padding(.top, 4)
                    }
                }
            } header: {
                Text("虚拟麦克风")
            } footer: {
                Text(virtualMicDetailText)
            }
        }
    }

    private func requestMicrophonePermission() {
        Task { await model.requestMicrophonePermission() }
    }

    private func openSystemSettings() {
        model.openMicrophoneSystemSettings()
    }

    private func refreshPermission() {
        model.refreshPermissionStatus()
    }

    private func refreshDevices() {
        Task { await model.refreshDevices() }
    }

    private func openAudioMIDISetup() {
        model.openAudioMIDISetup()
    }

    private func restartSession() {
        model.restartSessionIfRunning()
    }
}
