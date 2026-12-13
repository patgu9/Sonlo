import Testing
@testable import SonloMacCore

@Suite("Language Catalog")
struct LanguageCatalogTests {
    @Test func catalogMatchesCoreSupportedLanguagesAndNormalizes() {
        #expect(LanguageCatalog.defaultCode == "en")
        #expect(LanguageCatalog.all.count >= 70)
        #expect(LanguageCatalog.quickMenuCodes.contains("en"))
        #expect(LanguageCatalog.quickMenuCodes.contains("zh-CN"))
        #expect(LanguageCatalog.quickMenuCodes.contains("ja"))

        #expect(LanguageCatalog.normalize("  zh-cn ") == "zh-CN")
        #expect(LanguageCatalog.normalize("EN-gb") == "en-GB")
        #expect(LanguageCatalog.normalize("ja") == "ja")
        #expect(LanguageCatalog.normalize("yue") == "yue")
        #expect(LanguageCatalog.normalize("") == nil)
        #expect(LanguageCatalog.normalize("xx-YY") == nil)

        #expect(LanguageCatalog.language(for: "en")?.englishName == "English")
        #expect(LanguageCatalog.language(for: "zh-CN")?.englishName == "Chinese (Simplified)")
    }
}
