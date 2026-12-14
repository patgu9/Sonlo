import Foundation
import Observation

@MainActor @Observable
final class VoicePreviewController {
    typealias Play = (Data, @escaping @MainActor (Bool) -> Void) throws -> () -> Void
    private(set) var active: GeminiVoice?
    private(set) var failed = false
    init() {}
    init(request: @escaping VoiceRequest, play: @escaping Play) {}
    func toggle(_ voice: GeminiVoice) async {}
    func stop() {}
}
