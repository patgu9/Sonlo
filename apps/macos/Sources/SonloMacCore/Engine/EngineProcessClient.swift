import Darwin
import Foundation
import os

public struct EngineSessionConfiguration: Equatable, Sendable, CustomDebugStringConvertible {
    public var allowOfflinePassthrough = false
    public var personalVoice: PersonalVoiceStartConfiguration? = nil
    public var voice: GeminiVoice? = nil
    public var backupPipeline: TranslationModel? = nil
    public let pipeline: TranslationModel?
    public let apiKey: String
    public let targetLang: String
    public let inputDevice: String?
    public let inputDeviceUID: String?
    public let monitorSpeakers: Bool

    public init(
        apiKey: String,
        targetLang: String,
        inputDevice: String? = nil,
        inputDeviceUID: String? = nil,
        monitorSpeakers: Bool,
        pipeline: TranslationModel? = nil,
        personalVoice: PersonalVoiceStartConfiguration? = nil
    ) {
        self.personalVoice = personalVoice
        self.pipeline = pipeline
        self.apiKey = apiKey
        self.targetLang = targetLang
        self.inputDevice = inputDevice
        self.inputDeviceUID = inputDeviceUID
        self.monitorSpeakers = monitorSpeakers
    }

    public var debugDescription: String {
        "EngineSessionConfiguration(apiKey: <redacted>, personalVoice: <redacted>)"
    }
}

public enum EngineSessionNotification: Equatable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "EngineSessionNotification(<redacted>)" }

    case message(EngineIncomingMessage)
    case terminated(exitCode: Int32)
}

public enum EngineTransportError: Error, Equatable, Sendable, CustomDebugStringConvertible {
    public var debugDescription: String { "EngineTransportError(<redacted>)" }

    case executableNotFound(String)
    case launchFailed(String)
    case writeFailed(String)
    case deviceQueryFailed(String)
    case personalVoiceFailed(code: String)
    case deviceQueryTimedOut
    case unexpectedEOF
}

public protocol EngineSessionHandling: AnyObject, Sendable {
    var sessionID: UUID { get }
    func send(_ command: EngineCommand) throws
    func terminate()
}

public protocol EngineClientControlling: Sendable {
    func personalQuery(_ command: EngineCommand) async throws -> EngineIncomingMessage
    func listPersonalVoices(profileDir: String?) async throws -> [PersonalVoiceProfileSummary]
    func checkPersonalVoiceRuntime(runtimeDir: String?) async throws -> PersonalVoiceRuntimeStatus
    func deletePersonalVoice(profileID: String, profileDir: String?) async throws
    func runPersonalVoiceTask(command: EngineCommand) async throws -> PersonalVoiceTaskResult
    func queryDevices() async throws -> FfiDeviceSnapshot
    func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling
}

public extension EngineClientControlling {
    func personalQuery(_ command: EngineCommand) async throws -> EngineIncomingMessage {
        throw EngineTransportError.personalVoiceFailed(code: "engine_incompatible")
    }
    func listPersonalVoices(profileDir: String?) async throws -> [PersonalVoiceProfileSummary] {
        throw EngineTransportError.personalVoiceFailed(code: "engine_incompatible")
    }
    func checkPersonalVoiceRuntime(runtimeDir: String?) async throws -> PersonalVoiceRuntimeStatus {
        throw EngineTransportError.personalVoiceFailed(code: "engine_incompatible")
    }
    func deletePersonalVoice(profileID: String, profileDir: String?) async throws {
        throw EngineTransportError.personalVoiceFailed(code: "engine_incompatible")
    }
    func runPersonalVoiceTask(command: EngineCommand) async throws -> PersonalVoiceTaskResult {
        throw EngineTransportError.personalVoiceFailed(code: "engine_incompatible")
    }
}

private func makeEngineStdinPipe() throws -> Pipe {
    let stdinPipe = Pipe()
    guard fcntl(stdinPipe.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) != -1 else {
        throw EngineTransportError.launchFailed(String(cString: strerror(errno)))
    }
    return stdinPipe
}

func writeAll(_ payload: Data, write: (UnsafeRawBufferPointer) -> Int) -> Bool {
    payload.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
        var remaining = bytes
        for _ in 0..<16 {
            if remaining.isEmpty { return true }
            let count = write(remaining)
            if count == -1 && errno == EINTR { continue }
            guard count > 0, count <= remaining.count else { return false }
            remaining = UnsafeRawBufferPointer(rebasing: remaining.dropFirst(count))
        }
        return remaining.isEmpty
    }
}

