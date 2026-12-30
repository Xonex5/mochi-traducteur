//! The control center page: what you type on the left, its translation on the
//! right. Enter translates, Shift+Enter starts a new line. The languages are
//! buttons above that open the list, where typing searches, the arrows move,
//! Enter picks and Escape goes back. Its payload is the plugin's published
//! state, and the plugin does the searching.

use mochi_sdk::gpui::prelude::FluentBuilder as _;
use mochi_sdk::gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, relative,
};
use mochi_sdk::ui::button::{Tone, button};
use mochi_sdk::ui::daemon::EventKind;
use mochi_sdk::ui::edge_light::edge_light;
use mochi_sdk::ui::symbol::symbol;
use mochi_sdk::ui::text_field::{Enter, TextEvent, TextField};
use mochi_sdk::ui::{
    ActiveTheme as _, DaemonExt as _, MochiView, Theme, Ticker, Value, ViewInit, WindowInfo,
    payload,
};
use serde::Deserialize;

use crate::MODULE;
use crate::writing::Writing;

/// design: the panes and the list, whichever shows
const BODY: f32 = 300.;
const COLUMNS: usize = 5;

/// The plugin's state, as `publish` in src/main.rs writes it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Payload {
    engine: Option<String>,
    problem: Option<String>,
    from_title: Option<String>,
    into_title: String,
    into_spoken: String,
    other_title: String,
    list: Option<List>,
    page: Translated,
}

/// The page's text and its translation.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Translated {
    source: String,
    puts: u64,
    working: bool,
    step: Option<String>,
    error: Option<String>,
    text: Option<String>,
    from: String,
    into: String,
    engine: String,
    copied: bool,
}

/// What the last search for a language found.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct List {
    which: String,
    search: String,
    rows: usize,
    columns: Vec<Vec<Language>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Language {
    code: String,
    title: String,
    current: bool,
    marked: bool,
}

impl Payload {
    /// What the translation's pane says, and in which color.
    fn says<'a>(&'a self, typed: &str, t: &Theme) -> (&'a str, Hsla) {
        let page = &self.page;
        if page.working {
            return (page.step.as_deref().unwrap_or("Translating…"), t.muted);
        }
        match (&page.error, &page.text) {
            (Some(error), _) => (error, t.danger),
            // Of the text that was there before, until it's translated again.
            (None, Some(text)) if typed.trim() != page.source.trim() => (text, t.muted),
            (None, Some(text)) => (text, t.foreground),
            (None, None) => ("", t.muted),
        }
    }

    /// The line at the bottom.
    fn caption(&self) -> String {
        let page = &self.page;
        if let Some(problem) = &self.problem {
            return problem.clone();
        }
        if page.text.is_none() {
            let engine = self.engine.as_ref();
            return engine.map_or_else(String::new, |engine| format!("Translates {engine}"));
        }
        let into = format!("{}, {}", page.into, page.engine);
        if page.from.is_empty() {
            into
        } else {
            format!("{} → {into}", page.from)
        }
    }
}

/// Where the mark goes with an arrow, among `count` languages.
fn step(marked: Option<usize>, down: bool, count: usize) -> Option<usize> {
    let to = match marked {
        Some(marked) if down => marked + 1,
        Some(marked) => marked.saturating_sub(1),
        None => 0,
    };
    (count > 0).then(|| to.min(count - 1))
}

pub(crate) struct Page {
    payload: Payload,
    window: WindowInfo,
    writing: Entity<Writing>,
    reading: Entity<Writing>,
    search: Entity<TextField>,
    /// The language whose list shows instead of the text: from, into or other.
    opens: Option<&'static str>,
    /// What the plugin was asked to search last.
    asked: String,
    /// The list for that search, once it came.
    found: Option<List>,
    /// The language that Enter picks.
    marked: Option<usize>,
    /// Enter came before the list.
    picks: bool,
    /// The field that shows takes the keyboard once it's drawn.
    wants_keyboard: bool,
    ticker: Ticker,
}

