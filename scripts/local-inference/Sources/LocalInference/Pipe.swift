import Foundation

enum Failure: String, Error { case frame, timeout, model, process, mismatch, usage }
enum Op: UInt8 { case predict = 1, load, unload, metrics, quit, first, report, error, restarted }
let limit = 374 * 392 * 4

func header(_ data: Data, id: UInt32) throws -> Int {
    guard data.count == 9, Op(rawValue: data[data.startIndex]) != nil else { throw Failure.frame }
    return try data.withUnsafeBytes { bytes in
        let sequence = bytes.loadUnaligned(fromByteOffset: 1, as: UInt32.self).bigEndian
        let size = Int(bytes.loadUnaligned(fromByteOffset: 5, as: UInt32.self).bigEndian)
        guard sequence == id, size <= limit else { throw Failure.frame }
        return size
    }
}

func now() -> Double { ProcessInfo.processInfo.systemUptime }
func ms(_ start: Double) -> Double { (now() - start) * 1000 }

struct Channel {
    let input, output: Int32

    init(_ input: Int32, _ output: Int32) throws {
        self.input = input
        self.output = output
        for fd in [input, output] {
            let flags = fcntl(fd, F_GETFL)
            guard flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) == 0 else { throw Failure.process }
        }
        guard fcntl(output, F_SETNOSIGPIPE, 1) == 0 else { throw Failure.process }
    }

    private func transfer(_ buffer: UnsafeRawBufferPointer, writing: Bool, until: Double) throws {
        var fd = pollfd(fd: writing ? output : input, events: Int16(writing ? POLLOUT : POLLIN), revents: 0)
        var offset = 0
        while offset < buffer.count {
            let remaining = until - now()
            guard remaining > 0 else { throw Failure.timeout }
            let ready = poll(&fd, 1, Int32(ceil(remaining * 1000)))
            if ready < 0 && errno == EINTR { continue }
            guard ready > 0 else { throw ready == 0 ? Failure.timeout : Failure.frame }
            let ptr = buffer.baseAddress! + offset
            let count = writing ? write(output, ptr, buffer.count - offset)
                : read(input, UnsafeMutableRawPointer(mutating: ptr), buffer.count - offset)
            if count < 0 && (errno == EINTR || errno == EAGAIN) { continue }
            guard count > 0 else { throw Failure.frame }
            offset += count
        }
    }

    func send(_ op: Op, _ id: UInt32, _ body: Data, until: Double) throws {
        guard body.count <= limit else { throw Failure.frame }
        var prefix = Data([op.rawValue])
        for word in [id, UInt32(body.count)] {
            withUnsafeBytes(of: word.bigEndian) { prefix.append(contentsOf: $0) }
        }
        for part in [prefix, body] {
            try part.withUnsafeBytes { try transfer($0, writing: true, until: until) }
        }
    }

    func receive(_ id: UInt32, until: Double, expecting: Op? = nil) throws -> (Op, Data) {
        func take(_ size: Int) throws -> Data {
            var data = Data(count: size)
            try data.withUnsafeMutableBytes { try transfer(UnsafeRawBufferPointer($0), writing: false, until: until) }
            return data
        }
        let prefix = try take(9)
        let size = try header(prefix, id: id)
        let op = Op(rawValue: prefix[0])!
        if op == .error {
            guard expecting != nil, (1...8).contains(size),
                  let failure = Failure(rawValue: String(decoding: try take(size), as: UTF8.self))
            else { throw Failure.frame }
            throw failure
        }
        if let expecting {
            guard op == expecting else { throw Failure.frame }
        } else {
            guard [.load, .unload, .metrics, .quit, .predict].contains(op) else { throw Failure.frame }
        }
        switch op {
        case .predict: guard size == (expecting == nil ? inputBytes : limit) else { throw Failure.frame }
        case .first: guard size == 64 else { throw Failure.frame }
        case .report: guard size > 0 else { throw Failure.frame }
        case .metrics where expecting != nil: guard size > 0 else { throw Failure.frame }
        case .restarted: guard size == 4 else { throw Failure.frame }
        default: guard size == 0 else { throw Failure.frame }
        }
        let body = try take(size)
        switch op {
        case .first:
            guard body.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else { throw Failure.frame }
        case .report:
            guard (try? JSONDecoder().decode(Trial.self, from: body)) != nil else { throw Failure.frame }
        case .metrics where expecting != nil:
            guard (try? JSONDecoder().decode(Metrics.self, from: body)) != nil else { throw Failure.frame }
        default: break
        }
        return (op, body)
    }
}

