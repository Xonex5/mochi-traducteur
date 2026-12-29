//! The languages to translate into.

/// A code, and the language. The code is DeepL's in small letters.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("ar", "Arabic"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("zh-hans", "Chinese (simplified)"),
    ("zh-hant", "Chinese (traditional)"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en-us", "English (American)"),
    ("en-gb", "English (British)"),
    ("et", "Estonian"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("de", "German"),
    ("el", "Greek"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("nb", "Norwegian"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt-br", "Portuguese (Brazilian)"),
    ("pt-pt", "Portuguese (European)"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sr", "Serbian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("vi", "Vietnamese"),
];

/// The code in the table for one typed or read from a file, in any case. A
/// language with variants takes its most common one: `en` is `en-us`.
pub fn known(code: &str) -> Option<&'static str> {
    let code = code.trim().to_lowercase().replace('_', "-");
    let code = match code.as_str() {
        "en" => "en-us",
        "pt" => "pt-br",
        "zh" | "zh-cn" => "zh-hans",
        "zh-tw" => "zh-hant",
        "no" | "nn" => "nb",
        code => code,
    };
    LANGUAGES
        .iter()
        .map(|(known, _)| *known)
        .find(|known| *known == code)
}

pub fn title(code: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or("", |(_, title)| title)
}

/// A language whatever its variant, as text is written in: `en` for `en-US`.
pub fn base(code: &str) -> String {
    let code = code.trim().to_lowercase();
    match code.split(['-', '_']).next().unwrap_or_default() {
        "no" | "nn" => "nb".to_owned(),
        base => base.to_owned(),
    }
}

/// The name of the language a text is in: `English` for `EN`. One the table
/// doesn't have shows its code.
pub fn spoken(code: &str) -> String {
    let base = base(code);
    known(&base).map_or_else(
        || code.to_uppercase(),
        |known| {
            let title = title(known);
            title.split(" (").next().unwrap_or(title).to_owned()
        },
    )
}

/// The user's language, from the locale, and the one for text already in it.
pub fn from_locale() -> (&'static str, &'static str) {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default();
    pair(&locale)
}

fn pair(locale: &str) -> (&'static str, &'static str) {
    let name = locale.split(['.', '@']).next().unwrap_or_default();
    let into = known(name)
        .or_else(|| known(&base(name)))
        .unwrap_or("en-us");
    let other = if base(into) == "en" { "fr" } else { "en-us" };
    (into, other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_come_in_any_case_and_with_or_without_a_variant() {
        assert_eq!(known("FR"), Some("fr"));
        assert_eq!(known("en"), Some("en-us"));
        assert_eq!(known("pt_PT"), Some("pt-pt"));
        assert_eq!(known("xx"), None);
        assert_eq!(base("PT-BR"), "pt");
        assert_eq!(base("no"), base("NB"));
        assert_eq!(spoken("EN"), "English");
        assert_eq!(spoken("zh"), "Chinese");
        assert_eq!(spoken("eu"), "EU");
    }

    #[test]
    fn the_locale_gives_the_two_languages() {
        assert_eq!(pair("fr_CH.UTF-8"), ("fr", "en-us"));
        assert_eq!(pair("en_GB.UTF-8"), ("en-gb", "fr"));
        assert_eq!(pair("C.UTF-8"), ("en-us", "fr"));
    }
}