private struct DiagnosticFrame: Decodable {
    let audioHealth: AudioHealth?
    let runtimeError: String?
}

private final class ProcessEngineSessionHandle: EngineSessionHandling, @unchecked Sendable {
    let sessionID = UUID()
    private let process = Process()
    private let stdinPipe: Pipe
    private let stdout: EnginePipeReader
    private let stderr: EnginePipeReader
    private let ioQueue = DispatchQueue(label: "dev.sonlo.macos.engine")
    private let queueKey = DispatchSpecificKey<Void>()
    private let client: ProcessEngineClient
    private var diagnostics: EngineDiagnostics { client.diagnostics }
    private let onNotification: @Sendable (UUID, EngineSessionNotification) -> Void
    private let isQuery: Bool
    private let deviceQuery: Bool
    private let voiceTaskID: String?

    private var exchange: EngineExchange
    private let timer: DispatchSourceTimer
    private var retainedUntilExit: ProcessEngineSessionHandle?
    private var finished = false
    private var stdinClosed = false
    private var exited = false
    private var receivedHealth = false
    private var queryResult: Result<EngineIncomingMessage, EngineTransportError>?
    private var queryWaiter: CheckedContinuation<Result<EngineIncomingMessage, EngineTransportError>, Never>?

    init(
        client: ProcessEngineClient,
        executableURL: URL,
        initialCommand: EngineCommand,
        children: DispatchGroup,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws {
        self.client = client
        self.onNotification = onNotification
        deviceQuery = initialCommand == .devices
        voiceTaskID = initialCommand.voiceTaskID
        if case .start = initialCommand { isQuery = false } else { isQuery = true }
        stdinPipe = try makeEngineStdinPipe()
        stdout = try EnginePipeReader(limit: JSONLineBuffer.stdoutLimit, budget: 4096)
        stderr = try EnginePipeReader(limit: 512, budget: 16_384)
        self.timer = DispatchSource.makeTimerSource(queue: ioQueue)
        self.exchange = EngineExchange(command: initialCommand, now: ProcessInfo.processInfo.systemUptime)

        process.executableURL = executableURL
        process.arguments = client.arguments
        process.standardInput = stdinPipe
        process.standardOutput = stdout.pipe
        if PttTiming.flag == "1" {
            process.standardError = FileHandle.standardError
        } else {
            process.standardError = stderr.pipe
        }
        ioQueue.setSpecific(key: queueKey, value: ())
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            let actions = exchange.expire(now: now)
            perform(actions)
        }
        timer.resume()
        let input = stdinPipe.fileHandleForWriting.fileDescriptor
        let inputFlags = fcntl(input, F_GETFL)
        guard inputFlags != -1, fcntl(input, F_SETFL, inputFlags | O_NONBLOCK) != -1 else {
            throw EngineTransportError.launchFailed("stdin_flags")
        }

        children.enter()
        let id = sessionID
        process.terminationHandler = { [weak self, weak client] proc in
            client?.retiring.withLock { $0[id] = nil }
            children.leave()
            let status = proc.terminationStatus
            guard let self else { return }
            self.ioQueue.async { self.finish(exitCode: status) }
        }
        try ioQueue.sync {
            do {
                try process.run()
            } catch {
                process.terminationHandler = nil
                children.leave()
                throw EngineTransportError.launchFailed(error.localizedDescription)
            }
            do {
                try write(EngineFrame.hello)
            } catch {
                terminateProcess()
                throw EngineTransportError.launchFailed("hello_write")
            }
            stdout.start(on: ioQueue) { [weak self] in self?.readStdout(final: false) }
            if PttTiming.flag != "1" {
                stderr.start(on: ioQueue) { [weak self] in self?.readStderr(final: false) }
            }
            scheduleDeadline()
        }
    }

    deinit {
        timer.cancel()
        terminateProcess()
    }

    func query(deadline: ContinuousClock.Instant) async throws -> EngineIncomingMessage {
        let timeout = Task {
            try await Task.sleep(until: deadline, clock: .continuous)
            self.cancelQuery(self.deviceQuery ? .deviceQueryTimedOut : .personalVoiceFailed(code: "timeout"))
        }
        defer { timeout.cancel() }
        let result = await withTaskCancellationHandler {
            await withCheckedContinuation { (waiter: CheckedContinuation<Result<EngineIncomingMessage, EngineTransportError>, Never>) in
                ioQueue.async {
                    self.queryWaiter = waiter
                    if self.exited { self.completeQuery() }
                }
            }
        } onCancel: {
            self.cancelQuery(.unexpectedEOF)
        }
        try Task.checkCancellation()
        return try result.get()
    }

