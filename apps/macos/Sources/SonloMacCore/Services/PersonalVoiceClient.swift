import Foundation

public actor PersonalVoiceClient: CustomDebugStringConvertible {
    public nonisolated var debugDescription: String { "PersonalVoiceClient(<redacted>)" }
    public static var defaultProfileRoot: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Sonlo/voice-profiles")
    }

    private let keys: any ProfileKeyStoring
    private let engine: any EngineClientControlling
    public nonisolated let profileRoot: URL
    private let runtimeDir: String?
    private var active: [String: Task<PersonalVoiceTaskResult, Error>] = [:]

    public init(engine: any EngineClientControlling = ProcessEngineClient(),
                keys: any ProfileKeyStoring = SystemProfileKeyStore(),
                profileRoot: URL = PersonalVoiceClient.defaultProfileRoot, runtimeDir: String? = nil) {
        self.engine = engine
        self.keys = keys
        self.profileRoot = profileRoot
        self.runtimeDir = runtimeDir
    }

    public static func sampleDirectory() throws -> URL {
        if let url = Bundle.main.resourceURL?.appendingPathComponent("voice-samples"),
           (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true { return url }
        guard let url = Bundle.module.url(forResource: "voice-samples", withExtension: nil)
        else { throw EngineTransportError.personalVoiceFailed(code: "invalid_sample") }
        return url
    }

    static func taskDirectory(root: URL, id: String) throws -> URL {
        guard (1...64).contains(id.utf8.count),
              id.utf8.allSatisfy({ (48...57).contains($0) || (65...90).contains($0) ||
                  (97...122).contains($0) || $0 == 45 || $0 == 95 })
        else { throw EngineTransportError.personalVoiceFailed(code: "invalid_config") }
        let tasks = root.appendingPathComponent("tasks")
        let dir = tasks.appendingPathComponent(id)
        for url in [root, tasks, dir] {
            if let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
               attrs[.type] as? FileAttributeType != .typeDirectory {
                throw EngineTransportError.personalVoiceFailed(code: "invalid_config")
            }
        }
        return dir
    }

    public nonisolated func previewArtifactURL(artifactID: String) throws -> URL {
        try Self.taskDirectory(root: profileRoot, id: artifactID).appendingPathComponent("preview.wav")
    }

    func catalog() async throws -> VoiceCatalogSnapshot { throw EngineTransportError.unexpectedEOF }
    func rename(_ voice: NamedVoice, input: String, expected: String) async throws {}
    func delete(_ voice: NamedVoice, expected: String) async throws {}

    public func listProfiles() async throws -> [PersonalVoiceProfileSummary] {
        try await engine.listPersonalVoices(profileDir: profileRoot.path)
    }

    public func checkRuntime() async throws -> PersonalVoiceRuntimeStatus {
        try await engine.checkPersonalVoiceRuntime(runtimeDir: runtimeDir)
    }

    public func deleteProfile(profileID: String) async throws {
        guard VoiceSourceSelection.validID(profileID) else { throw EngineTransportError.personalVoiceFailed(code: "profile_failed") }
        try await engine.deletePersonalVoice(profileID: profileID, profileDir: profileRoot.path)
    }

    public func extractProfile(taskID: String, consentConfirmed: Bool) async throws -> PersonalVoiceProfileSummary {
        guard consentConfirmed else { throw EngineTransportError.personalVoiceFailed(code: "consent_required") }
        guard active[taskID] == nil else { throw EngineTransportError.personalVoiceFailed(code: "session_active") }
        let directory = try Self.taskDirectory(root: profileRoot, id: taskID)
        let file = directory.appendingPathComponent("recording.wav")
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: file.path),
              attrs[.type] as? FileAttributeType == .typeRegular
        else { throw EngineTransportError.personalVoiceFailed(code: "invalid_recording") }
        defer { ManagedRecording.remove(directory) }
        try Task.checkCancellation()
        let result = try await run(taskID, .personalVoiceExtract(taskID: taskID, consentConfirmed: true,
            profileKeySecret: keys.loadOrCreateProfileKey(), runtimeDir: runtimeDir, profileDir: profileRoot.path))
        guard let profile = result.profile else { throw EngineTransportError.personalVoiceFailed(code: "profile_failed") }
        return profile
    }

    public func renderPreview(taskID: String, sampleID: String, profileID: String,
                              profileVersion: UInt16, stepMs: UInt16) async throws -> URL {
        try Task.checkCancellation()
        guard PersonalVoicePreviewSample(rawValue: sampleID) != nil, VoiceSourceSelection.validID(profileID),
              profileVersion > 0, PersonalVoiceStepTier(rawValue: stepMs) != nil
        else { throw EngineTransportError.personalVoiceFailed(code: "invalid_config") }
        let file = try previewArtifactURL(artifactID: taskID)
        guard active[taskID] == nil, !FileManager.default.fileExists(atPath: file.deletingLastPathComponent().path)
        else { throw EngineTransportError.personalVoiceFailed(code: "preview_failed") }
        let samples = try Self.sampleDirectory()
        guard let key = try keys.loadProfileKey() else { throw EngineTransportError.personalVoiceFailed(code: "invalid_key") }
        do {
            let result = try await run(taskID, .personalVoicePreview(taskID: taskID, sampleID: sampleID,
                sampleDir: samples.path, profileID: profileID, profileVersion: profileVersion, stepMs: stepMs,
                profileKeySecret: key, runtimeDir: runtimeDir, profileDir: profileRoot.path))
            guard result.previewArtifactID == taskID,
                  let attrs = try? FileManager.default.attributesOfItem(atPath: file.path),
                  attrs[.type] as? FileAttributeType == .typeRegular
            else { throw EngineTransportError.personalVoiceFailed(code: "preview_failed") }
            return file
        } catch {
            Self.removePreview(file)
            throw error
        }
    }

    static func removePreview(_ file: URL) {
        let dir = file.deletingLastPathComponent()
        guard file.lastPathComponent == "preview.wav", dir.deletingLastPathComponent().lastPathComponent == "tasks",
              (try? FileManager.default.attributesOfItem(atPath: dir.path)[.type] as? FileAttributeType) == .typeDirectory
        else { return }
        try? FileManager.default.removeItem(at: file)
        for marker in (try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? []
            where marker.hasPrefix(".preview-") && VoiceSourceSelection.validID(String(marker.dropFirst(9))) {
            try? FileManager.default.removeItem(at: dir.appendingPathComponent(marker))
        }
        _ = rmdir(dir.path)
    }

    public func cancelTask(taskID: String) { active[taskID]?.cancel() }

    private func run(_ id: String, _ command: EngineCommand) async throws -> PersonalVoiceTaskResult {
        let task = Task { [engine] in try await engine.runPersonalVoiceTask(command: command) }
        active[id] = task
        defer { active[id] = nil }
        let result = try await withTaskCancellationHandler {
            try await task.value
        } onCancel: { task.cancel() }
        guard !task.isCancelled, result.errorCode != "cancelled" else { throw CancellationError() }
        guard result.taskID == id, result.ok else {
            throw EngineTransportError.personalVoiceFailed(code: result.errorCode ?? "worker_failed")
        }
        return result
    }
}
