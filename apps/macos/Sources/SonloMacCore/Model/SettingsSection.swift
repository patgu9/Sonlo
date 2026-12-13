import Foundation

public enum SettingsSection: String, CaseIterable, Identifiable, Sendable {
    case general
    case audio
    case apiKey

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .general:
            return "通用"
        case .audio:
            return "音频"
        case .apiKey:
            return "模型"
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
        }
    }
}
