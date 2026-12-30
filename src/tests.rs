//! The plugin's conversation with mochid, played on the other end of a socket
//! pair, with shell scripts for curl, claude, wl-paste and wl-copy. Nothing
//! leaves the computer.

use std::path::{Path, PathBuf};

use mochi_sdk::protocol::plugin::{CompositorState, FromPlugin, ToPlugin};
use mochi_sdk::protocol::{decode, encode};
use mochi_sdk::{ArgValue, EndReason};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use super::*;

/// A folder removed at the end of the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("traducteur-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> &Self {
        std::fs::write(self.0.join(name), text).unwrap();
        self
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.0.join(name)).ok()
    }

    fn languages(&self, into: &str, other: &str) -> &Self {
        self.write(
            "traducteur.json",
            &json!({ "into": into, "other": other }).to_string(),
        )
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `script` run by sh with `dir` as `$0`, then the program's own arguments.
fn script(dir: &Path, script: &str) -> Vec<String> {
    let dir = dir.display().to_string();
    vec!["/bin/sh".into(), "-c".into(), script.into(), dir]
}

/// curl writes half a megabyte that isn't a model, then waits when there is a
/// `slow`, or has no network with `offline`. claude notes its text in `claude`.
fn stand_ins(dir: &Path) -> Programs {
    Programs {
        curl: script(
            dir,
            r#"if [ -e "$0/offline" ]; then echo 'curl: (6) Could not resolve host' >&2; exit 6; fi
            echo "$*" >> "$0/curl"
            while [ "$1" != -o ]; do shift; done
            head -c 500000 /dev/zero > "$2"
            if [ -e "$0/slow" ]; then sleep 1; echo late > "$0/late"; fi"#,
        ),
        claude: script(
            dir,
            r#"cat > "$0/claude"; printf '%s\n' "$*" >> "$0/prompt"
            if [ -e "$0/slow" ]; then sleep 1; echo late > "$0/late"; fi
            printf '<from>%s</from>\n<translation lang="x">Bonjour\nle monde</translation>\n' "$(cat "$0/heard" 2>/dev/null || echo en)""#,
        ),
        wl_paste: script(
            dir,
            r#"case $* in *--primary*) f=selected;; *) f=copied;; esac; cat "$0/$f" 2>/dev/null"#,
        ),
        wl_copy: script(dir, r#"cat > "$0/clipboard""#),
    }
}

/// The settings for the tests that need a translation: a model is too large to
/// keep one here.
fn claude() -> Value {
    json!({ "engine": "claude" })
}

struct Mochid {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
    next: u64,
    calls: Vec<(String, String, Vec<String>)>,
}

impl Mochid {
    async fn start(scratch: &Scratch, settings: Value) -> Self {
        let (mochid, plugin) = UnixStream::pair().unwrap();
        let (reader, writer) = mochid.into_split();
        let mut mochid = Self {
            lines: BufReader::new(reader).lines(),
            writer,
            next: 0,
            calls: Vec::new(),
        };
        mochid
            .send(&ToPlugin::Hello {
                api: mochi_sdk::API,
                version: "test".into(),
                module: "traducteur".into(),
                settings,
                data_dir: "/nonexistent".into(),
                session_dir: "/nonexistent".into(),
                compositor: CompositorState::default(),
            })
            .await;
        let programs = stand_ins(&scratch.0);
        let store = Store::new(scratch.0.clone());
        let models = scratch.0.join("models");
        tokio::spawn(async move {
            let ctx = ModuleCtx::over(plugin).await.unwrap();
            run(ctx, programs, store, models).await.unwrap();
        });
        assert!(matches!(mochid.read().await, FromPlugin::Hello { .. }));
        mochid
    }

    async fn send(&mut self, message: &ToPlugin) {
        self.writer
            .write_all(&encode(message).unwrap())
            .await
            .unwrap();
    }

    /// The next message, with the calls to other modules refused as if none
    /// were enabled.
    async fn read(&mut self) -> FromPlugin {
        loop {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
                .await
                .expect("a message");
            match decode(&line.unwrap().expect("the plugin still runs")).unwrap() {
                FromPlugin::Call {
                    id,
                    module,
                    action,
                    args,
                } => {
                    let error = Some(CallError::NotEnabled(module.clone()));
                    self.calls.push((module, action, args));
                    self.send(&ToPlugin::CallResult {
                        id,
                        error,
                        output: None,
                    })
                    .await;
                }
                message => return message,
            }
        }
    }

    async fn command(&mut self, action: &str, args: &[(&str, &str)]) -> u64 {
        self.next += 1;
        let command = ToPlugin::Command {
            id: self.next,
            action: action.into(),
            args: args
                .iter()
                .map(|(name, value)| ((*name).to_owned(), ArgValue::String((*value).into())))
                .collect(),
        };
        self.send(&command).await;
        self.next
    }

    /// Runs a command and waits for its answer.
    async fn ask(&mut self, action: &str, args: &[(&str, &str)]) -> Result<String, String> {
        let command = self.command(action, args).await;
        loop {
            if let FromPlugin::Reply { id, output, error } = self.read().await
                && id == command
            {
                return error.map_or(Ok(output.unwrap_or_default()), Err);
            }
        }
    }

    /// The next activity whose payload is the one wanted.
    async fn activity(&mut self, wanted: impl Fn(&Value) -> bool) -> (u64, Value) {
        loop {
            if let FromPlugin::Present { id, spec } = self.read().await {
                assert_eq!(spec.compact, "Result");
                if wanted(&spec.payload) {
                    return (id, spec.payload);
                }
            }
        }
    }

    /// What the island shows once it's done.
    async fn shown(&mut self) -> Value {
        self.activity(|payload| payload["working"] == false).await.1
    }

    async fn state(&mut self, wanted: impl Fn(&Value) -> bool) -> Value {
        loop {
            if let FromPlugin::PublishState { state } = self.read().await
                && wanted(&state)
            {
                return state;
            }
        }
    }
}

#[tokio::test]
async fn the_selection_is_translated_and_the_copy_button_copies_it() {
    let scratch = Scratch::new("selection");
    scratch
        .languages("fr", "en")
        .write("selected", " Hello\nworld\n");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    assert_eq!(mochid.ask("selection", &[]).await, Ok(String::new()));
    assert_eq!(
        mochid.shown().await,
        json!({
            "text": "Bonjour\nle monde", "lines": 2, "right_to_left": null,
            "from": "English", "into": "French", "engine": "with Claude", "working": false, "step": null, "copied": false,
        })
    );
    assert_eq!(
        scratch.read("claude").unwrap(),
        "<text>\nHello\nworld\n</text>\n\nTranslate this text into French."
    );
    let prompt = scratch.read("prompt").unwrap();
    assert!(prompt.contains("--safe-mode --tools  --no-session-persistence"));
    assert!(!prompt.contains("Hello"));

    assert_eq!(
        mochid.ask("copy", &[("place", "island")]).await,
        Ok(String::new())
    );
    assert_eq!(scratch.read("clipboard").unwrap(), "Bonjour\nle monde");
}

#[tokio::test]
async fn claude_is_asked_again_for_a_text_already_in_the_first_language() {
    let scratch = Scratch::new("claude");
    scratch.languages("fr", "en").write("heard", "fr");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    mochid.command("show", &[("text", "Bonjour")]).await;
    let shown = mochid.shown().await;
    assert_eq!(shown["from"], "French");
    assert_eq!(shown["into"], "English");
    let prompts = scratch.read("prompt").unwrap();
    let first = prompts.find("You translate texts into French,").unwrap();
    let second = prompts.find("You translate texts into English,").unwrap();
    assert!(first < second);
}

#[tokio::test]
async fn the_language_set_on_the_page_is_the_texts() {
    let scratch = Scratch::new("from");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    assert_eq!(
        mochid.ask("from", &[("language", "FR")]).await,
        Ok(String::new())
    );
    mochid.command("page", &[("text", "Chat")]).await;
    let state = mochid.state(|state| state["page"]["text"] != Value::Null);
    let state = state.await;
    assert_eq!(state["from_title"], "French");
    assert_eq!(state["page"]["from"], "French");
    assert_eq!(state["page"]["into"], "English");
    // Said by the user, so once is enough.
    assert_eq!(
        scratch.read("claude").unwrap(),
        "<text>\nChat\n</text>\n\nThis text is in French. Translate this text into English."
    );
    assert_eq!(
        scratch.read("prompt").unwrap().matches("-p --safe").count(),
        1
    );
    // A cleared page detects it again.
    mochid.command("page", &[]).await;
    let state = mochid.state(|state| state["page"]["source"] == "").await;
    assert_eq!(state["from"], "");
}

#[tokio::test]
async fn a_missing_model_is_downloaded_and_the_island_says_how_far_it_is() {
    let scratch = Scratch::new("download");
    scratch.languages("fr", "en").write("slow", "");
    let mut mochid = Mochid::start(&scratch, json!({})).await;
    let german = [("text", "Die Besprechung fällt morgen aus.")];
    mochid.command("show", &german).await;
    let (_, payload) = mochid
        .activity(|payload| {
            payload["step"]
                .as_str()
                .is_some_and(|step| step.contains(", 1 of"))
        })
        .await;
    assert_eq!(payload["step"], "Downloading German and French, 1 of 45 MB");
    assert_eq!(payload["working"], true);
    // What came isn't the model of the catalog.
    let shown = mochid.shown().await;
    let error = shown["error"].as_str().unwrap();
    assert!(
        error.starts_with("Can't download German and French: the file is damaged"),
        "{error}"
    );
    let folder = scratch.0.join("models/de-en");
    assert_eq!(folder.read_dir().unwrap().count(), 0);
    assert!(scratch.read("curl").unwrap().contains(" https://"));

    scratch.write("offline", "");
    assert_eq!(
        mochid.ask("text", &german).await,
        Err("can't download German and French: (6) Could not resolve host".into())
    );
    assert_eq!(scratch.read("claude"), None);
}

#[tokio::test]
async fn nothing_selected_and_too_much_say_so() {
    let scratch = Scratch::new("limits");
    let mut mochid = Mochid::start(&scratch, json!({ "max_characters": 500 })).await;
    mochid.command("selection", &[]).await;
    assert_eq!(mochid.shown().await["error"], "No text is selected");
    scratch.write("copied", &"é".repeat(501));
    mochid.command("clipboard", &[]).await;
    assert_eq!(
        mochid.shown().await["error"],
        "This text has 501 characters, more than the 500 allowed by max_characters"
    );
    assert_eq!(scratch.read("curl"), None);
}

#[tokio::test]
async fn the_two_languages_trade_places_and_are_kept() {
    let scratch = Scratch::new("languages");
    scratch.languages("fr", "en-us");
    let mut mochid = Mochid::start(&scratch, json!({})).await;
    mochid.command("into", &[("language", "EN")]).await;
    let state = mochid.state(|state| state["into"] == "en").await;
    assert_eq!(state["other"], "fr");
    assert_eq!(
        mochid.ask("other", &[("language", "de")]).await,
        Ok(String::new())
    );
    let kept = Store::new(scratch.0.clone()).pair();
    assert_eq!((kept.into.as_str(), kept.other.as_str()), ("en", "de"));
    assert!(
        mochid
            .ask("into", &[("language", "klingon")])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn closing_the_island_stops_the_work_and_the_page_keeps_its_text() {
    for (name, settings) in [("stops", claude()), ("stops-download", json!({}))] {
        let scratch = Scratch::new(name);
        scratch.languages("fr", "en").write("slow", "");
        let mut mochid = Mochid::start(&scratch, settings).await;
        mochid.command("show", &[("text", "Hello world")]).await;
        let (activity, _) = mochid.activity(|payload| payload["working"] == true).await;
        mochid
            .send(&ToPlugin::Ended {
                activity,
                reason: EndReason::Dismissed,
            })
            .await;
        mochid.command("page", &[("text", "Typed")]).await;
        let state = mochid.state(|state| state["page"]["working"] == true).await;
        assert_eq!(state["page"]["source"], "Typed");
        mochid.command("page", &[]).await;
        let state = mochid
            .state(|state| state["page"]["working"] == false)
            .await;
        assert_eq!(state["page"]["source"], "");
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert_eq!(scratch.read("late"), None);
    }
}

#[tokio::test]
async fn typing_is_translated_once_it_pauses_and_never_written_back() {
    let scratch = Scratch::new("typing");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, json!({})).await;
    let text = "Die Besprechung fällt morgen aus.";
    let started = Instant::now();
    for (end, _) in text.char_indices().skip(1) {
        mochid.command("type", &[("text", &text[..end])]).await;
    }
    mochid.command("type", &[("text", text)]).await;
    let state = mochid
        .state(|state| {
            // Nothing in between was translated.
            assert!(["", text].contains(&state["page"]["source"].as_str().unwrap()));
            state["page"]["working"] == true
        })
        .await;
    assert!(started.elapsed() >= PAUSE);
    assert_eq!(state["page"]["source"], text);
    assert_eq!(state["page"]["puts"], 0);
    let state = mochid.state(|state| state["page"]["error"] != Value::Null);
    let state = state.await;
    assert_eq!(state["page"]["fresh"], true);
    let downloads = scratch.read("curl").unwrap().lines().count();
    // The field gives its text when the page opens again, and a space at the
    // end is no new text.
    mochid.command("type", &[("text", text)]).await;
    mochid
        .command("type", &[("text", &format!("{text} "))])
        .await;
    tokio::time::sleep(PAUSE * 2).await;
    assert_eq!(scratch.read("curl").unwrap().lines().count(), downloads);

    // Emptied by typing, the field has nothing to take.
    mochid.command("type", &[("text", "")]).await;
    let state = mochid.state(|state| state["page"]["source"] == "").await;
    assert_eq!(state["page"]["puts"], 0);
    // The Clear button empties it.
    mochid.command("page", &[]).await;
    let state = mochid.state(|state| state["page"]["puts"] == 1).await;
    assert_eq!(state["page"]["source"], "");
}

#[tokio::test]
async fn a_text_typed_during_a_download_waits_for_it() {
    let scratch = Scratch::new("typing-download");
    scratch.languages("fr", "en").write("slow", "");
    let mut mochid = Mochid::start(&scratch, json!({})).await;
    mochid
        .command("type", &[("text", "Die Besprechung fällt")])
        .await;
    mochid
        .state(|state| state["page"]["step"] != Value::Null)
        .await;
    let more = "Die Besprechung fällt morgen aus.";
    mochid.command("type", &[("text", more)]).await;
    let state = mochid.state(|state| state["page"]["source"] == more).await;
    assert_eq!(state["page"]["working"], true);
    assert_eq!(state["page"]["error"], Value::Null);
    // The first download went to its end.
    assert_eq!(scratch.read("late").as_deref(), Some("late\n"));
}

#[tokio::test]
async fn with_claude_what_is_typed_waits_to_be_asked() {
    let scratch = Scratch::new("typing-claude");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    mochid.command("type", &[("text", "Hello")]).await;
    let state = mochid.state(|state| state["page"]["fresh"] == false).await;
    assert_eq!(state["live"], false);
    tokio::time::sleep(PAUSE * 2).await;
    assert_eq!(scratch.read("claude"), None);
    // A new language asks.
    let picked = [("which", "into"), ("language", "deutsch")];
    assert_eq!(mochid.ask("pick", &picked).await, Ok(String::new()));
    let state = mochid.state(|state| state["page"]["text"] != Value::Null);
    let state = state.await;
    assert_eq!(state["page"]["source"], "Hello");
    assert_eq!(state["into"], "de");
    assert!(
        scratch
            .read("claude")
            .unwrap()
            .ends_with("Translate this text into German.")
    );
}

#[tokio::test]
async fn the_list_has_what_the_search_finds_and_enter_picks_the_first() {
    let scratch = Scratch::new("list");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    mochid.command("list", &[("which", "from")]).await;
    let state = mochid.state(|state| state["list"] != Value::Null).await;
    let sizes = |state: &Value| -> Vec<usize> {
        let columns = state["list"]["columns"].as_array().unwrap();
        columns
            .iter()
            .map(|column| column.as_array().unwrap().len())
            .collect()
    };
    assert_eq!(sizes(&state), [12, 12, 12, 12, 11]);
    assert_eq!(
        state["list"]["columns"][0][0],
        json!({ "code": "detect", "title": "Detect it", "current": true, "marked": false })
    );

    mochid
        .command("list", &[("which", "into"), ("search", "ФРАН")])
        .await;
    let state = mochid.state(|state| state["list"]["which"] == "into").await;
    assert_eq!(sizes(&state), [0; 5]);
    mochid
        .command("list", &[("which", "into"), ("search", "franc")])
        .await;
    let state = mochid.state(|state| sizes(state)[0] == 1).await;
    assert_eq!(
        state["list"]["columns"][0][0],
        json!({ "code": "fr", "title": "French", "current": true, "marked": true })
    );

    for nothing in ["klingon", ""] {
        let picked = [("which", "from"), ("language", nothing)];
        assert!(mochid.ask("pick", &picked).await.is_err());
    }
    mochid
        .command("pick", &[("which", "from"), ("language", "עבר")])
        .await;
    let state = mochid.state(|state| state["from"] == "he").await;
    assert_eq!(state["from_title"], "Hebrew");
    assert_eq!(state["picks"], 1);
    assert_eq!(state["list"], Value::Null);
    mochid
        .command("pick", &[("which", "from"), ("language", "detect")])
        .await;
    let state = mochid.state(|state| state["picks"] == 2).await;
    assert_eq!(state["from"], "");
}

#[tokio::test]
async fn a_swap_translates_the_translation_back() {
    let scratch = Scratch::new("swap");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    assert!(mochid.ask("swap", &[]).await.is_err());
    mochid.command("page", &[("text", "Hello\nworld")]).await;
    let state = mochid.state(|state| state["page"]["text"] != Value::Null);
    assert_eq!(state.await["page"]["swaps"], true);
    assert_eq!(mochid.ask("swap", &[]).await, Ok(String::new()));
    let state = mochid.state(|state| state["page"]["into"] == "English");
    let state = state.await;
    assert_eq!(state["page"]["source"], "Bonjour\nle monde");
    assert_eq!(state["page"]["puts"], 1);
    assert_eq!(state["from"], "");
    assert_eq!(
        scratch.read("claude").unwrap(),
        "<text>\nBonjour\nle monde\n</text>\n\n\
         This text is in French. Translate this text into English."
    );
    // From German it would come back in English.
    scratch.write("heard", "de");
    mochid.command("page", &[("text", "Hallo")]).await;
    let state = mochid.state(|state| state["page"]["from"] == "German");
    assert_eq!(state.await["page"]["swaps"], false);
    assert!(mochid.ask("swap", &[]).await.is_err());
}

#[tokio::test]
async fn edit_puts_the_islands_translation_on_the_page() {
    let scratch = Scratch::new("edit");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    mochid.command("show", &[("text", "Hello")]).await;
    mochid.shown().await;
    mochid.command("type", &[("text", "Something else")]).await;
    assert_eq!(mochid.ask("expand", &[]).await, Ok(String::new()));
    // The field sends back what it was given, which changes nothing.
    mochid.command("type", &[("text", "Hello")]).await;
    mochid.command("list", &[("which", "into")]).await;
    let state = mochid.state(|state| state["list"] != Value::Null).await;
    assert_eq!(state["page"]["source"], "Hello");
    assert_eq!(state["page"]["text"], "Bonjour\nle monde");
    assert_eq!(state["page"]["puts"], 1);
    assert_eq!(state["page"]["fresh"], true);
    let open = ("control-center", "open", PAGE);
    assert!(
        mochid
            .calls
            .iter()
            .any(|(module, action, args)| (&**module, &**action, &*args[0]) == open)
    );
}

#[tokio::test]
async fn the_pages_copy_button_says_it_copied_for_a_moment() {
    let scratch = Scratch::new("copied");
    scratch.languages("fr", "en");
    let mut mochid = Mochid::start(&scratch, claude()).await;
    mochid.command("page", &[("text", "Hello")]).await;
    mochid
        .state(|state| state["page"]["text"] != Value::Null)
        .await;
    mochid.command("copy", &[("place", "page")]).await;
    mochid.state(|state| state["page"]["copied"] == true).await;
    mochid.state(|state| state["page"]["copied"] == false).await;
    assert_eq!(scratch.read("clipboard").unwrap(), "Bonjour\nle monde");
}

#[test]
fn a_view_knows_about_how_many_lines_a_text_takes() {
    assert_eq!(lines(""), 1);
    assert_eq!(lines("a\n\nb"), 3);
    assert_eq!(lines(&"a".repeat(59)), 2);
    assert_eq!(lines(&"日".repeat(59)), 3);
}

#[test]
fn a_text_from_right_to_left_is_cut_in_lines_at_its_spaces() {
    // Nine of these and their spaces take 45 of the 48 letters of a line.
    let nine = "שלום ".repeat(9);
    assert_eq!(
        cut(&format!("{nine}סוף\n\n9:15 {nine}")),
        [
            &format!("\u{200f}{nine}סוף"),
            "\u{200f}",
            &format!("\u{200f}9:15 {}", "שלום ".repeat(8).trim()),
            "\u{200f}שלום",
        ]
    );
}

/// Downloads four models, 120 MB in all, and translates with them. Run it with
/// `cargo test -- --ignored`.
#[tokio::test]
#[ignore = "downloads models over the network"]
async fn the_models_translate_both_ways_and_through_english() {
    let scratch = Scratch::new("models");
    let firefox = Firefox::new(vec!["curl".into()], scratch.0.clone());
    let said = std::sync::Mutex::new(Vec::new());
    for (text, from, into) in [
        ("Der Zug fährt um neun Uhr ab.", "de", "fr"),
        (
            "The train leaves at nine.\n\n-----\n\n`ls` costs 5 €",
            "en",
            "fr",
        ),
        ("明日の会議は中止です。木曜日に会いましょう。", "ja", "fr"),
        ("Le train part à neuf heures.", "fr", "en"),
    ] {
        let request = Request {
            text: text.into(),
            from: None,
            into: "fr".into(),
            other: "en".into(),
        };
        let translation = firefox
            .translate(&request, |step| said.lock().unwrap().push(step))
            .await
            .unwrap();
        assert_eq!((&*translation.from, &*translation.into), (from, into));
        let text = translation.text;
        match (from, into) {
            ("en", _) => assert!(text.contains("\n\n-----\n\n`ls`"), "{text}"),
            (_, "en") => assert!(text.contains("train") && text.contains("nine"), "{text}"),
            ("ja", _) => assert!(text.contains(". ") && text.contains("jeudi"), "{text}"),
            _ => assert!(text.contains("train") && text.contains("neuf"), "{text}"),
        }
    }
    // Once here, a model isn't asked for again.
    let said = said.into_inner().unwrap();
    assert!(said[0].starts_with("Downloading German and French, 0 of "));
    assert!(said.last().unwrap().starts_with("Downloading French, "));
}
