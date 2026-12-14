import Foundation

public enum SessionFailureMapper {
    public static func chineseMessage(forSafeCode code: String) -> String {
        switch code {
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
