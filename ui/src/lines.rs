//! Where the letters of a text go when some are written from right to left:
//! its lines, the cursor and the selection.
//!
//! GPUI wraps such a paragraph wrong: `compute_wrap_boundaries` in its
//! `line_layout.rs` expects each letter to be further right than the one before.
//! So this cuts it in lines and each one is shaped alone, which GPUI does well.
//! Positions in a text are in bytes, and always between two characters.

use std::ops::Range;

/// Some letters drawn as one, on a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Its bytes in the text.
    pub bytes: Range<usize>,
    /// From the start of the line, in pixels.
    pub left: f32,
    pub right: f32,
    /// Read from right to left.
    pub backward: bool,
}

impl Cell {
    /// Where the cursor is before its first letter, or after its last.
    fn edge(&self, after: bool) -> f32 {
        if self.backward == after {
            self.left
        } else {
            self.right
        }
    }
}

/// A line as it's drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    /// Its bytes in the text, with the space it was cut at but not the newline.
    pub bytes: Range<usize>,
    /// Its paragraph goes on on the next line.
    pub cut: bool,
    /// Its paragraph is written from right to left.
    pub backward: bool,
    /// Where it starts in the pane.
    pub left: f32,
    pub width: f32,
    /// From left to right.
    pub cells: Vec<Cell>,
}

/// Whether a letter is written from right to left, or nothing for what goes
/// with the letters around it, like a digit or a space.
fn backward(letter: char) -> Option<bool> {
    match letter {
        '\u{200f}' => Some(true),
        letter if !letter.is_alphabetic() => None,
        '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}' => Some(true),
        '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}' => Some(true),
        _ => Some(false),
    }
}

/// Whether a text has letters written from right to left.
pub fn mixed(text: &str) -> bool {
    text.chars().any(|letter| backward(letter) == Some(true))
}

/// The paragraphs of a text and whether each is written from right to left. The
/// first letter says it, or the paragraph before when there is none.
pub fn paragraphs(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut start = 0;
    let mut before = false;
    let paragraph = |paragraph: &str| {
        before = paragraph.chars().find_map(backward).unwrap_or(before);
        let bytes = start..start + paragraph.len();
        start = bytes.end + 1;
        (bytes, before)
    };
    text.split('\n').map(paragraph).collect()
}

/// The cells of a line, from its glyphs, each with its place in the line's
/// bytes and in pixels. They come from left to right, or from right to left in a
/// paragraph that goes this way. `bytes` is the line in the text, and `mark` how
/// many bytes were put before it.
pub fn cells(
    mut glyphs: Vec<(usize, f32)>,
    width: f32,
    bytes: &Range<usize>,
    mark: usize,
    base: bool,
) -> Vec<Cell> {
    if glyphs.first().map(|first| first.1) > glyphs.last().map(|last| last.1) {
        glyphs.reverse();
    }
    glyphs.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut cells: Vec<Cell> = Vec::new();
    for (byte, left) in glyphs {
        if let Some(last) = cells.last_mut() {
            if last.bytes.start == byte {
                continue;
            }
            last.right = left.max(last.left);
        }
        cells.push(Cell {
            bytes: byte..byte,
            left,
            right: width.max(left),
            backward: base,
        });
    }
    let mut starts: Vec<usize> = cells.iter().map(|cell| cell.bytes.start).collect();
    starts.sort_unstable();
    for cell in &mut cells {
        let next = starts.partition_point(|start| *start <= cell.bytes.start);
        cell.bytes.end = starts.get(next).copied().unwrap_or(mark + bytes.len());
    }
    // The mark isn't in the text.
    cells.retain(|cell| cell.bytes.start >= mark);
    for cell in &mut cells {
        cell.bytes = cell.bytes.start - mark + bytes.start..cell.bytes.end - mark + bytes.start;
    }
    // Two neighbors that follow each other in the text say how it's read there.
    let spans: Vec<Range<usize>> = cells.iter().map(|cell| cell.bytes.clone()).collect();
    for (place, pair) in spans.windows(2).enumerate() {
        let read = match pair {
            [left, right] if left.end == right.start => false,
            [left, right] if right.end == left.start => true,
            _ => continue,
        };
        for cell in cells.iter_mut().skip(place).take(2) {
            cell.backward = read;
        }
    }
    cells
}