fn send<S: Into<String>>(action: &str, args: impl IntoIterator<Item = S>, cx: &App) {
    cx.daemon().command(MODULE, action, args);
}

impl Page {
    /// Translates the text, or clears the page when there is none.
    fn translate(&self, cx: &App) {
        if self.payload.problem.is_some() {
            return;
        }
        let text = self.writing.read(cx).text(cx);
        let text = Some(text).filter(|text| !text.trim().is_empty());
        send("page", text, cx);
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.writing
            .update(cx, |writing, cx| writing.set_text("", cx));
        send("page", [] as [&str; 0], cx);
    }

    /// Shows the list for a language, or the text again.
    fn show(&mut self, opens: Option<&'static str>, cx: &mut Context<Self>) {
        self.opens = opens.filter(|_| self.opens != opens);
        self.found = None;
        self.marked = None;
        self.picks = false;
        self.asked.clear();
        self.search.update(cx, |search, cx| search.set_text("", cx));
        if let Some(which) = self.opens {
            send("list", [which], cx);
            // The plugin says nothing when it's the list it had.
            self.take_list(cx);
        }
        self.wants_keyboard = true;
        cx.notify();
    }

    fn searched(&mut self, event: &TextEvent, cx: &mut Context<Self>) {
        let Some(which) = self.opens else {
            return;
        };
        match event {
            TextEvent::Changed => {
                let text = self.search.read(cx).text().to_owned();
                if text != self.asked {
                    self.asked = text;
                    send("list", [which, &self.asked], cx);
                }
            }
            TextEvent::Up | TextEvent::Down => {
                let down = *event == TextEvent::Down;
                self.marked = step(self.marked, down, self.languages().count());
                cx.notify();
            }
            TextEvent::Submit if self.arrived() => self.pick_marked(cx),
            TextEvent::Submit => self.picks = true,
            TextEvent::Escape => self.show(None, cx),
        }
    }

    /// Whether the list is the one for what is typed.
    fn arrived(&self) -> bool {
        let list = self.found.as_ref();
        list.is_some_and(|list| list.search == self.asked)
    }

    fn languages(&self) -> impl Iterator<Item = &Language> {
        let columns = self.found.iter().flat_map(|list| &list.columns);
        columns.flatten()
    }

    fn pick_marked(&mut self, cx: &mut Context<Self>) {
        let marked = self.marked.and_then(|marked| self.languages().nth(marked));
        if let Some(code) = marked.map(|language| language.code.clone()) {
            self.pick(&code, cx);
        }
    }

    /// Sets the language, which translates the text when there is one.
    fn pick(&mut self, code: &str, cx: &mut Context<Self>) {
        if let Some(which) = self.opens {
            let text = self.writing.read(cx).text(cx);
            let text = if self.payload.problem.is_some() {
                ""
            } else {
                text
            };
            send("pick", [which, code, text], cx);
        }
        self.show(None, cx);
    }

    /// Takes the list when it's for what is typed: one that comes late has the
    /// languages of a search before.
    fn take_list(&mut self, cx: &mut Context<Self>) {
        let list = self.payload.list.as_ref();
        let list = list.filter(|list| Some(&*list.which) == self.opens);
        let Some(list) = list.filter(|list| list.search == self.asked) else {
            return;
        };
        let new = !self.arrived();
        self.found = Some(list.clone());
        if new {
            let first = self.languages().position(|language| language.marked);
            self.marked = first;
        }
        if std::mem::take(&mut self.picks) {
            self.pick_marked(cx);
        }
    }

    /// Shows the translation, muted when it isn't of the text there is.
    fn read(&mut self, cx: &mut Context<Self>) {
        let typed = self.writing.read(cx).text(cx);
        let (text, color) = self.payload.says(typed, cx.theme());
        self.reading.update(cx, |reading, cx| {
            reading.set_text(text, cx);
            reading.set_color(color, cx);
        });
        cx.notify();
    }

