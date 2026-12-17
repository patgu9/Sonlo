import Foundation
import Observation

enum VoiceSourceTab: String, CaseIterable, Identifiable, Sendable {
    case defaultVoice
    case personal
    case gemini

    var id: String { rawValue }

    var title: String {
        switch self {
        case .defaultVoice: "默认音色"
        case .personal: "我的音色"
        case .gemini: "Gemini 预设"
        }
    }

    static func forSelection(_ source: VoiceSourceSelection) -> Self {
        switch source {
        case .defaultVoice: .defaultVoice
        case .personal: .personal
        case .gemini: .gemini
        }
    }
}

enum VoiceListOrdering {
    struct Row: Identifiable, Equatable {
        let id: GeminiVoice?
        let hint: String
        let selected: Bool
    }

    static func rows(catalog: [VoiceEntry], selected: GeminiVoice?, isDefaultSelected: Bool = true) -> [Row] {
        [Row(id: nil, hint: "", selected: selected == nil && isDefaultSelected)]
            + geminiRows(catalog: catalog, selected: selected, query: "")
    }

    static func geminiRows(catalog: [VoiceEntry], selected: GeminiVoice?, query: String = "") -> [Row] {
        var rows = catalog.map { Row(id: $0.voice, hint: $0.hint, selected: $0.voice == selected) }
        if let selected, !catalog.contains(where: { $0.voice == selected }) {
            rows.insert(Row(id: selected, hint: "", selected: true), at: 0)
        }
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return rows }
        return rows.filter { row in
            (row.id?.name.localizedCaseInsensitiveContains(trimmed) ?? false)
                || row.hint.localizedCaseInsensitiveContains(trimmed)
        }
    }
}

@MainActor @Observable
final class VoicePageState {
    enum State: Equatable {
        case idle, needsSetup, loading, loaded([VoiceEntry]), empty, failed
    }

    private(set) var state: State = .idle
    var selectedTab: VoiceSourceTab = .defaultVoice
    var searchQuery = ""
    let preview: VoicePreviewController
    private let catalog: GeminiVoiceCatalog

    init(catalog: GeminiVoiceCatalog = GeminiVoiceCatalog(), preview: VoicePreviewController = VoicePreviewController()) {
        self.catalog = catalog
        self.preview = preview
    }

    private var windowVisible = false
    private var wasOnVoicePage = false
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
            wasOnVoicePage = false
            model.stopAllVoicePreviews(reason: windowVisible ? .pageExit : .windowClosed)
            model.cancelPersonalVoiceRecording()
            if state == .loading { state = .idle }
            return
        }
        if !wasOnVoicePage {
            wasOnVoicePage = true
            selectedTab = VoiceSourceTab.forSelection(model.selectedVoiceSource)
            searchQuery = ""
        }
        model.stopAllVoicePreviews(reason: .voiceSwitch)
        localLoad = Task { [weak model] in await model?.refreshProfiles() }
        guard model.hasAPIKey, model.defaultModel != nil else {
            state = .needsSetup
            return
        }
        if case .loaded = state { return }
        startCatalogFetch(model)
    }

    func loadCatalogIfNeeded(_ model: AppModel) {
        guard model.hasAPIKey, model.defaultModel != nil else {
            state = .needsSetup
            return
        }
        switch state {
        case .loaded, .loading:
            return
        case .idle, .needsSetup, .empty, .failed:
            load?.cancel()
            load = nil
            generation = UUID()
            startCatalogFetch(model)
        }
    }

    private func startCatalogFetch(_ model: AppModel) {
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
