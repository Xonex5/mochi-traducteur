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
use tokio::time::Instant;

use crate::firefox::Firefox;
use crate::programs::{Programs, Request, Translation};
use crate::store::{Pair, Store};

/// How long a translation stays on the island; the time stops while the pointer
/// is on it.
const SHOWN: Duration = Duration::from_secs(20);
const FAILED: Duration = Duration::from_secs(8);
/// After its Copy button.
const COPIED: Duration = Duration::from_millis(1500);
/// How long the typing on the page stops before the text is translated.
const PAUSE: Duration = Duration::from_millis(600);
const PAGE: &str = "traducteur/page";
/// The columns of the page's list of languages.
const COLUMNS: usize = 5;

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
        typed: None,
        due: None,
        puts: 0,
        copied: None,
        search: None,
        picks: 0,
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
            () = reach(translator.due) => translator.translate_page(),
            () = reach(translator.copied) => translator.copied = None,
        }
        translator.publish(&ctx);
    }
}

/// Waits until then, or forever.
async fn reach(then: Option<Instant>) {
    match then {
        Some(then) => tokio::time::sleep_until(then).await,
        None => std::future::pending().await,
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

/// One of the page's three languages: the text's, the first or the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    From,
    Into,
    Other,
}

impl Which {
    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "from" => Ok(Self::From),
            "into" => Ok(Self::Into),
            "other" => Ok(Self::Other),
            name => Err(format!("{name} isn't from, into or other")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::From => "from",
            Self::Into => "into",
            Self::Other => "other",
        }
    }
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
    /// What was typed on the page since the text that's translated there.
    typed: Option<String>,
    /// When to translate it.
    due: Option<Instant>,
    /// How many times something other than typing set the page's text. The
    /// page's field takes the text only then: one that comes back late would
    /// replace what is being typed.
    puts: u64,
    /// Until when the page's Copy button says it's done.
    copied: Option<Instant>,
    /// The list of languages open on the page, and what its search has.
    search: Option<(Which, String)>,
    /// How many times a language was set, which closes the list.
    picks: u64,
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
            "type" => {
                self.follow(text("text"));
                Ok(())
            }
            "page" => {
                self.type_in(text("text"));
                Ok(())
            }
            "swap" => self.swap(),
            "expand" => self.expand(ctx),
            "copy" => return self.copy(ctx, command),
            "cancel" => {
                self.due = None;
                self.page.stop();
                self.island.stop();
                self.hide(ctx);
                Ok(())
            }
            "from" => self.set(Which::From, &text("language")),
            "into" => self.set(Which::Into, &text("language")),
            "other" => self.set(Which::Other, &text("language")),
            "list" => Which::parse(&text("which")).map(|which| {
                self.search = Some((which, text("search")));
            }),
            "pick" => {
                Which::parse(&text("which")).and_then(|which| self.pick(which, &text("language")))
            }
            "status" => return command.answer(Ok(self.status())),
            other => Err(format!("traducteur has no action {other}")),
        };
        command.reply(result);
    }

    fn done(&mut self, ctx: &ModuleCtx, done: Done) {
        match done {
            Done::Translated(place, job, result) => {
                // Typed while a model was downloading.
                let outdated = place == Where::Page && self.live() && self.typed.is_some();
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
                if outdated {
                    return self.translate_page();
                }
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
                match place {
                    Where::Page if result.is_ok() => self.copied = Some(Instant::now() + COPIED),
                    Where::Island if result.is_ok() && self.activity.is_some() => {
                        self.present(ctx, true);
                    }
                    _ => {}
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

    fn start(&mut self, place: Where, source: Source, from: Option<String>) {
        self.next += 1;
        let job = self.next;
        let steps = self.steps.clone();
        let work = self.translate(source, from, move |step| {
            let _ = steps.send(Step(place, job, step));
        });
        let task = self
            .work
            .spawn(async move { Done::Translated(place, job, work.await) });
        let shown = match place {
            Where::Island => &mut self.island,
            Where::Page => &mut self.page,
        };
        shown.stop();
        shown.job = Some((job, task));
        // The page keeps the last translation until the new one is made, so
        // that it doesn't blink at each pause in the typing.
        if place == Where::Island || matches!(shown.result, Some(Err(_))) {
            shown.result = None;
        }
    }

    /// Translates onto the island.
    fn show(&mut self, ctx: &ModuleCtx, source: Source) {
        self.start(Where::Island, source, None);
        self.present(ctx, false);
    }

    /// Translates a text on the page now, or clears it.
    fn type_in(&mut self, text: String) {
        if text.trim().is_empty() {
            self.clear();
            self.puts += 1;
            return;
        }
        self.typed = Some(text);
        self.translate_page();
    }

    /// Follows what is typed on the page, to translate it after a pause. With
    /// Claude it waits to be asked, since each translation counts toward the
    /// user's plan.
    fn follow(&mut self, text: String) {
        if text.trim().is_empty() {
            self.clear();
        } else if self.translates(&text) {
            // The field sends the text it was given too, and spaces at the end
            // change nothing.
            (self.typed, self.due) = (None, None);
            self.page.source = text;
        } else {
            self.typed = Some(text);
            // A download goes on, or it would start over at each letter: the
            // text typed since is translated after it.
            if self.live() && self.page.step.is_none() {
                self.page.stop();
                self.due = Some(Instant::now() + PAUSE);
            }
        }
    }

    /// Whether the page has the translation of `text`, or is making it.
    fn translates(&self, text: &str) -> bool {
        let text = text.trim();
        match &self.page.result {
            _ if self.page.job.is_some() => self.page.source.trim() == text,
            Some(Ok(outcome)) => outcome.source == text,
            Some(Err(_)) => self.page.source.trim() == text,
            None => false,
        }
    }

    fn clear(&mut self) {
        self.page.stop();
        self.page = Place::default();
        (self.typed, self.due) = (None, None);
        self.from = None;
    }

    /// Translates the page's text as it is now.
    fn translate_page(&mut self) {
        self.due = None;
        if let Some(text) = self.typed.take() {
            self.page.source = text;
        }
        if !self.page.source.is_empty() {
            let source = Source::Given(self.page.source.clone());
            self.start(Where::Page, source, self.from.clone());
        }
    }

    /// The page's translation and its language, when translating that gives the
    /// language of the text back: when both are the user's two.
    fn way_back(&self) -> Option<(&str, &'static str)> {
        let Some(Ok(outcome)) = &self.page.result else {
            return None;
        };
        let Translation {
            text, from, into, ..
        } = &outcome.translation;
        let theirs = [&self.pair.into, &self.pair.other].map(|code| languages::base(code));
        let both = [from, into].map(|code| theirs.contains(&languages::base(code)));
        (both == [true; 2]).then_some((text, languages::known(into)?))
    }

    /// Puts the page's translation in the place of its text, and translates it
    /// back.
    fn swap(&mut self) -> Result<(), String> {
        let Some((text, language)) = self.way_back() else {
            return Err("there is no translation between your two languages on the page".into());
        };
        let text = text.to_owned();
        (self.typed, self.due) = (None, None);
        self.from = None;
        self.puts += 1;
        self.page.source.clone_from(&text);
        self.start(Where::Page, Source::Given(text), Some(language.to_owned()));
        Ok(())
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
        (self.typed, self.due) = (None, None);
        self.puts += 1;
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

    /// Sets the language the search finds first, and translates the page's text
    /// again.
    fn pick(&mut self, which: Which, search: &str) -> Result<(), String> {
        let found = languages::search(search, which == Which::From);
        let found = found.first().filter(|_| !search.trim().is_empty());
        let (code, _) = found.ok_or("no language by that name")?;
        let set = self.set(which, code);
        self.translate_page();
        set
    }

    /// Sets one of the page's languages. For the text's, no code has it
    /// detected.
    fn set(&mut self, which: Which, code: &str) -> Result<(), String> {
        let detects = which == Which::From && ["", languages::DETECT.0].contains(&code);
        let code = if detects { None } else { Some(known(code)?) };
        self.picks += 1;
        self.search = None;
        match code {
            Some(code) if which != Which::From => self.set_language(code, which == Which::Into),
            code => {
                self.from = code.map(str::to_owned);
                Ok(())
            }
        }
    }

    fn set_language(&mut self, code: &str, into: bool) -> Result<(), String> {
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

    /// Whether the page translates what is typed after a pause.
    fn live(&self) -> bool {
        self.settings.engine == Choice::Firefox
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

    /// The languages for the list open on the page, in its columns.
    fn list(&self) -> Value {
        let Some((which, search)) = &self.search else {
            return Value::Null;
        };
        let detects = *which == Which::From;
        let current = match which {
            Which::From => self.from.as_deref().unwrap_or(languages::DETECT.0),
            Which::Into => &self.pair.into,
            Which::Other => &self.pair.other,
        };
        let marks = !search.trim().is_empty();
        let mut found = languages::search(search, detects).into_iter().enumerate();
        // As many rows as the whole list needs, so typing moves nothing around.
        let rows = (languages::LANGUAGES.len() + usize::from(detects)).div_ceil(COLUMNS);
        let columns: Vec<Vec<Value>> = (0..COLUMNS)
            .map(|_| {
                let column = found.by_ref().take(rows);
                let row = |(place, (code, title)): (usize, (&str, &str))| {
                    json!({
                        "code": code,
                        "title": title,
                        "current": code == current,
                        "marked": marks && place == 0,
                    })
                };
                column.map(row).collect()
            })
            .collect();
        json!({ "which": which.name(), "columns": columns })
    }

    fn publish(&mut self, ctx: &ModuleCtx) {
        let mut page = result(self.page.result.as_ref());
        page["source"] = json!(self.page.source);
        page["source_lines"] = json!(lines(&self.page.source));
        page["puts"] = json!(self.puts);
        page["working"] = json!(self.page.job.is_some());
        page["step"] = json!(self.page.step);
        // Whether the translation is of the text there is now.
        page["fresh"] = json!(self.typed.is_none() && self.page.job.is_none());
        page["swaps"] = json!(self.way_back().is_some());
        page["copied"] = json!(self.copied.is_some());
        let state = json!({
            "engine": self.engine(),
            "live": self.live(),
            "problem": self.problem(),
            "from": self.from.as_deref().unwrap_or_default(),
            "from_title": self.from.as_deref().map(languages::title),
            "into": self.pair.into,
            "into_title": languages::title(&self.pair.into),
            "into_spoken": languages::spoken(&self.pair.into),
            "other": self.pair.other,
            "other_title": languages::title(&self.pair.other),
            "other_spoken": languages::spoken(&self.pair.other),
            "list": self.list(),
            "picks": self.picks,
            "page": page,
        });
        if state != self.published {
            ctx.publish_state(state.clone());
            self.published = state;
        }
    }
}

/// About how many letters a view shows on a line.
const LINE: usize = 58;

/// About how many lines a view needs for a text, so it scrolls a long one.
fn lines(text: &str) -> usize {
    // The characters of Chinese, Japanese and Korean are twice as wide.
    let width = |c: char| match c {
        '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{d7ff}' | '\u{ff01}'..='\u{ff60}' => 2,
        _ => 1,
    };
    let rows = |line: &str| line.chars().map(width).sum::<usize>().div_ceil(LINE).max(1);
    text.split('\n').map(rows).sum()
}

/// The letters on a line of a text written from right to left. They're
/// narrower, and a line that is too long would be cut.
const RIGHT_TO_LEFT_LINE: usize = 48;

/// Before a line, has it drawn from right to left whatever it starts with.
const RIGHT_TO_LEFT_MARK: char = '\u{200f}';

/// A text written from right to left, cut in lines. Mochi draws one of them
/// well, but not a paragraph that it wraps itself, and without the mark a
/// number at the start of a line is missing.
fn cut(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::from(RIGHT_TO_LEFT_MARK);
        let mut count = 0;
        for word in paragraph.split_whitespace() {
            let more = word.chars().count();
            if count > 0 && count + 1 + more > RIGHT_TO_LEFT_LINE {
                lines.push(std::mem::replace(&mut line, RIGHT_TO_LEFT_MARK.into()));
                count = 0;
            }
            if count > 0 {
                line.push(' ');
                count += 1;
            }
            line.push_str(word);
            count += more;
        }
        lines.push(line);
    }
    lines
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
            let cut = languages::right_to_left(into).then(|| cut(text));
            json!({
                "text": text,
                "lines": cut.as_ref().map_or_else(|| lines(text), Vec::len),
                "right_to_left": cut,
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
