import AppKit
import CryptoKit
import Foundation
import SwiftUI
import Testing
@testable import SonloMacCore

private struct FakePreflight: XvcSystemPreflightChecking {
    let appleSilicon: Bool
    let freeBytes: Int64?

    func isAppleSilicon() -> Bool { appleSilicon }
    func availableDiskBytes(at directory: URL) -> Int64? { freeBytes }
}

private actor MockXvcDownloader: XvcArchiveDownloading {
    private let payload: Data
    private let failAfterBytes: Int?
    private let delayNanos: UInt64
    private var recordedOffsets: [Int64] = []
    private var recordedURLs: [URL] = []

    init(payload: Data, failAfterBytes: Int? = nil, delayNanos: UInt64 = 0) {
        self.payload = payload
        self.failAfterBytes = failAfterBytes
        self.delayNanos = delayNanos
    }

    func snapshot() -> (offsets: [Int64], urls: [URL]) {
        (recordedOffsets, recordedURLs)
    }

    func download(
        from url: URL,
        to destination: URL,
        resumeOffset: Int64,
        onProgress: @escaping @Sendable (Int64, Int64, Double) -> Void
    ) async throws {
        recordedOffsets.append(resumeOffset)
        recordedURLs.append(url)

        try FileManager.default.createDirectory(
            at: destination.deletingLastPathComponent(),
            withIntermediateDirectories: true
        )
        let start = Int(min(max(0, resumeOffset), Int64(payload.count)))
        if start == 0 || !FileManager.default.fileExists(atPath: destination.path) {
            FileManager.default.createFile(atPath: destination.path, contents: nil)
        }
        let handle = try FileHandle(forWritingTo: destination)
        defer { try? handle.close() }
        try handle.seek(toOffset: UInt64(start))

        let stopAt = failAfterBytes.map { min(payload.count, start + $0) } ?? payload.count
        var cursor = start
        let step = max(1, (stopAt - start) / 4)
        while cursor < stopAt {
            try Task.checkCancellation()
            if delayNanos > 0 {
                try await Task.sleep(nanoseconds: delayNanos)
            }
            let next = min(stopAt, cursor + step)
            try handle.write(contentsOf: payload.subdata(in: cursor..<next))
            cursor = next
            onProgress(Int64(cursor), Int64(payload.count), 10_000_000)
        }
        if failAfterBytes != nil && cursor < payload.count {
            throw XvcInstallerError.networkFailed("simulated_drop")
        }
    }
}

@MainActor
struct XvcInstallerTests {
    private func makeTempDir() throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sonlo-f6-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func createValidCoreMLTree(at root: URL, tag: String = "v1") throws {
        let fm = FileManager.default
        try fm.createDirectory(at: root, withIntermediateDirectories: true)
        var files: [[String: Any]] = []
        for (bundle, content) in [
            ("xvc_acoustic_fp32.mlmodelc", "acoustic-\(tag)"),
            ("xvc_main_fp16.mlmodelc", "main-\(tag)"),
            ("xvc_eres2net_fp16.mlmodelc", "speaker-\(tag)"),
        ] {
            let fileURL = root.appendingPathComponent(bundle).appendingPathComponent("model.mil")
            try fm.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            let data = Data(content.utf8)
            try data.write(to: fileURL)
            let sha = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
            files.append(["path": "\(bundle)/model.mil", "size": data.count, "sha256": sha])
        }
        let manifest: [String: Any] = [
            "schema_version": 2,
            "protocol_version": 1,
            "runtime_kind": "coreml",
            "model_id": "xvc",
            "model_version": "v1",
            "feature_version": 1,
            "models": [
                "acoustic": "xvc_acoustic_fp32.mlmodelc",
                "main": "xvc_main_fp16.mlmodelc",
                "speaker": "xvc_eres2net_fp16.mlmodelc",
            ],
            "files": files,
        ]
        let manifestData = try JSONSerialization.data(withJSONObject: manifest, options: [.sortedKeys])
        try manifestData.write(to: root.appendingPathComponent("manifest.json"))
    }

    private func tarDirectory(_ source: URL, to archive: URL) throws -> (Data, String) {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
        proc.arguments = ["-czf", archive.path, "-C", source.path, "."]
        try proc.run()
        proc.waitUntilExit()
        try #require(proc.terminationStatus == 0)
        let data = try Data(contentsOf: archive)
        let sha = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
        return (data, sha)
    }