/// Cuts a paragraph in lines no wider than `room`, at its spaces when it can.
/// `cells` are the ones of the whole paragraph on one line.
pub fn cut(text: &str, cells: &[Cell], bytes: &Range<usize>, room: f32) -> Vec<Range<usize>> {
    let mut cells: Vec<&Cell> = cells.iter().collect();
    cells.sort_unstable_by_key(|cell| cell.bytes.start);
    let mut lines = Vec::new();
    let mut start = bytes.start;
    // The width of the line so far, and of its last word.
    let (mut line, mut word) = (0., 0.);
    let mut word_start = start;
    for cell in cells {
        let width = cell.right - cell.left;
        let space = text
            .get(cell.bytes.clone())
            .is_some_and(|letters| letters.chars().all(char::is_whitespace));
        if space {
            // One at the end of a line can go past it.
            line += width;
            word = 0.;
            word_start = cell.bytes.end;
            continue;
        }
        if line + width > room && cell.bytes.start > start {
            // A word wider than the pane is cut where it is.
            let whole = word_start > start;
            let at = if whole { word_start } else { cell.bytes.start };
            lines.push(start..at);
            start = at;
            line = if whole { word } else { 0. };
            word = line;
            word_start = start;
        }
        line += width;
        word += width;
    }
    lines.push(start..bytes.end);
    lines
}

impl Line {
    /// Where the cursor is on this line, in the pane, before the byte `at`.
    fn cursor(&self, at: usize) -> f32 {
        let holds = |cell: &&Cell| cell.bytes.contains(&at);
        let last = || self.cells.iter().max_by_key(|cell| cell.bytes.end);
        self.left
            + match (self.cells.iter().find(holds), last()) {
                (Some(cell), _) => cell.edge(false),
                (None, Some(cell)) => cell.edge(true),
                (None, None) => 0.,
            }
    }

    /// The place in the text closest to `x`.
    fn closest(&self, text: &str, x: f32) -> usize {
        let x = x - self.left;
        let cell = self
            .cells
            .iter()
            .find(|cell| x < cell.right)
            .or(self.cells.last());
        let Some(cell) = cell else {
            return self.bytes.start;
        };
        let right = x >= (cell.left + cell.right) / 2.;
        let at = if right == cell.backward {
            cell.bytes.start
        } else {
            cell.bytes.end
        };
        // After the space a line was cut at is the start of the next line.
        let line = text.get(self.bytes.clone()).unwrap_or_default();
        let end = match line.char_indices().next_back() {
            Some((last, letter)) if self.cut && letter.is_whitespace() => self.bytes.start + last,
            _ => self.bytes.end,
        };
        at.min(end)
    }
}

/// The line the byte `at` is on, and where the cursor is before it.
pub fn cursor(lines: &[Line], at: usize) -> (usize, f32) {
    let on = lines.partition_point(|line| line.bytes.start <= at);
    let on = on.saturating_sub(1);
    (on, lines.get(on).map_or(0., |line| line.cursor(at)))
}

/// The place in the text closest to a point, whose height is in lines.
pub fn closest(lines: &[Line], text: &str, x: f32, y: f32) -> usize {
    let on = (y.max(0.) as usize).min(lines.len().saturating_sub(1));
    lines.get(on).map_or(0, |line| line.closest(text, x))
}