    private func cancelQuery(_ error: EngineTransportError) {
        ioQueue.async {
            guard !self.exited, self.queryResult == nil else { return }
            if let id = self.voiceTaskID {
                try? self.send(.personalVoiceCancel(taskID: id))
            }
            self.endQuery(.failure(error))
        }
    }

    private func endQuery(_ result: Result<EngineIncomingMessage, EngineTransportError>) {
        queryResult = result
        finished = true
        timer.cancel()
        closeStdin()
        if !exited {
            ioQueue.asyncAfter(deadline: .now() + .milliseconds(25)) { [weak self] in self?.expireDrain() }
        }
    }

    private func completeQuery() {
        queryWaiter?.resume(returning: queryResult ?? .failure(.unexpectedEOF))
        queryWaiter = nil
    }

    private var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    private func scheduleDeadline() {
        guard !finished else { return }
        if let deadline = exchange.deadline {
            timer.schedule(deadline: .now() + max(0, deadline - now))
        } else {
            timer.schedule(deadline: .distantFuture)
        }
    }

    private func write(_ payload: Data) throws {
        guard !stdinClosed else { throw EngineTransportError.writeFailed("stdin_closed") }
        let fd = stdinPipe.fileHandleForWriting.fileDescriptor
        let complete = writeAll(payload) { Darwin.write(fd, $0.baseAddress, $0.count) }
        guard complete else {
            diagnostics.count(\.writeFailures)
            closeStdin()
            throw EngineTransportError.writeFailed("stdin_write")
        }
    }

    func send(_ command: EngineCommand) throws {
        let start = client.now()
        defer { client.recordDuration(from: start, counter: \.slowSends) }
        let submit = {
            guard !self.stdinClosed else {
                self.diagnostics.count(\.writeFailures)
                throw EngineTransportError.writeFailed("stdin_closed")
            }
            let actions = self.exchange.control(command, now: self.now)
            try self.apply(actions)
        }
        if DispatchQueue.getSpecific(key: queueKey) != nil {
            try submit()
        } else {
            try ioQueue.sync(execute: submit)
        }
    }

    private func perform(_ actions: [EngineExchange.Action]) {
        do {
            try apply(actions)
        } catch {
            finish(.failure(code: "engine_protocol_error"))
        }
    }

    private func apply(_ actions: [EngineExchange.Action]) throws {
        for action in actions where !finished {
            switch action {
            case let .send(id, command):
                try write(EngineFrame.request(command, id: id))
                if command == .stop || command == .lock {
                    closeStdin()
                    let stopTimeout = exchange.started ? 3 : 1
                    retainForShutdown(timeout: command == .lock ? 2 : stopTimeout)
                } else if isQuery && voiceTaskID == nil {
                    closeStdin()
                }
            case .cancel:
                terminateOnQueue()
            case let .message(message):
                switch message {
                case .event(.personalVoiceTaskResult):
                    finish(message)
                case .event:
                    if case .event(.error) = message { diagnostics.count(\.sessionErrors) }
                    if !isQuery { onNotification(sessionID, .message(message)) }
                    if exchange.finished && !finished {
                        closeStdin()
                        retainForShutdown(timeout: 1)
                    }
                case .devices, .failure, .catalog, .personalVoices, .personalVoiceRuntime, .accepted, .ok:
                    finish(message)
                }
            }
        }
        scheduleDeadline()
    }

    private func retainForShutdown(timeout: Int) {
        guard !exited, retainedUntilExit == nil else { return }
        retainedUntilExit = self
        client.retiring.withLock { handlers in
            handlers[sessionID] = { [weak self] in
                self?.ioQueue.async { [weak self] in self?.expireDrain() }
            }
        }
        ioQueue.asyncAfter(deadline: .now() + .seconds(timeout)) { [weak self] in self?.expireDrain() }
    }

    private func finish(_ message: EngineIncomingMessage) {
        guard !finished else { return }
        if case let .failure(code) = message { diagnostics.recordFailure(code) }
        if isQuery {
            if case let .failure(code) = message {
                endQuery(.failure(deviceQuery ? .deviceQueryFailed(code) : .personalVoiceFailed(code: code)))
            } else {
                endQuery(.success(message))
            }
            return
        }
        terminateOnQueue()
        onNotification(sessionID, .message(message))
    }

    private func terminateOnQueue() {
        finished = true
        timer.cancel()
        retainForShutdown(timeout: 1)
        terminateProcess()
        ioQueue.asyncAfter(deadline: .now() + .milliseconds(500)) { [weak self] in
            self?.killUnresponsiveChild()
        }
    }

