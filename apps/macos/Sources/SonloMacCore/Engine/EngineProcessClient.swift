import Darwin
import Foundation

public struct EngineSessionConfiguration: Equatable, Sendable, CustomDebugStringConvertible {
    public var voice: GeminiVoice? = nil
    public let pipeline: TranslationModel?
    public let apiKey: String
    public let targetLang: String
    public let inputDevice: String?
    public let monitorSpeakers: Bool

    public init(
        apiKey: String,
        targetLang: String,
        inputDevice: String?,
        monitorSpeakers: Bool,
        pipeline: TranslationModel? = nil
    ) {
        self.pipeline = pipeline
        self.apiKey = apiKey
        self.targetLang = targetLang
        self.inputDevice = inputDevice
        self.monitorSpeakers = monitorSpeakers
    }

    public var debugDescription: String {
        let mic = inputDevice ?? "null"
        return "EngineSessionConfiguration(apiKey: <redacted>, targetLang: \(targetLang), inputDevice: \(mic), monitorSpeakers: \(monitorSpeakers))"
    }
}

public enum EngineSessionNotification: Equatable, Sendable {
    case message(EngineIncomingMessage)
    case terminated(exitCode: Int32)
}

public enum EngineTransportError: Error, Equatable, Sendable {
    case executableNotFound(String)
    case launchFailed(String)
    case writeFailed(String)
    case deviceQueryFailed(String)
    case unexpectedEOF
}

public protocol EngineSessionHandling: AnyObject, Sendable {
    var sessionID: UUID { get }
    func send(_ command: EngineCommand) throws
    func terminate()
}

public protocol EngineClientControlling: Sendable {
    func queryDevices() async throws -> FfiDeviceSnapshot
    func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling
}

private func makeEngineStdinPipe() throws -> Pipe {
    let stdinPipe = Pipe()
    guard fcntl(stdinPipe.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) != -1 else {
        throw EngineTransportError.launchFailed(String(cString: strerror(errno)))
    }
    return stdinPipe
}

private final class ProcessEngineSessionHandle: EngineSessionHandling, @unchecked Sendable {
    let sessionID: UUID
    private let process: Process
    private let stdinPipe: Pipe
    private let stdoutPipe: Pipe
    private let ioQueue: DispatchQueue
    private let onNotification: @Sendable (UUID, EngineSessionNotification) -> Void

    private let queueKey = DispatchSpecificKey<Void>()
    private var stdoutSource: DispatchSourceRead?
    private var lineBuffer = JSONLineBuffer()
    private var stdinClosed = false
    private var stdoutClosed = false
    private var terminationExitCode: Int32?
    private var emittedTermination = false

    init(
        sessionID: UUID = UUID(),
        executableURL: URL,
        arguments: [String],
        initialCommand: EngineCommand,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws {
        self.sessionID = sessionID
        self.process = Process()
        self.stdinPipe = try makeEngineStdinPipe()
        self.stdoutPipe = Pipe()
        self.ioQueue = DispatchQueue(label: "dev.sonlo.macos.engine.\(sessionID.uuidString)")
        self.onNotification = onNotification

        process.executableURL = executableURL
        process.arguments = arguments
        process.standardInput = stdinPipe
        process.standardOutput = stdoutPipe
        process.standardError = FileHandle.nullDevice

        ioQueue.setSpecific(key: queueKey, value: ())
        let stdout = stdoutPipe.fileHandleForReading
        let fd = stdout.fileDescriptor
        let flags = fcntl(fd, F_GETFL)
        guard flags != -1, fcntl(fd, F_SETFL, flags | O_NONBLOCK) != -1 else {
            throw EngineTransportError.launchFailed(String(cString: strerror(errno)))
        }

        process.terminationHandler = { [weak self] proc in
            let status = proc.terminationStatus
            guard let self else { return }
            self.ioQueue.async {
                self.handleProcessTerminatedOnQueue(exitCode: status)
            }
        }

        do {
            try ioQueue.sync {
                try process.run()
                let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: ioQueue)
                source.setEventHandler { [weak self] in
                    self?.drainStdoutOnQueue()
                }
                source.setCancelHandler { try? stdout.close() }
                stdoutSource = source
                source.resume()
            }
        } catch {
            process.terminationHandler = nil
            throw EngineTransportError.launchFailed(error.localizedDescription)
        }

        do {
            try send(initialCommand)
        } catch {
            terminate()
            throw error
        }
    }

