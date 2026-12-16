import Foundation

struct MeetingPreference: Equatable, Sendable {
    let targetLanguage: String
    let voiceName: String?

    static func canonicalID(_ raw: String) -> String? {
        let id = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = id.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count >= 2, parts.allSatisfy({ part in
            !part.isEmpty && part.utf8.allSatisfy {
                (65...90).contains($0) || (97...122).contains($0) || (48...57).contains($0) || $0 == 45
            }
        }) else { return nil }
        return id.lowercased()
    }

    static func defaultVoiceTitle(for source: VoiceSourceSelection) -> String {
        if case .personal = source { return "跟随我的音色" }
        return "默认音色"
    }

    func resolvedVoice(global: GeminiVoice?, available: [VoiceEntry]?) -> GeminiVoice? {
        guard let voiceName else { return nil }
        func usable(_ voice: GeminiVoice) -> Bool {
            available?.contains { $0.voice == voice } ?? true
        }
        if let voice = GeminiVoice(voiceName), usable(voice) { return voice }
        if let global, usable(global) { return global }
        return nil
    }
}
