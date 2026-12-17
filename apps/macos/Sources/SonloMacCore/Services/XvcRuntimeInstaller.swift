import CryptoKit
import Darwin
import Foundation
import os

public struct XvcArtifactDescriptor: Equatable, Sendable {
    public let version: String
    public let archiveFileName: String
    public let archiveSHA256: String
    public let expectedDownloadBytes: Int64
    public let estimatedDiskBytes: Int64
    public let officialURL: URL
    public let mirrorURL: URL

    public init(
        version: String,
        archiveFileName: String,
        archiveSHA256: String,
        expectedDownloadBytes: Int64,
        estimatedDiskBytes: Int64,
        officialURL: URL,
        mirrorURL: URL
    ) {
        self.version = version
        self.archiveFileName = archiveFileName
        self.archiveSHA256 = archiveSHA256
        self.expectedDownloadBytes = expectedDownloadBytes
        self.estimatedDiskBytes = estimatedDiskBytes
        self.officialURL = officialURL
        self.mirrorURL = mirrorURL
    }

    public func url(for source: XvcDownloadSource) -> URL {
        switch source {
        case .official: officialURL
        case .chinaMirror: mirrorURL
        }
    }

    /// Ensures the pinned digest is a valid non-zero 64-char SHA-256 hex string before any network transfer.
    public var hasValidChecksum: Bool {
        let lower = archiveSHA256.lowercased()
        guard lower.utf8.count == 64 else { return false }
        let isHex = lower.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
        return isHex && lower != String(repeating: "0", count: 64)
    }

    public static let defaultCoreMLV2 = XvcArtifactDescriptor(
        version: "coreml-v2-hybrid",
        archiveFileName: "sonlo-xvc-coreml-v2.tar.gz",
        archiveSHA256: "12d1632e7fbd305ee9729c13f9265a0cd017efc92e4ab734601989abc7bf6dc4",
        expectedDownloadBytes: 1_072_303_442,
        estimatedDiskBytes: 1_164_072_168,
        officialURL: URL(string: "https://huggingface.co/sonlo-app/xvc-coreml-v2/resolve/main/sonlo-xvc-coreml-v2.tar.gz")!,
        mirrorURL: URL(string: "https://hf-mirror.com/sonlo-app/xvc-coreml-v2/resolve/main/sonlo-xvc-coreml-v2.tar.gz")!
    )
}

public enum XvcInstallerError: Error, Equatable, Sendable {
    case unsupportedArchitecture
    case insufficientDiskSpace(available: Int64, required: Int64)
    case sessionActive
    case networkFailed(String)
    case checksumMismatch
    case unsafeArchive(String)
    case verificationFailed(String)
    case cancelled
    case ioFailed(String)

    public var code: String {
        switch self {
        case .unsupportedArchitecture: "unsupported_architecture"
        case .insufficientDiskSpace: "insufficient_disk_space"
        case .sessionActive: "session_active"
        case .networkFailed: "download_failed"
        case .checksumMismatch: "checksum_mismatch"
        case .unsafeArchive: "invalid_runtime_path"
        case .verificationFailed(let code): code
        case .cancelled: "cancelled"
        case .ioFailed: "io_failed"
        }
    }

    public var chineseMessage: String {
        switch self {
        case .unsupportedArchitecture:
            return "本地 X-VC 语音转换仅支持 Apple Silicon（arm64）Mac。"
        case let .insufficientDiskSpace(available, required):
            let availGB = Double(available) / 1_000_000_000.0
            let reqGB = Double(required) / 1_000_000_000.0
            return String(
                format: "磁盘可用空间不足（当前可用 %.1f GB，至少需要 %.1f GB）。请释放空间后重试。",
                availGB, reqGB
            )
        case .sessionActive:
            return "翻译会话正在运行或准备中，或按住了说话键。请停止会话并松开快捷键后再操作。"
        case .networkFailed:
            return "下载 X-VC 权重包时连接中断。已保留断点缓存，可重试续传或切换下载源。"
        case .checksumMismatch:
            return "权重包 SHA-256 校验未通过，已中止启用且未改动现有运行环境。"
        case .unsafeArchive:
            return "组件包或目录包含符号链接、非法路径或缺失必要文件，已拒绝安装。"
        case .verificationFailed(let code):
            return SessionFailureMapper.chineseMessage(forSafeCode: code)
        case .cancelled:
            return "已取消安装，断点缓存已保留以便下次续传。"
        case .ioFailed:
            return "写入或清理本地 X-VC 目录失败，请检查磁盘权限后重试。"
        }
    }
}