    deinit {
        stdoutSource?.cancel()
        terminateProcess()
    }

    func send(_ command: EngineCommand) throws {
        let payload = try EngineProtocolCodec.encodeLine(command)
        let shouldCloseStdin = (command == .stop || command == .lock)
        try ioQueue.sync {
            guard !stdinClosed else {
                throw EngineTransportError.writeFailed("stdin_closed")
            }
            do {
                try stdinPipe.fileHandleForWriting.write(contentsOf: payload)
                if shouldCloseStdin {
                    closeStdinOnQueue()
                }
            } catch {
                closeStdinOnQueue()
                throw EngineTransportError.writeFailed(error.localizedDescription)
            }
        }
    }

    func terminate() {
        if DispatchQueue.getSpecific(key: queueKey) != nil {
            terminateProcess()
        } else {
            ioQueue.sync { terminateProcess() }
        }
    }

    private func terminateProcess() {
        closeStdinOnQueue()
        if process.isRunning {
            process.terminate()
        }
    }

    private func closeStdinOnQueue() {
        guard !stdinClosed else { return }
        stdinClosed = true
        try? stdinPipe.fileHandleForWriting.close()
    }

    private func drainStdoutOnQueue() {
        guard !stdoutClosed else { return }
        let fd = stdoutPipe.fileHandleForReading.fileDescriptor
        var info = stat()
        var remaining = fstat(fd, &info) == 0 ? max(1, Int(info.st_size)) : Int.max
        var buffer = [UInt8](repeating: 0, count: min(remaining, 16_384))
        while remaining > 0 {
            let count = buffer.withUnsafeMutableBytes {
                Darwin.read(fd, $0.baseAddress, min(remaining, $0.count))
            }
            if count > 0 {
                remaining -= count
                handleStdoutChunkOnQueue(Data(buffer.prefix(count)))
            } else if count < 0 && errno == EINTR {
                continue
            } else {
                if count == 0 || errno != EAGAIN {
                    handleStdoutEOFOnQueue()
                }
                return
            }
        }
    }

    private func handleStdoutChunkOnQueue(_ chunk: Data) {
        guard !stdoutClosed, !emittedTermination else { return }
        let lines = lineBuffer.append(chunk)
        for line in lines {
            deliverDecodedLineOnQueue(line)
        }
    }

    private func handleStdoutEOFOnQueue() {
        guard !stdoutClosed else { return }
        stdoutClosed = true
        if let trailing = lineBuffer.finish() {
            deliverDecodedLineOnQueue(trailing)
        }
        stdoutSource?.cancel()
        emitTerminationIfReadyOnQueue()
    }

    private func handleProcessTerminatedOnQueue(exitCode: Int32) {
        closeStdinOnQueue()
        drainStdoutOnQueue()
        handleStdoutEOFOnQueue()
        terminationExitCode = exitCode
        emitTerminationIfReadyOnQueue()
    }

    private func deliverDecodedLineOnQueue(_ line: Data) {
        if let message = try? EngineProtocolCodec.decodeLine(line) {
            onNotification(sessionID, .message(message))
        }
    }

    private func emitTerminationIfReadyOnQueue() {
        guard stdoutClosed, let exitCode = terminationExitCode, !emittedTermination else { return }
        emittedTermination = true
        onNotification(sessionID, .terminated(exitCode: exitCode))
    }
}

