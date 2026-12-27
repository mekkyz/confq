//! `.properties`, read as `java.util.Properties` does it.

use super::Reading;
use crate::lines::{line_end, next_line, slice, text_start};
use crate::problem::Result;
use crate::text::Span;
use std::borrow::Cow;
use std::fmt::Write;

const BLANKS: [char; 3] = [' ', '\t', '\u{C}'];

/// One line for Java, which can go on over several lines of the text.
struct Line {
    /// Without the `\` in front of a line break and without the blanks behind it. Each letter has its place.
    letters: Vec<(usize, char)>,
    /// Where the key starts, also if it is empty.
    first: usize,
    /// Before the last line break.
    end: usize,
    next: usize,
}

/// `Err` for a comment and for an empty line, with the start of the next one.
fn read_line(text: &str, start: usize) -> std::result::Result<Line, usize> {
    let mut letters: Vec<(usize, char)> = Vec::new();
    let mut at = start;
    loop {
        let rest = slice(text, at, text.len());
        at = text.len() - rest.trim_start_matches(BLANKS).len();
        let (end, next) = (line_end(text, at), next_line(text, at));
        if letters.is_empty() && slice(text, at, end).starts_with(['#', '!']) {
            return Err(next);
        }
        let before = letters.len();
        letters.extend(
            slice(text, at, end)
                .char_indices()
                .map(|(place, letter)| (at + place, letter)),
        );
        let added = letters.iter().skip(before).rev();
        let is_open = added.take_while(|(_, letter)| *letter == '\\').count() % 2 == 1;
        let mark = letters.pop_if(|_| is_open);
        let is_whole = !is_open || next == text.len();
        // a single \ at the end of the file is an empty name for Java, but not in front of \r\n
        if is_whole && letters.is_empty() && (!is_open || next - end == 2) {
            return Err(next);
        }
        if is_whole {
            let first = letters.first().or(mark.as_ref()).map_or(end, |(at, _)| *at);
            return Ok(Line {
                letters,
                first,
                end,
                next,
            });
        }
        at = next;
    }
}

/// The end of the key, the start of the value, and true if a `=` or `:` is between them. All of them count letters.
fn split(letters: &[(usize, char)]) -> (usize, usize, bool) {
    let mut is_escaped = false;
    let is_end = |(_, letter): &(usize, char)| {
        let is_end = !is_escaped && (BLANKS.contains(letter) || matches!(letter, '=' | ':'));
        is_escaped = *letter == '\\' && !is_escaped;
        is_end
    };
    let key = letters.iter().position(is_end).unwrap_or(letters.len());
    let mut has_sign = false;
    let behind = letters.iter().skip(key).take_while(|(_, letter)| {
        let is_sign = matches!(letter, '=' | ':') && !has_sign;
        has_sign |= is_sign;
        is_sign || BLANKS.contains(letter)
    });
    let value = key + behind.count();
    (key, value, has_sign)
}

/// The text without each `\` in front of a line break and the blanks behind it.
fn joined(raw: &str) -> Cow<'_, str> {
    if !raw.contains('\\') {
        return raw.into();
    }
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((before, behind)) = rest.split_once('\\') {
        text.push_str(before);
        rest = match behind.chars().next() {
            Some('\n' | '\r') => slice(behind, next_line(behind, 0), behind.len()).trim_start_matches(BLANKS),
            Some(letter) => {
                text.extend(['\\', letter]);
                slice(behind, letter.len_utf8(), behind.len())
            }
            None => "",
        };
    }
    (text + rest).into()
}

/// The letters of a key or a value as Java counts them, `None` if a `\u` has no four digits behind it.
fn units(raw: &str) -> Option<Vec<u16>> {
    let joined = joined(raw);
    let mut units = Vec::with_capacity(joined.len());
    let mut letters = joined.chars();
    while let Some(letter) = letters.next() {
        let letter = match letter {
            '\\' => letters.next().unwrap_or_default(),
            _ => {
                units.extend(letter.encode_utf16(&mut [0; 2]).iter());
                continue;
            }
        };
        let meant = match letter {
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            'f' => '\u{C}',
            'u' => {
                let (digits, rest) = letters.as_str().split_at_checked(4)?;
                let is_number = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
                units.push(u16::from_str_radix(digits, 16).ok().filter(|_| is_number)?);
                letters = rest.chars();
                continue;
            }
            other => other,
        };
        units.extend(meant.encode_utf16(&mut [0; 2]).iter());
    }
    Some(units)
}

