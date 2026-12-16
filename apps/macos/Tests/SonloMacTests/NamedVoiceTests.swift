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

extension NamedVoiceTests {
    /// [TC-MAC-723]
    @Test func catalog_fixture_pagesAndEditsMatch() async throws {
        let frames = try Self.frames()
        let revision = String(repeating: "ab", count: 32)
        let id = String(repeating: "1", count: 32)
        let key = VoiceFixture.key
        let commands: [String: EngineCommand] = [
            "catalog_probe": .catalog(dir: nil, profileKeySecret: nil, cursor: nil),
            "catalog_page": .catalog(dir: nil, profileKeySecret: key, cursor: nil),
            "catalog_last": .catalog(dir: nil, profileKeySecret: key, cursor: .init(revision: revision, offset: 1)),
            "rename": .renameVoice(dir: nil, profileKeySecret: key, id: id, revision: revision, name: "午后"),
            "delete_named": .deleteNamed(dir: nil, profileKeySecret: key, id: id, revision: revision)
        ]
        for (name, command) in commands {
            let data = try EngineFrame.request(command, id: 2)
            #expect(try JSONSerialization.jsonObject(with: data) as? NSDictionary == frames[name]?["request"])
            #expect(!String(reflecting: command).contains("午后"))
        }
        let engine = FakeEngineClient()
        _ = await engine.voices.extract("fixture")
        let client = PersonalVoiceClient(engine: engine, keys: FixtureProfileKeys())
        let snapshot = try await client.catalog()
        #expect(snapshot.rows.first?.id == FakePersonalVoices.profile.id)
        #expect(!snapshot.canCreateKey)
    }
}
