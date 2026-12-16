import Darwin
import Foundation

public enum SXVCConstants {
    public static let magic: [UInt8] = Array("SXVC".utf8)
    public static let protocolVersion: UInt16 = 1
    public static let headerSize = 52
    public static let maxAudioPayload = 65_536
    public static let maxFeaturesPayload = 4 * 1024 * 1024
    public static let maxExtractPayload = 16 * 1024 * 1024
    public static let maxControlPayload = 4_096
}

public enum SXVCFrameKind: UInt16, CaseIterable, Sendable {
    case hello = 1
    case loadModel = 2
    case loadFeatures = 3
    case warmupStep = 4
    case beginTurn = 5
    case step = 6
    case drain = 7
    case cancelTurn = 8
    case shutdown = 9
    case extract = 10
    case ready = 101
    case audio = 102
    case stepDone = 103
    case drained = 104
    case cancelled = 105
    case features = 106
    case error = 127

    public func validatePayloadLength(_ count: Int) throws {
        let valid: Bool
        switch self {
        case .warmupStep, .step, .drain, .audio, .drained:
            valid = count <= SXVCConstants.maxAudioPayload && count % 2 == 0
        case .loadFeatures, .features:
            valid = count <= SXVCConstants.maxFeaturesPayload
        case .extract:
            valid = count <= SXVCConstants.maxExtractPayload
        default:
            valid = count <= SXVCConstants.maxControlPayload
        }
        guard valid else { throw SXVCError.protocolError("invalid_payload_length") }
    }
}

public enum SXVCError: Error, Equatable, Sendable {
    case protocolError(String)
    case sampleCountMismatch
    case modelError(String)
    case eof

    public var safeCode: String {
        switch self {
        case .protocolError(let code): code
        case .sampleCountMismatch: "sample_count_mismatch"
        case .modelError: "model_error"
        case .eof: "eof"
        }
    }
}

public struct SXVCFrame: Equatable, Sendable, CustomDebugStringConvertible {
    public let kind: SXVCFrameKind
    public let workerEpoch: UInt64
    public let sessionEpoch: UInt64
    public let turnGen: UInt64
    public let seq: UInt64
    public let realSamples: UInt32
    public let flags: UInt32
    public let payload: Data

    public var debugDescription: String {
        "SXVCFrame(kind: \(kind), seq: \(seq), bytes: \(payload.count))"
    }

    public init(
        kind: SXVCFrameKind,
        workerEpoch: UInt64 = 1,
        sessionEpoch: UInt64 = 1,
        turnGen: UInt64 = 0,
        seq: UInt64 = 0,
        realSamples: UInt32 = 0,
        flags: UInt32 = 0,
        payload: Data = Data()
    ) {
        self.kind = kind
        self.workerEpoch = workerEpoch
        self.sessionEpoch = sessionEpoch
        self.turnGen = turnGen
        self.seq = seq
        self.realSamples = realSamples
        self.flags = flags
        self.payload = payload
    }

    public func reply(
        kind: SXVCFrameKind,
        payload: Data = Data(),
        realSamples: UInt32 = 0,
        flags: UInt32 = 0
    ) -> SXVCFrame {
        SXVCFrame(
            kind: kind,
            workerEpoch: workerEpoch,
            sessionEpoch: sessionEpoch,
            turnGen: turnGen,
            seq: seq,
            realSamples: realSamples,
            flags: flags,
            payload: payload
        )
    }

    public func replyJSON(kind: SXVCFrameKind, object: [String: Any]) throws -> SXVCFrame {
        let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        return reply(kind: kind, payload: data)
    }

    public func encode() throws -> Data {
        try kind.validatePayloadLength(payload.count)
        var data = Data(capacity: SXVCConstants.headerSize + payload.count)
        data.append(contentsOf: SXVCConstants.magic)
        appendLE(&data, SXVCConstants.protocolVersion)
        appendLE(&data, kind.rawValue)
        appendLE(&data, UInt32(payload.count))
        appendLE(&data, workerEpoch)
        appendLE(&data, sessionEpoch)
        appendLE(&data, turnGen)
        appendLE(&data, seq)
        appendLE(&data, realSamples)
        appendLE(&data, flags)
        data.append(payload)
        return data
    }

