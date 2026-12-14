import Foundation
import Observation

enum VoiceListOrdering {
    struct Row: Identifiable, Equatable {
        let id: GeminiVoice?
        let hint: String
        let selected: Bool
    }

    static func rows(catalog: [VoiceEntry], selected: GeminiVoice?) -> [Row] { [] }
}

@MainActor @Observable
final class VoicePageState {
    enum State: Equatable {
        case idle, needsSetup, loading, loaded([VoiceEntry]), empty, failed
    }

    private(set) var state: State = .idle
    let preview: VoicePreviewController
    private let catalog: GeminiVoiceCatalog

    init(catalog: GeminiVoiceCatalog = GeminiVoiceCatalog(), preview: VoicePreviewController = VoicePreviewController()) {
        self.catalog = catalog
        self.preview = preview
    }

    func retry(_ model: AppModel) {}
    func toggle(_ voice: GeminiVoice, model: AppModel) {}
}
