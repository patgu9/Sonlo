import AVFoundation
import Observation

@MainActor protocol PersonalVoiceAudioCapturing: AnyObject {
    var duration: Double { get }
    var isRecording: Bool { get }
    func start(at url: URL) throws
    func stop()
}

@MainActor private final class MicrophoneCapture: PersonalVoiceAudioCapturing {
    private var recorder: AVAudioRecorder?
    var duration: Double { recorder?.currentTime ?? 0 }
    var isRecording: Bool { recorder?.isRecording == true }

    func start(at url: URL) throws {
        let capture = try AVAudioRecorder(url: url, settings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 24000, AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false,
        ])
        guard capture.prepareToRecord() else { throw EngineTransportError.personalVoiceFailed(code: "invalid_recording") }
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
        guard capture.record(forDuration: 30) else { throw EngineTransportError.personalVoiceFailed(code: "invalid_recording") }
        recorder = capture
    }

    func stop() {
        recorder?.stop()
        recorder = nil
    }
}

final class ManagedRecording {
    let directory: URL
    var file: URL { directory.appendingPathComponent("recording.wav") }

    init(root: URL, id: String) throws {
        let directory = try PersonalVoiceClient.taskDirectory(root: root, id: id)
        let manager = FileManager.default
        try manager.createDirectory(at: directory.deletingLastPathComponent(), withIntermediateDirectories: true,
                                    attributes: [.posixPermissions: 0o700])
        try manager.createDirectory(at: directory, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        self.directory = directory
    }

    static func remove(_ directory: URL) {
        _ = unlink(directory.appendingPathComponent("recording.wav").path)
        _ = rmdir(directory.path)
    }

    deinit { Self.remove(directory) }
}

enum VoiceWAV {
    static func pcm(_ data: Data) throws -> Data {
        let invalid = EngineTransportError.personalVoiceFailed(code: "invalid_wav")
        guard data.count >= 44, data.count <= 2_097_152, data.starts(with: "RIFF".utf8),
              data[8..<12].elementsEqual("WAVE".utf8) else { throw invalid }
        var offset = 12
        var valid = false
        var samples: Data?
        while offset + 8 <= data.count {
            let tag = data[offset..<offset + 4]
            let count = data.withUnsafeBytes { Int(UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: offset + 4, as: UInt32.self))) }
            offset += 8
            guard offset + count <= data.count else { throw invalid }
            let chunk = data[offset..<offset + count]
            if tag.elementsEqual("fmt ".utf8) {
                valid = chunk.starts(with: [1, 0, 1, 0, 192, 93, 0, 0, 128, 187, 0, 0, 2, 0, 16, 0])
            } else if tag.elementsEqual("data".utf8), samples == nil {
                samples = Data(chunk)
            }
            offset += count + count % 2
        }
        guard valid, let samples, !samples.isEmpty, samples.count.isMultiple(of: 2) else { throw invalid }
        return samples
    }
}

@MainActor @Observable final class PersonalVoiceRecorder {
    private let profileRoot: URL
    private let capture: any PersonalVoiceAudioCapturing
    private var recording: ManagedRecording?
    private var timer: Task<Void, Never>?
    private(set) var duration = 0.0
    private(set) var isRecording = false
    private(set) var errorCode: String?
    var canFinish: Bool { isRecording && duration >= 20 }

    init(profileRoot: URL = PersonalVoiceClient.defaultProfileRoot, capture: (any PersonalVoiceAudioCapturing)? = nil) {
        self.profileRoot = profileRoot
        self.capture = capture ?? MicrophoneCapture()
    }

    func start(taskID: String, consentConfirmed: Bool) throws {
        cancel()
        guard consentConfirmed else { throw EngineTransportError.personalVoiceFailed(code: "consent_required") }
        do {
            let managed = try ManagedRecording(root: profileRoot, id: taskID)
            recording = managed
            try capture.start(at: managed.file)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: managed.file.path)
            isRecording = true
            timer = Task { [weak self] in
                while !Task.isCancelled {
                    do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
                    guard let self, isRecording else { return }
                    updateDuration()
                }
            }
        } catch {
            cancel()
            throw error
        }
    }

    func updateDuration() {
        guard isRecording else { return }
        duration = min(30, max(duration, capture.duration))
        if duration >= 30 || !capture.isRecording {
            do { try finish() }
            catch EngineTransportError.personalVoiceFailed(let code) { errorCode = code }
            catch { errorCode = "invalid_recording" }
        }
    }

    func finish() throws {
        guard isRecording, let recording else { throw EngineTransportError.personalVoiceFailed(code: "invalid_recording") }
        timer?.cancel()
        timer = nil
        capture.stop()
        isRecording = false
        do {
            let samples = try VoiceWAV.pcm(Data(contentsOf: recording.file))
            guard samples.count >= 20 * 48000 else { throw EngineTransportError.personalVoiceFailed(code: "too_short") }
            guard samples.count <= 30 * 48000 else { throw EngineTransportError.personalVoiceFailed(code: "too_long") }
            duration = Double(samples.count) / 48000
        } catch {
            cancel()
            throw error
        }
    }

    func cancel() {
        timer?.cancel()
        timer = nil
        capture.stop()
        recording = nil
        isRecording = false
        duration = 0
        errorCode = nil
    }
}
