//! A text to write or to read, in a pane that scrolls. The kit's field has the
//! text, the keys and the clipboard, and draws it too, unless some of it is
//! written from right to left: then this draws the lines of [`crate::lines`].

use std::ops::Range;

use mochi_sdk::gpui::{
    AbsoluteLength, Action, App, AppContext as _, AvailableSpace, Bounds, ClipboardItem,
    ContentMask, Context, CursorStyle, DecorationRun, Div, Element, ElementId, Entity,
    EntityInputHandler as _, Font, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, LineLayout, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    ShapedLine, SharedString, Style, Styled as _, TextAlign, TextRun, TextStyle, Window, canvas,
    div, fill, point, px, relative, size,
};
use mochi_sdk::ui::ActiveTheme as _;
use mochi_sdk::ui::scroll::scroll_area;
use mochi_sdk::ui::text_field::{self as keys, TextField};
use mochi_sdk::ui::theme::LINE_HEIGHT;

use crate::lines::{self, Line};

/// Before a line, they have it drawn the way of its paragraph.
const RIGHT_TO_LEFT: char = '\u{200f}';
const LEFT_TO_RIGHT: char = '\u{200e}';

/// The lines of a text at some width, once shaped.
#[derive(Default)]
struct Drawn {
    text: String,
    width: Pixels,
    font: Option<(Font, AbsoluteLength)>,
    lines: Vec<Line>,
    shaped: Vec<ShapedLine>,
}

pub struct Writing {
    field: Entity<TextField>,
    reads: bool,
    color: Option<Hsla>,
    scroll: ScrollHandle,
    /// Some of the text is written from right to left.
    mixed: bool,
    drawn: Drawn,
    /// Where the text was drawn last.
    bounds: Bounds<Pixels>,
    /// Where the cursor was at the last look, and the length of the text.
    seen: (usize, usize),
    /// The last selection made here, and which of its ends has the cursor.
    placed: (Range<usize>, usize),
    /// Where the selection being made with the mouse started.
    selecting: Option<usize>,
    /// The x that up and down keep through short lines, for this cursor.
    goal: Option<(usize, f32)>,
    /// The next arrow is one this turned around.
    turned: bool,
}

