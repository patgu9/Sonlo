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

extension NamedVoiceTests {
    /// [TC-MAC-724]
    @Test func catalog_pages_validateWholeSnapshot() async throws {
        let engine = FakeEngineClient()
        let client = PersonalVoiceClient(engine: engine, keys: FixtureProfileKeys())
        let frames = try Self.frames()
        func page(_ name: String) throws -> VoiceCatalogPage {
            let response = try #require(frames[name]?["response"])
            let reply = try #require(response["reply"] as? NSDictionary)
            let json = try #require(reply["personal_voice_catalog"])
            return try JSONDecoder().decode(VoiceCatalogPage.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let first = try page("catalog_page")
        let last = try page("catalog_last")
        let changed = VoiceCatalogPage(revision: String(repeating: "c", count: 64), rows: last.rows,
                                       next_cursor: nil, can_create_key: nil)
        await engine.voices.enqueue([first, changed, first, last])
        let snapshot = try await client.catalog()
        #expect(snapshot.rows.map(\.name) == ["晨光", "Evening"])
        #expect(!String(reflecting: snapshot).contains("晨光"))
        let duplicate = VoiceCatalogPage(revision: first.revision, rows: first.rows, next_cursor: nil, can_create_key: nil)
        let stuck = VoiceCatalogPage(revision: first.revision, rows: first.rows,
                                     next_cursor: .init(revision: first.revision, offset: 0), can_create_key: nil)
        for pages in [[first, duplicate], [stuck]] {
            await engine.voices.enqueue(pages)
            await #expect(throws: EngineTransportError.personalVoiceFailed(code: "catalog_unreadable")) {
                try await client.catalog()
            }
        }
        let voice = try #require(first.rows.first)
        await #expect(throws: EngineTransportError.personalVoiceFailed(code: "name_too_long")) {
            try await client.rename(voice, input: String(repeating: "声", count: 22000), expected: first.revision)
        }
    }

    /// [TC-MAC-725]
    @Test(arguments: [nil, false, true] as [Bool?])
    func extraction_missingKey_requiresFreshStore(_ hint: Bool?) async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let file = try ManagedRecording(root: root, id: "fresh")
        try Data([1]).write(to: file.file)
        let engine = FakeEngineClient()
        let client = PersonalVoiceClient(engine: engine, keys: FixtureProfileKeys(available: false), profileRoot: root)
        await engine.voices.enqueue([.init(revision: String(repeating: "f", count: 64), rows: [],
                                           next_cursor: nil, can_create_key: hint)])
        if hint == true {
            let saved = try await client.extractProfile(taskID: "fresh", consentConfirmed: true)
            #expect(saved.id == FakePersonalVoices.profile.id)
        } else {
            await #expect(throws: EngineTransportError.personalVoiceFailed(code: "invalid_key")) {
                try await client.extractProfile(taskID: "fresh", consentConfirmed: true)
            }
        }
        #expect(!FileManager.default.fileExists(atPath: file.file.path))
    }
}