    public static func decodeHeader(_ header: Data) throws -> (SXVCFrameKind, Int, UInt64, UInt64, UInt64, UInt64, UInt32, UInt32) {
        guard header.count == SXVCConstants.headerSize else {
            throw SXVCError.protocolError("short_header")
        }
        guard Array(header.prefix(4)) == SXVCConstants.magic else {
            throw SXVCError.protocolError("bad_magic")
        }
        let version: UInt16 = readLE(header, at: 4)
        guard version == SXVCConstants.protocolVersion else {
            throw SXVCError.protocolError("unsupported_protocol")
        }
        let rawKind: UInt16 = readLE(header, at: 6)
        guard let kind = SXVCFrameKind(rawValue: rawKind) else {
            throw SXVCError.protocolError("unknown_kind")
        }
        let length = Int(readLE(header, at: 8) as UInt32)
        try kind.validatePayloadLength(length)
        let workerEpoch: UInt64 = readLE(header, at: 12)
        let sessionEpoch: UInt64 = readLE(header, at: 20)
        let turnGen: UInt64 = readLE(header, at: 28)
        let seq: UInt64 = readLE(header, at: 36)
        let realSamples: UInt32 = readLE(header, at: 44)
        let flags: UInt32 = readLE(header, at: 48)
        return (kind, length, workerEpoch, sessionEpoch, turnGen, seq, realSamples, flags)
    }

    public static func decode(_ data: Data) throws -> SXVCFrame {
        guard data.count >= SXVCConstants.headerSize else {
            throw SXVCError.protocolError("short_frame")
        }
        let (kind, length, wEpoch, sEpoch, turnGen, seq, realSamples, flags) = try decodeHeader(
            data.prefix(SXVCConstants.headerSize)
        )
        let end = SXVCConstants.headerSize + length
        guard data.count >= end else {
            throw SXVCError.protocolError("truncated_payload")
        }
        let payload = data.subdata(in: SXVCConstants.headerSize..<end)
        return SXVCFrame(
            kind: kind,
            workerEpoch: wEpoch,
            sessionEpoch: sEpoch,
            turnGen: turnGen,
            seq: seq,
            realSamples: realSamples,
            flags: flags,
            payload: payload
        )
    }
}

private func appendLE<T: FixedWidthInteger>(_ data: inout Data, _ value: T) {
    var little = value.littleEndian
    withUnsafeBytes(of: &little) { data.append(contentsOf: $0) }
}

private func readLE<T: FixedWidthInteger>(_ data: Data, at offset: Int) -> T {
    var value: T = 0
    _ = withUnsafeMutableBytes(of: &value) { dest in
        data.copyBytes(to: dest, from: offset..<(offset + MemoryLayout<T>.size))
    }
    return T(littleEndian: value)
}

public enum SXVCIO {
    /// Duplicates stdout fd for binary SXVC output and redirects fd 1 to stderr so
    /// CoreML/Metal diagnostics can never corrupt framed binary stdout.
    public static func isolateBinaryStdout() -> Int32 {
        let binaryFD = dup(STDOUT_FILENO)
        _ = dup2(STDERR_FILENO, STDOUT_FILENO)
        return binaryFD
    }

    public static func readFrame(from fd: Int32) throws -> SXVCFrame? {
        guard let header = try readExact(from: fd, count: SXVCConstants.headerSize, allowCleanEOF: true) else {
            return nil
        }
        let (kind, length, wEpoch, sEpoch, turnGen, seq, realSamples, flags) = try SXVCFrame.decodeHeader(header)
        let payload: Data
        if length == 0 {
            payload = Data()
        } else {
            guard let body = try readExact(from: fd, count: length, allowCleanEOF: false) else {
                throw SXVCError.eof
            }
            payload = body
        }
        return SXVCFrame(
            kind: kind,
            workerEpoch: wEpoch,
            sessionEpoch: sEpoch,
            turnGen: turnGen,
            seq: seq,
            realSamples: realSamples,
            flags: flags,
            payload: payload
        )
    }

    public static func writeFrame(_ frame: SXVCFrame, to fd: Int32) throws {
        let bytes = try frame.encode()
        try bytes.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return }
            var written = 0
            while written < bytes.count {
                let n = Darwin.write(fd, base.advanced(by: written), bytes.count - written)
                if n < 0 {
                    if errno == EINTR { continue }
                    throw SXVCError.eof
                }
                if n == 0 { throw SXVCError.eof }
                written += n
            }
        }
    }

    private static func readExact(from fd: Int32, count: Int, allowCleanEOF: Bool) throws -> Data? {
        var data = Data(count: count)
        var offset = 0
        while offset < count {
            let n = data.withUnsafeMutableBytes { raw -> Int in
                guard let base = raw.baseAddress else { return -1 }
                return Darwin.read(fd, base.advanced(by: offset), count - offset)
            }
            if n < 0 {
                if errno == EINTR { continue }
                throw SXVCError.eof
            }
            if n == 0 {
                if offset == 0 && allowCleanEOF { return nil }
                throw SXVCError.eof
            }
            offset += n
        }
        return data
    }
}