impl Writing {
    /// A field to write in, or with `reads` only to read and select.
    pub fn new(reads: bool, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            let mut field = TextField::area(cx);
            field.set_read_only(reads, cx);
            field
        });
        cx.observe(&field, |this, field, cx| {
            this.mixed = lines::mixed(field.read(cx).text());
            cx.notify();
        })
        .detach();
        Self {
            field,
            reads,
            color: None,
            scroll: ScrollHandle::new(),
            mixed: false,
            drawn: Drawn::default(),
            bounds: Bounds::default(),
            seen: (0, 0),
            placed: (0..0, 0),
            selecting: None,
            goal: None,
            turned: false,
        }
    }

    pub fn field(&self) -> &Entity<TextField> {
        &self.field
    }

    pub fn text<'a>(&self, cx: &'a App) -> &'a str {
        self.field.read(cx).text()
    }

    /// Puts a text there. One to read shows from its start.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text(cx) == text {
            return;
        }
        if self.reads {
            self.scroll.set_offset(Point::default());
        }
        self.mixed = lines::mixed(text);
        self.field.update(cx, |field, cx| field.set_text(text, cx));
        cx.notify();
    }

    pub fn set_color(&mut self, color: Hsla, cx: &mut Context<Self>) {
        if self.color != Some(color) {
            self.color = Some(color);
            self.field
                .update(cx, |field, cx| field.set_color(color, cx));
            cx.notify();
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// Where the cursor is in the text.
    fn cursor(&self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        let selection = self.field.read(cx).selection();
        if self.placed.0 == selection {
            return self.placed.1;
        }
        let of = |field: &mut TextField, cx: &mut Context<TextField>| {
            field.selected_text_range(true, window, cx)
        };
        let reversed = self.field.update(cx, of).is_some_and(|it| it.reversed);
        if reversed {
            selection.start
        } else {
            selection.end
        }
    }

    /// The end of the selection that stays when the cursor moves.
    fn anchor(&self, cursor: usize, cx: &App) -> usize {
        let selection = self.field.read(cx).selection();
        if cursor == selection.start {
            selection.end
        } else {
            selection.start
        }
    }

    fn select(
        &mut self,
        anchor: usize,
        cursor: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = anchor.min(cursor)..anchor.max(cursor);
        self.placed = (range.clone(), cursor);
        self.field.update(cx, |field, cx| {
            let before = |at| field.text().get(..at).unwrap_or_default();
            let place = |at| before(at).encode_utf16().count();
            let range = place(range.start)..place(range.end);
            field.set_selected_text_range(range, window, cx);
        });
    }

    fn line_height(&self) -> f32 {
        f32::from(self.bounds.size.height) / self.drawn.lines.len().max(1) as f32
    }

    /// The place in the text under the pointer, or the closest to it.
    fn under(&self, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if self.mixed {
            let at = pointer - self.bounds.origin;
            let line = f32::from(at.y) / self.line_height().max(1.);
            let at = lines::closest(&self.drawn.lines, &self.drawn.text, at.x.into(), line);
            // The text can be another one since it was drawn.
            return self.text(cx).floor_char_boundary(at);
        }
        self.field.update(cx, |field, cx| {
            let at = field.character_index_for_point(pointer, window, cx);
            bytes(field.text(), at.unwrap_or_default())
        })
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        let at = self.under(event.position, window, cx);
        let text = self.text(cx);
        let range = match event.click_count {
            2 => keys::word_around(text, at),
            n if n > 2 => keys::line_start(text, at)..keys::line_end(text, at),
            _ => {
                let start = if event.modifiers.shift {
                    let cursor = self.cursor(window, cx);
                    self.anchor(cursor, cx)
                } else {
                    at
                };
                self.selecting = Some(start);
                start..at
            }
        };
        self.select(range.start, range.end, window, cx);
        self.share(cx);
    }

    /// The pane around the text takes clicks too.
    fn around(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.scroll.bounds().contains(&event.position) {
            self.mouse_down(event, window, cx);
        } else if !self.mixed {
            // The kit's field selects there.
            self.selecting = None;
        }
    }

    /// Pastes the text selected last anywhere, as on any Linux desktop.
    fn middle_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        let selected = cx.read_from_primary().and_then(|item| item.text());
        if let Some(text) = selected.filter(|_| !self.reads) {
            let at = self.under(event.position, window, cx);
            self.select(at, at, window, cx);
            self.field.update(cx, |field, cx| {
                field.replace_text_in_range(None, &text, window, cx);
            });
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(start) = self.selecting
            && event.pressed_button == Some(MouseButton::Left)
        {
            let at = self.under(event.position, window, cx);
            self.select(start, at, window, cx);
        }
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        if self.selecting.take().is_some() {
            self.share(cx);
        }
    }

    /// Gives the selection to a middle click elsewhere.
    fn share(&self, cx: &mut Context<Self>) {
        let field = self.field.read(cx);
        let selected = field.text().get(field.selection()).unwrap_or_default();
        if !selected.is_empty() {
            cx.write_to_primary(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    /// Moves the cursor a line up or down. The kit's field would count lines
    /// that aren't the ones drawn here.
    fn vertical(&mut self, up: bool, selects: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor(window, cx);
        let anchor = self.anchor(cursor, cx);
        let (line, x) = lines::cursor(&self.drawn.lines, cursor);
        let goal = self.goal.filter(|(at, _)| *at == cursor);
        let x = goal.map_or(x, |(_, x)| x);
        let to = match line.checked_add_signed(if up { -1 } else { 1 }) {
            None => 0,
            Some(line) if line >= self.drawn.lines.len() => self.drawn.text.len(),
            Some(line) => lines::closest(&self.drawn.lines, &self.drawn.text, x, line as f32),
        };
        self.goal = Some((to, x));
        self.select(if selects { anchor } else { to }, to, window, cx);
    }

    /// Whether the paragraph with the cursor is written from right to left.
    fn backward(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mixed {
            return false;
        }
        let cursor = self.cursor(window, cx);
        let (line, _) = lines::cursor(&self.drawn.lines, cursor);
        self.drawn.lines.get(line).is_some_and(|line| line.backward)
    }

    /// Scrolls to the cursor when it's out of view.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.cursor(window, cx);
        let (top, bottom) = if self.mixed {
            let (line, _) = lines::cursor(&self.drawn.lines, cursor);
            let height = self.line_height();
            (line as f32 * height, (line + 1) as f32 * height)
        } else {
            let bounds = self.field.update(cx, |field, cx| {
                let before = field.text().get(..cursor).unwrap_or_default();
                let at = before.encode_utf16().count();
                field.bounds_for_range(at..at, Bounds::default(), window, cx)
            });
            let Some(bounds) = bounds else {
                return;
            };
            (bounds.top().into(), bounds.bottom().into())
        };
        let view = f32::from(self.scroll.bounds().size.height);
        let from = -f32::from(self.scroll.offset().y);
        let to = if bottom > from + view {
            bottom - view
        } else {
            from.min(top)
        };
        if to != from {
            self.scroll.set_offset(point(px(0.), px(-to)));
            cx.notify();
        }
    }

    /// Cuts and shapes the text for a width, unless it's done.
    fn draw(&mut self, width: Pixels, style: &TextStyle, window: &Window, cx: &App) -> usize {
        let text = self.field.read(cx).text();
        let font = Some((style.font(), style.font_size));
        let same = self.drawn.width == width && self.drawn.font == font;
        if same && self.drawn.text == text {
            return self.drawn.lines.len();
        }
        let mut drawn = Drawn {
            text: text.to_owned(),
            width,
            font,
            ..Drawn::default()
        };
        for (bytes, backward) in lines::paragraphs(text) {
            let (_, whole) = shape(text, &bytes, backward, style, window);
            let cut = lines::cut(text, &whole, &bytes, width.into());
            let last = cut.len();
            for (place, bytes) in cut.into_iter().enumerate() {
                let (shaped, cells) = shape(text, &bytes, backward, style, window);
                let long = shaped.width();
                let left = if backward { width - long } else { px(0.) };
                drawn.lines.push(Line {
                    bytes,
                    cut: place + 1 < last,
                    backward,
                    left: left.into(),
                    width: long.into(),
                    cells,
                });
                drawn.shaped.push(shaped);
            }
        }
        self.drawn = drawn;
        self.drawn.lines.len()
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        self.bounds = bounds;
        let (height, theme) = (window.line_height(), cx.theme());
        let (accent, ink, bar) = (theme.accent, theme.on_accent, theme.foreground);
        let color = window.text_style().color;
        let top = |line: usize| bounds.top() + height * line as f32;
        let field = self.field.read(cx);
        let focused = field.is_focused(window);
        let selection = field.selection();
        for (place, line) in self.drawn.shaped.iter().enumerate() {
            let left = self.drawn.lines.get(place).map_or(0., |line| line.left);
            let at = point(bounds.left() + px(left), top(place));
            paint(line, color, at, window, cx);
        }
        if !focused {
            return;
        }
        // As the kit's field has it, a third of a letter's size.
        let newline = f32::from(size_of(window)) / 3.;
        for (place, left, right) in lines::selected(&self.drawn.lines, &selection, newline) {
            let quad = Bounds::from_corners(
                point(bounds.left() + px(left), top(place)),
                point(bounds.left() + px(right), top(place + 1)),
            );
            window.paint_quad(fill(quad, accent));
            // The letters on it again, in their color there.
            let line = self
                .drawn
                .lines
                .get(place)
                .zip(self.drawn.shaped.get(place));
            if let Some((line, shaped)) = line {
                let at = point(bounds.left() + px(line.left), top(place));
                window.with_content_mask(Some(ContentMask { bounds: quad }), |window| {
                    paint(shaped, ink, at, window, cx);
                });
            }
        }
        if selection.is_empty() && !self.reads {
            let (line, x) = lines::cursor(&self.drawn.lines, selection.end);
            // design: the kit's cursor
            let bar_width = px(1.5);
            let x = px(x).clamp(px(0.), (bounds.size.width - bar_width).max(px(0.)));
            let at = point(bounds.left() + x, top(line));
            window.paint_quad(fill(Bounds::new(at, size(bar_width, height)), bar));
        }
    }
}

/// A place in a text counted in UTF-16, as input methods do, in its bytes.
fn bytes(text: &str, utf16: usize) -> usize {
    let mut left = utf16;
    let mut letters = text.char_indices();
    let past = letters.find(|(_, letter)| {
        let end = left == 0;
        left = left.saturating_sub(letter.len_utf16());
        end
    });
    past.map_or(text.len(), |(at, _)| at)
}

fn size_of(window: &Window) -> Pixels {
    window.text_style().font_size.to_pixels(window.rem_size())
}

/// Shapes a part of a text on one line, with the way of its paragraph.
fn shape(
    text: &str,
    bytes: &Range<usize>,
    backward: bool,
    style: &TextStyle,
    window: &Window,
) -> (ShapedLine, Vec<lines::Cell>) {
    let mark = if backward {
        RIGHT_TO_LEFT
    } else {
        LEFT_TO_RIGHT
    };
    let line = text.get(bytes.clone()).unwrap_or_default();
    let line = SharedString::from(format!("{mark}{line}"));
    let run = TextRun {
        len: line.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let size = style.font_size.to_pixels(window.rem_size());
    let shaped = window.text_system().shape_line(line, size, &[run], None);
    let glyphs = shaped.runs.iter().flat_map(|run| run.glyphs.iter());
    let glyphs = glyphs.map(|glyph| (glyph.index, f32::from(glyph.position.x)));
    let glyphs = glyphs.collect();
    let width = shaped.width().into();
    let cells = lines::cells(glyphs, width, bytes, mark.len_utf8(), backward);
    (shaped, cells)
}

/// Draws a line in one color.
fn paint(line: &LineLayout, color: Hsla, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let height = window.line_height();
    let run = DecorationRun {
        len: line.len as u32,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let _ = line.paint(at, height, TextAlign::Left, None, &[run], window, cx);
}

/// Turns an arrow around where the text goes from right to left, so that it
/// moves the cursor the way it points.
fn turn<A: Action + Default, B: Action + Default>(element: Div, cx: &mut Context<Writing>) -> Div {
    element
        .capture_action(cx.listener(|this, _: &A, window, cx| this.turn::<B>(window, cx)))
        .capture_action(cx.listener(|this, _: &B, window, cx| this.turn::<A>(window, cx)))
}

/// Up and down where this draws the lines.
fn vertical<A: Action>(element: Div, up: bool, selects: bool, cx: &mut Context<Writing>) -> Div {
    element.capture_action(cx.listener(move |this, _: &A, window, cx| {
        if this.mixed {
            cx.stop_propagation();
            this.vertical(up, selects, window, cx);
        }
    }))
}

impl Writing {
    /// Sends the arrow the other way, where the text goes from right to left.
    fn turn<B: Action + Default>(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.turned) {
            return;
        }
        if self.backward(window, cx) {
            cx.stop_propagation();
            self.turned = true;
            window.dispatch_action(Box::new(B::default()), cx);
        }
    }

    /// Looks for the cursor after this frame, once the text is drawn, when it
    /// moved.
    fn look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let seen = (self.cursor(window, cx), self.text(cx).len());
        if self.seen != seen && !self.reads {
            self.seen = seen;
            cx.on_next_frame(window, Self::follow);
        }
    }
}

impl Render for Writing {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.look(window, cx);
        let t = cx.theme();
        let (size, background) = (t.text_body, t.surface);
        let field = self.field.clone();
        let content = div()
            .flex_none()
            .w_full()
            .min_h_full()
            .font_family(t.font_family.clone())
            .text_size(size)
            .line_height((size * LINE_HEIGHT).round())
            .text_color(self.color.unwrap_or(t.foreground));
        let content = if self.mixed {
            content
                .relative()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
                .on_mouse_down(MouseButton::Middle, cx.listener(Self::middle_down))
                .child(Text(cx.entity()))
                // The field still has the keys, out of sight.
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h(px(0.))
                        .overflow_hidden()
                        .child(field),
                )
        } else {
            // In a row the field is as tall as the pane, and all of it takes
            // clicks.
            content.flex().child(field)
        };
        let writing = cx.entity();
        let root = div()
            .size_full()
            .p(t.space_medium)
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::around))
            .child(
                scroll_area("text")
                    .track(&self.scroll)
                    .size_full()
                    .fade_color(background)
                    .child(content),
            )
            .child(canvas(|_, _, _| (), |_, (), window, _| drags(writing, window)).absolute());
        let root = turn::<keys::Left, keys::Right>(root, cx);
        let root = turn::<keys::SelectLeft, keys::SelectRight>(root, cx);
        let root = turn::<keys::WordLeft, keys::WordRight>(root, cx);
        let root = turn::<keys::SelectWordLeft, keys::SelectWordRight>(root, cx);
        let root = vertical::<keys::Up>(root, true, false, cx);
        let root = vertical::<keys::Down>(root, false, false, cx);
        let root = vertical::<keys::SelectUp>(root, true, true, cx);
        vertical::<keys::SelectDown>(root, false, true, cx)
    }
}

