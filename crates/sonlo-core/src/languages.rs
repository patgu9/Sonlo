//! BCP-47 target language registry for Sonlo AI live speech translation (70+ spoken languages, F2-AC2).

/// Canonical list of BCP-47 language codes supported by Sonlo AI live speech translation.
pub const SUPPORTED_LANGUAGES: &[(&str, &str)] = &[
    ("af", "Afrikaans"),
    ("am", "Amharic"),
    ("ar", "Arabic"),
    ("ar-EG", "Arabic (Egypt)"),
    ("ar-SA", "Arabic (Saudi Arabia)"),
    ("as", "Assamese"),
    ("az", "Azerbaijani"),
    ("be", "Belarusian"),
    ("bg", "Bulgarian"),
    ("bn", "Bengali"),
    ("bs", "Bosnian"),
    ("ca", "Catalan"),
    ("cs", "Czech"),
    ("cy", "Welsh"),
    ("da", "Danish"),
    ("de", "German"),
    ("el", "Greek"),
    ("en", "English"),
    ("en-AU", "English (Australia)"),
    ("en-GB", "English (United Kingdom)"),
    ("en-IN", "English (India)"),
    ("en-US", "English (United States)"),
    ("es", "Spanish"),
    ("es-ES", "Spanish (Spain)"),
    ("es-MX", "Spanish (Mexico)"),
    ("es-US", "Spanish (United States)"),
    ("et", "Estonian"),
    ("eu", "Basque"),
    ("fa", "Persian"),
    ("fi", "Finnish"),
    ("fil", "Filipino"),
    ("fr", "French"),
    ("fr-CA", "French (Canada)"),
    ("fr-FR", "French (France)"),
    ("gl", "Galician"),
    ("gu", "Gujarati"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hr", "Croatian"),
    ("hu", "Hungarian"),
    ("hy", "Armenian"),
    ("id", "Indonesian"),
    ("is", "Icelandic"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("jv", "Javanese"),
    ("ka", "Georgian"),
    ("kk", "Kazakh"),
    ("km", "Khmer"),
    ("kn", "Kannada"),
    ("ko", "Korean"),
    ("lo", "Lao"),
    ("lt", "Lithuanian"),
    ("lv", "Latvian"),
    ("mk", "Macedonian"),
    ("ml", "Malayalam"),
    ("mn", "Mongolian"),
    ("mr", "Marathi"),
    ("ms", "Malay"),
    ("my", "Burmese"),
    ("ne", "Nepali"),
    ("nl", "Dutch"),
    ("no", "Norwegian"),
    ("or", "Odia"),
    ("pa", "Punjabi"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("pt-PT", "Portuguese (Portugal)"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("si", "Sinhala"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("sq", "Albanian"),
    ("sr", "Serbian"),
    ("sv", "Swedish"),
    ("sw", "Swahili"),
    ("ta", "Tamil"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("uz", "Uzbek"),
    ("vi", "Vietnamese"),
    ("yue", "Cantonese"),
    ("zh", "Chinese"),
    ("zh-CN", "Chinese (Simplified)"),
    ("zh-HK", "Chinese (Hong Kong)"),
    ("zh-TW", "Chinese (Traditional)"),
    ("zu", "Zulu"),
];

/// Returns true if `code` matches a supported BCP-47 language code (case-insensitive).
pub fn is_supported_language(code: &str) -> bool {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return false;
    }
    SUPPORTED_LANGUAGES
        .iter()
        .any(|(c, _)| c.eq_ignore_ascii_case(trimmed))
}

/// Normalizes a supported BCP-47 code to its canonical casing.
pub fn normalize_language_code(code: &str) -> Option<&'static str> {
    let trimmed = code.trim();
    SUPPORTED_LANGUAGES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(trimmed))
        .map(|(c, _)| *c)
}

/// Returns the display name of a supported BCP-47 language code.
pub fn language_display_name(code: &str) -> Option<&'static str> {
    let trimmed = code.trim();
    SUPPORTED_LANGUAGES
        .iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(trimmed))
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-CORE-033] Language names follow the same lookup rules as canonical codes.
    #[test]
    fn language_display_name_padded_mixed_case_returns_registered_name() {
        assert_eq!(
            language_display_name("  eN-gB\t"),
            Some("English (United Kingdom)")
        );
        assert_eq!(language_display_name("ZH-cn"), Some("Chinese (Simplified)"));
        assert_eq!(language_display_name("  "), None);
        assert_eq!(language_display_name("xx-YY"), None);
    }

    /// [TC-CORE-024] [F2-AC2]
    #[test]
    fn supported_languages_has_at_least_70_entries_and_normalizes_case_and_whitespace() {
        assert!(
            SUPPORTED_LANGUAGES.len() >= 70,
            "expected >= 70 supported languages, got {}",
            SUPPORTED_LANGUAGES.len()
        );
        assert!(is_supported_language("en"));
        assert!(is_supported_language("  ZH-cn  "));
        assert_eq!(normalize_language_code("zh-cn"), Some("zh-CN"));
        assert_eq!(normalize_language_code("  EN-us "), Some("en-US"));
        assert_eq!(normalize_language_code("JA"), Some("ja"));

        assert!(!is_supported_language(""));
        assert!(!is_supported_language("   "));
        assert!(!is_supported_language("xx-YY"));
        assert_eq!(normalize_language_code("invalid-xx"), None);
    }
}