    /// [TC-MAC-760] F6-E1 & F6-E2: Hardware architecture and 2.9 GB vs 3.0 GB disk space boundaries.
    @Test func preflight_archAndDiskBoundary_blocksIntelAndUnderThreeGB() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let downloader = MockXvcDownloader(payload: Data([1, 2, 3]))
        let artifact = XvcArtifactDescriptor(
            version: "test", archiveFileName: "test.tar.gz", archiveSHA256: String(repeating: "a", count: 64),
            expectedDownloadBytes: 3, estimatedDiskBytes: 3,
            officialURL: URL(string: "https://example.com/official.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/mirror.tar.gz")!
        )

        let intelInstaller = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc"),
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: false, freeBytes: 20_000_000_000),
            downloader: downloader,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.unsupportedArchitecture) {
            _ = try await intelInstaller.installOnline(source: .official) { _ in }
        }
        #expect(await downloader.snapshot().urls.isEmpty)

        let lowDiskInstaller = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc"),
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 2_900_000_000),
            downloader: downloader,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.insufficientDiskSpace(available: 2_900_000_000, required: 3_000_000_000)) {
            _ = try await lowDiskInstaller.installOnline(source: .official) { _ in }
        }
        #expect(await downloader.snapshot().urls.isEmpty)

        let exactDiskInstaller = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc"),
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 3_000_000_000),
            downloader: downloader,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.checksumMismatch) {
            _ = try await exactDiskInstaller.installOnline(source: .official) { _ in }
        }
        #expect(await downloader.snapshot().urls.count == 1)
    }

    /// [TC-MAC-761] F6-E3 & F6-E4: Staged online install activates atomically and rejects 1-byte tamper without corrupting existing xvc/.
    @Test func onlineInstall_validAndTampered_activatesAtomicallyWithoutCorruptingExisting() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let srcV1 = tmp.appendingPathComponent("src-v1")
        try createValidCoreMLTree(at: srcV1, tag: "v1")
        let (archiveBytes, sha) = try tarDirectory(srcV1, to: tmp.appendingPathComponent("v1.tar.gz"))

        let installRoot = tmp.appendingPathComponent("xvc")
        let stagingRoot = tmp.appendingPathComponent(".xvc-staging")
        let artifact = XvcArtifactDescriptor(
            version: "v2", archiveFileName: "sonlo-xvc-coreml-v2.tar.gz", archiveSHA256: sha,
            expectedDownloadBytes: Int64(archiveBytes.count), estimatedDiskBytes: Int64(archiveBytes.count),
            officialURL: URL(string: "https://example.com/official.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/mirror.tar.gz")!
        )

        let okInstaller = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: stagingRoot,
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: MockXvcDownloader(payload: archiveBytes),
            verifyRuntime: { dir in
                let manifestExists = FileManager.default.fileExists(atPath: dir.appendingPathComponent("manifest.json").path)
                return PersonalVoiceRuntimeStatus(ready: manifestExists, errorCode: manifestExists ? nil : "invalid_manifest",
                                                  expectedDir: dir.path, modelVersion: "v1")
            }
        )
        let status = try await okInstaller.installOnline(source: .official) { _ in }
        #expect(status.ready)
        #expect(FileManager.default.fileExists(atPath: installRoot.appendingPathComponent("xvc_main_fp16.mlmodelc/model.mil").path))
        #expect(!FileManager.default.fileExists(atPath: stagingRoot.path))

        var tampered = archiveBytes
        tampered[tampered.count / 2] ^= 0xFF
        let badInstaller = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: stagingRoot,
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: MockXvcDownloader(payload: tampered),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.checksumMismatch) {
            _ = try await badInstaller.installOnline(source: .chinaMirror) { _ in }
        }
        let preserved = try String(contentsOf: installRoot.appendingPathComponent("xvc_main_fp16.mlmodelc/model.mil"), encoding: .utf8)
        #expect(preserved == "main-v1")
    }

    /// [TC-MAC-762] F6-E5: Interrupted/cancelled download preserves partial cache, resumes via Range, and clearCache removes partials.
    @Test func onlineInstall_dropAndResume_usesRangeOffsetAndClearsCache() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let src = tmp.appendingPathComponent("src")
        try createValidCoreMLTree(at: src, tag: "resume")
        let (archiveBytes, sha) = try tarDirectory(src, to: tmp.appendingPathComponent("resume.tar.gz"))

        let installRoot = tmp.appendingPathComponent("xvc")
        let stagingRoot = tmp.appendingPathComponent(".xvc-staging")
        let artifact = XvcArtifactDescriptor(
            version: "v2", archiveFileName: "resume.tar.gz", archiveSHA256: sha,
            expectedDownloadBytes: Int64(archiveBytes.count), estimatedDiskBytes: Int64(archiveBytes.count),
            officialURL: URL(string: "https://example.com/official.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/mirror.tar.gz")!
        )

        let half = max(16, archiveBytes.count / 2)
        let dropping = MockXvcDownloader(payload: archiveBytes, failAfterBytes: half)
        let firstInstaller = XvcRuntimeInstaller(
            installRoot: installRoot, stagingRoot: stagingRoot, artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: dropping,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.networkFailed("simulated_drop")) {
            _ = try await firstInstaller.installOnline(source: .official) { _ in }
        }
        let cached = firstInstaller.cachedBytes()
        #expect(cached == Int64(half))

        let resuming = MockXvcDownloader(payload: archiveBytes)
        let retryInstaller = XvcRuntimeInstaller(
            installRoot: installRoot, stagingRoot: stagingRoot, artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: resuming,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        let ok = try await retryInstaller.installOnline(source: .chinaMirror) { _ in }
        #expect(ok.ready)
        #expect(await resuming.snapshot().offsets == [Int64(half)])
        #expect(await resuming.snapshot().urls == [artifact.mirrorURL])
        #expect(retryInstaller.cachedBytes() == 0)
    }

    /// [TC-MAC-762] F6-E4/E5: Redirected partials cannot supply resume offsets or receive writes.
    @Test(arguments: ["staging", "download", "symlink", "hardlink"])
    func onlineInstall_redirectedCache_rejectsBeforeTransfer(link: String) async throws {
        let tmp = try makeTempDir()
        let fm = FileManager.default
        defer { try? fm.removeItem(at: tmp) }
        let profiles = tmp.appendingPathComponent("voice-profiles")
        let downloader = MockXvcDownloader(payload: Data(repeating: 42, count: 64), failAfterBytes: 8)
        let installer = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc"),
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: downloader,
            verifyRuntime: { _ in throw XvcInstallerError.verificationFailed("unexpected") }
        )
        let part = installer.partialArchiveURL()
        let download = part.deletingLastPathComponent()
        let target = link == "staging" ? profiles.appendingPathComponent("download") : profiles
        try fm.createDirectory(at: target, withIntermediateDirectories: true)
        let sentinel = target.appendingPathComponent(part.lastPathComponent)
        let original = Data("profile".utf8)
        try original.write(to: sentinel)
        let entry = link == "staging" ? installer.stagingRoot : (link == "download" ? download : part)
        try fm.createDirectory(at: entry.deletingLastPathComponent(), withIntermediateDirectories: true)
        if link == "hardlink" {
            try fm.linkItem(at: sentinel, to: part)
        } else {
            try fm.createSymbolicLink(at: entry, withDestinationURL: entry == part ? sentinel : profiles)
        }

        #expect(installer.cachedBytes() == 0)
        await #expect(throws: XvcInstallerError.unsafeArchive("unsafe_staging")) {
            try await URLSessionXvcDownloader().download(from: sentinel, to: part, resumeOffset: 0) { _, _, _ in }
        }
        await #expect(throws: XvcInstallerError.unsafeArchive("unsafe_staging")) {
            try await installer.installOnline(source: .official) { _ in }
        }
        #expect(await downloader.snapshot().offsets.isEmpty)
        #expect(try Data(contentsOf: sentinel) == original)
    }

    /// [TC-MAC-763] F6-E6: Import must reject redirected staging before copying or activating.
    @Test func localImport_redirectedStaging_preservesRuntime() async throws {
        let tmp = try makeTempDir()
        let fm = FileManager.default
        defer { try? fm.removeItem(at: tmp) }
        let source = tmp.appendingPathComponent("source")
        let root = tmp.appendingPathComponent("xvc")
        let profiles = tmp.appendingPathComponent("voice-profiles")
        try createValidCoreMLTree(at: source)
        try fm.createDirectory(at: profiles, withIntermediateDirectories: false)
        try fm.createDirectory(at: root, withIntermediateDirectories: false)
        let old = root.appendingPathComponent("old")
        try Data([1]).write(to: old)
        let installer = XvcRuntimeInstaller(installRoot: root) { dir in
            Issue.record("Redirected import reached verification")
            return PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1")
        }
        try fm.createSymbolicLink(at: installer.stagingRoot, withDestinationURL: profiles)
        await #expect(throws: XvcInstallerError.unsafeArchive("unsafe_staging")) {
            try await installer.importLocalDirectory(from: source) { _ in }
        }
        #expect(try Data(contentsOf: old) == Data([1]))
    }

    /// [TC-MAC-762] F6-E5: URL loading cancellation must reach the installer as cancellation.
    @Test func onlineInstall_transportCancelled_reportsCancellation() async throws {
        struct CancelledDownload: XvcArchiveDownloading {
            func download(
                from url: URL, to destination: URL, resumeOffset: Int64,
                onProgress: @escaping @Sendable (Int64, Int64, Double) -> Void
            ) async throws {
                throw URLError(.cancelled)
            }
        }
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let installer = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc"),
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: CancelledDownload(),
            verifyRuntime: { _ in throw XvcInstallerError.verificationFailed("unexpected") }
        )
        await #expect(throws: XvcInstallerError.cancelled) {
            try await installer.installOnline(source: .official) { _ in }
        }
    }

    /// [TC-MAC-763] F6-E6: Local directory import accepts valid regular tree and rejects symlink without mutating xvc/.
    @Test func localImport_validVsSymlink_activatesOrRejectsCleanly() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let installRoot = tmp.appendingPathComponent("xvc")
        let validFolder = tmp.appendingPathComponent("valid-folder")
        try createValidCoreMLTree(at: validFolder, tag: "local")

        let symlinkFolder = tmp.appendingPathComponent("symlink-folder")
        try createValidCoreMLTree(at: symlinkFolder, tag: "bad")
        try FileManager.default.createSymbolicLink(
            atPath: symlinkFolder.appendingPathComponent("escape").path,
            withDestinationPath: "/etc/passwd"
        )

        let installer = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: tmp.appendingPathComponent(".xvc-staging"),
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.unsafeArchive("symlink_or_special")) {
            _ = try await installer.importLocalDirectory(from: symlinkFolder) { _ in }
        }
        #expect(!FileManager.default.fileExists(atPath: installRoot.path))

        let status = try await installer.importLocalDirectory(from: validFolder) { _ in }
        #expect(status.ready)
        #expect(FileManager.default.fileExists(atPath: installRoot.appendingPathComponent("manifest.json").path))
    }

    /// [TC-MAC-764] F6-E7 & F6-E8: Uninstall preserves encrypted profiles & reverts active personal voice; active session / PTT blocks install & uninstall.
    @Test func appModel_uninstallAndSessionLock_preservesProfilesAndEnforcesExclusivity() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let profileRoot = tmp.appendingPathComponent("voice-profiles")
        let installRoot = tmp.appendingPathComponent("xvc")
        try createValidCoreMLTree(at: installRoot, tag: "installed")
        try FileManager.default.createDirectory(at: profileRoot, withIntermediateDirectories: true)
        let profileSentinel = profileRoot.appendingPathComponent("encrypted.svp")
        try Data("encrypted-bytes".utf8).write(to: profileSentinel)

        let keys = FixtureProfileKeys()
        let client = PersonalVoiceClient(engine: engine, keys: keys, profileRoot: profileRoot)
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine,
            profileKeyStore: keys,
            personalVoiceClient: client
        )
        model.xvcInstaller = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: tmp.appendingPathComponent(".xvc-staging"),
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )

        let kore = try #require(GeminiVoice("Kore"))
        model.setVoice(kore)
        model.selectPersonalVoice(profileID: FakePersonalVoices.profile.id, version: 1)

        model.startSession()
        #expect(model.xvcLifecycleBlocked)
        #expect(model.startXvcOnlineInstall() == nil)
        let blockedUninstall = await model.uninstallXvcRuntime()
        #expect(!blockedUninstall)
        #expect(FileManager.default.fileExists(atPath: installRoot.path))
        model.stopSession()

        model.handleHotkeyPressed()
        #expect(model.xvcLifecycleBlocked)
        #expect(await !model.uninstallXvcRuntime())
        model.handleHotkeyReleased()

        let uninstalled = await model.uninstallXvcRuntime()
        #expect(uninstalled)
        #expect(!FileManager.default.fileExists(atPath: installRoot.path))
        #expect(FileManager.default.fileExists(atPath: profileSentinel.path))
        #expect(model.selectedVoiceSource == .defaultVoice)
        #expect(model.geminiVoice == kore)
    }

    /// [TC-MAC-765] F6-AC7: While installing, personal-voice launch is blocked while non-personal-voice launch succeeds.
    @Test func appModel_whileInstalling_blocksPersonalLaunchAllowsStandardLaunch() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine,
            profileKeyStore: FixtureProfileKeys()
        )
        model.personalVoice.installerStatus = .running(XvcInstallProgress(stage: .downloading, completedBytes: 100, totalBytes: 1000, source: .official))
        model.selectPersonalVoice(profileID: FakePersonalVoices.profile.id, version: 1)
        model.startSession()
        #expect(!model.isSessionRunning)
        #expect(engine.snapshotState().configs.isEmpty)

        model.selectDefaultVoice()
        model.startSession()
        #expect(model.isSessionRunning)
        #expect(engine.snapshotState().configs.count == 1)
        model.stopSession()
    }

    /// [TC-MAC-766] F6-AC2: Production descriptor pins a valid non-zero .tar.gz checksum; zero checksum & spaced tar traversal are rejected.
    @Test func onlineInstall_defaultChecksumValidAndSpacedTraversalRejected() async throws {
        #expect(XvcArtifactDescriptor.defaultCoreMLV2.hasValidChecksum)
        #expect(XvcArtifactDescriptor.defaultCoreMLV2.archiveFileName.hasSuffix(".tar.gz"))

        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }

        let zeroArtifact = XvcArtifactDescriptor(
            version: "v2",
            archiveFileName: "bad.tar.gz",
            archiveSHA256: String(repeating: "0", count: 64),
            expectedDownloadBytes: 128,
            estimatedDiskBytes: 128,
            officialURL: URL(string: "https://example.com/bad.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/bad.tar.gz")!
        )
        #expect(!zeroArtifact.hasValidChecksum)
        let spy = MockXvcDownloader(payload: Data("ignored".utf8))
        let zeroInstaller = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc-zero"),
            stagingRoot: tmp.appendingPathComponent(".stage-zero"),
            artifact: zeroArtifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: spy,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.checksumMismatch) {
            _ = try await zeroInstaller.installOnline(source: .official) { _ in }
        }
        #expect(await spy.snapshot().urls.isEmpty)

        let evilTar = tmp.appendingPathComponent("evil.tar.gz")
        let py = Process()
        py.executableURL = URL(fileURLWithPath: "/usr/bin/python3")
        py.arguments = [
            "-c",
            """
            import io, sys, tarfile
            with tarfile.open(sys.argv[1], "w:gz") as tf:
                data = b"pwn"
                info = tarfile.TarInfo(name="../evil dir/payload.txt")
                info.size = len(data)
                tf.addfile(info, io.BytesIO(data))
            """,
            evilTar.path,
        ]
        try py.run()
        py.waitUntilExit()
        #expect(py.terminationStatus == 0)
        let evilBytes = try Data(contentsOf: evilTar)
        let evilSHA = SHA256.hash(data: evilBytes).map { String(format: "%02x", $0) }.joined()
        let evilArtifact = XvcArtifactDescriptor(
            version: "v2",
            archiveFileName: "evil.tar.gz",
            archiveSHA256: evilSHA,
            expectedDownloadBytes: Int64(evilBytes.count),
            estimatedDiskBytes: Int64(evilBytes.count),
            officialURL: URL(string: "https://example.com/evil.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/evil.tar.gz")!
        )
        let evilInstaller = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc-evil"),
            stagingRoot: tmp.appendingPathComponent(".stage-evil"),
            artifact: evilArtifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: MockXvcDownloader(payload: evilBytes),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.unsafeArchive("path_traversal")) {
            _ = try await evilInstaller.installOnline(source: .official) { _ in }
        }
    }

    /// [TC-MAC-762] F6-E5: A locked archive stays visible until cleanup succeeds.
    @Test func clearCache_lockedArchive_preservesRetryAndActivatedRuntime() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let src = tmp.appendingPathComponent("src")
        try createValidCoreMLTree(at: src, tag: "complete-cache")
        let (archiveBytes, sha) = try tarDirectory(src, to: tmp.appendingPathComponent("complete.tar.gz"))

        let installRoot = tmp.appendingPathComponent("xvc")
        let stagingRoot = tmp.appendingPathComponent(".xvc-staging")
        let artifact = XvcArtifactDescriptor(
            version: "v2",
            archiveFileName: "complete.tar.gz",
            archiveSHA256: sha,
            expectedDownloadBytes: Int64(archiveBytes.count),
            estimatedDiskBytes: Int64(archiveBytes.count),
            officialURL: URL(string: "https://example.com/complete.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/complete-mirror.tar.gz")!
        )

        let downloader = MockXvcDownloader(payload: archiveBytes)
        let installer = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: stagingRoot,
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: downloader,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        let partial = installer.partialArchiveURL()
        try FileManager.default.createDirectory(at: partial.deletingLastPathComponent(), withIntermediateDirectories: true)
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let engine = FakeEngineClient()
        let profileRoot = tmp.appendingPathComponent("voice-profiles")
        let keys = FixtureProfileKeys()
        let client = PersonalVoiceClient(engine: engine, keys: keys, profileRoot: profileRoot)
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: engine,
            profileKeyStore: keys,
            personalVoiceClient: client
        )
        model.xvcInstaller = installer
        let fm = FileManager.default
        let error = XvcInstallerError.ioFailed("remove_staging").chineseMessage
        func failed(_ bytes: Int64) -> XvcInstallerStatus {
            .failed(XvcInstallFailure(stage: .downloading, code: "interrupted", message: "下载中断", cachedBytes: bytes))
        }

        try archiveBytes.prefix(16).write(to: partial)
        try fm.setAttributes([.immutable: true], ofItemAtPath: partial.path)
        defer { try? fm.setAttributes([.immutable: false], ofItemAtPath: partial.path) }
        model.personalVoice.installerStatus = failed(32)
        await model.clearXvcInstallCache()
        #expect(installer.cachedBytes() == 16)
        #expect(model.personalVoice.cachedDownloadBytes == 16)
        #expect(model.personalVoice.installerStatus == failed(16))
        #expect(model.lastErrorMessage == error)

        try fm.setAttributes([.immutable: false], ofItemAtPath: partial.path)
        await model.clearXvcInstallCache()
        #expect(!fm.fileExists(atPath: partial.path))
        #expect(model.personalVoice.cachedDownloadBytes == 0)
        #expect(model.personalVoice.installerStatus == failed(0))
        #expect(model.lastErrorMessage == nil)

        model.dismissXvcInstallFailure()
        try fm.createDirectory(at: partial.deletingLastPathComponent(), withIntermediateDirectories: true)
        try archiveBytes.write(to: partial)
        try fm.setAttributes([.immutable: true], ofItemAtPath: partial.path)
        let task = try #require(model.startXvcOnlineInstall())
        await task.value
        let bytes = Int64(archiveBytes.count)
        #expect(model.personalVoice.runtime?.ready == true)
        #expect(model.personalVoice.installerStatus == .idle)
        #expect(installer.cachedBytes() == bytes)
        #expect(model.personalVoice.cachedDownloadBytes == bytes)
        await model.clearXvcInstallCache()
        #expect(model.personalVoice.installerStatus == .idle)
        #expect(model.personalVoice.cachedDownloadBytes == bytes)
        #expect(model.lastErrorMessage == error)

        try fm.setAttributes([.immutable: false], ofItemAtPath: partial.path)
        await model.clearXvcInstallCache()
        #expect(!fm.fileExists(atPath: stagingRoot.path))
        await model.clearXvcInstallCache()
        #expect(model.personalVoice.cachedDownloadBytes == 0)
        #expect(model.lastErrorMessage == nil)
        #expect(model.personalVoice.runtime?.ready == true)
    }

    /// [TC-MAC-767] F6-AC3: Complete cached archive recovers without EOF Range request; cancel-then-retry never clobbers retry state.
    @Test func onlineInstall_completeCacheSkipsDownloadAndCancelRetryKeepsGenerationIntegrity() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let src = tmp.appendingPathComponent("src")
        try createValidCoreMLTree(at: src, tag: "complete-cache")
        let (archiveBytes, sha) = try tarDirectory(src, to: tmp.appendingPathComponent("complete.tar.gz"))

        let installRoot = tmp.appendingPathComponent("xvc")
        let stagingRoot = tmp.appendingPathComponent(".xvc-staging")
        let artifact = XvcArtifactDescriptor(
            version: "v2",
            archiveFileName: "complete.tar.gz",
            archiveSHA256: sha,
            expectedDownloadBytes: Int64(archiveBytes.count),
            estimatedDiskBytes: Int64(archiveBytes.count),
            officialURL: URL(string: "https://example.com/complete.tar.gz")!,
            mirrorURL: URL(string: "https://example.com/complete-mirror.tar.gz")!
        )

        let downloader = MockXvcDownloader(payload: archiveBytes)
        let installer = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: stagingRoot,
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: downloader,
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        let partial = installer.partialArchiveURL()
        try FileManager.default.createDirectory(at: partial.deletingLastPathComponent(), withIntermediateDirectories: true)
        try archiveBytes.write(to: partial)

        let cancelledHashTask = Task {
            try await installer.installOnline(source: .official) { _ in }
        }
        cancelledHashTask.cancel()
        do {
            _ = try await cancelledHashTask.value
            Issue.record("Expected cancellation")
        } catch XvcInstallerError.cancelled, is CancellationError {
        }
        #expect(installer.cachedBytes() == Int64(archiveBytes.count))

        let status = try await installer.installOnline(source: .official) { _ in }
        #expect(status.ready)
        #expect(await downloader.snapshot().urls.isEmpty)

        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient(),
            profileKeyStore: FixtureProfileKeys()
        )
        let retryRoot = tmp.appendingPathComponent("xvc-retry")
        model.xvcInstaller = XvcRuntimeInstaller(
            installRoot: retryRoot,
            stagingRoot: tmp.appendingPathComponent(".stage-retry"),
            artifact: artifact,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            downloader: MockXvcDownloader(payload: archiveBytes, delayNanos: 50_000_000),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        let firstTask = try #require(model.startXvcOnlineInstall())
        try await Task.sleep(nanoseconds: 65_000_000)
        model.cancelXvcInstallation()
        #expect(model.isXvcInstallerBusy)
        #expect(model.xvcLifecycleBlocked)
        #expect(model.startXvcOnlineInstall() == nil)
        await firstTask.value
        #expect(!model.isXvcInstallerBusy)
        let secondTask = try #require(model.startXvcOnlineInstall())
        await secondTask.value
        #expect(model.personalVoice.runtime?.ready == true)
        #expect(model.personalVoice.installerStatus == .idle)
    }

    /// [TC-MAC-768] F6-AC1, F6-AC3, F6-AC6: Damaged runtime exposes uninstall, cold-start cancelled cache exposes clear, sheet shows download size.
    @Test func installerUI_damagedRuntimeAndCancelledCacheAndSheet_renderRequiredControls() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient(),
            profileKeyStore: FixtureProfileKeys()
        )
        let installer = XvcRuntimeInstaller(
            installRoot: tmp.appendingPathComponent("xvc"),
            stagingRoot: tmp.appendingPathComponent(".xvc-staging"),
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: false, errorCode: "checksum_mismatch", expectedDir: dir.path, modelVersion: nil) }
        )
        let partial = installer.partialArchiveURL()
        try FileManager.default.createDirectory(at: partial.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(repeating: 0xAB, count: 4096).write(to: partial)
        model.xvcInstaller = installer
        model.selectPersonalVoice(profileID: FakePersonalVoices.profile.id, version: 1)
        model.personalVoice.runtime = PersonalVoiceRuntimeStatus(
            ready: false,
            errorCode: "checksum_mismatch",
            expectedDir: installer.installRoot.path,
            modelVersion: "v1"
        )
        model.personalVoice.runtimeFault = PersonalVoiceFault(
            code: "checksum_mismatch",
            message: "校验失败",
            kind: .runtimeMissing(expectedDir: installer.installRoot.path)
        )
        model.personalVoice.installerStatus = .idle

        final class BoundsBox { var bounds: [String: NSRect] = [:] }
        let controller = SettingsWindowController(model: model, activateApplication: {})
        let window = controller.openSettings(section: .voice)
        defer { window.close() }
        let original = try #require(window.contentView as? NSHostingView<SettingsRootView>)
        let sectionBox = BoundsBox()
        let sectionView = original.rootView.overlayPreferenceValue(SettingsControlBounds.self) { anchors in
            GeometryReader { geometry in
                let frames = anchors.mapValues { geometry[$0] }
                Color.clear.allowsHitTesting(false)
                    .onChange(of: frames, initial: true) { _, value in sectionBox.bounds = value }
            }
        }
        let sectionHost = NSHostingView(rootView: sectionView)
        sectionHost.safeAreaRegions = original.safeAreaRegions
        sectionHost.sizingOptions = original.sizingOptions
        window.orderOut(nil)
        window.contentView = sectionHost
        window.makeKeyAndOrderFront(nil)
        window.setContentSize(NSSize(width: 700, height: 520))
        let sectionDeadline = ContinuousClock.now + .seconds(1)
        repeat {
            window.layoutIfNeeded()
            window.displayIfNeeded()
            await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
        } while ContinuousClock.now < sectionDeadline
            && (sectionBox.bounds["卸载并释放空间"] == nil || sectionBox.bounds["清理缓存"] == nil)
        #expect(sectionBox.bounds["卸载并释放空间"] != nil)
        #expect(sectionBox.bounds["清理缓存"] != nil)

        let sheetBox = BoundsBox()
        let sheetView = XvcInstallerSheet(model: model).overlayPreferenceValue(SettingsControlBounds.self) { anchors in
            GeometryReader { geometry in
                let frames = anchors.mapValues { geometry[$0] }
                Color.clear.allowsHitTesting(false)
                    .onChange(of: frames, initial: true) { _, value in sheetBox.bounds = value }
            }
        }
        let sheetHost = NSHostingView(rootView: sheetView)
        let sheetWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 460, height: 520),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        sheetWindow.isReleasedWhenClosed = false
        sheetWindow.contentView = sheetHost
        sheetWindow.makeKeyAndOrderFront(nil)
        let sheetDeadline = ContinuousClock.now + .seconds(1)
        repeat {
            sheetWindow.layoutIfNeeded()
            sheetWindow.displayIfNeeded()
            await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
        } while ContinuousClock.now < sheetDeadline && sheetBox.bounds["预计下载体积"] == nil
        #expect(sheetBox.bounds["预计下载体积"] != nil)
        sheetWindow.close()
    }

    /// [TC-MAC-769] F6-AC5, F6-AC6, F6-E6, F6-E7: Overlapping import rejected, partial uninstall reconciled, uninstall non-cancellable, distinct verification errors.
    @Test func installer_overlappingImportPartialUninstallAndDistinctErrors_handledSafely() async throws {
        let tmp = try makeTempDir()
        defer { try? FileManager.default.removeItem(at: tmp) }
        let installRoot = tmp.appendingPathComponent("xvc")
        let stagingRoot = tmp.appendingPathComponent(".xvc-staging")
        try createValidCoreMLTree(at: installRoot, tag: "existing")
        try FileManager.default.createDirectory(at: stagingRoot, withIntermediateDirectories: true)

        let installer = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: stagingRoot,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )

        await #expect(throws: XvcInstallerError.unsafeArchive("overlapping_directory")) {
            _ = try await installer.importLocalDirectory(from: tmp) { _ in }
        }
        await #expect(throws: XvcInstallerError.unsafeArchive("overlapping_directory")) {
            _ = try await installer.importLocalDirectory(from: installRoot) { _ in }
        }
        let realParent = tmp.appendingPathComponent("real-parent")
        let linkParent = tmp.appendingPathComponent("link-parent")
        try FileManager.default.createDirectory(at: realParent, withIntermediateDirectories: true)
        try FileManager.default.createSymbolicLink(at: linkParent, withDestinationURL: realParent)
        let absentInstaller = XvcRuntimeInstaller(
            installRoot: linkParent.appendingPathComponent("xvc-absent"),
            stagingRoot: linkParent.appendingPathComponent(".xvc-staging-absent"),
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        await #expect(throws: XvcInstallerError.unsafeArchive("overlapping_directory")) {
            _ = try await absentInstaller.importLocalDirectory(from: realParent) { _ in }
        }

        let lockedParent = tmp.appendingPathComponent("locked-staging")
        let lockedStaging = lockedParent.appendingPathComponent("stage")
        try FileManager.default.createDirectory(at: lockedStaging, withIntermediateDirectories: true)
        try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: lockedParent.path)
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: lockedParent.path) }

        let defaults = EphemeralUserDefaults()
        defer { defaults.cleanup() }
        let model = AppModel(
            settingsStore: UserDefaultsSettingsStore(userDefaults: defaults.defaults),
            keychainStore: InMemoryKeychainStore(initialKey: "fixture"),
            microphonePermissionProvider: FakeMicrophonePermissionProvider(state: .authorized),
            hotkeyController: FakeHotkeyController(),
            hotkeyConflictChecker: FakeHotkeyConflictChecker(),
            engineClient: FakeEngineClient(),
            profileKeyStore: FixtureProfileKeys()
        )
        model.xvcInstaller = XvcRuntimeInstaller(
            installRoot: installRoot,
            stagingRoot: lockedStaging,
            preflightChecker: FakePreflight(appleSilicon: true, freeBytes: 10_000_000_000),
            onUninstallHook: {
                await MainActor.run { model.handleHotkeyPressed() }
            },
            verifyRuntime: { dir in PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: dir.path, modelVersion: "v1") }
        )
        model.personalVoice.runtime = PersonalVoiceRuntimeStatus(ready: true, errorCode: nil, expectedDir: installRoot.path, modelVersion: "v1")
        model.selectPersonalVoice(profileID: FakePersonalVoices.profile.id, version: 1)

        model.personalVoice.installerStatus = .running(XvcInstallProgress(stage: .uninstalling))
        model.cancelXvcInstallation()
        #expect(model.personalVoice.installerStatus == .running(XvcInstallProgress(stage: .uninstalling)))
        model.personalVoice.installerStatus = .idle

        let ok = await model.uninstallXvcRuntime()
        #expect(model.voiceChangesBlocked)
        model.handleHotkeyReleased()
        #expect(!ok)
        #expect(!FileManager.default.fileExists(atPath: installRoot.path))
        #expect(model.personalVoice.runtime == nil)
        #expect(model.selectedVoiceSource == .defaultVoice)

        let messages = Set([
            "runtime_unavailable", "invalid_manifest", "incompatible_runtime",
            "invalid_runtime_path", "invalid_interpreter", "size_mismatch", "checksum_mismatch",
        ].map { SessionFailureMapper.chineseMessage(forSafeCode: $0) })
        #expect(messages.count == 7)
    }
}
