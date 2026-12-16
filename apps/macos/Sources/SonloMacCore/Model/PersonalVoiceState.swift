public enum VoiceSourceSelection: Equatable, Hashable, Sendable {
    case defaultVoice
    case gemini(GeminiVoice)
    case personal(profileID: String, version: UInt16)
}
