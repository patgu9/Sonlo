import CoreAudio
import Foundation
import Testing
@testable import SonloMacCore

@MainActor
private final class Route: AudioOutputRouteChecking {
    var name = "Headphones"
    var transport = UInt32(kAudioDeviceTransportTypeUSB)
    var changed: (@MainActor @Sendable () -> Void)?
    func verifiedPhysicalOutputDevice() -> AudioOutputDeviceInfo? {
        .init(deviceID: 71, uid: "audio", name: name, transportType: transport)
    }
    func observe(_ handler: @escaping @MainActor @Sendable () -> Void) throws -> () -> Void {
        changed = handler
        return { self.changed = nil }
    }
}

@MainActor
private final class Output: AudioSamplePlaying {
    var destinations: [UInt32] = []
    var completion: (@MainActor @Sendable () -> Void)?
    var playing = false
    func play(_ data: Data, deviceID: UInt32, completion: @escaping @MainActor @Sendable () -> Void) throws {
        destinations.append(deviceID)
        playing = true
        self.completion = completion
    }
    func stop() { playing = false }
}

@MainActor
private final class Capture: PersonalVoiceAudioCapturing {
    var started = false
    var isRecording: Bool { started }
    var seconds = 20.0
    var duration: Double { seconds }
    func start(at url: URL) throws {
        started = true
        var bytes = try Data(contentsOf: PersonalVoiceClient.sampleDirectory().appendingPathComponent("en.wav"))
        bytes = bytes.prefix(44)
        let count = Int(seconds * 48000)
        bytes.append(Data(repeating: 0, count: count))
        for (offset, length) in [(4, count + 36), (40, count)] {
            withUnsafeBytes(of: UInt32(length).littleEndian) { bytes.replaceSubrange(offset..<offset + 4, with: $0) }
        }
        try bytes.write(to: url)
    }
    func stop() { started = false }
}

@MainActor
struct PhysicalPreviewTests {
    private func verify(_ data: Data) throws {
        try #require(data.count > 44)
        #expect(data.starts(with: "RIFF".utf8))
        #expect(data[8..<16].elementsEqual("WAVEfmt ".utf8))
        #expect(Array(data[20..<36]) == [1,0,1,0,192,93,0,0,128,187,0,0,2,0,16,0])
        #expect(data[36..<40].elementsEqual("data".utf8))
    }

    /// [TC-MAC-708]
    @Test func samples_bundled_matchRust() throws {
        var samples = Set<Data>()
        for language in ["en", "ja", "zh"] {
            let data = try Data(contentsOf: PersonalVoiceClient.sampleDirectory().appendingPathComponent(language + ".wav"))
            try verify(data)
            #expect((48044...72044).contains(data.count))
            samples.insert(data)
        }
        #expect(samples.count == 3)
    }

