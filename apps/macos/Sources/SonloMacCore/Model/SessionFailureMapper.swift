import Foundation

public enum SessionFailureMapper {
    static let voiceRuntimeCodes: Set<String> = [
        "runtime_unavailable", "invalid_manifest", "incompatible_runtime", "invalid_runtime_path",
        "invalid_interpreter", "size_mismatch", "checksum_mismatch"
    ]

    public static func chineseMessage(forSafeCode code: String) -> String {
        switch code {
        case "session_active":
            return "当前翻译会话正在运行或准备中，请先停止会话后再管理或试听我的音色。"
        case "consent_required":
            return "请先勾选本人或明确授权确认，再开始录制个人音色。"
        case "too_short":
            return "录音时长不足 20 秒，请重新录制 20–30 秒单人清晰语音。"
        case "too_long":
            return "录音时长超过 30 秒，请控制在 20–30 秒内重新录制。"
        case "clipping_detected":
            return "检测到录音爆音或削波，请降低麦克风增益或稍远离麦克风后重录。"
        case "excessive_noise":
            return "背景噪声过高，请在安静环境中重新录制。"
        case "insufficient_speech":
            return "有效人声过少，请连续自然朗读 20–30 秒后重试。"
        case "overlapping_speakers":
            return "检测到多人声音重叠，请仅保留单人语音重新录制。"
        case "no_clean_segment":
            return "未能提取到连续 10 秒清晰片段，请在安静环境中重新录制。"
        case "runtime_unavailable":
            return "尚未安装本地 X-VC 运行时目录，请一键安装、导入本地目录，或改用默认音色。"
        case "invalid_manifest":
            return "本地 X-VC 清单（manifest.json）缺失或格式损坏，请修复安装或重新导入完整目录。"
        case "incompatible_runtime":
            return "本地 X-VC 运行时版本与当前 Sonlo 不兼容，请修复安装兼容版本。"
        case "invalid_runtime_path":
            return "本地 X-VC 目录缺失必需权重文件、包含符号链接或未登记文件，请修复安装或重新导入。"
        case "invalid_interpreter":
            return "本地 X-VC 解释器不可执行或权限异常，请修复安装或重新导入。"
        case "size_mismatch":
            return "本地 X-VC 权重文件大小与清单不符，请修复安装或重新校验。"
        case "checksum_mismatch":
            return "本地 X-VC 权重文件 SHA-256 校验未通过，请修复安装或重新校验。"
        case "profile_key_required":
            return "请解锁钥匙串后重试。"
        case "name_empty":
            return "请输入音色名称。"
        case "name_duplicate":
            return "已有同名个人音色，请换一个名称。"
        case "name_too_long":
            return "名称超出传输上限，请缩短名称。"
        case "catalog_changed":
            return "音色已被修改，请核对当前名称后再次确认。"
        case "catalog_unreadable":
            return "无法读取个人音色，请恢复完整的音色目录后重试。"
        case "cleanup_pending":
            return "音色已移除，仍有文件待清理，请重新读取目录。"
        case "profile_failed":
            return "无法读写个人音色，请检查本地文件权限后重试。"
        case "invalid_recording", "invalid_wav", "recording_rejected":
            return "录音无效，请检查麦克风后重新录制。"
        case "invalid_sample":
            return "试听样本不可用，请重新安装完整的 Sonlo 应用。"
        case "invalid_key":
            return "无法读取个人音色密钥，请解锁钥匙串后重试，或改用默认音色。"
        case "preview_failed":
            return "无法生成试听音频，请重新选择音色后重试。"
        case "lease_failed":
            return "个人音色正在使用中，请结束其他音色任务后重试。"
        case "worker_failed", "protocol", "exited", "unresponsive", "sample_count_mismatch":
            return "本地音色转换进程已停止，请重新启动会话。"
        case "timeout":
            return "个人音色处理超时，请关闭占用资源的应用后重试。"
        case "cancelled":
            return "个人音色任务已取消，可重新开始。"
        case "preparation_failed":
            return "个人音色准备失败，请重试或改用默认音色。"
        case "closed", "turn_failed":
            return "本次音色转换已中断，请松开快捷键后重试。"
        case "step_timeout":
            return "本次音色转换超时，请松开快捷键后重试。"
        case "buffer_overflow", "buffer_cap_exceeded", "playback_full":
            return "本次语音积压过多，请松开快捷键后分段说话。"
        case "sustained_overload":
            return "这句话的音色转换过载，请分段重说或改用默认音色。"
        case "missing_api_key", "api_key_missing":
            return "缺少 Gemini API 密钥，请前往「设置」的「模型」页添加密钥。"
        case "invalid_api_key", "auth_failed", "unauthorized":
            return "Gemini API 鉴权失败，请检查钥匙串中的 API 密钥是否有效。"
        case "mic_permission_denied", "permission_denied", "mic_permission_missing":
            return "麦克风权限被拒绝，请在系统设置中授权 Sonlo 使用麦克风。"
        case "input_monitoring_not_ready":
            return "输入监听权限尚未就绪，请在系统设置中开启后重试。"
        case "virtual_mic_not_ready", "missing_virtual_mic":
            return "Sonlo 虚拟麦克风尚未就绪，请前往「音频」查看恢复指引。"
        case "input_device_not_found", "mic_not_found", "no_valid_physical_mic":
            return "所选物理麦克风不可用，请刷新设备列表或切换回系统默认麦克风。"
        case "loopback_detected", "default_mic_loopback":
            return "检测到默认麦克风指向虚拟环回设备，请选择真实的物理麦克风以避免啸叫。"
        case "connection_failed", "network_error", "websocket_error":
            return "无法连接到 Gemini Live 服务，请检查网络连接后重试。"
        case "connection_degraded":
            return "翻译连接中断，正在尝试重连。"
        case "invalid_target_lang", "unsupported_language", "target_language_missing":
            return "当前目标语言不受支持，请重新选择目标语言。"
        case "already_running":
            return "翻译会话已在运行中。"
        case "not_running":
            return "当前翻译会话未在运行，请重新启动会话。"
        case "invalid_config":
            return "会话配置无效，请检查 Gemini API 密钥、目标语言与音频设置后重试。"
        case "runtime_error":
            return "翻译引擎运行异常，请检查网络连接与 API 密钥后重新启动会话。"
        case "audio_error":
            return "音频设备初始化或采集失败，请前往「音频」检查麦克风与虚拟麦克风状态。"
        case "invalid_command":
            return "应用与翻译引擎通信异常，请重新启动会话。"
        case "engine_incompatible":
            return "内置翻译引擎与当前应用不兼容，请重新安装完整的 Sonlo 应用。"
        case "engine_timeout":
            return "本地翻译引擎响应超时，请重试。"
        case "engine_protocol_error":
            return "本地翻译引擎返回的数据无效或通信中断，请重试。"
        case "engine_init_failed":
            return "翻译引擎初始化失败，请前往「音频」检查音频驱动状态并重试。"
        case "engine_not_found":
            return "未找到内置的 sonlo-engine 引擎组件，请重新打包或检查应用完整性。"
        case "session_error":
            return "翻译会话发生异常，请检查网络连接、API 密钥与音频设备后重新启动会话。"
        case "hotkey_unbound":
            return "按住说话快捷键未绑定，请先在「通用」中切换为可用组合键后再启动会话。"
        default:
            return "翻译引擎发生异常，请检查网络、密钥与音频设备后重新启动会话。"
        }
    }

    public static func chineseConnectionDegradedMessage(forSafeCode code: String) -> String {
        switch code {
        case "connection_degraded":
            return "翻译连接中断，正在尝试重连。"
        case "connection_failed", "network_error", "websocket_error":
            return chineseMessage(forSafeCode: code)
        default:
            return "网络连接不稳定，正在尝试自动重连，请检查网络环境。"
        }
    }
}
