//! The text of a comment, and the comments above an entry.

use super::proof::Plan;
use super::spot::Spot;
use super::{CommentChange, CommentPlace};
use crate::change::Edit;
use crate::comment_words::{Line, inner_text, read_line};
use crate::entries::Places;
use crate::lines::{line_start_of_text, slice};
use crate::path::Path;
use crate::problem::{Problem, Result};
use crate::text::Span;
use crate::tree::Comment;

/// Refuses a text that would end the comment, or that no program takes.
pub(super) fn check(place: CommentPlace, change: &CommentChange) -> Result<()> {
    let (CommentChange::Set(text) | CommentChange::Add(text)) = change else {
        return Ok(());
    };
    let wrong = |message: &str, hint: &str| Err(Problem::new("comment-text", message, hint));
    if text.trim().is_empty() {
        return wrong("the text of the comment is empty", "");
    }
    if text.contains('\n') && place == CommentPlace::Beside {
        return wrong("a comment beside a value has only one line", "");
    }
    if ["# ", "// ", "; "].iter().any(|sign| text.starts_with(sign)) {
        return wrong(
            "the text of a comment comes without its sign",
            "leave out the sign at the start",
        );
    }
    // some programs also end a line at the last three
    let is_wrong = |sign: char| {
        sign.is_control() && !matches!(sign, '\t' | '\n') || matches!(sign, '\u{2028}' | '\u{2029}' | '\u{FEFF}')
    };
    if text.contains(is_wrong) {
        return wrong("the text of the comment has a control character in it", "");
    }
    Ok(())
}

/// The sign and the blanks in front of the text, such as `# `. `None` for a comment without a text.
fn start_of(raw: &str) -> Option<&str> {
    let first = raw.chars().next()?;
    let behind = raw.trim_start_matches(first).trim_start_matches([' ', '\t']);
    (!behind.is_empty()).then(|| slice(raw, 0, raw.len() - behind.len()))
}

/// The sign of a new comment. INI and HCL know two, so the one of the file counts.
pub(super) fn sign(places: &Places) -> &'static str {
    let tree = places.tree;
    let first = places.comments.iter().map(|comment| tree.raw(comment.span));
    let mut first = first.filter(|raw| !raw.starts_with("/*"));
    if tree.is_json() {
        return "//";
    }
    let usual = match tree.settings() {
        // every program that reads INI knows it
        Some(settings) if !settings.is_env() => ";",
        _ => "#",
    };
    if tree.is_settings() || tree.is_hcl() {
        return match first.next() {
            Some(raw) if raw.starts_with("//") => "//",
            Some(raw) if raw.starts_with(';') => ";",
            Some(_) => "#",
            None => usual,
        };
    }
    usual
}

/// The comment with a new text. It keeps its sign and the blanks behind the sign.
pub(super) fn with_text(places: &Places, old: Option<&str>, text: &str) -> Result<String> {
    let text = text.trim_end();
    if let Some(old) = old.filter(|old| old.starts_with("/*")) {
        if text.contains("*/") {
            let message = "the comment there ends at */, so its text cannot have it";
            return Err(Problem::new("comment-text", message, ""));
        }
        let inside = slice(old, 2, old.len());
        let blanks = slice(inside, 0, inside.len() - inside.trim_start_matches([' ', '\t']).len());
        let blanks = if inside.trim() == "*/" { " " } else { blanks };
        let end = if old.ends_with(" */") { " */" } else { "*/" };
        return Ok(format!("/*{blanks}{text}{end}"));
    }
    match old.and_then(start_of) {
        // `//` and `/* x` would be `///* x`
        Some(start) if text.starts_with(slice(start, 0, 1)) && !start.ends_with([' ', '\t']) => {
            Ok(format!("{start} {text}"))
        }
        Some(start) => Ok(format!("{start}{text}")),
        None => Ok(format!("{} {text}", sign(places))),
    }
}