public protocol XvcSystemPreflightChecking: Sendable {
    func isAppleSilicon() -> Bool
    func availableDiskBytes(at directory: URL) -> Int64?
}

public struct SystemXvcPreflightChecker: XvcSystemPreflightChecking {
    public init() {}

    public func isAppleSilicon() -> Bool {
        #if arch(arm64)
        return true
        #else
        return false
        #endif
    }

    public func availableDiskBytes(at directory: URL) -> Int64? {
        var probe = directory
        let fm = FileManager.default
        while !fm.fileExists(atPath: probe.path) {
            let parent = probe.deletingLastPathComponent()
            if parent.path == probe.path { break }
            probe = parent
        }
        guard let values = try? probe.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]),
              let capacity = values.volumeAvailableCapacityForImportantUsage
        else { return nil }
        return capacity
    }
}

public protocol XvcArchiveDownloading: Sendable {
    func download(
        from url: URL,
        to destination: URL,
        resumeOffset: Int64,
        onProgress: @escaping @Sendable (Int64, Int64, Double) -> Void
    ) async throws
}

private enum XvcStaging {
    private static func metadata(_ url: URL) throws -> stat? {
        var info = stat()
        if lstat(url.path, &info) == 0 { return info }
        if errno == ENOENT { return nil }
        throw XvcInstallerError.ioFailed("inspect_staging")
    }

    static func checkDirectory(_ url: URL) throws {
        if let info = try metadata(url), info.st_mode & S_IFMT != S_IFDIR {
            throw XvcInstallerError.unsafeArchive("unsafe_staging")
        }
    }

    static func partialSize(_ file: URL) throws -> Int64 {
        let download = file.deletingLastPathComponent()
        try checkDirectory(download.deletingLastPathComponent())
        try checkDirectory(download)
        guard let info = try metadata(file) else { return 0 }
        guard info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1 else {
            throw XvcInstallerError.unsafeArchive("unsafe_staging")
        }
        return info.st_size
    }

    static func openPartial(_ file: URL, offset: Int64) throws -> FileHandle {
        let download = file.deletingLastPathComponent()
        let root = download.deletingLastPathComponent()
        try checkDirectory(root)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        let flags = O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC
        let rootFD = open(root.path, flags)
        guard rootFD >= 0 else { throw XvcInstallerError.ioFailed("open_staging") }
        defer { close(rootFD) }
        if mkdirat(rootFD, download.lastPathComponent, 0o700) != 0 && errno != EEXIST {
            throw XvcInstallerError.ioFailed("create_download")
        }
        let dirFD = openat(rootFD, download.lastPathComponent, flags)
        guard dirFD >= 0 else { throw XvcInstallerError.unsafeArchive("unsafe_staging") }
        defer { close(dirFD) }
        // Check the opened inode before truncation, even if the path changed during the request.
        let fd = openat(dirFD, file.lastPathComponent, O_WRONLY | O_CREAT | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw XvcInstallerError.ioFailed("open_partial") }
        var info = stat()
        guard fstat(fd, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1,
              offset == 0 || info.st_size == offset else {
            close(fd)
            throw XvcInstallerError.unsafeArchive("unsafe_staging")
        }
        return FileHandle(fileDescriptor: fd, closeOnDealloc: true)
    }
}

public struct URLSessionXvcDownloader: XvcArchiveDownloading {
    public init() {}