/// The lines a [`Writing`] draws itself.
struct Text(Entity<Writing>);

impl Element for Text {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let height = window.line_height();
        let writing = self.0.clone();
        // The style of the text is only known here, and the width only there.
        let text_style = window.text_style();
        let layout = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let Some(width) = width else {
                return size(px(0.), height);
            };
            let lines = writing.update(cx, |writing, cx| {
                writing.draw(width, &text_style, window, cx)
            });
            size(width, height * lines as f32)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let style = window.text_style();
        self.0.update(cx, |writing, cx| {
            writing.draw(bounds.size.width, &style, window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0
            .update(cx, |writing, cx| writing.paint(bounds, window, cx));
    }
}

/// Has a selection being made follow the pointer, out of the pane too.
fn drags(writing: Entity<Writing>, window: &mut Window) {
    let moved = writing.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() {
            moved.update(cx, |writing, cx| writing.mouse_move(event, window, cx));
        }
    });
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() && event.button == MouseButton::Left {
            writing.update(cx, |writing, cx| writing.mouse_up(cx));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_in_utf16_is_found_in_the_bytes() {
        let text = "aש🙂b";
        let places = [0, 1, 2, 4, 5, 9].map(|utf16| bytes(text, utf16));
        assert_eq!(places, [0, 1, 3, 7, 8, 8]);
        // In the middle of a character is after it.
        assert_eq!(bytes(text, 3), 7);
        assert_eq!(bytes("", 2), 0);
    }
}
