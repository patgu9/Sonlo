struct VoiceUse: Equatable {
    let model: TranslationModel?
    let backup: TranslationModel?
    let preset: GeminiVoice?
    var id: String?
    var version: UInt16?
    var step: UInt16?
}

enum VoiceResolver {
    static func resolve(source: VoiceSourceSelection, tier: PersonalVoiceStepTier,
                        model: TranslationModel?, backup: TranslationModel?,
                        meeting: MeetingPreference?, available: [VoiceEntry]?) -> VoiceUse {
        let global: GeminiVoice?
        if case .gemini(let voice) = source, available?.contains(where: { $0.voice == voice }) != false {
            global = voice
        } else {
            global = nil
        }
        let preset = meeting == nil ? global : meeting?.resolvedVoice(global: global, available: available)
        if case let .personal(id, version) = source, preset == nil {
            return VoiceUse(model: .livePrompt, backup: nil, preset: nil, id: id, version: version, step: tier.rawValue)
        }
        return VoiceUse(model: model, backup: backup, preset: model == nil ? nil : preset)
    }
}
