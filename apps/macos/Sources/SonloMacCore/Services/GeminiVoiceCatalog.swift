import Foundation

public struct GeminiVoice: Hashable, Sendable {
    public let name: String

    public init?(_ name: String) {
        let bytes = name.utf8
        guard bytes.count <= 64, let first = bytes.first, (65...90).contains(first),
              bytes.dropFirst().allSatisfy({ (97...122).contains($0) }) else { return nil }
        self.name = name
    }
}

struct VoiceEntry: Equatable {
    let voice: GeminiVoice
    let hint: String
}

enum VoiceCatalogError: Error {
    case missingKey, unavailable
}

typealias VoiceRequest = @MainActor (URLRequest) async throws -> Data

private final class RejectVoiceRedirects: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }
}

enum VoiceDownload {
    static func fetch(_ request: URLRequest) async throws -> Data {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForResource = 20
        let session = URLSession(configuration: config, delegate: RejectVoiceRedirects(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let (data, response) = try await session.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw VoiceCatalogError.unavailable }
        return data
    }
}

@MainActor
struct GeminiVoiceCatalog {
    private struct Page: Decodable {
        let voices: [Record]?
        let nextPageToken: String?
    }

    private nonisolated static let styleHints: [String: String] = [
        "Aoede": "轻快自然",
        "Charon": "沉稳低沉",
        "Fenrir": "浑厚有力",
        "Kore": "清晰干练",
        "Leda": "温和自然",
        "Orus": "稳重清晰",
        "Puck": "明快活泼",
        "Sulafat": "温暖柔和",
        "Zephyr": "明亮清脆"
    ]

    private struct Record: Decodable {
        let id, type, displayName, languageCode, gender, pitch, style: String?

        var entry: VoiceEntry? {
            guard type == "prebuilt", languageCode == nil || languageCode == "en-US",
                  let displayName, let voice = GeminiVoice(displayName),
                  displayName.lowercased() == id else { return nil }
            let genderLabel = ["male": "男声", "female": "女声"][gender ?? ""]
            let pitchLabel = ["low": "低音", "medium": "中音", "high": "高音"][pitch ?? ""]
            let trimmedStyle = style?.trimmingCharacters(in: .whitespacesAndNewlines)
            let styleLabel = (trimmedStyle?.isEmpty == false ? trimmedStyle : nil)
                ?? GeminiVoiceCatalog.styleHints[displayName]
            return VoiceEntry(
                voice: voice,
                hint: [genderLabel, pitchLabel, styleLabel].compactMap { $0 }.joined(separator: " · ")
            )
        }
    }

    private let request: VoiceRequest

    init(request: @escaping VoiceRequest = VoiceDownload.fetch) {
        self.request = request
    }

    func fetch(key: String) async throws -> [VoiceEntry] {
        let base = "https://generativelanguage.googleapis.com/v1beta/voices?type=prebuilt&language_code=en-US&page_size=1000"
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        var seen = Set<String>()
        var entries = [GeminiVoice: VoiceEntry]()
        var url = base
        while true {
            try Task.checkCancellation()
            guard let endpoint = URL(string: url) else { throw VoiceCatalogError.unavailable }
            var query = URLRequest(url: endpoint)
            query.setValue(key, forHTTPHeaderField: "x-goog-api-key")
            let page = try decoder.decode(Page.self, from: await request(query))
            for entry in (page.voices ?? []).compactMap(\.entry) where entries[entry.voice] == nil {
                entries[entry.voice] = entry
            }
            guard let token = page.nextPageToken, !token.isEmpty else { break }
            guard seen.insert(token).inserted,
                  let encoded = token.addingPercentEncoding(withAllowedCharacters: .alphanumerics)
            else { throw VoiceCatalogError.unavailable }
            url = base + "&page_token=" + encoded
        }
        return entries.values.sorted { $0.voice.name < $1.voice.name }
    }
}
