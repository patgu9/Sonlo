import Foundation

@MainActor protocol PersonalVoiceAudioCapturing: AnyObject {
    var duration: Double { get }
    func start(at url: URL) throws
    func stop()
}

@MainActor final class PersonalVoiceRecorder {
    init(profileRoot: URL, capture: any PersonalVoiceAudioCapturing) {}
    func start(taskID: String, consentConfirmed: Bool) throws {}
    func finish() throws {}
    func cancel() {}
}
