import Foundation
import Testing
@testable import SonloMacCore

@MainActor
struct VoiceTests {
    @Test func voiceGrammar() {
        let longest = "A" + String(repeating: "b", count: 63)
        #expect(GeminiVoice(longest) != nil)
        for bad in ["", "novel", "AA", "A1", "Ā", "A-b", "A/", "A\n", longest + "b"] {
            #expect(GeminiVoice(bad) == nil)
        }
    }

    @Test func voiceDirectoryFiltersPagesAndProtectsCredentials() async throws {
        var urls: [String] = []
        let catalog = GeminiVoiceCatalog { request in
            #expect(request.httpMethod == "GET")
            #expect(request.allHTTPHeaderFields?.count == 1)
            #expect(request.value(forHTTPHeaderField: "x-goog-api-key") == "fixture")
            urls.append(request.url?.absoluteString ?? "")
            if urls.count == 1 {
                return Data(#"""
                {"voices":[
                  {"type":"prebuilt","id":"novel","display_name":"Novel","gender":"female","pitch":"high"},
                  {"type":"custom","id":"private","display_name":"Private"},
                  {"type":"prebuilt","id":"us-test","display_name":"Test"},
                  {"type":"prebuilt","id":"bad-name","display_name":"Bad-name"},
                  {"type":"prebuilt","id":"other","display_name":"Different"}],
                 "next_page_token":"x&key=bad+#"}
                """#.utf8)
            }
            return Data(#"""
            {"voices":[{"type":"prebuilt","id":"novel","displayName":"Novel"},
                       {"type":"prebuilt","id":"alpha","displayName":"Alpha","gender":"male","pitch":"low"}]}
            """#.utf8)
        }
        let entries = try await catalog.fetch(key: "fixture")
        #expect(entries.map { $0.voice.name } == ["Alpha", "Novel"])
        #expect(entries.map(\.hint) == ["男声 · 低音", "女声 · 高音"])
        let base = "https://generativelanguage.googleapis.com/v1beta/voices?type=prebuilt&language_code=en-US&page_size=1000"
        #expect(urls == [base, base + "&page_token=x%26key%3Dbad%2B%23"])
        let loop = GeminiVoiceCatalog { _ in Data(#"{"voices":[],"nextPageToken":"same"}"#.utf8) }
        await #expect(throws: (any Error).self) { try await loop.fetch(key: "fixture") }
    }

    @Test func voicePreviewStopsRecoversAndIgnoresStaleResults() async throws {
        let a = try #require(GeminiVoice("Alpha"))
        let b = try #require(GeminiVoice("Beta"))
        var pending: CheckedContinuation<Data, Never>?
        var playing = false
        var completions: [@MainActor (Bool) -> Void] = []
        var attempts = 0
        let preview = VoicePreviewController(request: { request in
            #expect(request.allHTTPHeaderFields?.isEmpty != false)
            #expect(request.httpMethod == "GET")
            let base = "https://www.gstatic.com/aistudio/voices/samples/"
            if request.url?.absoluteString == base + "Alpha.wav" {
                return await withCheckedContinuation { pending = $0 }
            }
            #expect(request.url?.absoluteString == base + "Beta.wav")
            attempts += 1
            if attempts == 2 { throw URLError(.notConnectedToInternet) }
            return Data([2])
        }, play: { data, completion in
            #expect(!playing)
            #expect(data == Data([2]))
            playing = true
            completions.append(completion)
            return { playing = false }
        })
        let stale = Task { await preview.toggle(a) }
        for _ in 0..<100 where pending == nil { await Task.yield() }
        let download = try #require(pending)
        await preview.toggle(b)
        download.resume(returning: Data([1]))
        await stale.value
        #expect(preview.active == b && playing)
        await preview.toggle(b)
        #expect(!playing && preview.active == nil)
        await preview.toggle(b)
        #expect(preview.failed && !playing)
        await preview.toggle(b)
        #expect(!preview.failed && playing)
        completions.first?(true)
        #expect(preview.active == b)
        completions.last?(true)
        #expect(preview.active == nil)
        playing = false
        await preview.toggle(b)
        preview.stop()
        #expect(!playing && preview.active == nil)
    }
}
