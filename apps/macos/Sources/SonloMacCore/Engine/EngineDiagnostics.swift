import os
import Foundation

struct DiagnosticSnapshot: Encodable, Equatable, Sendable {
    let version = 1
    var audioSamples: UInt64 = 0
    var droppedSamples: UInt64 = 0
    var renderSamples: UInt64 = 0
    var droppedFrames: UInt64 = 0
    var renderErrors: UInt64 = 0
    var outputUnderruns: UInt64 = 0
    var runtimeAudio: UInt64 = 0
    var runtimeAi: UInt64 = 0
    var runtimeCore: UInt64 = 0
    var runtimeIo: UInt64 = 0
    var runtimeConfig: UInt64 = 0
    var runtimeUnknown: UInt64 = 0
    var alreadyRunning: UInt64 = 0
    var notRunning: UInt64 = 0
    var invalidConfig: UInt64 = 0
    var runtimeError: UInt64 = 0
    var audioError: UInt64 = 0
    var invalidCommand: UInt64 = 0
    var engineInitFailed: UInt64 = 0
    var unknownFailure: UInt64 = 0
    var sessionErrors: UInt64 = 0
    var launchFailures: UInt64 = 0
    var writeFailures: UInt64 = 0
    var abnormalExits: UInt64 = 0
    var invalidUTF8: UInt64 = 0
    var malformed: UInt64 = 0
    var unknownMessage: UInt64 = 0
    var oversizedStdout: UInt64 = 0
    var stderrPanic: UInt64 = 0
    var stderrWarning: UInt64 = 0
    var stderrOther: UInt64 = 0
    var oversizedStderr: UInt64 = 0
    var slowQueries: UInt64 = 0
    var slowStarts: UInt64 = 0
    var slowSends: UInt64 = 0
}

enum DiagnosticSaveResult: Equatable {
    case cancelled, failed, saved
}

struct AudioHealth: Decodable {
    let droppedFrames: UInt64?
    let renderErrors: UInt64?
    let outputUnderruns: UInt64
}

private extension UInt64 {
    mutating func addClamped(_ amount: UInt64 = 1) {
        self += Swift.min(amount, UInt64.max - self)
    }
}

final class EngineDiagnostics: Sendable {
    typealias Counter = WritableKeyPath<DiagnosticSnapshot, UInt64> & Sendable
    private let counters = OSAllocatedUnfairLock(initialState: DiagnosticSnapshot())

    func snapshot() -> DiagnosticSnapshot { counters.withLock { $0 } }

    func count(_ counter: Counter) {
        counters.withLock { $0[keyPath: counter].addClamped() }
    }

    func record(_ health: AudioHealth) {
        counters.withLock { stats in
            stats.audioSamples.addClamped()
            stats.outputUnderruns.addClamped(health.outputUnderruns)
            if let dropped = health.droppedFrames {
                stats.droppedSamples.addClamped()
                stats.droppedFrames.addClamped(dropped)
            }
            if let errors = health.renderErrors {
                stats.renderSamples.addClamped()
                stats.renderErrors.addClamped(errors)
            }
        }
    }

    func recordRuntimeError(_ category: String) {
        switch category {
        case "audio": count(\.runtimeAudio)
        case "ai": count(\.runtimeAi)
        case "core": count(\.runtimeCore)
        case "io": count(\.runtimeIo)
        case "config": count(\.runtimeConfig)
        default: count(\.runtimeUnknown)
        }
    }

    func recordFailure(_ code: String) {
        switch code {
        case "already_running": count(\.alreadyRunning)
        case "not_running": count(\.notRunning)
        case "invalid_config": count(\.invalidConfig)
        case "runtime_error": count(\.runtimeError)
        case "audio_error": count(\.audioError)
        case "invalid_command": count(\.invalidCommand)
        case "engine_init_failed": count(\.engineInitFailed)
        default: count(\.unknownFailure)
        }
    }

    func recordStderr(_ line: Data) {
        if line.starts(with: "panic:".utf8) || line.range(of: Data("panicked at".utf8)) != nil {
            count(\.stderrPanic)
        } else if line.starts(with: "warning:".utf8) || line.starts(with: "WARN ".utf8) {
            count(\.stderrWarning)
        } else {
            count(\.stderrOther)
        }
    }

    func save(to url: URL?) -> DiagnosticSaveResult {
        guard let url else { return .cancelled }
        do {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            try Self.write(encoder.encode(snapshot()), to: url)
            return .saved
        } catch {
            return .failed
        }
    }

    static func write(_ data: Data, to url: URL) throws {
        guard data.count <= 16_384, url.isFileURL, (url.host ?? "").isEmpty || url.host == "localhost" else {
            throw CocoaError(.fileWriteUnknown)
        }
        try data.write(to: url, options: .atomic)
    }
}