    public func download(
        from url: URL,
        to destination: URL,
        resumeOffset: Int64,
        onProgress: @escaping @Sendable (Int64, Int64, Double) -> Void
    ) async throws {
        try Task.checkCancellation()
        _ = try XvcStaging.partialSize(destination)
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        config.timeoutIntervalForRequest = 30
        config.timeoutIntervalForResource = 3600
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        if resumeOffset > 0 {
            request.setValue("bytes=\(resumeOffset)-", forHTTPHeaderField: "Range")
        }

        let (bytes, response): (URLSession.AsyncBytes, URLResponse)
        do {
            (bytes, response) = try await session.bytes(for: request)
        } catch is CancellationError {
            throw XvcInstallerError.cancelled
        } catch {
            if Task.isCancelled || (error as? URLError)?.code == .cancelled { throw XvcInstallerError.cancelled }
            throw XvcInstallerError.networkFailed("request_failed")
        }

        guard let http = response as? HTTPURLResponse else {
            throw XvcInstallerError.networkFailed("http_status")
        }
        _ = try XvcStaging.partialSize(destination)
        if http.statusCode == 416 && resumeOffset > 0 {
            if let total = Self.parseContentRangeTotal(http.value(forHTTPHeaderField: "Content-Range")),
               total == resumeOffset
            {
                onProgress(resumeOffset, total, 0)
                return
            }
            try? FileManager.default.removeItem(at: destination)
            try await download(from: url, to: destination, resumeOffset: 0, onProgress: onProgress)
            return
        }
        guard http.statusCode == 200 || http.statusCode == 206 else {
            throw XvcInstallerError.networkFailed("http_status")
        }

        let appending = http.statusCode == 206 && resumeOffset > 0
        let handle = try XvcStaging.openPartial(destination, offset: appending ? resumeOffset : 0)
        defer { try? handle.close() }

        var written: Int64
        if appending {
            try handle.seek(toOffset: UInt64(resumeOffset))
            written = resumeOffset
        } else {
            try handle.truncate(atOffset: 0)
            written = 0
        }

        let expectedRemaining = http.expectedContentLength > 0 ? http.expectedContentLength : 0
        let totalExpected = expectedRemaining > 0 ? (appending ? resumeOffset + expectedRemaining : expectedRemaining) : 0

        var buffer = Data()
        buffer.reserveCapacity(65_536)
        let started = ContinuousClock.now
        var lastReport = started
        let initialBytes = written

        do {
            for try await byte in bytes {
                try Task.checkCancellation()
                buffer.append(byte)
                if buffer.count >= 65_536 {
                    try handle.write(contentsOf: buffer)
                    written += Int64(buffer.count)
                    buffer.removeAll(keepingCapacity: true)
                    let now = ContinuousClock.now
                    if now - lastReport >= .milliseconds(100) {
                        let elapsed = max(0.05, started.duration(to: now).secondsValue)
                        let speed = Double(written - initialBytes) / elapsed
                        onProgress(written, totalExpected, speed)
                        lastReport = now
                    }
                }
            }
            if !buffer.isEmpty {
                try handle.write(contentsOf: buffer)
                written += Int64(buffer.count)
                buffer.removeAll(keepingCapacity: false)
            }
            let elapsed = max(0.05, started.duration(to: .now).secondsValue)
            onProgress(written, max(totalExpected, written), Double(written - initialBytes) / elapsed)
        } catch is CancellationError {
            if !buffer.isEmpty {
                try? handle.write(contentsOf: buffer)
            }
            throw XvcInstallerError.cancelled
        } catch let error as XvcInstallerError {
            throw error
        } catch {
            if !buffer.isEmpty {
                try? handle.write(contentsOf: buffer)
            }
            if Task.isCancelled || (error as? URLError)?.code == .cancelled { throw XvcInstallerError.cancelled }
            throw XvcInstallerError.networkFailed("stream_interrupted")
        }
    }

