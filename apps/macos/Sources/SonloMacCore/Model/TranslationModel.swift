public enum TranslationModel: String, CaseIterable, Sendable {
    case livePrompt = "live-prompt"
    case liveTranslate = "live-translate"

    public var title: String {
        switch self {
        case .livePrompt: "Gemini Live"
        case .liveTranslate: "Gemini Live Translate"
        }
    }
}
