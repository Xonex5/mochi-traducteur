//! The language a text is in, from fastText's model for 176 languages, the one
//! Firefox uses too. It's sure of a sentence and guesses at a word or two.

use std::collections::HashMap;

use fasttext::FastText;

use crate::languages;

const MODEL: &[u8] = include_bytes!("../models/lid.176.ftz");
/// More than enough to tell.
const ENOUGH: usize = 2000;
/// How many times likelier one of the user's two languages is. On 100 sentences
/// in each of 57 languages, this finds the user's own in 91 of 100 instead of
/// 86, and the others in 84 instead of 85.
const THEIRS: f32 = 3.0;
/// How sure it must be of a language Firefox doesn't have to say so.
const SURE: f32 = 0.6;
/// Characters that only one of the two ways to write Chinese has, by pairs.
const CHINESE: &str = "们們个個来來这這时時会會说說为為国國学學对對开開关關问問题題经經过過还還应應该該实實际際点點没沒两兩从從将將与與东東车車马馬书書长長门門见見风風电電话話语語";

/// The code of the language `text` is in. `theirs` are the user's two, the
/// second for a text that says nothing about its language.
pub fn language(text: &str, theirs: [&str; 2]) -> Result<&'static str, String> {
    let model = FastText::load(&mut &MODEL[..])
        .map_err(|error| format!("the language model can't be read: {error}"))?;
    // It knows words by their case too, so capitals alone would hide them.
    let text: String = text
        .chars()
        .take(ENOUGH)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let mut scores: HashMap<String, f32> = HashMap::new();
    for form in [&text, &text.to_lowercase()] {
        for guess in model.predict(form, usize::MAX, 0.0) {
            let code = guess.label.trim_start_matches("__label__");
            *scores.entry(near(code).to_owned()).or_default() += guess.prob / 2.0;
        }
    }
    let foreign = scores
        .iter()
        .find(|(code, score)| **score > SURE && languages::known(code).is_none());
    if let Some((code, _)) = foreign {
        return Err(format!(
            "this text looks like a language Firefox has no model for ({code}): if it isn't, \
             set the one it's in on the page"
        ));
    }
    let theirs = theirs.map(|code| languages::known(code).unwrap_or("en"));
    let bases = theirs.map(languages::base);
    let found = scores
        .iter()
        .filter_map(|(code, score)| {
            let weight = if bases.contains(code) { THEIRS } else { 1.0 };
            Some((languages::known(code)?, score * weight))
        })
        .max_by(|(_, one), (_, other)| one.total_cmp(other))
        .map_or(theirs[1], |(code, _)| code);
    Ok(if found == "zh-hans" {
        chinese(&text, theirs)
    } else {
        found
    })
}

/// The language with a model for one that is close to it.
fn near(code: &str) -> &str {
    match code {
        "arz" => "ar",
        "ast" => "es",
        "azb" | "mzn" => "fa",
        "nn" | "no" => "nb",
        "pnb" => "ur",
        "sh" => "sr",
        "wuu" | "yue" => "zh",
        code => code,
    }
}

/// Which of the two ways to write Chinese `text` is in.
fn chinese(text: &str, theirs: [&'static str; 2]) -> &'static str {
    let (mut simplified, mut traditional) = (0, 0);
    for c in text.chars() {
        match CHINESE.chars().position(|known| known == c) {
            Some(place) if place % 2 == 0 => simplified += 1,
            Some(_) => traditional += 1,
            None => {}
        }
    }
    match simplified.cmp(&traditional) {
        std::cmp::Ordering::Greater => "zh-hans",
        std::cmp::Ordering::Less => "zh-hant",
        std::cmp::Ordering::Equal => theirs
            .into_iter()
            .find(|code| code.starts_with("zh"))
            .unwrap_or("zh-hans"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_told_apart() {
        let found = |text| language(text, ["fr", "en"]).unwrap();
        assert_eq!(found("Die Besprechung fällt morgen aus."), "de");
        assert_eq!(found("¿Dónde está la estación?"), "es");
        assert_eq!(found("Salut, tu viens ce soir ?"), "fr");
        assert_eq!(found("BONJOUR LE MONDE"), "fr");
        assert_eq!(found("The meeting was moved\nto Thursday"), "en");
        assert_eq!(found("明日の会議は中止になりました。"), "ja");
        assert_eq!(found("这个问题还没有解决。"), "zh-hans");
        assert_eq!(found("這個問題還沒有解決。"), "zh-hant");
        // Nothing to go by.
        assert_eq!(found("12:30"), "en");
    }

    #[test]
    fn a_language_without_a_model_is_said() {
        let refused = language("Mi estas tre feliĉa hodiaŭ", ["fr", "en"]);
        assert!(refused.unwrap_err().contains("(eo)"));
    }
}
