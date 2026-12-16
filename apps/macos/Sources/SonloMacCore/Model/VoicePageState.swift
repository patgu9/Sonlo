import Foundation
import Observation

enum VoiceListOrdering {
    struct Row: Identifiable, Equatable {
        let id: GeminiVoice?
        let hint: String
        let selected: Bool
    }

    static func rows(catalog: [VoiceEntry], selected: GeminiVoice?, isDefaultSelected: Bool = true) -> [Row] {
        var rows = [Row(id: nil, hint: "", selected: selected == nil && isDefaultSelected)]
        if let selected {
            let hint = catalog.first { $0.voice == selected }?.hint ?? ""
            rows.append(Row(id: selected, hint: hint, selected: true))
        }
        for entry in catalog where entry.voice != selected {
            rows.append(Row(id: entry.voice, hint: entry.hint, selected: false))
        }
        return rows
    }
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

    private var windowVisible = false
    private var generation = UUID()
    private var load: Task<Void, Never>?
    private var localLoad: Task<Void, Never>?
    private var playback: Task<Void, Never>?

    var entries: [VoiceEntry] {
        if case .loaded(let entries) = state { return entries }
        return []
    }

    func setWindowVisible(_ visible: Bool, model: AppModel) {
        guard visible != windowVisible else { return }
        windowVisible = visible
        refresh(model)
    }

    func cancelLocalLoad() {
        localLoad?.cancel()
        localLoad = nil
    }

    func refresh(_ model: AppModel) {
        cancelLocalLoad()
        load?.cancel()
        load = nil
        generation = UUID()
        guard windowVisible, model.selectedSection == .voice else {
            model.stopAllVoicePreviews(reason: windowVisible ? .pageExit : .windowClosed)
            model.cancelPersonalVoiceRecording()
            if state == .loading { state = .idle }
            return
        }
        model.stopAllVoicePreviews(reason: .voiceSwitch)
        localLoad = Task { [weak model] in await model?.refreshProfiles() }
        guard model.hasAPIKey, model.defaultModel != nil else {
            state = .needsSetup
            return
        }
        if case .loaded = state { return }
        state = .loading
        let current = generation
        load = Task { [weak self, weak model, catalog] in
            guard let model, !Task.isCancelled else { return }
            let result: State
            do {
                let voices = try await model.loadVoices(using: catalog)
                result = voices.isEmpty ? .empty : .loaded(voices)
            } catch VoiceCatalogError.missingKey {
                result = .needsSetup
            } catch {
                result = .failed
            }
            guard let self, current == self.generation else { return }
            self.state = result
            self.load = nil
        }
    }

    func retry(_ model: AppModel) {
        guard state == .empty || state == .failed else { return }
        refresh(model)
    }

    func toggle(_ voice: GeminiVoice, model: AppModel) {
        guard windowVisible, model.selectedSection == .voice, !model.voiceChangesBlocked else { return }
        if preview.active == voice {
            stop()
            return
        }
        model.stopAllVoicePreviews(reason: .voiceSwitch)
        playback = Task { [weak model, preview] in
            guard !Task.isCancelled, let model, !model.voiceChangesBlocked else { return }
            await preview.toggle(voice)
        }
    }

    func stop() {
        playback?.cancel()
        playback = nil
        preview.stop()
    }
}
