import Foundation

public struct SupportedLanguage: Equatable, Hashable, Identifiable, Sendable {
    public let code: String
    public let englishName: String
    public let chineseName: String?

    public var id: String { code }

    public var menuDisplayTitle: String {
        ""
    }

    public init(code: String, englishName: String, chineseName: String? = nil) {
        self.code = code
        self.englishName = englishName
        self.chineseName = chineseName
    }
}

public enum LanguageCatalog {
    public static let defaultCode: String = "en"
    public static let quickMenuCodes: [String] = []
    public static let all: [SupportedLanguage] = []

    public static func normalize(_ code: String) -> String? {
        nil
    }

    public static func language(for code: String) -> SupportedLanguage? {
        nil
    }

    public static func displayName(for code: String) -> String {
        code
    }
}
