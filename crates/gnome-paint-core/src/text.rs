//! Text while it is being typed.
//!
//! What counts as a word follows Paint.NET 3.36 (`TextTool`), MIT License; see
//! `LICENSES/Paint.NET.txt`.

use crate::raster::Point;

/// How far a key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Char,
    Word,
}

/// Characters of the same kind make a word; the others stand alone.
#[derive(PartialEq, Eq)]
enum Kind {
    Alphanumeric,
    Space,
    Punctuation,
    Alone,
}

fn kind(c: char) -> Kind {
    match c {
        '\n' => Kind::Alone,
        _ if c.is_alphanumeric() => Kind::Alphanumeric,
        _ if c.is_whitespace() => Kind::Space,
        _ if c.is_ascii_punctuation() => Kind::Punctuation,
        _ => Kind::Alone,
    }
}

/// How many bytes `step` takes off the front of `chars`.
fn reach(mut chars: impl Iterator<Item = char>, step: Step) -> usize {
    let Some(first) = chars.next() else { return 0 };
    let first_kind = kind(first);
    let more = step == Step::Word && first_kind != Kind::Alone;
    let rest = chars.take_while(|c| more && kind(*c) == first_kind);
    first.len_utf8() + rest.map(char::len_utf8).sum::<usize>()
}

/// A text with a cursor in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    /// In bytes from the start, always between two characters.
    cursor: usize,
}

impl TextBuffer {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Puts the cursor at byte `index`, or before the character that is there.
    pub fn set_cursor(&mut self, index: usize) {
        self.cursor = self.text.floor_char_boundary(index);
    }

    /// Types `text`. Control characters other than new lines and tabs are
    /// left out.
    pub fn insert(&mut self, text: &str) {
        let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
        text.retain(|c| !c.is_control() || c == '\n' || c == '\t');
        self.text.insert_str(self.cursor, &text);
        self.cursor += text.len();
    }

    fn before(&self, step: Step) -> usize {
        self.cursor - reach(self.text[..self.cursor].chars().rev(), step)
    }

    fn after(&self, step: Step) -> usize {
        self.cursor + reach(self.text[self.cursor..].chars(), step)
    }

    pub fn left(&mut self, step: Step) {
        self.cursor = self.before(step);
    }

    pub fn right(&mut self, step: Step) {
        self.cursor = self.after(step);
    }

    pub fn backspace(&mut self, step: Step) {
        let start = self.before(step);
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    pub fn delete(&mut self, step: Step) {
        let end = self.after(step);
        self.text.replace_range(self.cursor..end, "");
    }

    /// To the start of the line, or of `all`.
    pub fn home(&mut self, all: bool) {
        let line = self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
        self.cursor = if all { 0 } else { line };
    }

    /// To the end of the line, or of `all`.
    pub fn end(&mut self, all: bool) {
        let rest = &self.text[self.cursor..];
        let line = rest.find('\n').unwrap_or(rest.len());
        self.cursor += if all { rest.len() } else { line };
    }
}

/// How a text looks in the picture; the core cannot draw letters itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextLook {
    /// How much of each pixel the letters cover, 255 being all of it.
    pub pixels: Vec<(Point, u8)>,
    /// The left top corner of the box around it, and the one right below it.
    pub bounds: (Point, Point),
    /// The top of the cursor, and its height.
    pub caret: (Point, i32),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer with `|` marking the cursor.
    fn buffer(marked: &str) -> TextBuffer {
        let mut b = TextBuffer::default();
        b.insert(&marked.replace('|', ""));
        b.set_cursor(marked.find('|').unwrap());
        b
    }

    fn marked(b: &TextBuffer) -> String {
        format!("{}|{}", &b.text()[..b.cursor()], &b.text()[b.cursor()..])
    }

    fn check(f: impl Fn(&mut TextBuffer), cases: &[(&str, &str)]) {
        for (from, to) in cases {
            let mut b = buffer(from);
            f(&mut b);
            assert_eq!(marked(&b), *to, "from {from:?}");
        }
    }

    #[test]
    fn typing_goes_where_the_cursor_is() {
        check(|b| b.insert("né"), &[("|", "né|"), ("a|b", "ané|b")]);
        check(|b| b.insert("1\r\n2\r3\u{7}\t4"), &[("|", "1\n2\n3\t4|")]);
    }

    #[test]
    fn cursor_stays_between_characters() {
        let mut b = buffer("|aéb");
        for (to, at) in [(1, 1), (2, 1), (3, 3), (99, 4)] {
            b.set_cursor(to);
            assert_eq!(b.cursor(), at);
        }
    }

    #[test]
    fn moves_by_characters() {
        check(|b| b.left(Step::Char), &[("|a", "|a"), ("aé|", "a|é"), ("a\n|b", "a|\nb")]);
        check(|b| b.right(Step::Char), &[("a|", "a|"), ("a|éb", "aé|b"), ("a|\nb", "a\n|b")]);
    }

    #[test]
    fn moves_by_words() {
        check(
            |b| b.left(Step::Word),
            &[
                ("ab c1é|", "ab |c1é"),
                ("ab  |c", "ab|  c"),
                ("a?!|", "a|?!"),
                ("a ?|", "a |?"),
                ("a€€|", "a€|€"),
                ("?€|", "?|€"),
                ("€?|", "€|?"),
                ("a \n|b", "a |\nb"),
                ("a\n  |", "a\n|  "),
            ],
        );
        check(
            |b| b.right(Step::Word),
            &[("|c1é ab", "c1é| ab"), ("a|  b", "a  |b"), ("|?!a", "?!|a"), ("a| \nb", "a |\nb"), ("|\n\na", "\n|\na")],
        );
    }

    #[test]
    fn deletes() {
        check(|b| b.backspace(Step::Char), &[("aé|b", "a|b"), ("|a", "|a"), ("a\n|b", "a|b")]);
        check(|b| b.backspace(Step::Word), &[("one two|!", "one |!")]);
        check(|b| b.delete(Step::Char), &[("a|éb", "a|b"), ("a|", "a|"), ("a|\nb", "a|b")]);
        check(|b| b.delete(Step::Word), &[("|one two", "| two")]);
    }

    #[test]
    fn home_and_end() {
        check(|b| b.home(false), &[("ab\ncd|e\nf", "ab\n|cde\nf"), ("ab|", "|ab"), ("a\n|b", "a\n|b")]);
        check(|b| b.end(false), &[("ab\nc|de\nf", "ab\ncde|\nf"), ("|ab", "ab|"), ("a|\nb", "a|\nb")]);
        check(|b| b.home(true), &[("ab\ncd|e\nf", "|ab\ncde\nf")]);
        check(|b| b.end(true), &[("ab\nc|de\nf", "ab\ncde\nf|")]);
    }
}
