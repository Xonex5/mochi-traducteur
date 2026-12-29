//! Translates the text selected in a window, or typed on the plugin's page in
//! the control center.
//!
//! The models of Firefox translate on this computer (see [`firefox`]), or Claude
//! Code when the user prefers it. Two languages are set: a text goes into the
//! first, or into the second when it's already in the first, so one shortcut
//! works both ways.
//!
//! Texts stay in memory. They're never logged; the page's is in the published
//! state, so it's still there when the control center opens again.

mod detect;
mod firefox;
mod languages;
mod programs;
mod store;

use std::path::PathBuf;
use std::time::Duration;

use mochi_sdk::{
    ActivityId, ActivitySpec, CallError, ModuleCommand, ModuleCtx, ModuleEvent, Priority, json,
};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::{AbortHandle, JoinSet};

use crate::firefox::Firefox;
use crate::programs::{Programs, Request, Translation};
use crate::store::{Pair, Store};

/// How long a translation stays on the island; the time stops while the pointer
/// is on it.
const SHOWN: Duration = Duration::from_secs(20);
const FAILED: Duration = Duration::from_secs(8);
/// After its Copy button.
const COPIED: Duration = Duration::from_millis(1500);
const PAGE: &str = "traducteur/page";

fn main() -> std::process::ExitCode {
    mochi_sdk::run(|ctx| run(ctx, Programs::default(), Store::home(), store::models()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Firefox,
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
            engine: Choice::Firefox,
            claude_model: "sonnet".into(),
            max_characters: 10_000,
        }
    }
}

async fn run(
    mut ctx: ModuleCtx,
    programs: Programs,
    store: Store,
    models: PathBuf,
) -> Result<(), mochi_sdk::Error> {
    let (steps, mut steps_made): (_, UnboundedReceiver<Step>) = unbounded_channel();
    let mut translator = Translator {
        settings: ctx.settings()?,
        pair: store.pair(),
        from: None,
        firefox: Firefox::new(programs.curl.clone(), models),
        programs,
        store,
        steps,
        work: JoinSet::new(),
        next: 0,
        island: Place::default(),
        activity: None,
        page: Place::default(),
        last: Where::Page,
        published: Value::Null,
    };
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
            Some(step) = steps_made.recv() => translator.step(&ctx, step),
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
    /// What the job is doing, when it isn't translating yet.
    step: Option<String>,
    source: String,
    result: Option<Result<Outcome, String>>,
}

impl Place {
    fn stop(&mut self) {
        self.step = None;
        if let Some((_, job)) = self.job.take() {
            job.abort();
        }
    }
}

#[derive(Debug, Clone)]
struct Outcome {
    source: String,
    translation: Translation,
}

/// How far a job is with a download.
struct Step(Where, u64, String);

enum Done {
    Translated(Where, u64, Result<Outcome, String>),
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
    programs: Programs,
    firefox: Firefox,
    store: Store,
    pair: Pair,
    /// The language of the page's text, when the user set it.
    from: Option<String>,
    steps: UnboundedSender<Step>,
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
                let work = self.translate(Source::Given(text("text")), None, |_| {});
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
            "from" => self.set_from(&text("language")),
            "into" => self.set_language(&text("language"), true),
            "other" => self.set_language(&text("language"), false),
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
                shown.step = None;
                if let Err(problem) = &result {
                    eprintln!("{problem}");
                }
                shown.result = Some(result);
                self.last = place;
                if place == Where::Island {
                    self.present(ctx, false);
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

    /// A download went on.
    fn step(&mut self, ctx: &ModuleCtx, Step(place, job, step): Step) {
        let shown = match place {
            Where::Island => &mut self.island,
            Where::Page => &mut self.page,
        };
        if shown
            .job
            .as_ref()
            .is_some_and(|(current, _)| *current == job)
        {
            shown.step = Some(step);
            if place == Where::Island {
                self.present(ctx, false);
            }
        }
    }

    /// The work of translating, without where it shows. `say` hears how far a
    /// download is.
    fn translate(
        &self,
        source: Source,
        from: Option<String>,
        say: impl Fn(String) + Send + Sync + 'static,
    ) -> impl Future<Output = Result<Outcome, String>> + Send + 'static {
        let programs = self.programs.clone();
        let firefox = self.firefox.clone();
        let settings = self.settings.clone();
        let pair = self.pair.clone();
        async move {
            let text = match source {
                Source::Given(text) => text,
                Source::Pasted { primary } => programs.paste(primary).await?,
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
                from,
                into: pair.into,
                other: pair.other,
            };
            let translation = match settings.engine {
                Choice::Firefox => firefox.translate(&request, say).await?,
                Choice::Claude => {
                    let model = &settings.claude_model;
                    programs.with_claude(model, &request).await?
                }
            };
            Ok(Outcome {
                source: request.text,
                translation,
            })
        }
    }