final class Peer {
    private let task = Process(), inbound = Pipe(), outbound = Pipe()
    private let done = DispatchSemaphore(value: 0)
    private let channel: Channel
    private var sequence: UInt32 = 0
    private var reaped = true
    var pid: pid_t { task.processIdentifier }

    init(_ executable: URL, _ args: [String]) throws {
        task.executableURL = executable
        task.arguments = args
        task.standardInput = outbound
        task.standardOutput = inbound
        task.standardError = FileHandle.nullDevice
        channel = try Channel(inbound.fileHandleForReading.fileDescriptor, outbound.fileHandleForWriting.fileDescriptor)
        task.terminationHandler = { [done] _ in done.signal() }
        do { try task.run() } catch { throw Failure.process }
        reaped = false
    }

    deinit { if !reaped { try? stop(killNow: true) } }

    func stop(killNow: Bool = false) throws {
        guard !reaped else { throw Failure.process }
        if killNow && task.isRunning { kill(pid, SIGKILL) }
        guard done.wait(timeout: .now() + 3) == .success else { throw Failure.timeout }
        reaped = true
        guard killNow ? (task.terminationReason == .uncaughtSignal && task.terminationStatus == SIGKILL)
            : (task.terminationReason == .exit && task.terminationStatus == 0) else { throw Failure.process }
    }

    func crash() throws { try stop(killNow: true) }

    func request(_ data: Data = Data(), seconds: Double = 20, op: Op = .predict,
                 receiveOnly: Bool = false) throws -> Data {
        guard !reaped else { throw Failure.process }
        sequence += 1
        let deadline = now() + seconds
        do {
            if !receiveOnly { try channel.send(op, sequence, data, until: deadline) }
            return try channel.receive(sequence, until: deadline, expecting: op).1
        } catch {
            try? stop(killNow: true)
            throw error
        }
    }
}

func capture(_ task: Process, seconds: Double) throws -> Data {
    let pipe = Pipe(), done = DispatchSemaphore(value: 0)
    task.standardOutput = pipe
    task.standardError = FileHandle.nullDevice
    task.terminationHandler = { _ in done.signal() }
    let deadline = now() + seconds
    do { try task.run() } catch { throw Failure.process }
    var finished = false
    defer {
        if !finished {
            if task.isRunning { kill(task.processIdentifier, SIGKILL) }
            _ = done.wait(timeout: .now() + 3)
        }
    }
    var data = Data()
    var fd = pollfd(fd: pipe.fileHandleForReading.fileDescriptor, events: Int16(POLLIN), revents: 0)
    var buffer = [UInt8](repeating: 0, count: 16384)
    while true {
        let remaining = deadline - now()
        guard remaining > 0 else { throw Failure.timeout }
        let ready = poll(&fd, 1, Int32(ceil(remaining * 1000)))
        if ready < 0 && errno == EINTR { continue }
        guard ready > 0 else { throw ready == 0 ? Failure.timeout : Failure.process }
        let count = read(fd.fd, &buffer, buffer.count)
        if count < 0 && errno == EINTR { continue }
        guard count >= 0, data.count + count <= 4 * 1024 * 1024 else { throw Failure.process }
        if count == 0 { break }
        data.append(contentsOf: buffer.prefix(count))
    }
    guard done.wait(timeout: .now() + max(0, deadline - now())) == .success else { throw Failure.timeout }
    finished = true
    guard task.terminationReason == .exit, task.terminationStatus == 0 else { throw Failure.process }
    return data
}