    func terminate() {
        if DispatchQueue.getSpecific(key: queueKey) != nil {
            terminateOnQueue()
        } else {
            ioQueue.sync { terminateOnQueue() }
        }
    }

    private func terminateProcess() {
        closeStdin()
        if process.isRunning { process.terminate() }
    }

    private func expireDrain() {
        guard !exited else { return }
        if process.isRunning { process.terminate() }
        ioQueue.asyncAfter(deadline: .now() + .milliseconds(250)) { [weak self] in
            self?.killUnresponsiveChild()
        }
        ioQueue.asyncAfter(deadline: .now() + .milliseconds(750)) { [weak self] in
            guard let self, !self.exited else { return }
            self.finish(exitCode: self.process.isRunning ? -1 : self.process.terminationStatus)
        }
    }

    private func killUnresponsiveChild() {
        guard !exited, process.isRunning else { return }
        let pid = process.processIdentifier
        guard pid > 0 else { return }
        // Verify child ownership without consuming Foundation's exit status.
        var info = siginfo_t()
        while waitid(P_PID, id_t(pid), &info, WEXITED | WNOHANG | WNOWAIT) != 0 {
            if errno != EINTR { return }
        }
        guard info.si_pid == 0, process.isRunning else { return }
        _ = Darwin.kill(pid, SIGKILL)
    }

    private func closeStdin() {
        guard !stdinClosed else { return }
        stdinClosed = true
        try? stdinPipe.fileHandleForWriting.close()
    }

    private func readStdout(final: Bool) {
        stdout.drain(final: final, oversized: { diagnostics.count(\.oversizedStdout) }, deliver: receive)
        if !final && stdout.isClosed && !finished {
            ioQueue.asyncAfter(deadline: .now() + .milliseconds(25)) { [weak self] in
                guard let self, !exited, !finished, process.isRunning else { return }
                if isQuery {
                    endQuery(.failure(.unexpectedEOF))
                } else {
                    let actions = exchange.eof(now: now)
                    perform(actions)
                }
            }
        }
    }

    private func readStderr(final: Bool) {
        stderr.drain(final: final, oversized: { diagnostics.count(\.oversizedStderr) }, deliver: diagnostics.recordStderr)
    }

    private func finish(exitCode: Int32) {
        guard !exited else { return }
        exited = true
        closeStdin()
        readStdout(final: true)
        readStderr(final: true)
        timer.cancel()
        if exitCode != 0 { diagnostics.count(\.abnormalExits) }
        retainedUntilExit = nil
        client.retiring.withLock { $0[sessionID] = nil }
        if isQuery { completeQuery() }
        else { onNotification(sessionID, .terminated(exitCode: exitCode)) }
    }

    private func receive(_ line: Data) {
        if line.count > JSONLineBuffer.stdoutLimit, line.starts(with: JSONLineBuffer.transcriptPrefix),
           EngineProtocolCodec.decodeLargeTranscript(line) == nil {
            diagnostics.count(\.oversizedStdout)
            return
        }
        guard String(data: line, encoding: .utf8) != nil else {
            diagnostics.count(\.invalidUTF8)
            return
        }
        guard let object = try? JSONSerialization.jsonObject(with: line) as? [String: Any] else {
            diagnostics.count(\.malformed)
            return
        }
        if object.count == 1 && (object["audio_health"] != nil || object["runtime_error"] != nil) {
            receivePrivateFrame(line)
            return
        }
        guard !finished else { return }
        if object["id"] == nil && object["reply"] == nil && object["failure"] == nil,
           (try? EngineProtocolCodec.decodeLine(line)) == nil {
            diagnostics.count(\.unknownMessage)
            return
        }
        let actions = exchange.receive(line, now: now)
        perform(actions)
    }

    private func receivePrivateFrame(_ line: Data) {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        guard let frame = try? decoder.decode(DiagnosticFrame.self, from: line) else {
            diagnostics.count(\.malformed)
            return
        }
        if let category = frame.runtimeError {
            diagnostics.recordRuntimeError(category)
        } else if let health = frame.audioHealth {
            if !isQuery && !receivedHealth {
                receivedHealth = true
                diagnostics.record(health)
            }
        } else {
            diagnostics.count(\.unknownMessage)
        }
    }
}

protocol EngineShutdownHandling {
    func shutdown()
}

public final class ProcessEngineClient: EngineClientControlling, EngineShutdownHandling {
    private let children = DispatchGroup()