    fn start(&mut self, place: Where, source: Source) {
        self.next += 1;
        let job = self.next;
        let from = match place {
            Where::Island => None,
            Where::Page => self.from.clone(),
        };
        let steps = self.steps.clone();
        let work = self.translate(source, from, move |step| {
            let _ = steps.send(Step(place, job, step));
        });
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
            self.from = None;
            return;
        }
        self.start(Where::Page, Source::Given(text.clone()));
        self.page.source = text;
    }

    fn present(&mut self, ctx: &ModuleCtx, copied: bool) {
        let mut payload = result(self.island.result.as_ref());
        payload["working"] = json!(self.island.job.is_some());
        payload["step"] = json!(self.island.step);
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
        self.from = None;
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
        let programs = self.programs.clone();
        self.work.spawn(async move {
            let copied = match call.await {
                Ok(()) => Ok(()),
                Err(CallError::NotEnabled(_)) => programs.copy(text).await,
                Err(error) => Err(format!("the clipboard module couldn't copy: {error}")),
            };
            Done::Copied(command, place, copied)
        });
    }

    /// Sets the language of the page's text, or with no code has it detected.
    fn set_from(&mut self, code: &str) -> Result<(), String> {
        self.from = match code {
            "" => None,
            code => Some(known(code)?.to_owned()),
        };
        Ok(())
    }

    fn set_language(&mut self, code: &str, into: bool) -> Result<(), String> {
        let code = known(code)?;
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

    /// Why nobody can translate, or nothing when all is well.
    fn problem(&self) -> Option<&'static str> {
        (self.settings.engine == Choice::Claude && !self.programs.has_claude())
            .then_some("Claude Code isn't installed")
    }

    /// Where the next translation is made, as the end of a sentence.
    fn engine(&self) -> &'static str {
        match self.settings.engine {
            Choice::Firefox => "on this computer",
            Choice::Claude => "with Claude",
        }
    }

    fn status(&self) -> String {
        let mut lines = vec![match self.problem() {
            None => format!("ready, translates {}", self.engine()),
            Some(problem) => format!("can't translate: {problem}"),
        }];
        lines.push(format!(
            "into {} ({}), or {} ({}) when it's already {}",
            languages::title(&self.pair.into),
            self.pair.into,
            languages::title(&self.pair.other),
            self.pair.other,
            languages::spoken(&self.pair.into),
        ));
        lines.push(format!("models: {}", self.firefox.kept()));
        let missing = self.programs.missing();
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
        let available: Vec<Value> = languages::LANGUAGES
            .iter()
            .map(|(code, title)| json!({ "code": code, "title": title }))
            .collect();
        let mut page = result(self.page.result.as_ref());
        page["source"] = json!(self.page.source);
        page["working"] = json!(self.page.job.is_some());
        page["step"] = json!(self.page.step);
        let state = json!({
            "engine": self.engine(),
            "problem": self.problem(),
            "from": self.from.as_deref().unwrap_or_default(),
            "from_title": self.from.as_deref().map(languages::title),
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

fn known(code: &str) -> Result<&'static str, String> {
    languages::known(code).ok_or_else(|| format!("no language has the code {code}: see `status`"))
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
