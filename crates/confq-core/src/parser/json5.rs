//! What only JSON5 has: other escapes, texts that go on in the next line, and more numbers.
//!
//! The parser of YAML finds the brackets and commas. Texts that it does not know are hidden from it, and read here.

use crate::text::Span;
use std::borrow::Cow;

/// The text between two quotes. The error is the place of the first wrong escape or line break in it.
pub(crate) fn text(inside: &str) -> Result<Cow<'_, str>, usize> {
    let mut found = String::new();
    let mut letters = inside.char_indices();
    let mut half: Option<(usize, u32)> = None;
    if !inside.contains(['\\', '\n', '\r']) {
        return Ok(inside.into());
    }
    while let Some((at, letter)) = letters.next() {
        let is_code = letter == '\\' && letters.as_str().starts_with('u');
        if let Some((start, _)) = half.filter(|_| !is_code) {
            return Err(start);
        }
        if matches!(letter, '\n' | '\r') {
            return Err(at);
        }
        if letter != '\\' {
            found.push(letter);
            continue;
        }
        let (_, escaped) = letters.next().ok_or(at)?;
        let rest = letters.as_str();
        match escaped {
            'b' => found.push('\u{8}'),
            'f' => found.push('\u{C}'),
            'n' => found.push('\n'),
            'r' => found.push('\r'),
            't' => found.push('\t'),
            'v' => found.push('\u{B}'),
            '0' if !rest.starts_with(|next: char| next.is_ascii_digit()) => found.push('\0'),
            '0'..='9' => return Err(at),
            '\r' if rest.starts_with('\n') => drop(letters.next()),
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => {}
            'x' | 'u' => {
                let length = if escaped == 'x' { 2 } else { 4 };
                let digits = rest.get(..length).ok_or(at)?;
                let is_number = digits.bytes().all(|digit| digit.is_ascii_hexdigit());
                let code = u32::from_str_radix(digits, 16).ok().filter(|_| is_number).ok_or(at)?;
                letters.nth(length - 1);
                match (half.take(), code) {
                    (None, 0xD800..=0xDBFF) if escaped == 'u' => half = Some((at, code)),
                    (Some((_, first)), 0xDC00..=0xDFFF) => {
                        let code = 0x10000 + ((first - 0xD800) << 10) + (code - 0xDC00);
                        found.push(char::from_u32(code).ok_or(at)?);
                    }
                    (Some((start, _)), _) => return Err(start),
                    (None, code) => found.push(char::from_u32(code).ok_or(at)?),
                }
            }
            other => found.push(other),
        }
    }
    half.map_or(Ok(found.into()), |(start, _)| Err(start))
}

/// A number that YAML writes in another way, as YAML writes it. `None` for everything else.
pub(crate) fn number(raw: &str) -> Option<String> {
    let digits = raw.trim_start_matches(['+', '-']);
    let sign = raw.get(..raw.len() - digits.len()).filter(|sign| sign.len() <= 1)?;
    let hex = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X"));
    match (digits, hex) {
        ("Infinity", _) => Some(format!("{sign}.inf")),
        ("NaN", _) => Some(".nan".into()),
        (_, Some(hex)) if !hex.is_empty() && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            // YAML knows 0xff too
            if sign.is_empty() && digits.starts_with("0x") {
                return None;
            }
            let number = u128::from_str_radix(hex, 16).ok();
            let sign = if sign == "-" { sign } else { "" };
            match number {
                Some(number) => Some(format!("{sign}{number}")),
                None if sign.is_empty() => Some(format!("0x{hex}")),
                None => None,
            }
        }
        _ => None,
    }
}

/// True for a text in quotes that YAML reads in another way or not at all.
pub(crate) fn is_hidden(quoted: &str) -> bool {
    let is_single = quoted.starts_with('\'');
    is_single && quoted.contains('\\')
        || quoted.contains(['\n', '\r'])
        || !is_single && super::json::wrong_escape(quoted).is_some()
        || quoted.contains(|letter: char| letter.is_control())
}

/// The text with the same length and with `x` in place of what YAML does not know in quotes.
pub(super) fn masked<'text>(text: Cow<'text, str>, quotes: &[Span]) -> Cow<'text, str> {
    let hidden = |span: &&Span| text.get(span.range()).is_some_and(is_hidden);
    let spans: Vec<Span> = quotes.iter().filter(hidden).copied().collect();
    if spans.is_empty() {
        return text;
    }
    let mut masked = String::with_capacity(text.len());
    let mut at = 0;
    for span in spans {
        let (start, end) = (span.start as usize + 1, span.end as usize - 1);
        masked.push_str(text.get(at..start).unwrap_or_default());
        masked.extend(std::iter::repeat_n('x', end.saturating_sub(start)));
        at = end;
    }
    masked.push_str(text.get(at..).unwrap_or_default());
    masked.into()
}

/// Behind the closing quote. `None` if there is none on this line, or on the next one behind a `\`.
pub(super) fn end_of_quotes(bytes: &[u8], start: usize) -> Option<usize> {
    let quote = bytes.get(start);
    let mut at = start + 1;
    while let Some(byte) = bytes.get(at) {
        match byte {
            b'\n' | b'\r' => return None,
            b'\\' if bytes.get(at + 1) == Some(&b'\r') && bytes.get(at + 2) == Some(&b'\n') => at += 2,
            b'\\' if bytes.get(at + 1).is_some() => at += 1,
            _ if Some(byte) == quote => return Some(at + 1),
            _ => {}
        }
        at += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_read_as_in_the_standard() {
        for (inside, expected) in [
            ("it\\'s", Ok("it's")),
            ("a\\\nb\\\r\nc\\\u{2028}d", Ok("abcd")),
            ("\\x41\\u0042\\ud83d\\ude00\\v\\0\\q\\/", Ok("AB😀\u{b}\0q/")),
            ("a\nb", Err(1)),
            ("a\\1", Err(1)),
            ("\\01", Err(0)),
            ("\\x4", Err(0)),
            ("a\\ud83d", Err(1)),
            ("\\ud83dx", Err(0)),
            ("\\ud83d\\n", Err(0)),
            ("\\ud83d\\u0041", Err(0)),
            ("\\ude00", Err(0)),
            ("\\u+123", Err(0)),
        ] {
            assert_eq!(
                text(inside).as_deref(),
                expected.as_ref().map(|text| *text),
                "{inside:?}"
            );
        }
    }

    #[test]
    fn numbers_get_the_form_of_yaml() {
        for (raw, expected) in [
            ("Infinity", Some(".inf")),
            ("-Infinity", Some("-.inf")),
            ("+NaN", Some(".nan")),
            ("0XfF", Some("255")),
            ("-0x10", Some("-16")),
            ("+0x10", Some("16")),
            ("0xff", None),
            ("--0x10", None),
            ("0x", None),
            ("1", None),
            ("infinity", None),
        ] {
            assert_eq!(number(raw).as_deref(), expected, "{raw}");
        }
    }
}