    fileprivate let retiring = OSAllocatedUnfairLock(initialState: [UUID: @Sendable () -> Void]())

    func shutdown() {
        for drain in retiring.withLock({ Array($0.values) }) { drain() }
        _ = children.wait(timeout: .now() + .seconds(1))
    }

    public let executableURLProvider: @Sendable () -> URL?
    public let arguments: [String]
    let diagnostics = EngineDiagnostics()
    let now: @Sendable () -> UInt64

    public init(
        executableURLProvider: @escaping @Sendable () -> URL? = ProcessEngineClient.defaultExecutableURL,
        arguments: [String] = [],
        now: @escaping @Sendable () -> UInt64 = { DispatchTime.now().uptimeNanoseconds }
    ) {
        self.executableURLProvider = executableURLProvider
        self.arguments = arguments
        self.now = now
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

    fileprivate func recordDuration(from start: UInt64, counter: EngineDiagnostics.Counter) {
        let end = now()
        if end >= start && end - start >= 500_000_000 { diagnostics.count(counter) }
    }

    private func launch(
        _ command: EngineCommand,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> ProcessEngineSessionHandle {
        do {
            guard let executableURL = executableURLProvider() else {
                throw EngineTransportError.executableNotFound("sonlo-engine")
            }
            return try ProcessEngineSessionHandle(
                client: self, executableURL: executableURL, initialCommand: command, children: children,
                onNotification: onNotification
            )
        } catch {
            if case EngineTransportError.writeFailed = error { throw error }
            diagnostics.count(\.launchFailures)
            throw error
        }
    }

    public func queryDevices() async throws -> FfiDeviceSnapshot {
        try await queryDevices(timeout: .seconds(5))
    }

    func queryDevices(timeout: Duration) async throws -> FfiDeviceSnapshot {
        try Task.checkCancellation()
        let deadline = ContinuousClock.now + timeout
        let start = now()
        defer { recordDuration(from: start, counter: \.slowQueries) }
        let query = try launch(.devices) { _, _ in }
        guard case let .devices(snapshot) = try await query.query(deadline: deadline) else {
            throw EngineTransportError.unexpectedEOF
        }
        return snapshot
    }

    public func personalQuery(_ command: EngineCommand) async throws -> EngineIncomingMessage {
        try Task.checkCancellation()
        let handle = try launch(command) { _, _ in }
        return try await handle.query(deadline: .now + .seconds(command.voiceTaskID == nil ? 14 : 49))
    }

    public func listPersonalVoices(profileDir: String? = nil) async throws -> [PersonalVoiceProfileSummary] {
        guard case let .personalVoices(list) = try await personalQuery(.personalVoiceList(profileDir: profileDir))
        else { throw EngineTransportError.unexpectedEOF }
        return list
    }

    public func checkPersonalVoiceRuntime(runtimeDir: String? = nil) async throws -> PersonalVoiceRuntimeStatus {
        guard case let .personalVoiceRuntime(status) = try await personalQuery(.personalVoiceCheck(runtimeDir: runtimeDir))
        else { throw EngineTransportError.unexpectedEOF }
        return status
    }

    public func deletePersonalVoice(profileID: String, profileDir: String? = nil) async throws {
        guard case .ok = try await personalQuery(.personalVoiceDelete(profileID: profileID, profileDir: profileDir))
        else { throw EngineTransportError.unexpectedEOF }
    }

    public func runPersonalVoiceTask(command: EngineCommand) async throws -> PersonalVoiceTaskResult {
        guard command.voiceTaskID != nil,
              case let .event(.personalVoiceTaskResult(result)) = try await personalQuery(command)
        else { throw EngineTransportError.unexpectedEOF }
        return result
    }

    public func startSession(
        configuration: EngineSessionConfiguration,
        onNotification: @escaping @Sendable (UUID, EngineSessionNotification) -> Void
    ) throws -> any EngineSessionHandling {
        let start = now()
        defer { recordDuration(from: start, counter: \.slowStarts) }
        let startCommand = EngineCommand.start(
            apiKey: configuration.apiKey,
            targetLang: configuration.targetLang,
            inputDevice: configuration.inputDevice,
            inputDeviceUID: configuration.inputDeviceUID,
            monitorSpeakers: configuration.monitorSpeakers,
            pipeline: configuration.pipeline,
            backupPipeline: configuration.backupPipeline,
            voice: configuration.voice,
            allowOfflinePassthrough: configuration.allowOfflinePassthrough,
            personalVoice: configuration.personalVoice
        )

        return try launch(startCommand, onNotification: onNotification)
    }
}
