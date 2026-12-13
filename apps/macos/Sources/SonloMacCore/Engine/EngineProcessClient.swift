import Foundation

public struct EngineSessionConfiguration: Equatable, Sendable, CustomDebugStringConvertible {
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

private final class ProcessEngineSessionHandle: EngineSessionHandling, @unchecked Sendable {
    let sessionID: UUID
    private let process: Process
    private let stdinPipe: Pipe
    private let stdoutPipe: Pipe
    private let ioQueue: DispatchQueue
    private let onNotification: @Sendable (UUID, EngineSessionNotification) -> Void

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
        self.stdinPipe = Pipe()
        self.stdoutPipe = Pipe()
        self.ioQueue = DispatchQueue(label: "dev.sonlo.macos.engine.\(sessionID.uuidString)")
        self.onNotification = onNotification

        process.executableURL = executableURL
        process.arguments = arguments
        process.standardInput = stdinPipe
        process.standardOutput = stdoutPipe
        process.standardError = FileHandle.nullDevice

        stdoutPipe.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let chunk = handle.availableData
            guard let self else {
                handle.readabilityHandler = nil
                return
            }
            if chunk.isEmpty {
                handle.readabilityHandler = nil
                self.ioQueue.async {
                    self.handleStdoutEOFOnQueue()
                }
            } else {
                self.ioQueue.async {
                    self.handleStdoutChunkOnQueue(chunk)
                }
            }
        }

        process.terminationHandler = { [weak self] proc in
            let status = proc.terminationStatus
            guard let self else { return }
            self.ioQueue.async {
                self.handleProcessTerminatedOnQueue(exitCode: status)
            }
        }

        do {
            try process.run()
        } catch {
            stdoutPipe.fileHandleForReading.readabilityHandler = nil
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
        stdoutPipe.fileHandleForReading.readabilityHandler = nil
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
        ioQueue.async { [weak self] in
            guard let self else { return }
            self.closeStdinOnQueue()
            if self.process.isRunning {
                self.process.terminate()
            }
        }
    }

    private func closeStdinOnQueue() {
        guard !stdinClosed else { return }
        stdinClosed = true
        try? stdinPipe.fileHandleForWriting.close()
    }

    private func handleStdoutChunkOnQueue(_ chunk: Data) {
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
        try? stdoutPipe.fileHandleForReading.close()
        emitTerminationIfReadyOnQueue()
    }

    private func handleProcessTerminatedOnQueue(exitCode: Int32) {
        terminationExitCode = exitCode
        closeStdinOnQueue()
        if !stdoutClosed {
            // Drain any remaining bytes synchronously after process exit so no final lines are lost.
            stdoutPipe.fileHandleForReading.readabilityHandler = nil
            if let remaining = try? stdoutPipe.fileHandleForReading.readToEnd(), !remaining.isEmpty {
                handleStdoutChunkOnQueue(remaining)
            }
            handleStdoutEOFOnQueue()
        } else {
            emitTerminationIfReadyOnQueue()
        }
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
        let stdinPipe = Pipe()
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
            pipeline: configuration.pipeline
        )

        return try ProcessEngineSessionHandle(
            executableURL: executableURL,
            arguments: arguments,
            initialCommand: startCommand,
            onNotification: onNotification
        )
    }
}
