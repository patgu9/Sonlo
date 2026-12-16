import AVFoundation
import Observation

@MainActor @Observable
final class VoicePreviewController {
    typealias Play = @MainActor (Data, @escaping @MainActor (Bool) -> Void) throws -> () -> Void
    private(set) var active: GeminiVoice?
    private(set) var failed = false
    private let coordinator: PreviewPlaybackCoordinator
    private let owner = UUID()
    private let request: VoiceRequest
    private let play: Play
    private var generation = UUID()
    private var download: Task<Data, Error>?
    private var stopPlayback: (() -> Void)?

    init(request: @escaping VoiceRequest = VoiceDownload.fetch, play: @escaping Play = SamplePlayer.start,
         coordinator: PreviewPlaybackCoordinator = .shared) {
        self.coordinator = coordinator
        self.request = request
        self.play = play
    }

    func toggle(_ voice: GeminiVoice) async {
        let wasActive = active == voice
        stop()
        guard !wasActive, !Task.isCancelled,
              let url = URL(string: "https://www.gstatic.com/aistudio/voices/samples/\(voice.name).wav")
        else { return }
        coordinator.claim(owner) { [weak self] in self?.stop() }
        active = voice
        let current = generation
        let task = Task { [request] in try await request(URLRequest(url: url)) }
        download = task
        do {
            let data = try await task.value
            guard generation == current else { return }
            download = nil
            stopPlayback = try play(data) { [weak self] success in
                guard let self, self.generation == current else { return }
                self.stop()
                self.failed = !success
            }
        } catch {
            guard generation == current else { return }
            stop()
            failed = true
        }
    }

    func stop() {
        coordinator.release(owner)
        generation = UUID()
        download?.cancel()
        download = nil
        stopPlayback?()
        stopPlayback = nil
        active = nil
        failed = false
    }
}

@MainActor
private final class SamplePlayer: NSObject, AVAudioPlayerDelegate {
    private let player: AVAudioPlayer
    private let completion: @MainActor (Bool) -> Void

    private init(data: Data, completion: @escaping @MainActor (Bool) -> Void) throws {
        player = try AVAudioPlayer(data: data)
        self.completion = completion
        super.init()
        player.delegate = self
    }

    static func start(data: Data, completion: @escaping @MainActor (Bool) -> Void) throws -> () -> Void {
        let sample = try SamplePlayer(data: data, completion: completion)
        guard sample.player.play() else { throw VoiceCatalogError.unavailable }
        return { sample.player.stop() }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        Task { @MainActor in completion(flag) }
    }

    nonisolated func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
        Task { @MainActor in completion(false) }
    }
}
