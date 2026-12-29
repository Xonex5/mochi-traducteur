//! Translates the text selected in a window, or typed on the plugin's page in
//! the control center.
//!
//! DeepL translates once the user gave a key, and Claude Code otherwise (see
//! [`engines`]). Two languages are set: a text goes into the first, or into the
//! second when it's already in the first, so one shortcut works both ways.
//!
//! Texts stay in memory. They're never logged; the page's is in the published
//! state, so it's still there when the control center opens again.

mod engines;
mod languages;
mod store;

use std::time::Duration;

use mochi_sdk::{
    ActivityId, ActivitySpec, CallError, ModuleCommand, ModuleCtx, ModuleEvent, Priority, json,
};
use serde::Deserialize;
use serde_json::Value;
use tokio::task::{AbortHandle, JoinSet};

use crate::engines::{Engines, Fault, Key, Request, Translation, Usage};
use crate::store::{Pair, Store};

/// How long a translation stays on the island; the time stops while the pointer
/// is on it.
const SHOWN: Duration = Duration::from_secs(20);
const FAILED: Duration = Duration::from_secs(8);
/// After its Copy button.
const COPIED: Duration = Duration::from_millis(1500);
const PAGE: &str = "traducteur/page";
const KEYS: &str = "https://www.deepl.com/your-account/keys";

fn main() -> std::process::ExitCode {
    mochi_sdk::run(|ctx| run(ctx, Engines::default(), Store::home()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Auto,
    DeepL,
    Claude,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    engine: Choice,
    claude_model: String,
    max_characters: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            engine: Choice::Auto,
            claude_model: "sonnet".into(),
            max_characters: 10_000,
        }
    }
}

