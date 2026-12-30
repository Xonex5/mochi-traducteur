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

/// What each one is called in itself.
const OWN: &[(&str, &str)] = &[
    ("af", "Afrikaans"),
    ("sq", "shqip"),
    ("ar", "العربية"),
    ("az", "azərbaycan"),
    ("bn", "বাংলা"),
    ("eu", "euskara"),
    ("be", "беларуская"),
    ("bs", "bosanski"),
    ("bg", "български"),
    ("ca", "català"),
    ("zh-hans", "简体中文"),
    ("zh-hant", "繁體中文"),
    ("hr", "hrvatski"),
    ("cs", "čeština"),
    ("da", "dansk"),
    ("nl", "Nederlands"),
    ("en", "English"),
    ("et", "eesti"),
    ("tl", "Filipino"),
    ("fi", "suomi"),
    ("fr", "français"),
    ("gl", "galego"),
    ("de", "Deutsch"),
    ("el", "Ελληνικά"),
    ("gu", "ગુજરાતી"),
    ("he", "עברית"),
    ("hi", "हिन्दी"),
    ("hu", "magyar"),
    ("is", "íslenska"),
    ("id", "Bahasa Indonesia"),
    ("it", "italiano"),
    ("ja", "日本語"),
    ("kn", "ಕನ್ನಡ"),
    ("ko", "한국어"),
    ("lv", "latviešu"),
    ("lt", "lietuvių"),
    ("ms", "Bahasa Melayu"),
    ("ml", "മലയാളം"),
    ("mr", "मराठी"),
    ("nb", "norsk bokmål"),
    ("fa", "فارسی"),
    ("pl", "polski"),
    ("pt", "português"),
    ("ro", "română"),
    ("ru", "русский"),
    ("sr", "српски"),
    ("sk", "slovenčina"),
    ("sl", "slovenščina"),
    ("es", "español"),
    ("sv", "svenska"),
    ("ta", "தமிழ்"),
    ("te", "తెలుగు"),
    ("th", "ไทย"),
    ("tr", "Türkçe"),
    ("uk", "українська"),
    ("ur", "اردو"),
    ("ug", "ئۇيغۇرچە"),
    ("vi", "Tiếng Việt"),
];

/// The first choice for the language of a text, as a code and a title.
pub const DETECT: (&str, &str) = ("detect", "Detect it");

/// The languages for what is typed in the search, in English, in the language
/// itself or as a code: the one it names, then those that start with it, then
/// those that have it inside. Nothing typed gives them all. `detects` adds
/// [`DETECT`].
pub fn search(typed: &str, detects: bool) -> Vec<(&'static str, &'static str)> {
    let typed = plain(typed.trim());
    let rank = |(code, title): &(&'static str, &'static str)| {
        let names = [plain(code), plain(title), plain(own(code))];
        if names.contains(&typed) {
            Some(0)
        } else if names.iter().any(|name| name.starts_with(&typed)) {
            Some(1)
        } else {
            names.iter().any(|name| name.contains(&typed)).then_some(2)
        }
    };
    let all = detects.then_some(DETECT).into_iter();
    let mut found: Vec<_> = all
        .chain(LANGUAGES.iter().copied())
        .filter_map(|language| Some((rank(&language)?, language)))
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, language)| language).collect()
}

fn own(code: &str) -> &'static str {
    OWN.iter()
        .find(|(known, _)| *known == code)
        .map_or("", |(_, own)| own)
}

