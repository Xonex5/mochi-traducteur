//! The languages to translate between: the ones Firefox has models for.

/// A code in small letters, and the language.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("af", "Afrikaans"),
    ("sq", "Albanian"),
    ("ar", "Arabic"),
    ("az", "Azerbaijani"),
    ("bn", "Bangla"),
    ("eu", "Basque"),
    ("be", "Belarusian"),
    ("bs", "Bosnian"),
    ("bg", "Bulgarian"),
    ("ca", "Catalan"),
    ("zh-hans", "Chinese (simplified)"),
    ("zh-hant", "Chinese (traditional)"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("et", "Estonian"),
    ("tl", "Filipino"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("gl", "Galician"),
    ("de", "German"),
    ("el", "Greek"),
    ("gu", "Gujarati"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("kn", "Kannada"),
    ("ko", "Korean"),
    ("lv", "Latvian"),
    ("lt", "Lithuanian"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mr", "Marathi"),
    ("nb", "Norwegian"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sr", "Serbian"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("es", "Spanish"),
    ("sv", "Swedish"),
    ("ta", "Tamil"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("tr", "Turkish"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("ug", "Uyghur"),
    ("vi", "Vietnamese"),
];

/// The code in the table for one typed or read from a file, in any case. A
/// variant the table doesn't have is its language: `en-US` is `en`.
pub fn known(code: &str) -> Option<&'static str> {
    let code = code.trim().to_lowercase().replace('_', "-");
    let find = |code: &str| {
        LANGUAGES
            .iter()
            .map(|(known, _)| *known)
            .find(|known| *known == code)
    };
    find(match code.as_str() {
        "zh-tw" | "zh-hk" | "zh-mo" => "zh-hant",
        code => code,
    })
    .or_else(|| {
        find(match code.split('-').next().unwrap_or_default() {
            "zh" => "zh-hans",
            "no" | "nn" => "nb",
            "fil" => "tl",
            base => base,
        })
    })
}

pub fn title(code: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or("", |(_, title)| title)
}

/// A language whatever its script: `zh` for `zh-hans`.
pub fn base(code: &str) -> String {
    let code = known(code).map_or_else(|| code.trim().to_lowercase(), str::to_owned);
    code.split('-').next().unwrap_or_default().to_owned()
}

/// The name of the language a text is in, without its script. One the table
/// doesn't have shows its code.
pub fn spoken(code: &str) -> String {
    known(code).map_or_else(
        || code.trim().to_uppercase(),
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
    let into = known(name).unwrap_or("en");
    let other = if into == "en" { "fr" } else { "en" };
    (into, other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_come_in_any_case_and_with_or_without_a_variant() {
        assert_eq!(known("FR"), Some("fr"));
        assert_eq!(known("en-us"), Some("en"));
        assert_eq!(known("pt_PT"), Some("pt"));
        assert_eq!(known("zh"), Some("zh-hans"));
        assert_eq!(known("zh_TW"), Some("zh-hant"));
        assert_eq!(known("xx"), None);
        assert_eq!(base("zh-Hant"), "zh");
        assert_eq!(base("no"), base("NB"));
        assert_eq!(spoken("EN"), "English");
        assert_eq!(spoken("zh-hant"), "Chinese");
        assert_eq!(spoken("cy"), "CY");
    }

    #[test]
    fn the_locale_gives_the_two_languages() {
        assert_eq!(pair("fr_CH.UTF-8"), ("fr", "en"));
        assert_eq!(pair("en_GB.UTF-8"), ("en", "fr"));
        assert_eq!(pair("C.UTF-8"), ("en", "fr"));
    }
}