async fn run(mut ctx: ModuleCtx, engines: Engines, store: Store) -> Result<(), mochi_sdk::Error> {
    let mut translator = Translator {
        settings: ctx.settings()?,
        pair: store.pair(),
        key: store.key(),
        engines,
        store,
        usage: None,
        checking: false,
        key_problem: None,
        work: JoinSet::new(),
        next: 0,
        island: Place::default(),
        activity: None,
        page: Place::default(),
        last: Where::Page,
        published: Value::Null,
    };
    translator.look_up_usage();
    translator.publish(&ctx);
    loop {
        tokio::select! {
            event = ctx.next_event() => match event {
                None => return Ok(()),
                Some(ModuleEvent::Command(command)) => translator.command(&ctx, command),
                Some(ModuleEvent::Ended { activity, .. }) => translator.ended(activity),
                Some(_) => {}
            },
            Some(done) = translator.work.join_next() => {
                // Work that was stopped is an error here: nothing to do.
                if let Ok(done) = done {
                    translator.done(&ctx, done);
                }
            }
        }
        translator.publish(&ctx);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Where {
    Island,
    Page,
}

/// A place that shows a translation, with the one being made for it.
#[derive(Default)]
struct Place {
    job: Option<(u64, AbortHandle)>,
    source: String,
    result: Option<Result<Outcome, String>>,
}

impl Place {
    fn stop(&mut self) {
        if let Some((_, job)) = self.job.take() {
            job.abort();
        }
    }
}

#[derive(Debug, Clone)]
struct Outcome {
    source: String,
    translation: Translation,
    /// Why it wasn't DeepL that translated, when it should have.
    note: Option<String>,
}

enum Done {
    Translated(Where, u64, Result<Outcome, String>),
    Key(ModuleCommand, Result<(Key, Usage), String>),
    Usage(Result<Usage, Fault>),
    Copied(ModuleCommand, Where, Result<(), String>),
}

/// Where the text comes from.
enum Source {
    Given(String),
    /// The selection, or the clipboard when it's off.
    Pasted {
        primary: bool,
    },
}

struct Translator {
    settings: Settings,
    engines: Engines,
    store: Store,
    pair: Pair,
    key: Option<Key>,
    usage: Option<Usage>,
    /// Asking DeepL about a new key.
    checking: bool,
    key_problem: Option<String>,
    work: JoinSet<Done>,
    next: u64,
    island: Place,
    activity: Option<ActivityId>,
    page: Place,
    /// Which one has the last translation, for `copy`.
    last: Where,
    published: Value,
}

impl Translator {
    fn command(&mut self, ctx: &ModuleCtx, command: ModuleCommand) {
        let text = |name| command.args.str(name).unwrap_or_default().to_owned();
        let result = match command.action.as_str() {
            "selection" => {
                self.show(ctx, Source::Pasted { primary: true });
                Ok(())
            }
            "start" => {
                tokio::spawn(ctx.call("control-center", "close", &[]));
                self.show(ctx, Source::Pasted { primary: true });
                Ok(())
            }
            "clipboard" => {
                self.show(ctx, Source::Pasted { primary: false });
                Ok(())
            }
            "show" => {
                self.show(ctx, Source::Given(text("text")));
                Ok(())
            }
            "text" => {
                let work = self.translate(Source::Given(text("text")));
                tokio::spawn(async move {
                    command.answer(work.await.map(|outcome| outcome.translation.text));
                });
                return;
            }
            "page" => {
                self.type_in(text("text"));
                Ok(())
            }
            "expand" => self.expand(ctx),
            "copy" => return self.copy(ctx, command),
            "cancel" => {
                self.page.stop();
                self.island.stop();
                self.hide(ctx);
                Ok(())
            }
            "into" => self.set_language(&text("language"), true),
            "other" => self.set_language(&text("language"), false),
            "key" => return self.check_key(command),
            "forget-key" => {
                self.usage = None;
                self.key_problem = None;
                self.key = None;
                self.store.keep_key(None)
            }
            "get-key" => {
                let engines = self.engines.clone();
                tokio::spawn(async move { command.reply(engines.open(KEYS).await) });
                return;
            }
            "status" => return command.answer(Ok(self.status())),
            other => Err(format!("traducteur has no action {other}")),
        };
        command.reply(result);
    }

    fn done(&mut self, ctx: &ModuleCtx, done: Done) {
        match done {
            Done::Translated(place, job, result) => {
                let shown = match place {
                    Where::Island => &mut self.island,
                    Where::Page => &mut self.page,
                };
                // Another one took its place as it finished.
                if shown
                    .job
                    .as_ref()
                    .is_none_or(|(current, _)| *current != job)
                {
                    return;
                }
                shown.job = None;
                if let Err(problem) = &result {
                    eprintln!("{problem}");
                }
                let deepl = matches!(&result, Ok(outcome)
                    if outcome.translation.engine == "DeepL" || outcome.note.is_some());
                shown.result = Some(result);
                self.last = place;
                if place == Where::Island {
                    self.present(ctx, false);
                }
                if deepl {
                    self.look_up_usage();
                }
            }
            Done::Key(command, result) => {
                self.checking = false;
                let kept = result.and_then(|(key, usage)| {
                    self.store.keep_key(Some(&key))?;
                    self.key = Some(key);
                    self.usage = Some(usage);
                    Ok(())
                });
                self.key_problem = kept.as_ref().err().map(|problem| sentence(problem));
                command.reply(kept);
            }
            // Only the number on the page needs it: the next translation says
            // what's wrong.
            Done::Usage(usage) => {
                if self.key.is_some()
                    && let Ok(usage) = usage
                {
                    self.usage = Some(usage);
                }
            }
            Done::Copied(command, place, result) => {
                if place == Where::Island && result.is_ok() && self.activity.is_some() {
                    self.present(ctx, true);
                }
                command.reply(result);
            }
        }
    }

    /// The work of translating, without where it shows.
    fn translate(
        &self,
        source: Source,
    ) -> impl Future<Output = Result<Outcome, String>> + Send + 'static {
        let engines = self.engines.clone();
        let settings = self.settings.clone();
        let pair = self.pair.clone();
        let key = self.key.clone();
        let spent = self.spent();
        async move {
            let text = match source {
                Source::Given(text) => text,
                Source::Pasted { primary } => engines.paste(primary).await?,
            };
            let text = text.trim().to_owned();
            if text.is_empty() {
                return Err("there is no text to translate".into());
            }
            let count = text.chars().count();
            if count > settings.max_characters {
                return Err(format!(
                    "this text has {count} characters, more than the {} allowed by max_characters",
                    settings.max_characters
                ));
            }
            let request = Request {
                text,
                into: pair.into,
                other: pair.other,
            };
            let (translation, note) = engine(&engines, &settings, key, spent, &request).await?;
            Ok(Outcome {
                source: request.text,
                translation,
                note,
            })
        }
    }

    fn start(&mut self, place: Where, source: Source) {
        self.next += 1;
        let job = self.next;
        let work = self.translate(source);
        let task = self
            .work
            .spawn(async move { Done::Translated(place, job, work.await) });
        let place = match place {
            Where::Island => &mut self.island,
            Where::Page => &mut self.page,
        };
        place.stop();
        place.job = Some((job, task));
        place.result = None;
    }

    /// Translates onto the island.
    fn show(&mut self, ctx: &ModuleCtx, source: Source) {
        self.start(Where::Island, source);
        self.present(ctx, false);
    }

    /// Translates what was typed on the page, or clears it.
    fn type_in(&mut self, text: String) {
        if text.trim().is_empty() {
            self.page.stop();
            self.page = Place::default();
            return;
        }
        self.start(Where::Page, Source::Given(text.clone()));
        self.page.source = text;
    }

    fn present(&mut self, ctx: &ModuleCtx, copied: bool) {
        let mut payload = result(self.island.result.as_ref());
        payload["working"] = json!(self.island.job.is_some());
        payload["copied"] = json!(copied);
        let mut spec = ActivitySpec::new("Result")
            .key("result")
            .priority(Priority::HIGH)
            .over_fullscreen()
            .payload(payload);
        if let Some(result) = &self.island.result {
            spec = spec.timeout(match result {
                _ if copied => COPIED,
                Ok(_) => SHOWN,
                Err(_) => FAILED,
            });
        }
        self.activity = Some(ctx.present(spec));
    }

    fn hide(&mut self, ctx: &ModuleCtx) {
        if let Some(activity) = self.activity.take() {
            ctx.withdraw(activity);
        }
    }

    fn ended(&mut self, activity: ActivityId) {
        if self.activity == Some(activity) {
            self.activity = None;
            // Closed while it was translating.
            self.island.stop();
        }
    }

    /// Moves the island's translation to the page.
    fn expand(&mut self, ctx: &ModuleCtx) -> Result<(), String> {
        let Some(Ok(outcome)) = &self.island.result else {
            return Err("there is no translation on the island".into());
        };
        self.page.stop();
        self.page.source = outcome.source.clone();
        self.page.result = self.island.result.clone();
        self.last = Where::Page;
        self.hide(ctx);
        // The page opens on what's published.
        self.publish(ctx);
        tokio::spawn(ctx.call("control-center", "open", &[PAGE]));
        Ok(())
    }

    fn copy(&mut self, ctx: &ModuleCtx, command: ModuleCommand) {
        let place = match command.args.str("place") {
            Some("island") => Where::Island,
            Some(_) => Where::Page,
            None => self.last,
        };
        let shown = match place {
            Where::Island => &self.island,
            Where::Page => &self.page,
        };
        let Some(Ok(outcome)) = &shown.result else {
            return command.reply(Err("there is no translation to copy".into()));
        };
        let text = outcome.translation.text.clone();
        let call = ctx.call("clipboard", "copy-text", &[&text]);
        let engines = self.engines.clone();
        self.work.spawn(async move {
            let copied = match call.await {
                Ok(()) => Ok(()),
                Err(CallError::NotEnabled(_)) => engines.copy(text).await,
                Err(error) => Err(format!("the clipboard module couldn't copy: {error}")),
            };
            Done::Copied(command, place, copied)
        });
    }

    fn set_language(&mut self, code: &str, into: bool) -> Result<(), String> {
        let code = languages::known(code)
            .ok_or_else(|| format!("no language has the code {code}: see `status`"))?;
        let Pair {
            into: first,
            other: second,
        } = &mut self.pair;
        let (set, kept) = if into {
            (first, second)
        } else {
            (second, first)
        };
        // Both the same would translate nothing: they trade places.
        if languages::base(code) == languages::base(kept) {
            kept.clone_from(set);
        }
        code.clone_into(set);
        self.store.keep_pair(&self.pair)
    }

    fn check_key(&mut self, command: ModuleCommand) {
        let key = command.args.str("key").unwrap_or_default().to_owned();
        let engines = self.engines.clone();
        self.checking = true;
        self.key_problem = None;
        self.work.spawn(async move {
            let result = engines.check_key(&key).await;
            Done::Key(command, result)
        });
    }

    fn look_up_usage(&mut self) {
        let Some(key) = self.key.clone() else {
            return;
        };
        let engines = self.engines.clone();
        self.work
            .spawn(async move { Done::Usage(engines.usage(&key).await) });
    }

    /// Whether DeepL said the plan has no characters left.
    fn spent(&self) -> bool {
        self.usage.is_some_and(|usage| usage.count >= usage.limit)
    }

    /// Who translates next, or why nobody can.
    fn who(&self) -> Result<&'static str, String> {
        let deepl = self.key.is_some();
        match self.settings.engine {
            Choice::Auto if deepl && !self.spent() => Ok("DeepL"),
            Choice::Auto if self.engines.has_claude() => Ok("Claude"),
            Choice::DeepL if deepl => Ok("DeepL"),
            Choice::Claude if self.engines.has_claude() => Ok("Claude"),
            Choice::Claude => Err("Claude Code isn't installed".into()),
            Choice::Auto if deepl => Err("your DeepL plan has no characters left".into()),
            Choice::Auto | Choice::DeepL => Err("add your DeepL key to translate".into()),
        }
    }

    fn status(&self) -> String {
        let mut lines = vec![match self.who() {
            Ok(engine) => format!("ready, translates with {engine}"),
            Err(problem) => format!("can't translate: {problem}"),
        }];
        lines.push(format!(
            "into {} ({}), or {} ({}) when it's already {}",
            languages::title(&self.pair.into),
            self.pair.into,
            languages::title(&self.pair.other),
            self.pair.other,
            languages::spoken(&self.pair.into),
        ));
        lines.push(match (&self.key, self.usage) {
            (None, _) => "DeepL key: none".to_owned(),
            (Some(_), None) => "DeepL key: kept".to_owned(),
            (Some(_), Some(usage)) => format!(
                "DeepL key: kept, {} of {} characters used",
                usage.count, usage.limit
            ),
        });
        let missing = self.engines.missing();
        lines.push(if missing.is_empty() {
            "missing programs: none".to_owned()
        } else {
            format!("missing programs: {}", missing.join(", "))
        });
        let codes: Vec<&str> = languages::LANGUAGES.iter().map(|(code, _)| *code).collect();
        lines.push(format!("languages: {}", codes.join(" ")));
        lines.join("\n")
    }

    fn publish(&mut self, ctx: &ModuleCtx) {
        let (engine, problem) = match self.who() {
            Ok(engine) => (engine, None),
            Err(problem) => ("", Some(sentence(&problem))),
        };
        let available: Vec<Value> = languages::LANGUAGES
            .iter()
            .map(|(code, title)| json!({ "code": code, "title": title }))
            .collect();
        let mut page = result(self.page.result.as_ref());
        page["source"] = json!(self.page.source);
        page["working"] = json!(self.page.job.is_some());
        let state = json!({
            "engine": engine,
            "problem": problem,
            "key": self.key.is_some(),
            "checking": self.checking,
            "key_problem": self.key_problem,
            "usage": self.usage.map(|usage| json!({ "count": usage.count, "limit": usage.limit })),
            "into": self.pair.into,
            "into_title": languages::title(&self.pair.into),
            "into_spoken": languages::spoken(&self.pair.into),
            "other": self.pair.other,
            "other_title": languages::title(&self.pair.other),
            "other_spoken": languages::spoken(&self.pair.other),
            "available": available,
            "page": page,
        });
        if state != self.published {
            ctx.publish_state(state.clone());
            self.published = state;
        }
    }
}

