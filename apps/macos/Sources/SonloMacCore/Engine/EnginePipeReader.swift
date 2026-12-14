import Darwin
import Foundation

/// Access is serialized by the owning process handle's I/O queue.
final class EnginePipeReader {
    let pipe = Pipe()
    private var source: DispatchSourceRead?
    var isClosed: Bool { source == nil }
    private var framing: JSONLineBuffer
    private let budget: Int

    init(limit: Int, budget: Int) throws {
        framing = JSONLineBuffer(limit: limit)
        self.budget = budget
        let fd = pipe.fileHandleForReading.fileDescriptor
        let flags = fcntl(fd, F_GETFL)
        guard flags != -1, fcntl(fd, F_SETFL, flags | O_NONBLOCK) != -1 else {
            throw EngineTransportError.launchFailed("pipe_setup")
        }
    }

    func start(on queue: DispatchQueue, read: @escaping @Sendable () -> Void) {
        let file = pipe.fileHandleForReading
        let source = DispatchSource.makeReadSource(fileDescriptor: file.fileDescriptor, queue: queue)
        source.setEventHandler(handler: read)
        source.setCancelHandler { try? file.close() }
        self.source = source
        source.resume()
    }

    deinit { source?.cancel() }

    func drain(
        final: Bool,
        read: (Int32, UnsafeMutableRawPointer?, Int) -> Int = Darwin.read,
        oversized: () -> Void,
        deliver: (Data) -> Void
    ) {
        guard let source else { return }
        let fd = pipe.fileHandleForReading.fileDescriptor
        var bytes = [UInt8](repeating: 0, count: budget)
        // Descendants can keep a pipe open and continue writing after the helper exits.
        var remaining = budget
        if final {
            var info = stat()
            remaining = fstat(fd, &info) == 0 && info.st_size > 0 ? min(1_048_576, Int(info.st_size)) : 65_536
        }
        while remaining > 0 {
            let count = bytes.withUnsafeMutableBytes {
                read(fd, $0.baseAddress, min(remaining, $0.count))
            }
            if count <= 0 {
                if count < 0 && errno == EINTR { continue }
                if count < 0 && errno == EAGAIN && !final { return }
                break
            }
            remaining -= count
            for line in framing.append(Data(bytes.prefix(count)), oversized: oversized) {
                deliver(line)
            }
            if !final { return }
        }
        if let tail = framing.finish() { deliver(tail) }
        source.cancel()
        self.source = nil
    }
}
