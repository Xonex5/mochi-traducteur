//! The plugin's conversation with mochid, played on the other end of a socket
//! pair, with shell scripts for curl, claude, wl-paste and wl-copy. Nothing
//! leaves the computer.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use mochi_sdk::protocol::plugin::{CompositorState, FromPlugin, ToPlugin};
use mochi_sdk::protocol::{decode, encode};
use mochi_sdk::{ArgValue, EndReason};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

use super::*;

const FRENCH: &str = "Dis \"oui\" \\ 'non'\n\tà 5 €";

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

    fn keep_key(&self) -> &Self {
        self.write(
            "traducteur.key",
            r#"{"key":"secret:fx","host":"https://api-free.deepl.com"}"#,
        )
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

/// curl notes its arguments in `curl` and its config in `config`. It answers
/// 403 to a host in `refused`, else what `status` says, else a translation from
/// the language in `spoken`. claude notes its text in `claude`.
fn stand_ins(dir: &Path) -> Engines {
    Engines {
        curl: script(
            dir,
            r#"for url; do :; done; echo "$*" | tr '\n' ' ' >> "$0/curl"; echo >> "$0/curl"
            config=$(cat); printf '%s\n' "$config" >> "$0/config"
            host=${url#https://}; host=${host%%/*}
            if [ "$(cat "$0/refused" 2>/dev/null)" = "$host" ]; then printf '{"message":"Forbidden"}\n403'; exit; fi
            if [ -e "$0/offline" ]; then echo 'curl: (6) Could not resolve host' >&2; exit 6; fi
            case $url in */usage) printf '{"character_count":12,"character_limit":1000}\n200'; exit;; esac
            if [ -e "$0/status" ]; then printf '{"message":"said"}\n%s' "$(cat "$0/status")"; exit; fi
            into=${config##*target_lang}; into=${into#*:??}; into=${into%%\\*}
            printf '{"translations":[{"detected_source_language":"%s","text":"to %s"}]}\n200' "$(cat "$0/spoken")" "$into""#,
        ),
        claude: script(
            dir,
            r#"cat > "$0/claude"; printf '%s\n' "$*" >> "$0/prompt"
            printf '<from>%s</from>\n<translation lang="x">Bonjour\nle monde</translation>\n' "$(cat "$0/heard" 2>/dev/null || echo en)""#,
        ),
        wl_paste: script(
            dir,
            r#"case $* in *--primary*) f=selected;; *) f=copied;; esac; cat "$0/$f" 2>/dev/null"#,
        ),
        wl_copy: script(dir, r#"cat > "$0/clipboard""#),
        xdg_open: vec!["true".into()],
    }
}

struct Mochid {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
    next: u64,
    calls: Vec<(String, String, Vec<String>)>,
}

impl Mochid {
    async fn start(scratch: &Scratch, settings: Value, engines: Engines) -> Self {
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
        let store = Store::new(scratch.0.clone());
        tokio::spawn(async move {
            let ctx = ModuleCtx::over(plugin).await.unwrap();
            run(ctx, engines, store).await.unwrap();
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

    /// The next activity that isn't still translating.
    async fn shown(&mut self) -> (u64, ActivitySpec) {
        loop {
            if let FromPlugin::Present { id, spec } = self.read().await {
                assert_eq!(spec.compact, "Result");
                if spec.payload["working"] == false {
                    return (id, spec);
                }
            }
        }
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
async fn deepl_translates_the_selection_and_the_copy_button_copies_it() {
    let scratch = Scratch::new("deepl");
    scratch
        .keep_key()
        .languages("en-us", "fr")
        .write("spoken", "FR")
        .write("selected", FRENCH);
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    assert_eq!(mochid.ask("selection", &[]).await, Ok(String::new()));
    let (_, shown) = mochid.shown().await;
    assert_eq!(
        shown.payload,
        json!({
            "text": "to EN-US", "from": "French", "into": "English (American)",
            "engine": "DeepL", "note": null, "working": false, "copied": false,
        })
    );
    // What curl reads from its config is the text as it was, and the key is
    // nowhere among its arguments.
    let config = scratch.read("config").unwrap();
    let data = config
        .lines()
        .find_map(|line| line.strip_prefix("data-binary = \""))
        .and_then(|line| line.strip_suffix('"'))
        .unwrap();
    let data = data.replace("\\\"", "\"").replace("\\\\", "\\");
    let body: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(body, json!({ "text": [FRENCH], "target_lang": "EN-US" }));
    assert!(config.contains("header = \"Authorization: DeepL-Auth-Key secret:fx\""));
    assert!(!scratch.read("curl").unwrap().contains("secret"));

    assert_eq!(
        mochid.ask("copy", &[("place", "island")]).await,
        Ok(String::new())
    );
    assert_eq!(scratch.read("clipboard").unwrap(), "to EN-US");
}

#[tokio::test]
async fn a_text_already_in_the_first_language_goes_into_the_other() {
    let scratch = Scratch::new("other");
    scratch
        .keep_key()
        .languages("fr", "en-gb")
        .write("spoken", "FR");
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    assert_eq!(
        mochid.ask("text", &[("text", "Bonjour")]).await,
        Ok("to EN-GB".into())
    );
}

#[tokio::test]
async fn without_characters_left_claude_translates_and_says_why() {
    let scratch = Scratch::new("spent");
    scratch
        .keep_key()
        .languages("fr", "en-us")
        .write("status", "456");
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    mochid.command("show", &[("text", "Hello\nworld")]).await;
    let (_, shown) = mochid.shown().await;
    assert_eq!(shown.payload["text"], "Bonjour\nle monde");
    assert_eq!(shown.payload["engine"], "Claude");
    assert_eq!(shown.payload["from"], "English");
    assert_eq!(
        shown.payload["note"],
        "Your DeepL plan has no characters left"
    );
    assert_eq!(
        scratch.read("claude").unwrap(),
        "<text>\nHello\nworld\n</text>\n\nTranslate this text into French."
    );
    let prompt = scratch.read("prompt").unwrap();
    assert!(prompt.contains("--safe-mode --tools  --no-session-persistence"));
    assert!(!prompt.contains("Hello"));
}

#[tokio::test]
async fn claude_is_asked_again_for_a_text_already_in_the_first_language() {
    let scratch = Scratch::new("claude");
    scratch.languages("fr", "en-us").write("heard", "fr");
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    mochid.command("show", &[("text", "Bonjour")]).await;
    let (_, shown) = mochid.shown().await;
    assert_eq!(shown.payload["from"], "French");
    assert_eq!(shown.payload["into"], "English (American)");
    assert_eq!(shown.payload["note"], Value::Null);
    let prompts = scratch.read("prompt").unwrap();
    let first = prompts.find("You translate texts into French,").unwrap();
    let second = prompts
        .find("You translate texts into English (American),")
        .unwrap();
    assert!(first < second);
}

#[tokio::test]
async fn deepl_alone_says_what_went_wrong() {
    let scratch = Scratch::new("alone");
    scratch.keep_key().write("status", "456");
    let settings = json!({ "engine": "deepl" });
    let mut mochid = Mochid::start(&scratch, settings, stand_ins(&scratch.0)).await;
    assert_eq!(
        mochid.ask("text", &[("text", "Hello")]).await,
        Err("your DeepL plan has no characters left".into())
    );
    // The network isn't DeepL's own trouble, so `auto` says so too.
    scratch.write("offline", "");
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    assert_eq!(
        mochid.ask("text", &[("text", "Hello")]).await,
        Err("can't reach DeepL: (6) Could not resolve host".into())
    );
    assert_eq!(scratch.read("claude"), None);
}

#[tokio::test]
async fn a_key_is_checked_at_both_addresses_and_kept_for_this_user_only() {
    let scratch = Scratch::new("key");
    scratch.write("refused", "api.deepl.com");
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    assert!(
        mochid
            .ask("key", &[("key", "a\"\nurl = \"x")])
            .await
            .is_err()
    );
    assert_eq!(scratch.read("curl"), None);
    mochid.command("key", &[("key", " my-key ")]).await;
    let state = mochid.state(|state| state["key"] == true).await;
    assert_eq!(state["engine"], "DeepL");
    assert_eq!(state["usage"], json!({ "count": 12, "limit": 1000 }));
    assert!(!state.to_string().contains("my-key"));
    let path = scratch.0.join("traducteur.key");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        scratch.read("traducteur.key").unwrap(),
        r#"{"key":"my-key","host":"https://api-free.deepl.com"}"#
    );
    assert_eq!(mochid.ask("forget-key", &[]).await, Ok(String::new()));
    assert!(!path.exists());
}

#[tokio::test]
async fn nothing_selected_and_too_much_say_so() {
    let scratch = Scratch::new("limits");
    let settings = json!({ "max_characters": 500 });
    let mut mochid = Mochid::start(&scratch, settings, stand_ins(&scratch.0)).await;
    mochid.command("selection", &[]).await;
    let (_, shown) = mochid.shown().await;
    assert_eq!(shown.payload["error"], "No text is selected");
    scratch.write("copied", &"é".repeat(501));
    mochid.command("clipboard", &[]).await;
    let (_, shown) = mochid.shown().await;
    assert_eq!(
        shown.payload["error"],
        "This text has 501 characters, more than the 500 allowed by max_characters"
    );
    assert_eq!(scratch.read("claude"), None);
}

#[tokio::test]
async fn the_two_languages_trade_places_and_are_kept() {
    let scratch = Scratch::new("languages");
    scratch.languages("fr", "en-us");
    let mut mochid = Mochid::start(&scratch, json!({}), stand_ins(&scratch.0)).await;
    mochid.command("into", &[("language", "EN")]).await;
    let state = mochid.state(|state| state["into"] == "en-us").await;
    assert_eq!(state["other"], "fr");
    assert_eq!(
        mochid.ask("other", &[("language", "de")]).await,
        Ok(String::new())
    );
    let kept = Store::new(scratch.0.clone()).pair();
    assert_eq!((kept.into.as_str(), kept.other.as_str()), ("en-us", "de"));
    assert!(
        mochid
            .ask("into", &[("language", "klingon")])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn closing_the_island_stops_the_work_and_the_page_keeps_its_text() {
    let scratch = Scratch::new("stops");
    let mut engines = stand_ins(&scratch.0);
    engines.claude = script(&scratch.0, r#"sleep 1; echo late > "$0/late""#);
    let mut mochid = Mochid::start(&scratch, json!({}), engines).await;
    mochid.command("show", &[("text", "Hello")]).await;
    let activity = loop {
        if let FromPlugin::Present { id, spec } = mochid.read().await {
            assert_eq!(spec.payload["working"], true);
            break id;
        }
    };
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

/// DeepL itself refuses a made-up key, so the address, the header and the
/// config curl reads are right. Run it with `cargo test -- --ignored`.
#[tokio::test]
#[ignore = "asks DeepL over the network"]
async fn deepl_refuses_a_made_up_key() {
    let refused = Engines::default()
        .check_key("00000000-0000-0000-0000-000000000000:fx")
        .await;
    assert_eq!(
        refused,
        Err("DeepL refused this key: copy it again from your account".into())
    );
}
