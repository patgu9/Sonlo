import Foundation

public enum SettingsSection: String, CaseIterable, Identifiable, Sendable {
    case general
    case audio
    case apiKey
    case voice

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .general:
            return "通用"
        case .audio:
            return "音频"
        case .apiKey:
            return "模型"
        case .voice:
            return "音色选择"
        }
    }

    public var symbolName: String {
        switch self {
        case .general:
            return "gearshape.fill"
        case .audio:
            return "waveform"
        case .apiKey:
            return "cube.fill"
        case .voice:
            return "person.wave.2.fill"
        }
    }
}