/// The new lines above an entry, `None` if they are there already.
pub(super) fn above(
    places: &Places,
    spot: &Spot,
    path: &Path,
    (change, is_one_of_several): (&CommentChange, bool),
) -> Result<Option<Plan>> {
    let Some(line) = spot.line_start(places, true) else {
        let message = format!("{path} does not start its line, so a comment above would belong to something else");
        return Err(Problem::new("no-place", message, "name what starts this line"));
    };
    let old = spot.comments_above(places);
    let from = match old.first() {
        Some(first) => line_start_of_text(places.text, first.span.start as usize),
        None => line,
    };
    check_alone(places, old, (from, line), path)?;
    let (from, old) = match change {
        CommentChange::Add(text) => {
            let count = text.trim_end().lines().count();
            let raw: Vec<&str> = old.iter().map(|comment| places.tree.raw(comment.span)).collect();
            let last = raw.get(raw.len().saturating_sub(count)..).unwrap_or_default();
            let is_same = |(raw, new): (&&str, &str)| inner_text(raw).trim() == new.trim();
            if last.len() == count && last.iter().zip(text.trim_end().lines()).all(is_same) {
                return Ok(None);
            }
            (line, old.last())
        }
        CommentChange::Set(text) => {
            let raw = old
                .iter()
                .map(|comment| inner_text(places.tree.raw(comment.span)).trim());
            if raw.eq(text.trim_end().lines().map(str::trim)) {
                return Ok(None);
            }
            check_replaced(places, old)?;
            (from, old.first())
        }
        CommentChange::Delete if old.is_empty() => return Ok(None),
        CommentChange::Delete => {
            // whoever names a single entry means its comment
            if is_one_of_several {
                check_replaced(places, old)?;
            }
            (from, None)
        }
    };
    let (CommentChange::Set(text) | CommentChange::Add(text)) = change else {
        return Ok(Some(Plan::new(from, line, String::new(), Vec::new())));
    };
    let first = line + slice(places.text, line, spot.start).len()
        - slice(places.text, line, spot.start)
            .trim_start_matches([' ', '\t'])
            .len();
    let indentation = slice(places.text, line, first);
    let old = old.map(|comment| places.tree.raw(comment.span));
    let old = old.filter(|raw| !raw.starts_with("/*"));
    let mut lines = Vec::new();
    for new in text.trim_end().lines() {
        let new = with_text(places, old, new)?;
        lines.push(new.trim_end().to_string());
    }
    let text = lines
        .iter()
        .map(|new| format!("{indentation}{new}{}", places.newline))
        .collect();
    Ok(Some(Plan::new(from, line, text, lines)))
}

/// In JSON, two comments can share a line, and `/* */` can end on one with something else.
fn check_alone(places: &Places, comments: &[Comment], (from, to): (usize, usize), path: &Path) -> Result<()> {
    let mut at = from;
    for comment in comments {
        if !slice(places.text, at, comment.span.start as usize).trim().is_empty() {
            break;
        }
        at = comment.span.end as usize;
    }
    if slice(places.text, at, to).trim().is_empty() {
        return Ok(());
    }
    let message = format!("the comment above {path} shares its line with something else");
    Err(Problem::new("no-place", message, "change it in your editor"))
}

/// Stops before a comment gets lost that is hardly about this entry alone.
fn check_replaced(places: &Places, old: &[Comment]) -> Result<()> {
    let Some(first) = old.first() else { return Ok(()) };
    let raw = |comment: &Comment| places.tree.raw(comment.span);
    let mut lines = old.iter().flat_map(|comment| raw(comment).lines());
    let is_at_top = places.comments.first() == Some(first) && places.tree.line(first.span.start) == 1;
    let reason = if is_at_top {
        "it stands at the top and can be about the whole file"
    } else if lines.clone().any(|line| read_line(line, true) == Line::Code) {
        "it looks like a switched-off entry"
    } else if lines.any(|line| read_line(line, true) == Line::Empty && !inner_text(line).trim().is_empty()) {
        "it is the frame of a heading"
    } else {
        return Ok(());
    };
    let message = format!("the comment above would be lost, and {reason}");
    Err(Problem::new("keeps-comment", message, "").at(places.tree.place(first.span.start)))
}

impl Plan {
    pub(super) fn new(start: usize, end: usize, text: String, comments: Vec<String>) -> Plan {
        Plan {
            edit: Edit {
                span: Span::new(start, end),
                text,
            },
            comments: Some(comments),
        }
    }
}