/// What Java reads.
pub(super) fn value(raw: &str) -> Cow<'_, str> {
    if raw.contains('\\') {
        String::from_utf16_lossy(&units(raw).unwrap_or_default()).into()
    } else {
        raw.into()
    }
}

/// True if one half of a character such as an emoji is missing.
fn has_half_letter(raw: &str) -> bool {
    raw.contains('\\') && units(raw).is_some_and(|units| String::from_utf16(&units).is_err())
}

/// True for a value that Java reads, but that is easily something else than it looks like.
pub(super) fn doubt_of(text: &str, key: Span, raw: &str) -> Option<&'static str> {
    if key.start as usize == text_start(text) && key.start > 0 {
        Some("Java takes the invisible mark at the start of the file as a part of this name")
    } else if has_half_letter(raw) {
        Some("a \\u is only one half of a letter here, and a \u{FFFD} stands for it")
    } else if !raw.is_ascii() {
        Some("programs that do not read the file as UTF-8 see other letters here, set writes them as \\u")
    } else if raw.ends_with(BLANKS) {
        Some("Java takes the blanks at the end of this value as a part of it")
    } else {
        None
    }
}

/// The same for every program, whatever encoding it takes the file for.
fn escape(text: &mut String, letter: char) {
    match letter {
        '\\' => text.push_str("\\\\"),
        '\t' => text.push_str("\\t"),
        '\n' => text.push_str("\\n"),
        '\r' => text.push_str("\\r"),
        '\u{C}' => text.push_str("\\f"),
        ' '..='~' => text.push(letter),
        _ => {
            for unit in letter.encode_utf16(&mut [0; 2]) {
                let _ = write!(text, "\\u{unit:04X}");
            }
        }
    }
}

/// A value as `Properties.store` writes it, but with a `\` only where it is needed.
pub(super) fn written(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    let last = value.char_indices().next_back().map(|(at, _)| at);
    for (at, letter) in value.char_indices() {
        match letter {
            ' ' | '=' | ':' if at == 0 => text.extend(['\\', letter]),
            // many editors take the blanks at the end of a line away
            ' ' if Some(at) == last => text.push_str("\\u0020"),
            _ => escape(&mut text, letter),
        }
    }
    text
}

pub(super) fn written_key(key: &str) -> String {
    let mut text = String::with_capacity(key.len());
    for (at, letter) in key.char_indices() {
        match letter {
            ' ' | '=' | ':' => text.extend(['\\', letter]),
            '#' | '!' if at == 0 => text.extend(['\\', letter]),
            _ => escape(&mut text, letter),
        }
    }
    text
}

impl Reading<'_> {
    /// Returns the start of the next line that is not read yet.
    pub(super) fn properties_line(&mut self, start: usize) -> Result<usize> {
        let line = match read_line(self.text, start) {
            Ok(line) => line,
            Err(next) => return Ok(next),
        };
        let (key, value, has_sign) = split(&line.letters);
        let start_of = |number: usize| {
            let before = number.checked_sub(1).and_then(|before| line.letters.get(before));
            let behind = || before.map(|(at, letter)| at + letter.len_utf8());
            let at = line.letters.get(number).map(|(at, _)| *at);
            at.or_else(behind).unwrap_or(line.end)
        };
        let first = line.first;
        let last = key.checked_sub(1).and_then(|last| line.letters.get(last));
        let key_span = Span::new(first, last.map_or(first, |(at, letter)| at + letter.len_utf8()));
        let has_value = has_sign || value < line.letters.len();
        let value = has_value.then(|| Span::new(start_of(value), line.end));
        for (span, is_key) in [(Some(key_span), true), (value, false)] {
            let Some(span) = span else { continue };
            let raw = slice(self.text, span.start as usize, span.end as usize);
            if units(raw).is_none() {
                return self.broken(
                    first,
                    "Java cannot read this line, because a \\u has no four digits behind it",
                );
            }
            if is_key && has_half_letter(raw) {
                return self.broken(first, "a \\u in this name is only one half of a letter");
            }
        }
        self.push(key_span, value, None, Span::new(start, line.next), None);
        Ok(line.next)
    }
}

/// True if the last line of the file has a `\` at its end, so a new line would be a part of it.
pub(super) fn is_open(entry: &str) -> bool {
    let line = entry.trim_end_matches(['\n', '\r']);
    let is_last = next_line(entry, line.len()) == entry.len();
    let marks = line.len() - line.trim_end_matches('\\').len();
    is_last && marks % 2 == 1
}