    fn head(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let language = |which: &'static str, title: &str, cx: &mut Context<Self>| {
            let open = self.opens == Some(which);
            button(which)
                .icon(if open { "expand_less" } else { "expand_more" })
                .tone(if open { Tone::Accent } else { Tone::Neutral })
                .text(title.to_owned())
                .on_click(cx.listener(move |this, _, _, cx| this.show(Some(which), cx)))
        };
        let payload = &self.payload;
        let from = payload.from_title.as_deref().unwrap_or("Detect it");
        let or = format!("or, from {}, into", payload.into_spoken);
        div()
            .flex_none()
            .h(t.control_height)
            .flex()
            .items_center()
            .gap(t.space_small)
            .child(caption("From", t))
            .child(language("from", from, cx))
            .child(caption("into", t))
            .child(language("into", &payload.into_title, cx))
            .child(caption(or, t))
            .child(language("other", &payload.other_title, cx))
    }

    /// The text and its translation, side by side.
    fn texts(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let pane = || {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .rounded(t.radius_field)
                .bg(t.surface)
        };
        let light = edge_light("light")
            .radius(f32::from(t.radius_field))
            .working(self.payload.page.working)
            .now(self.ticker.now(cx));
        div()
            .size_full()
            .flex()
            .gap(t.space_medium)
            .child(
                pane()
                    .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                        if !window.modifiers().shift {
                            cx.stop_propagation();
                            this.translate(cx);
                        }
                    }))
                    .child(self.writing.clone()),
            )
            .child(pane().child(light).child(self.reading.clone()))
    }

    /// The search and the languages it found.
    fn list(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let search = div()
            .flex_none()
            .w_full()
            .h(t.control_height)
            .px(t.space_medium)
            .flex()
            .items_center()
            .gap(t.space_small)
            .rounded_full()
            .bg(t.surface)
            // design: the magnifier
            .child(symbol("search").size(14.).color(t.muted))
            .child(div().flex_1().min_w_0().child(self.search.clone()));
        let rows = self.found.as_ref().map_or(1, |list| list.rows.max(1));
        let languages = self.languages().enumerate();
        let cells: Vec<AnyElement> = languages
            .map(|(place, language)| self.language(place, language, rows, t, cx))
            .collect();
        let none = self.found.is_some() && cells.is_empty();
        let grid = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .children(cells)
            .when(none, |el| {
                el.flex()
                    .justify_center()
                    .pt(t.space_small)
                    .child(t.text("No language by that name").text_color(t.muted))
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(t.space_small)
            .child(search)
            .child(grid)
    }

    /// A language of the list, in a grid that goes down first.
    fn language(
        &self,
        place: usize,
        language: &Language,
        rows: usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let share = |of: usize| 1. / of as f32;
        let code = language.code.clone();
        let highlight = t.highlight;
        div()
            .id(("language", place))
            .absolute()
            .left(relative((place / rows) as f32 * share(COLUMNS)))
            .top(relative((place % rows) as f32 * share(rows)))
            .w(relative(share(COLUMNS)))
            .h(relative(share(rows)))
            .px(t.space_small)
            .flex()
            .items_center()
            .rounded(t.radius_control)
            .when(language.current, |el| el.bg(t.raised))
            .when(self.marked == Some(place), |el| el.bg(highlight))
            .hover(|style| style.bg(highlight))
            .cursor_pointer()
            .child(
                t.text(language.title.clone())
                    .w_full()
                    .overflow_hidden()
                    .text_ellipsis()
                    .when(language.current, |el| {
                        el.text_color(t.accent).font_weight(t.weight_title)
                    }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick(&code, cx)))
            .into_any_element()
    }

    fn foot(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let (payload, page) = (&self.payload, &self.payload.page);
        let text = self.writing.read(cx).text(cx);
        let texts = self.opens.is_none();
        let off = text.trim().is_empty() || payload.problem.is_some();
        let clear = (texts && !text.is_empty()).then(|| {
            button("clear")
                .tone(Tone::Ghost)
                .text("Clear")
                .on_click(cx.listener(|this, _, _, cx| this.clear(cx)))
        });
        let copy = (page.text.is_some() && !page.working).then(|| {
            button("copy")
                .icon(if page.copied { "check" } else { "copy" })
                .text(if page.copied { "Copied" } else { "Copy" })
                .on_click(|_, _, cx| send("copy", ["page"], cx))
        });
        let translate = texts.then(|| {
            button("translate")
                .tone(Tone::Accent)
                .icon("translate")
                .text("Translate")
                .disabled(off)
                .on_click(cx.listener(|this, _, _, cx| this.translate(cx)))
        });
        let says = caption(payload.caption(), t)
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .when(payload.problem.is_some(), |el| el.text_color(t.danger));
        div()
            .flex_none()
            .h(t.control_height)
            .flex()
            .items_center()
            .gap(t.space_small)
            .child(says)
            .children(clear)
            .children(copy)
            .children(translate)
    }
}

fn caption(text: impl Into<SharedString>, t: &Theme) -> Div {
    t.text(text).text_size(t.text_caption).text_color(t.muted)
}

impl MochiView for Page {
    fn new(value: &Value, init: ViewInit, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let payload: Payload = payload(value);
        let writing = cx.new(|cx| Writing::new(false, cx));
        let reading = cx.new(|cx| Writing::new(true, cx));
        let search = cx.new(|cx| {
            let mut search = TextField::new(cx);
            search.set_placeholder("Search a language", cx);
            search
        });
        let field = writing.read(cx).field().clone();
        field.update(cx, |field, cx| {
            field.set_placeholder("Type or paste a text, then press Enter", cx);
        });
        writing.update(cx, |writing, cx| writing.set_text(&payload.page.source, cx));
        cx.subscribe(
            &field,
            |this: &mut Self, _, event: &TextEvent, cx| match event {
                TextEvent::Changed => this.read(cx),
                // Ctrl+Enter.
                TextEvent::Submit => this.translate(cx),
                TextEvent::Escape => cx.daemon().event(EventKind::Dismiss),
                TextEvent::Up | TextEvent::Down => {}
            },
        )
        .detach();
        let field = reading.read(cx).field().clone();
        cx.subscribe(&field, |_, _, event: &TextEvent, cx| {
            if *event == TextEvent::Escape {
                cx.daemon().event(EventKind::Dismiss);
            }
        })
        .detach();
        cx.subscribe(&search, |this: &mut Self, _, event: &TextEvent, cx| {
            this.searched(event, cx);
        })
        .detach();
        let mut page = Self {
            payload,
            window: init.window,
            writing,
            reading,
            search,
            opens: None,
            asked: String::new(),
            found: None,
            marked: None,
            picks: false,
            wants_keyboard: true,
            ticker: Ticker::new(),
        };
        page.read(cx);
        page
    }

    fn set_payload(&mut self, value: &Value, _: &mut Window, cx: &mut Context<Self>) {
        let puts = self.payload.page.puts;
        self.payload = payload(value);
        let page = &self.payload.page;
        // Another text came to the page, not one typed here and cleared.
        if page.puts != puts && !page.source.is_empty() {
            let source = page.source.clone();
            self.writing
                .update(cx, |writing, cx| writing.set_text(&source, cx));
        }
        self.take_list(cx);
        self.read(cx);
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.wants_keyboard) {
            cx.on_next_frame(window, |this, window, cx| {
                if this.opens.is_some() {
                    this.search
                        .update(cx, |search, cx| search.focus(window, cx));
                } else {
                    this.writing
                        .update(cx, |writing, cx| writing.focus(window, cx));
                }
            });
        }
        let t = cx.theme().clone();
        let moves = self.payload.page.working && self.opens.is_none() && !t.reduced_motion;
        let moves = moves && cx.daemon().shows(&self.window);
        self.ticker.set_running(moves, cx);
        let body = if self.opens.is_some() {
            self.list(&t, cx)
        } else {
            self.texts(&t, cx)
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(t.space_medium)
            // A click on a button leaves the keyboard in the field.
            .on_any_mouse_down(|_, window, _| window.prevent_default())
            .child(self.head(&t, cx))
            .child(div().flex_none().w_full().h(px(BODY)).child(body))
            .child(self.foot(&t, cx))
    }
}

#[cfg(test)]
mod tests {
    use mochi_sdk::ui::theme::ShellFonts;

    use super::*;

    fn state(value: &str) -> Payload {
        // Read as the view gets it.
        payload(&value.parse::<Value>().unwrap_or_default())
    }

    #[test]
    fn the_plugins_state_parses() {
        let translated = state(
            r#"{
                "engine": "on this computer", "problem": null,
                "from": "", "from_title": null,
                "into": "fr", "into_title": "French", "into_spoken": "French",
                "other": "en", "other_title": "English", "other_spoken": "English",
                "picks": 2,
                "list": {
                    "which": "into", "search": "ge", "rows": 12,
                    "columns": [
                        [{"code": "de", "title": "German", "current": false, "marked": true}],
                        [], [], [], []
                    ]
                },
                "page": {
                    "source": "Hello", "source_lines": 1, "puts": 3, "copied": false,
                    "text": "Bonjour", "lines": 1, "right_to_left": null,
                    "from": "English", "into": "French", "engine": "on this computer",
                    "working": false, "step": null
                }
            }"#,
        );
        assert_eq!(translated.from_title, None);
        assert_eq!(translated.page.puts, 3);
        assert_eq!(translated.caption(), "English → French, on this computer");
        let list = translated.list.unwrap_or_default();
        assert_eq!((&*list.which, &*list.search, list.rows), ("into", "ge", 12));
        assert!(list.columns[0][0].marked);
    }

    #[test]
    fn the_caption_says_who_translates_or_why_nobody_does() {
        assert_eq!(state("null").caption(), "");
        let ready = state(r#"{"engine": "with Claude", "page": {}}"#);
        assert_eq!(ready.caption(), "Translates with Claude");
        let problem = state(r#"{"engine": "with Claude", "problem": "Claude is missing"}"#);
        assert_eq!(problem.caption(), "Claude is missing");
        // A language that isn't known has no name.
        let page = r#"{"text": "Bonjour", "from": "", "into": "French", "engine": "with Claude"}"#;
        let unknown = state(&format!(r#"{{"page": {page}}}"#));
        assert_eq!(unknown.caption(), "French, with Claude");
    }

    #[test]
    fn a_translation_is_muted_once_the_text_changed() {
        let t = Theme::new(None, ShellFonts::default());
        let translated = state(r#"{"page": {"source": "Hello ", "text": "Bonjour"}}"#);
        assert_eq!(translated.says("Hello", &t), ("Bonjour", t.foreground));
        assert_eq!(translated.says("Hello you", &t), ("Bonjour", t.muted));

        let working = state(r#"{"page": {"working": true, "error": "Before"}}"#);
        assert_eq!(working.says("", &t), ("Translating…", t.muted));
        let step = state(r#"{"page": {"working": true, "step": "Downloading"}}"#);
        assert_eq!(step.says("", &t), ("Downloading", t.muted));
        let error = state(r#"{"page": {"error": "No network"}}"#);
        assert_eq!(error.says("Hello", &t), ("No network", t.danger));
        assert_eq!(state("{}").says("Hello", &t).0, "");
    }

    #[test]
    fn the_mark_stays_among_the_languages() {
        assert_eq!(step(None, true, 3), Some(0));
        assert_eq!(step(None, false, 3), Some(0));
        assert_eq!(step(Some(0), true, 3), Some(1));
        assert_eq!(step(Some(2), true, 3), Some(2));
        assert_eq!(step(Some(0), false, 3), Some(0));
        assert_eq!(step(Some(5), false, 3), Some(2));
        assert_eq!(step(Some(1), true, 0), None);
    }
}
