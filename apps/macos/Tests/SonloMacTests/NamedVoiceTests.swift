import Foundation
import Testing
@testable import SonloMacCore

struct NamedVoiceTests {
    static func frames() throws -> [String: [String: NSDictionary]] {
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { root.deleteLastPathComponent() }
        let file = root.appendingPathComponent("crates/sonlo-ffi/tests/integration/fixtures/personal_voice_names_v1.json")
        return try #require(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: [String: NSDictionary]])
    }

    /// [TC-MAC-720]
    @Test func namedVoice_sharedReplies_decodeAndProtectKeys() throws {
        for (name, pair) in try Self.frames() {
            let data = try JSONSerialization.data(withJSONObject: #require(pair["response"]))
            #expect(throws: Never.self) { _ = try EngineFrame.decode(data) }
            if name == "hello" {
                var exchange = EngineExchange(command: .personalVoiceExtract(taskID: "a", consentConfirmed: true,
                    profileKeySecret: "secret"), now: 0)
                let legacy = Data(#"{"id":1,"reply":{"hello":{"version":1,"capabilities":["personal_voice"]}}}"#.utf8)
                #expect(exchange.receive(legacy, now: 1) == [.message(.failure(code: "engine_incompatible"))])
            }
        }
    }
}
