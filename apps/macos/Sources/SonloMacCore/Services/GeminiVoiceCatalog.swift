import Foundation

public struct GeminiVoice: Hashable, Sendable {
    public let name: String
    public init?(_ name: String) { self.name = name }
}

struct VoiceEntry: Equatable {
    let voice: GeminiVoice
    let hint: String
}

typealias VoiceRequest = @MainActor (URLRequest) async throws -> Data

@MainActor
struct GeminiVoiceCatalog {
    let request: VoiceRequest
    func fetch(key: String) async throws -> [VoiceEntry] { [] }
}