    /// [TC-MAC-709]
    @Test func recorder_consentAndDuration_protectRawFiles() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let capture = Capture()
        let recorder = PersonalVoiceRecorder(profileRoot: root, capture: capture)
        let directory = root.appendingPathComponent("tasks/record")
        let file = directory.appendingPathComponent("recording.wav")
        #expect(throws: (any Error).self) { try recorder.start(taskID: "record", consentConfirmed: false) }
        #expect(!capture.started)
        #expect(!FileManager.default.fileExists(atPath: root.path))
        try recorder.start(taskID: "record", consentConfirmed: true)
        try recorder.finish()
        try verify(Data(contentsOf: file))
        for (url, mode) in [(directory, 0o700), (file, 0o600)] {
            let attrs = try FileManager.default.attributesOfItem(atPath: url.path)
            #expect(attrs[.posixPermissions] as? Int == mode)
        }
        recorder.cancel()
        #expect(!FileManager.default.fileExists(atPath: directory.path))
        capture.seconds = 19.9
        try recorder.start(taskID: "record", consentConfirmed: true)
        #expect(throws: (any Error).self) { try recorder.finish() }
        #expect(!FileManager.default.fileExists(atPath: directory.path))
    }

    /// [TC-MAC-710]
    @Test func preview_routes_blockUnsafeOutputsAndStopOnChange() async throws {
        let route = Route()
        let output = Output()
        let owner = PreviewPlaybackCoordinator()
        let player = PhysicalPreviewPlayer(routeChecker: route, player: output, coordinator: owner)
        func play(_ running: Bool = false, _ held: Bool = false) {
            player.play(data: Data([1]), isSessionRunning: running, isPTTPressed: held)
        }
        for name in ["BlackHole 2ch", "Sonlo Virtual Mic"] {
            route.name = name
            play()
            #expect(player.errorMessage != nil)
        }
        route.name = "Headphones"
        for kind in [kAudioDeviceTransportTypeVirtual, kAudioDeviceTransportTypeAggregate, kAudioDeviceTransportTypeUnknown] {
            route.transport = UInt32(kind)
            play()
        }
        route.transport = UInt32(kAudioDeviceTransportTypeUSB)
        play(true)
        play(false, true)
        #expect(output.destinations.isEmpty)
        play()
        #expect(output.destinations == [71])
        let late = output.completion
        route.changed?()
        #expect(player.errorMessage != nil)
        #expect(!output.playing)
        play()
        late?()
        #expect(output.playing)
        player.stop()
        #expect(!output.playing)
        for reason in [PreviewStopReason.ptt, .screenLock, .pageExit, .windowClosed] {
            play()
            owner.stop(reason)
            #expect(!output.playing)
        }
        var stopped = false
        let gemini = VoicePreviewController(request: { _ in Data([1]) }, play: { _, _ in
            { stopped = true }
        }, coordinator: owner)
        let voice = try #require(GeminiVoice("Kore"))
        play()
        await gemini.toggle(voice)
        #expect(!output.playing)
        play()
        #expect(stopped)
        #expect(gemini.active == nil)
        player.stop()
    }
}

extension PhysicalPreviewTests {
    /// [TC-MAC-714]
    @Test func recorder_limitAndRelease_cleanTaskDirectory() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let capture = Capture()
        capture.seconds = 30
        let directory = root.appendingPathComponent("tasks/record")
        do {
            let recorder = PersonalVoiceRecorder(profileRoot: root, capture: capture)
            #expect(throws: (any Error).self) { try recorder.start(taskID: "../bad", consentConfirmed: true) }
            try recorder.start(taskID: "record", consentConfirmed: true)
            recorder.updateDuration()
            #expect(!recorder.isRecording && !capture.started)
            #expect(recorder.duration == 30)
            #expect(FileManager.default.fileExists(atPath: directory.path))
        }
        #expect(!FileManager.default.fileExists(atPath: directory.path))
        capture.seconds = 30.1
        let recorder = PersonalVoiceRecorder(profileRoot: root, capture: capture)
        try recorder.start(taskID: "record", consentConfirmed: true)
        recorder.updateDuration()
        #expect(recorder.errorCode == "too_long")
        #expect(!FileManager.default.fileExists(atPath: directory.path))
    }

    /// [TC-MAC-715]
    @Test func preview_cancelledGeneration_discardsLateFile() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let directory = root.appendingPathComponent("tasks/test")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent("preview.wav")
        try Data([1]).write(to: file)
        let output = Output()
        let player = PhysicalPreviewPlayer(routeChecker: Route(), player: output, coordinator: PreviewPlaybackCoordinator())
        player.playConverted(isSessionRunning: false, isPTTPressed: false) { file }
        player.stop()
        for _ in 0..<100 {
            if !FileManager.default.fileExists(atPath: file.path) { break }
            try await Task.sleep(for: .milliseconds(2))
        }
        #expect(!FileManager.default.fileExists(atPath: directory.path))
        #expect(output.destinations.isEmpty)
    }
}
