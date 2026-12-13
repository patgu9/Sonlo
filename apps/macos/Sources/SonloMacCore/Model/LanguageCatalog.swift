import Foundation

public struct SupportedLanguage: Equatable, Hashable, Identifiable, Sendable {
    public let code: String
    public let englishName: String
    public let chineseName: String?

    public var id: String { code }

    public var shortDisplayName: String {
        chineseName ?? englishName
    }

    public var menuDisplayTitle: String {
        if let chineseName {
            return "\(chineseName) (\(code))"
        }
        return "\(englishName) (\(code))"
    }

    public var detailSubtitle: String {
        if chineseName != nil {
            return "\(englishName) · \(code)"
        }
        return code
    }

    public init(code: String, englishName: String, chineseName: String? = nil) {
        self.code = code
        self.englishName = englishName
        self.chineseName = chineseName
    }
}

public enum LanguageCatalog {
    public static let defaultCode: String = "en"

    public static let quickMenuCodes: [String] = [
        "en",
        "en-US",
        "zh-CN",
        "zh-TW",
        "yue",
        "ja",
        "ko",
        "fr",
        "de",
        "es",
        "it",
        "pt-BR",
        "ru",
    ]

    /// Canonical BCP-47 languages aligned with `crates/sonlo-core/src/languages.rs`.
    public static let all: [SupportedLanguage] = [
        SupportedLanguage(code: "af", englishName: "Afrikaans", chineseName: "南非荷兰语"),
        SupportedLanguage(code: "am", englishName: "Amharic", chineseName: "阿姆哈拉语"),
        SupportedLanguage(code: "ar", englishName: "Arabic", chineseName: "阿拉伯语"),
        SupportedLanguage(code: "ar-EG", englishName: "Arabic (Egypt)", chineseName: "阿拉伯语（埃及）"),
        SupportedLanguage(code: "ar-SA", englishName: "Arabic (Saudi Arabia)", chineseName: "阿拉伯语（沙特）"),
        SupportedLanguage(code: "as", englishName: "Assamese", chineseName: "阿萨姆语"),
        SupportedLanguage(code: "az", englishName: "Azerbaijani", chineseName: "阿塞拜疆语"),
        SupportedLanguage(code: "be", englishName: "Belarusian", chineseName: "白俄罗斯语"),
        SupportedLanguage(code: "bg", englishName: "Bulgarian", chineseName: "保加利亚语"),
        SupportedLanguage(code: "bn", englishName: "Bengali", chineseName: "孟加拉语"),
        SupportedLanguage(code: "bs", englishName: "Bosnian", chineseName: "波斯尼亚语"),
        SupportedLanguage(code: "ca", englishName: "Catalan", chineseName: "加泰罗尼亚语"),
        SupportedLanguage(code: "cs", englishName: "Czech", chineseName: "捷克语"),
        SupportedLanguage(code: "cy", englishName: "Welsh", chineseName: "威尔士语"),
        SupportedLanguage(code: "da", englishName: "Danish", chineseName: "丹麦语"),
        SupportedLanguage(code: "de", englishName: "German", chineseName: "德语"),
        SupportedLanguage(code: "el", englishName: "Greek", chineseName: "希腊语"),
        SupportedLanguage(code: "en", englishName: "English", chineseName: "英语"),
        SupportedLanguage(code: "en-AU", englishName: "English (Australia)", chineseName: "英语（澳大利亚）"),
        SupportedLanguage(code: "en-GB", englishName: "English (United Kingdom)", chineseName: "英语（英国）"),
        SupportedLanguage(code: "en-IN", englishName: "English (India)", chineseName: "英语（印度）"),
        SupportedLanguage(code: "en-US", englishName: "English (United States)", chineseName: "英语（美国）"),
        SupportedLanguage(code: "es", englishName: "Spanish", chineseName: "西班牙语"),
        SupportedLanguage(code: "es-ES", englishName: "Spanish (Spain)", chineseName: "西班牙语（西班牙）"),
        SupportedLanguage(code: "es-MX", englishName: "Spanish (Mexico)", chineseName: "西班牙语（墨西哥）"),
        SupportedLanguage(code: "es-US", englishName: "Spanish (United States)", chineseName: "西班牙语（美国）"),
        SupportedLanguage(code: "et", englishName: "Estonian", chineseName: "爱沙尼亚语"),
        SupportedLanguage(code: "eu", englishName: "Basque", chineseName: "巴斯克语"),
        SupportedLanguage(code: "fa", englishName: "Persian", chineseName: "波斯语"),
        SupportedLanguage(code: "fi", englishName: "Finnish", chineseName: "芬兰语"),
        SupportedLanguage(code: "fil", englishName: "Filipino", chineseName: "菲律宾语"),
        SupportedLanguage(code: "fr", englishName: "French", chineseName: "法语"),
        SupportedLanguage(code: "fr-CA", englishName: "French (Canada)", chineseName: "法语（加拿大）"),
        SupportedLanguage(code: "fr-FR", englishName: "French (France)", chineseName: "法语（法国）"),
        SupportedLanguage(code: "gl", englishName: "Galician", chineseName: "加利西亚语"),
        SupportedLanguage(code: "gu", englishName: "Gujarati", chineseName: "古吉拉特语"),
        SupportedLanguage(code: "he", englishName: "Hebrew", chineseName: "希伯来语"),
        SupportedLanguage(code: "hi", englishName: "Hindi", chineseName: "印地语"),
        SupportedLanguage(code: "hr", englishName: "Croatian", chineseName: "克罗地亚语"),
        SupportedLanguage(code: "hu", englishName: "Hungarian", chineseName: "匈牙利语"),
        SupportedLanguage(code: "hy", englishName: "Armenian", chineseName: "亚美尼亚语"),
        SupportedLanguage(code: "id", englishName: "Indonesian", chineseName: "印度尼西亚语"),
        SupportedLanguage(code: "is", englishName: "Icelandic", chineseName: "冰岛语"),
        SupportedLanguage(code: "it", englishName: "Italian", chineseName: "意大利语"),
        SupportedLanguage(code: "ja", englishName: "Japanese", chineseName: "日语"),
        SupportedLanguage(code: "jv", englishName: "Javanese", chineseName: "爪哇语"),
        SupportedLanguage(code: "ka", englishName: "Georgian", chineseName: "格鲁吉亚语"),
        SupportedLanguage(code: "kk", englishName: "Kazakh", chineseName: "哈萨克语"),
        SupportedLanguage(code: "km", englishName: "Khmer", chineseName: "高棉语"),
        SupportedLanguage(code: "kn", englishName: "Kannada", chineseName: "卡纳达语"),
        SupportedLanguage(code: "ko", englishName: "Korean", chineseName: "韩语"),
        SupportedLanguage(code: "lo", englishName: "Lao", chineseName: "老挝语"),
        SupportedLanguage(code: "lt", englishName: "Lithuanian", chineseName: "立陶宛语"),
        SupportedLanguage(code: "lv", englishName: "Latvian", chineseName: "拉脱维亚语"),
        SupportedLanguage(code: "mk", englishName: "Macedonian", chineseName: "马其顿语"),
        SupportedLanguage(code: "ml", englishName: "Malayalam", chineseName: "马拉雅拉姆语"),
        SupportedLanguage(code: "mn", englishName: "Mongolian", chineseName: "蒙古语"),
        SupportedLanguage(code: "mr", englishName: "Marathi", chineseName: "马拉地语"),
        SupportedLanguage(code: "ms", englishName: "Malay", chineseName: "马来语"),
        SupportedLanguage(code: "my", englishName: "Burmese", chineseName: "缅甸语"),
        SupportedLanguage(code: "ne", englishName: "Nepali", chineseName: "尼泊尔语"),
        SupportedLanguage(code: "nl", englishName: "Dutch", chineseName: "荷兰语"),
        SupportedLanguage(code: "no", englishName: "Norwegian", chineseName: "挪威语"),
        SupportedLanguage(code: "or", englishName: "Odia", chineseName: "奥里亚语"),
        SupportedLanguage(code: "pa", englishName: "Punjabi", chineseName: "旁遮普语"),
        SupportedLanguage(code: "pl", englishName: "Polish", chineseName: "波兰语"),
        SupportedLanguage(code: "pt", englishName: "Portuguese", chineseName: "葡萄牙语"),
        SupportedLanguage(code: "pt-BR", englishName: "Portuguese (Brazil)", chineseName: "葡萄牙语（巴西）"),
        SupportedLanguage(code: "pt-PT", englishName: "Portuguese (Portugal)", chineseName: "葡萄牙语（葡萄牙）"),
        SupportedLanguage(code: "ro", englishName: "Romanian", chineseName: "罗马尼亚语"),
        SupportedLanguage(code: "ru", englishName: "Russian", chineseName: "俄语"),
        SupportedLanguage(code: "si", englishName: "Sinhala", chineseName: "僧伽罗语"),
        SupportedLanguage(code: "sk", englishName: "Slovak", chineseName: "斯洛伐克语"),
        SupportedLanguage(code: "sl", englishName: "Slovenian", chineseName: "斯洛文尼亚语"),
        SupportedLanguage(code: "sq", englishName: "Albanian", chineseName: "阿尔巴尼亚语"),
        SupportedLanguage(code: "sr", englishName: "Serbian", chineseName: "塞尔维亚语"),
        SupportedLanguage(code: "sv", englishName: "Swedish", chineseName: "瑞典语"),
        SupportedLanguage(code: "sw", englishName: "Swahili", chineseName: "斯瓦希里语"),
        SupportedLanguage(code: "ta", englishName: "Tamil", chineseName: "泰米尔语"),
        SupportedLanguage(code: "te", englishName: "Telugu", chineseName: "泰卢固语"),
        SupportedLanguage(code: "th", englishName: "Thai", chineseName: "泰语"),
        SupportedLanguage(code: "tr", englishName: "Turkish", chineseName: "土耳其语"),
        SupportedLanguage(code: "uk", englishName: "Ukrainian", chineseName: "乌克兰语"),
        SupportedLanguage(code: "ur", englishName: "Urdu", chineseName: "乌尔都语"),
        SupportedLanguage(code: "uz", englishName: "Uzbek", chineseName: "乌兹别克语"),
        SupportedLanguage(code: "vi", englishName: "Vietnamese", chineseName: "越南语"),
        SupportedLanguage(code: "yue", englishName: "Cantonese", chineseName: "粤语"),
        SupportedLanguage(code: "zh", englishName: "Chinese", chineseName: "中文"),
        SupportedLanguage(code: "zh-CN", englishName: "Chinese (Simplified)", chineseName: "简体中文"),
        SupportedLanguage(code: "zh-HK", englishName: "Chinese (Hong Kong)", chineseName: "繁体中文（香港）"),
        SupportedLanguage(code: "zh-TW", englishName: "Chinese (Traditional)", chineseName: "繁体中文（台湾）"),
        SupportedLanguage(code: "zu", englishName: "Zulu", chineseName: "祖鲁语"),
    ]

    public static var quickMenuLanguages: [SupportedLanguage] {
        quickMenuCodes.compactMap { language(for: $0) }
    }

    public static func normalize(_ code: String) -> String? {
        let trimmed = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        return all.first { $0.code.caseInsensitiveCompare(trimmed) == .orderedSame }?.code
    }

    public static func language(for code: String) -> SupportedLanguage? {
        guard let normalized = normalize(code) else { return nil }
        return all.first { $0.code == normalized }
    }

    public static func shortDisplayName(for code: String) -> String {
        language(for: code)?.shortDisplayName ?? code
    }

    public static func displayName(for code: String) -> String {
        language(for: code)?.menuDisplayTitle ?? code
    }
}