public final class ProcessEngineClient: EngineClientControlling {
    public let executableURLProvider: @Sendable () -> URL?
    public let arguments: [String]

    public init(
        executableURLProvider: @escaping @Sendable () -> URL? = ProcessEngineClient.defaultExecutableURL,
        arguments: [String] = []
    ) {
        self.executableURLProvider = executableURLProvider
        self.arguments = arguments
    }

    public static func defaultExecutableURL() -> URL? {
        bundledExecutableURL(forMainExecutableURL: Bundle.main.executableURL)
    }

    static func bundledExecutableURL(
        forMainExecutableURL mainExecutableURL: URL?,
        fileManager: FileManager = .default
    ) -> URL? {
        guard let mainExecutableURL else {
            return nil
        }

        let bundled = mainExecutableURL
            .deletingLastPathComponent()
            .appendingPathComponent("sonlo-engine")
        var isDirectory: ObjCBool = false
        guard fileManager.fileExists(atPath: bundled.path, isDirectory: &isDirectory),
              !isDirectory.boolValue,
              fileManager.isExecutableFile(atPath: bundled.path)
        else {
            return nil
        }

        return bundled
    }

    public func queryDevices() async throws -> FfiDeviceSnapshot {
        guard let executableURL = executableURLProvider() else {
            throw EngineTransportError.executableNotFound("sonlo-engine")
        }
        let args = arguments

        return try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    let snapshot = try Self.runDevicesQuerySync(executableURL: executableURL, arguments: args)
                    continuation.resume(returning: snapshot)
                } catch {
                    continuation.resume(throwing: error)
                }
            }
        }
    }

    private static func runDevicesQuerySync(executableURL: URL, arguments: [String]) throws -> FfiDeviceSnapshot {
        let process = Process()
        let stdinPipe = try makeEngineStdinPipe()
        let stdoutPipe = Pipe()
        process.executableURL = executableURL
        process.arguments = arguments
        process.standardInput = stdinPipe
        process.standardOutput = stdoutPipe
        process.standardError = FileHandle.nullDevice

        do {
            try process.run()
        } catch {
            throw EngineTransportError.launchFailed(error.localizedDescription)
        }

        let commandData = try EngineProtocolCodec.encodeLine(.devices)
        do {
            try stdinPipe.fileHandleForWriting.write(contentsOf: commandData)
            try stdinPipe.fileHandleForWriting.close()
        } catch {
            if process.isRunning {
                process.terminate()
            }
            throw EngineTransportError.writeFailed(error.localizedDescription)
        }

        let outputData = (try? stdoutPipe.fileHandleForReading.readToEnd()) ?? Data()
        try? stdoutPipe.fileHandleForReading.close()
        process.waitUntilExit()

        var buffer = JSONLineBuffer()
        var lines = buffer.append(outputData)
        if let tail = buffer.finish() {
            lines.append(tail)
        }

        for line in lines {
            if let message = try? EngineProtocolCodec.decodeLine(line) {
                switch message {
                case let .devices(snapshot):
                    return snapshot
                case let .failure(code):
                    throw EngineTransportError.deviceQueryFailed(code)
                case .event:
                    continue
                }
            }
        }

        throw EngineTransportError.unexpectedEOF
    }

    public func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling {
        guard let executableURL = executableURLProvider() else {
            throw EngineTransportError.executableNotFound("sonlo-engine")
        }

        let startCommand = EngineCommand.start(
            apiKey: configuration.apiKey,
            targetLang: configuration.targetLang,
            inputDevice: configuration.inputDevice,
            monitorSpeakers: configuration.monitorSpeakers,
            pipeline: configuration.pipeline,
            voice: configuration.voice
        )

        return try ProcessEngineSessionHandle(
            executableURL: executableURL,
            arguments: arguments,
            initialCommand: startCommand,
            onNotification: onNotification
        )
    }
}