/// What to color for a selection: the line, and from where to where in the
/// pane. A newline in it is `newline` wide.
pub fn selected(lines: &[Line], bytes: &Range<usize>, newline: f32) -> Vec<(usize, f32, f32)> {
    let mut spans: Vec<(usize, f32, f32)> = Vec::new();
    for (on, line) in lines.iter().enumerate() {
        for cell in &line.cells {
            if cell.bytes.start < bytes.start || cell.bytes.start >= bytes.end {
                continue;
            }
            let (left, right) = (line.left + cell.left, line.left + cell.right);
            match spans.last_mut() {
                Some((last, _, end)) if *last == on && (*end - left).abs() < 0.01 => *end = right,
                _ => spans.push((on, left, right)),
            }
        }
        let end = line.bytes.end;
        if !line.cut && bytes.start <= end && end < bytes.end {
            let x = if line.backward {
                line.left - newline
            } else {
                line.left + line.width
            };
            spans.push((on, x, x + newline));
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line whose letters are ten pixels wide, drawn in the order given.
    fn drawn(text: &str, order: &[usize], backward: bool) -> Vec<Cell> {
        let glyphs = order.iter().enumerate();
        let mut glyphs: Vec<_> = glyphs
            .map(|(place, byte)| (*byte, place as f32 * 10.))
            .collect();
        if backward {
            glyphs.reverse();
        }
        let width = order.len() as f32 * 10.;
        cells(glyphs, width, &(0..text.len()), 0, backward)
    }

    fn line(text: &str, order: &[usize], backward: bool) -> Line {
        Line {
            bytes: 0..text.len(),
            backward,
            width: order.len() as f32 * 10.,
            cells: drawn(text, order, backward),
            ..Line::default()
        }
    }

    #[test]
    fn a_paragraph_goes_the_way_of_its_first_letter() {
        let text = "9:15 שלום\n\n12\nHello שלום\n\nمرحبا";
        let ways: Vec<bool> = paragraphs(text).into_iter().map(|(_, way)| way).collect();
        assert_eq!(ways, [true, true, true, false, false, true]);
        assert_eq!(paragraphs("a\nbc")[1].0, 2..4);
        assert_eq!(paragraphs(""), [(0..0, false)]);
        assert!(mixed(text));
        assert!(!mixed("Où est-ce ? 明日 9:15"));
    }

    #[test]
    fn letters_are_found_in_the_order_they_are_read() {
        // Two letters of two bytes each, after a mark of three.
        let glyphs = vec![(0, 20.), (3, 10.), (5, 0.)];
        let cells = cells(glyphs, 20., &(7..11), 3, true);
        let bytes: Vec<_> = cells.iter().map(|cell| cell.bytes.clone()).collect();
        assert_eq!(bytes, [9..11, 7..9]);
        assert_eq!((cells[1].left, cells[1].right), (10., 20.));
        assert!(cells.iter().all(|cell| cell.backward));
    }

    #[test]
    fn the_cursor_follows_the_reading_order() {
        // "אב 12" is drawn "12 בא".
        let line = line("אב 12", &[5, 6, 4, 2, 0], true);
        let at = |byte| cursor(std::slice::from_ref(&line), byte).1;
        assert_eq!([at(0), at(2), at(4)], [50., 40., 30.]);
        // Inside the number it goes from left to right.
        assert_eq!([at(5), at(6), at(7)], [0., 10., 20.]);

        let closest = |x| closest(std::slice::from_ref(&line), "אב 12", x, 0.);
        assert_eq!([closest(49.), closest(41.), closest(99.)], [0, 2, 0]);
        assert_eq!([closest(-5.), closest(9.), closest(18.)], [5, 6, 7]);
    }

    #[test]
    fn a_selection_can_be_in_two_parts() {
        let line = line("אב 12", &[5, 6, 4, 2, 0], true);
        let lines = [line];
        // The second letter, the space and the first digit.
        assert_eq!(selected(&lines, &(2..6), 4.), [(0, 0., 10.), (0, 20., 40.)]);
        // All of it with the newline after it.
        assert_eq!(selected(&lines, &(0..8), 4.), [(0, 0., 50.), (0, -4., 0.)]);
        assert_eq!(selected(&lines, &(3..3), 4.), []);
    }

    #[test]
    fn a_paragraph_is_cut_at_its_spaces() {
        let text = "אב גד הוז";
        let order: Vec<usize> = text.char_indices().map(|(byte, _)| byte).rev().collect();
        let cells = drawn(text, &order, true);
        let cut = |room| -> Vec<&str> {
            let lines = cut(text, &cells, &(0..text.len()), room);
            lines.into_iter().map(|bytes| &text[bytes]).collect()
        };
        assert_eq!(cut(90.), [text]);
        assert_eq!(cut(50.), ["אב גד ", "הוז"]);
        assert_eq!(cut(40.), ["אב ", "גד ", "הוז"]);
        // Narrower than a word, or than a letter.
        assert_eq!(cut(20.), ["אב ", "גד ", "הו", "ז"]);
        assert_eq!(cut(1.).len(), 7);
        assert_eq!(super::cut("", &[], &(0..0), 50.).len(), 1);
    }

    #[test]
    fn a_click_past_a_line_that_was_cut_stays_on_it() {
        let text = "אב גד";
        let mut line = line("אב ", &[4, 2, 0], true);
        line.cut = true;
        assert_eq!(line.closest(text, -20.), 4);
        line.cut = false;
        assert_eq!(line.closest(text, -20.), 5);
        assert_eq!(cursor(&[], 3), (0, 0.));
        assert_eq!(closest(&[], "", 3., 3.), 0);
    }
}