    private static func parseContentRangeTotal(_ header: String?) -> Int64? {
        guard let header, let slash = header.lastIndex(of: "/") else { return nil }
        return Int64(header[header.index(after: slash)...].trimmingCharacters(in: .whitespaces))
    }
}

private extension Duration {
    var secondsValue: Double {
        let (sec, atto) = components
        return Double(sec) + Double(atto) / 1e18
    }
}

public actor XvcRuntimeInstaller: CustomDebugStringConvertible {
    public nonisolated var debugDescription: String { "XvcRuntimeInstaller(<redacted>)" }

    public static let requiredFreeDiskBytes: Int64 = 3_000_000_000 // 3.0 GB (F6-AC1 / F6-E1)

    public nonisolated let installRoot: URL
    public nonisolated let stagingRoot: URL
    public nonisolated let artifact: XvcArtifactDescriptor
    private let preflightChecker: any XvcSystemPreflightChecking
    private let downloader: any XvcArchiveDownloading
    private let verifyRuntime: @Sendable (URL) async throws -> PersonalVoiceRuntimeStatus
    private let onUninstallHook: (@Sendable () async -> Void)?

    public init(
        installRoot: URL = PersonalVoiceClient.defaultProfileRoot
            .deletingLastPathComponent()
            .appendingPathComponent("xvc"),
        stagingRoot: URL? = nil,
        artifact: XvcArtifactDescriptor = .defaultCoreMLV2,
        preflightChecker: any XvcSystemPreflightChecking = SystemXvcPreflightChecker(),
        downloader: any XvcArchiveDownloading = URLSessionXvcDownloader(),
        onUninstallHook: (@Sendable () async -> Void)? = nil,
        verifyRuntime: @escaping @Sendable (URL) async throws -> PersonalVoiceRuntimeStatus
    ) {
        self.installRoot = installRoot
        self.stagingRoot = stagingRoot
            ?? installRoot.deletingLastPathComponent().appendingPathComponent(".xvc-staging")
        self.artifact = artifact
        self.preflightChecker = preflightChecker
        self.downloader = downloader
        self.onUninstallHook = onUninstallHook
        self.verifyRuntime = verifyRuntime
    }

    public nonisolated func preflight() -> XvcPreflightSnapshot {
        XvcPreflightSnapshot(
            isAppleSilicon: preflightChecker.isAppleSilicon(),
            availableBytes: preflightChecker.availableDiskBytes(at: installRoot),
            requiredBytes: Self.requiredFreeDiskBytes,
            estimatedDiskBytes: artifact.estimatedDiskBytes,
            estimatedDownloadBytes: artifact.expectedDownloadBytes,
            installPath: installRoot.path
        )
    }

    public nonisolated func partialArchiveURL() -> URL {
        stagingRoot
            .appendingPathComponent("download", isDirectory: true)
            .appendingPathComponent(artifact.archiveFileName + ".part")
    }

    public nonisolated func cachedBytes() -> Int64 {
        (try? XvcStaging.partialSize(partialArchiveURL())) ?? 0
    }

    public nonisolated func installedDiskBytes() -> Int64? {
        guard FileManager.default.fileExists(atPath: installRoot.path) else { return nil }
        return Self.directoryByteSize(at: installRoot)
    }

    public func clearCache() {
        try? FileManager.default.removeItem(at: stagingRoot)
    }

    public func installOnline(
        source: XvcDownloadSource,
        onProgress: @escaping @Sendable (XvcInstallProgress) -> Void
    ) async throws -> PersonalVoiceRuntimeStatus {
        onProgress(XvcInstallProgress(stage: .checking, source: source))
        let check = preflight()
        guard check.isAppleSilicon else { throw XvcInstallerError.unsupportedArchitecture }
        let available = check.availableBytes ?? 0
        guard available >= Self.requiredFreeDiskBytes else {
            throw XvcInstallerError.insufficientDiskSpace(available: available, required: Self.requiredFreeDiskBytes)
        }
        guard artifact.hasValidChecksum else {
            throw XvcInstallerError.checksumMismatch
        }
        try Task.checkCancellation()

        let partial = partialArchiveURL()
        var resumeOffset = try XvcStaging.partialSize(partial)
        let url = artifact.url(for: source)
        let totalEstimate = artifact.expectedDownloadBytes
        let expectedHash = artifact.archiveSHA256.lowercased()

        // If a complete archive is already cached (e.g. after a previous extraction/verification failure),
        // verify it directly instead of issuing an HTTP Range request starting at EOF (which yields HTTP 416).
        // Propagate cancellation and read errors without deleting the cached archive.
        var alreadyVerifiedComplete = false
        if resumeOffset > 0 && totalEstimate > 0 && resumeOffset >= totalEstimate {
            let existingSHA: String
            do {
                existingSHA = try Self.sha256Hex(of: partial)
            } catch is CancellationError {
                throw XvcInstallerError.cancelled
            } catch let error as XvcInstallerError {
                throw error
            } catch {
                throw XvcInstallerError.ioFailed("hash_cache")
            }
            if existingSHA == expectedHash {
                alreadyVerifiedComplete = true
            } else {
                try? FileManager.default.removeItem(at: partial)
                resumeOffset = 0
            }
        }

        if !alreadyVerifiedComplete {
            onProgress(XvcInstallProgress(
                stage: .downloading,
                completedBytes: resumeOffset,
                totalBytes: totalEstimate,
                source: source
            ))

            do {
                try await downloader.download(from: url, to: partial, resumeOffset: resumeOffset) { done, total, speed in
                    onProgress(XvcInstallProgress(
                        stage: .downloading,
                        completedBytes: done,
                        totalBytes: total > 0 ? total : totalEstimate,
                        bytesPerSecond: speed,
                        source: source
                    ))
                }
            } catch let error as URLError where error.code == .cancelled {
                throw XvcInstallerError.cancelled
            }
            try Task.checkCancellation()
        }

        onProgress(XvcInstallProgress(stage: .extracting, completedBytes: totalEstimate, totalBytes: totalEstimate, source: source))
        _ = try XvcStaging.partialSize(partial)
        if !alreadyVerifiedComplete {
            let actualSHA = try Self.sha256Hex(of: partial)
            guard actualSHA == expectedHash else {
                // Corrupt/tampered archive must be discarded so retries do not append to corrupt bytes.
                try? FileManager.default.removeItem(at: partial)
                throw XvcInstallerError.checksumMismatch
            }
        }
        try Task.checkCancellation()

        let stagedDir = stagingRoot.appendingPathComponent("staged-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: stagedDir) }
        try await Self.safeExtractTarArchive(partial, to: stagedDir)
        try Task.checkCancellation()

        onProgress(XvcInstallProgress(stage: .verifying, completedBytes: totalEstimate, totalBytes: totalEstimate, source: source))
        let status = try await verifyAndActivate(stagedDir: stagedDir)
        clearCache()
        return status
    }

    public func importLocalDirectory(
        from sourceDir: URL,
        onProgress: @escaping @Sendable (XvcInstallProgress) -> Void
    ) async throws -> PersonalVoiceRuntimeStatus {
        onProgress(XvcInstallProgress(stage: .importing))
        try Task.checkCancellation()

        // Reject symlink source root and any overlap with stagingRoot or installRoot BEFORE creating staging dir.
        let fm = FileManager.default
        guard let rootAttrs = try? fm.attributesOfItem(atPath: sourceDir.path),
              rootAttrs[.type] as? FileAttributeType == .typeDirectory
        else {
            throw XvcInstallerError.unsafeArchive("not_directory")
        }
        try XvcStaging.checkDirectory(stagingRoot)
        let resolvedSource = Self.canonicalPathResolvingExistingAncestor(sourceDir)
        let resolvedStaging = Self.canonicalPathResolvingExistingAncestor(stagingRoot)
        let resolvedInstall = Self.canonicalPathResolvingExistingAncestor(installRoot)
        if Self.pathsOverlap(resolvedSource, resolvedStaging)
            || Self.pathsOverlap(resolvedSource, resolvedInstall)
        {
            throw XvcInstallerError.unsafeArchive("overlapping_directory")
        }

        let stagedDir = stagingRoot.appendingPathComponent("import-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: stagedDir) }
        try Self.copyRegularTreeRejectingSymlinks(from: sourceDir, to: stagedDir)
        try Task.checkCancellation()

        onProgress(XvcInstallProgress(stage: .verifying))
        let status = try await verifyAndActivate(stagedDir: stagedDir)
        return status
    }

    /// Resolves symlinks on the nearest existing ancestor even when the target path does not yet exist.
    private static func canonicalPathResolvingExistingAncestor(_ url: URL) -> URL {
        let fm = FileManager.default
        var cursor = url.standardizedFileURL
        var tail: [String] = []
        while !fm.fileExists(atPath: cursor.path) {
            let parent = cursor.deletingLastPathComponent()
            if parent.path == cursor.path { break }
            tail.append(cursor.lastPathComponent)
            cursor = parent
        }
        var resolved = cursor.resolvingSymlinksInPath().standardizedFileURL
        for component in tail.reversed() {
            resolved.appendPathComponent(component)
        }
        return resolved.standardizedFileURL
    }

    private static func pathsOverlap(_ a: URL, _ b: URL) -> Bool {
        let normA = (a.path.hasSuffix("/") ? String(a.path.dropLast()) : a.path).lowercased()
        let normB = (b.path.hasSuffix("/") ? String(b.path.dropLast()) : b.path).lowercased()
        if normA == normB { return true }
        return normA.hasPrefix(normB + "/") || normB.hasPrefix(normA + "/")
    }

    public func uninstall() async throws {
        let fm = FileManager.default
        if fm.fileExists(atPath: installRoot.path) {
            do { try fm.removeItem(at: installRoot) }
            catch { throw XvcInstallerError.ioFailed("remove_install") }
        }
        if let onUninstallHook {
            await onUninstallHook()
        }
        if fm.fileExists(atPath: stagingRoot.path) {
            do { try fm.removeItem(at: stagingRoot) }
            catch { throw XvcInstallerError.ioFailed("remove_staging") }
        }
    }

    private func verifyAndActivate(stagedDir: URL) async throws -> PersonalVoiceRuntimeStatus {
        let status: PersonalVoiceRuntimeStatus
        do {
            status = try await verifyRuntime(stagedDir)
        } catch is CancellationError {
            throw XvcInstallerError.cancelled
        } catch EngineTransportError.personalVoiceFailed(let code) {
            throw XvcInstallerError.verificationFailed(code)
        } catch {
            throw XvcInstallerError.verificationFailed("runtime_unavailable")
        }
        guard status.ready else {
            throw XvcInstallerError.verificationFailed(status.errorCode ?? "runtime_unavailable")
        }
        try Task.checkCancellation()
        try Self.atomicActivate(stagedDir: stagedDir, destination: installRoot)
        return PersonalVoiceRuntimeStatus(
            ready: true,
            errorCode: nil,
            expectedDir: installRoot.path,
            modelVersion: status.modelVersion
        )
    }

    private static func atomicActivate(stagedDir: URL, destination: URL) throws {
        let fm = FileManager.default
        try fm.createDirectory(at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
        if fm.fileExists(atPath: destination.path) {
            _ = try fm.replaceItemAt(destination, withItemAt: stagedDir, backupItemName: nil, options: [])
        } else {
            try fm.moveItem(at: stagedDir, to: destination)
        }
    }

    public static func sha256Hex(of file: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        var hasher = SHA256()
        while true {
            try Task.checkCancellation()
            let chunk = try handle.read(upToCount: 65_536) ?? Data()
            if chunk.isEmpty { break }
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    private static func safeExtractTarArchive(_ archive: URL, to destination: URL) async throws {
        // Inspect both verbose listing (entry types) and plain listing (exact unsplit pathnames,
        // preserving spaces) to reject symlinks, hardlinks, special files, absolute paths, and `..`.
        let verboseData = try await runTar(arguments: ["-tvf", archive.path])
        let namesData = try await runTar(arguments: ["-tf", archive.path])
        let verboseLines = String(decoding: verboseData, as: UTF8.self)
            .split(separator: "\n", omittingEmptySubsequences: true)
        let nameLines = String(decoding: namesData, as: UTF8.self)
            .split(separator: "\n", omittingEmptySubsequences: true)
        guard !verboseLines.isEmpty, verboseLines.count == nameLines.count else {
            throw XvcInstallerError.unsafeArchive("empty_or_malformed_archive")
        }
        for line in verboseLines {
            guard let modeChar = line.first, modeChar == "-" || modeChar == "d" else {
                throw XvcInstallerError.unsafeArchive("non_regular_entry")
            }
        }
        for rawName in nameLines {
            let name = String(rawName)
            if name.isEmpty || name.hasPrefix("/") || name.contains("\r") || name.contains("\\") {
                throw XvcInstallerError.unsafeArchive("path_traversal")
            }
            if name.split(separator: "/").contains("..") {
                throw XvcInstallerError.unsafeArchive("path_traversal")
            }
        }
        let fm = FileManager.default
        try fm.createDirectory(at: destination, withIntermediateDirectories: true)
        _ = try await runTar(arguments: [
            "--no-same-owner", "--no-same-permissions",
            "-xf", archive.path, "-C", destination.path,
        ])
        // Post-extraction audit: verify zero symlinks or special files inside destination.
        try auditRegularTree(at: destination)
    }

    private static func runTar(arguments: [String]) async throws -> Data {
        try Task.checkCancellation()
        let state = OSAllocatedUnfairLock<(pid: pid_t, cancelled: Bool)>(initialState: (0, false))
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let resumed = OSAllocatedUnfairLock<Bool>(initialState: false)
                let finish: @Sendable (Result<Data, Error>) -> Void = { result in
                    let shouldResume = resumed.withLock { done -> Bool in
                        if done { return false }
                        done = true
                        return true
                    }
                    if shouldResume {
                        continuation.resume(with: result)
                    }
                }
                DispatchQueue.global(qos: .userInitiated).async {
                    if state.withLock({ $0.cancelled }) {
                        finish(.failure(XvcInstallerError.cancelled))
                        return
                    }
                    let process = Process()
                    process.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
                    process.arguments = arguments
                    process.environment = ["PATH": "/usr/bin:/bin"]
                    let stdout = Pipe()
                    process.standardOutput = stdout
                    process.standardError = FileHandle.nullDevice
                    do {
                        try process.run()
                    } catch {
                        finish(.failure(XvcInstallerError.ioFailed("tar_launch")))
                        return
                    }
                    let pid = process.processIdentifier
                    let alreadyCancelled = state.withLock { box -> Bool in
                        box.pid = pid
                        return box.cancelled
                    }
                    if alreadyCancelled {
                        _ = Darwin.kill(pid, SIGTERM)
                    }
                    let data = stdout.fileHandleForReading.readDataToEndOfFile()
                    process.waitUntilExit()
                    let wasCancelled = state.withLock { box -> Bool in
                        box.pid = 0
                        return box.cancelled
                    }
                    if wasCancelled {
                        finish(.failure(XvcInstallerError.cancelled))
                    } else if process.terminationStatus == 0 {
                        finish(.success(data))
                    } else {
                        finish(.failure(XvcInstallerError.unsafeArchive("tar_failed")))
                    }
                }
            }
        } onCancel: {
            let pidToStop = state.withLock { box -> pid_t in
                box.cancelled = true
                return box.pid
            }
            if pidToStop > 0 {
                _ = Darwin.kill(pidToStop, SIGTERM)
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + .milliseconds(400)) {
                    let stillRunning = state.withLock { $0.pid == pidToStop }
                    if stillRunning {
                        _ = Darwin.kill(pidToStop, SIGKILL)
                    }
                }
            }
        }
    }

    private static func copyRegularTreeRejectingSymlinks(from source: URL, to destination: URL) throws {
        let fm = FileManager.default
        let rootAttrs = try fm.attributesOfItem(atPath: source.path)
        guard rootAttrs[.type] as? FileAttributeType == .typeDirectory else {
            throw XvcInstallerError.unsafeArchive("not_directory")
        }
        try fm.createDirectory(at: destination, withIntermediateDirectories: true)
        let children = try fm.contentsOfDirectory(atPath: source.path)
        for name in children {
            try Task.checkCancellation()
            guard !name.isEmpty, name != ".", name != "..", !name.contains("/") else {
                throw XvcInstallerError.unsafeArchive("bad_name")
            }
            let srcChild = source.appendingPathComponent(name)
            let dstChild = destination.appendingPathComponent(name)
            let attrs = try fm.attributesOfItem(atPath: srcChild.path)
            let type = attrs[.type] as? FileAttributeType
            if type == .typeDirectory {
                try copyRegularTreeRejectingSymlinks(from: srcChild, to: dstChild)
            } else if type == .typeRegular {
                try fm.copyItem(at: srcChild, to: dstChild)
            } else {
                throw XvcInstallerError.unsafeArchive("symlink_or_special")
            }
        }
    }

    private static func auditRegularTree(at root: URL) throws {
        let fm = FileManager.default
        let children = try fm.contentsOfDirectory(atPath: root.path)
        for name in children {
            let child = root.appendingPathComponent(name)
            let attrs = try fm.attributesOfItem(atPath: child.path)
            let type = attrs[.type] as? FileAttributeType
            if type == .typeDirectory {
                try auditRegularTree(at: child)
            } else if type != .typeRegular {
                throw XvcInstallerError.unsafeArchive("symlink_or_special")
            }
        }
    }

    public static func directoryByteSize(at root: URL) -> Int64 {
        let fm = FileManager.default
        guard let children = try? fm.contentsOfDirectory(atPath: root.path) else { return 0 }
        var total: Int64 = 0
        for name in children {
            let child = root.appendingPathComponent(name)
            guard let attrs = try? fm.attributesOfItem(atPath: child.path),
                  let type = attrs[.type] as? FileAttributeType
            else { continue }
            if type == .typeDirectory {
                total += directoryByteSize(at: child)
            } else if type == .typeRegular, let size = attrs[.size] as? NSNumber {
                total += size.int64Value
            }
        }
        return total
    }
}