/// Letters with an accent, by the one they are without it.
const ACCENTS: &[(char, &str)] = &[
    ('a', "àáâãäåāăąảạấầẩẫậắằẳẵặ"),
    ('c', "çćĉċč"),
    ('d', "ď"),
    ('e', "èéêëēĕėęěẻẽẹếềểễệə"),
    ('g', "ĝğġģ"),
    ('h', "ĥ"),
    ('i', "ìíîïĩīĭįỉị"),
    ('j', "ĵ"),
    ('k', "ķ"),
    ('l', "ĺļľ"),
    ('n', "ñńņň"),
    ('o', "òóôõöōŏőỏọốồổỗộơớờởỡợ"),
    ('r', "ŕŗř"),
    ('s', "śŝşšș"),
    ('t', "ţťț"),
    ('u', "ùúûüũūŭůűųủụưứừửữự"),
    ('w', "ŵ"),
    ('y', "ýÿŷỳỷỹỵ"),
    ('z', "źżž"),
    ('α', "ά"),
    ('ε', "έ"),
    ('η', "ή"),
    ('ι', "ίϊΐ"),
    ('ο', "ό"),
    ('υ', "ύϋΰ"),
    ('ω', "ώ"),
    ('е', "ѐё"),
    ('и', "ѝй"),
    ('і', "ї"),
    ('у', "ў"),
];

/// Without capitals and accents, so "francais" finds "français".
fn plain(name: &str) -> String {
    let bare = |c: char| {
        let known = ACCENTS.iter().find(|(_, accented)| accented.contains(c));
        known.map_or(c, |(bare, _)| *bare)
    };
    let name = name.to_lowercase();
    // The filter is for an accent that comes on its own, after its letter.
    let letters = name
        .chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c));
    letters.map(bare).collect()
}

/// Whether a language is written from right to left.
pub fn right_to_left(code: &str) -> bool {
    matches!(base(code).as_str(), "ar" | "fa" | "he" | "ug" | "ur")
}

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

    /// The codes `search` finds, in order.
    fn found(typed: &str) -> Vec<&'static str> {
        search(typed, false).iter().map(|(code, _)| *code).collect()
    }

    #[test]
    fn every_language_is_found_by_its_name_its_own_name_and_its_code() {
        assert_eq!(OWN.len(), LANGUAGES.len());
        for ((code, title), (same, own)) in LANGUAGES.iter().zip(OWN) {
            assert_eq!(code, same);
            // The code of one can be inside the name of another.
            for typed in [*code, title, own, &own.to_uppercase()] {
                assert_eq!(found(typed)[0], *code, "{typed}");
            }
            // Without the accents, and with them as letters of their own.
            assert!(!plain(own).contains(|c| ACCENTS.iter().any(|(_, all)| all.contains(c))));
        }
        for (typed, code) in [
            ("Deutsch", "de"),
            ("francais", "fr"),
            ("FRANÇAIS", "fr"),
            ("franc\u{327}ais", "fr"),
            ("turkce", "tr"),
            ("tieng viet", "vi"),
            ("ελληνικα", "el"),
            ("украінська", "uk"),
            ("עברית", "he"),
            ("العربية", "ar"),
            ("日本", "ja"),
            ("简体", "zh-hans"),
            ("繁體", "zh-hant"),
            ("한국", "ko"),
            ("bahasa m", "ms"),
        ] {
            assert_eq!(found(typed)[0], code, "{typed}");
        }
    }

    #[test]
    fn the_one_named_comes_first_then_those_that_start_with_it() {
        // "Chinese" has it inside.
        assert_eq!(found("es")[..3], ["es", "et", "zh-hans"]);
        assert_eq!(found("nor"), ["nb"]);
        assert_eq!(found(" chinese "), ["zh-hans", "zh-hant"]);
        assert_eq!(found("klingon"), Vec::<&str>::new());
        assert_eq!(found("").len(), LANGUAGES.len());
        assert_eq!(search("", true)[0], DETECT);
        assert_eq!(search("det", true), [DETECT]);
        assert!(search("det", false).is_empty());
    }

    #[test]
    fn the_locale_gives_the_two_languages() {
        assert_eq!(pair("fr_CH.UTF-8"), ("fr", "en"));
        assert_eq!(pair("en_GB.UTF-8"), ("en", "fr"));
        assert_eq!(pair("C.UTF-8"), ("en", "fr"));
    }
}