/// Translates with the engine the settings choose. `auto` starts with DeepL when
/// there is a key, and goes to Claude Code when the trouble is DeepL's own.
async fn engine(
    engines: &Engines,
    settings: &Settings,
    key: Option<Key>,
    spent: bool,
    request: &Request,
) -> Result<(Translation, Option<String>), String> {
    let model = &settings.claude_model;
    let claude = match settings.engine {
        Choice::Auto => engines.has_claude(),
        Choice::DeepL => false,
        Choice::Claude => {
            return Ok((engines.with_claude(model, request).await?, None));
        }
    };
    let note = match key {
        None if claude => None,
        None => return Err("add your DeepL key in the control center".into()),
        Some(_) if spent && claude => Some("your DeepL plan has no characters left".to_owned()),
        Some(key) => match engines.with_deepl(&key, request).await {
            Ok(translation) => return Ok((translation, None)),
            Err(Fault::Mine(why)) if claude => Some(why),
            Err(fault) => return Err(fault.message()),
        },
    };
    let translation = engines.with_claude(model, request).await?;
    Ok((translation, note.map(|why| sentence(&why))))
}

/// A translation as the views get it.
fn result(result: Option<&Result<Outcome, String>>) -> Value {
    match result {
        None => json!({}),
        Some(Err(problem)) => json!({ "error": sentence(problem) }),
        Some(Ok(outcome)) => {
            let Translation {
                text,
                from,
                into,
                engine,
            } = &outcome.translation;
            let from = if from.is_empty() {
                String::new()
            } else {
                languages::spoken(from)
            };
            json!({
                "text": text,
                "from": from,
                "into": languages::title(into),
                "engine": engine,
                "note": outcome.note,
            })
        }
    }
}

/// A problem as the views show it, with a capital.
fn sentence(problem: &str) -> String {
    let mut letters = problem.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[cfg(test)]
mod tests;
