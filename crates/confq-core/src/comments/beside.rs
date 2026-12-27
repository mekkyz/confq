//! The comment on the line of a value.

use super::CommentChange;
use super::proof::Plan;
use super::spot::{Spot, end_of_header, end_with_quote, is_rest};
use super::words::with_text;
use crate::entries::Places;
use crate::lines::{blanks_before, line_end, slice};
use crate::path::Path;
use crate::problem::{Problem, Result};
use crate::tree::{Comment, Style};

/// The blanks in front of a new comment: two if the first one of the file has more than one.
pub(super) fn usual_gap(places: &Places) -> &'static str {
    let mut beside = places.comments.iter().filter(|comment| !comment.has_own_line);
    let count = beside.next().map_or(1, |comment| {
        let start = comment.span.start as usize;
        start - blanks_before(places.text, start)
    });
    if count > 1 { "  " } else { " " }
}

/// Behind which characters the comment of the value can stand, the usual place first.
fn ends(places: &Places, spot: &Spot) -> Vec<usize> {
    let tree = places.tree;
    let value = places.node(spot.value);
    let is_header = spot.statement.is_some_and(|statement| statement.is_header);
    if let Some(statement) = spot.statement.filter(|_| is_header) {
        let end = statement.span.end as usize;
        if !tree.is_hcl() {
            return vec![end];
        }
        let name = statement.keys.last().map_or(end, |key| key.end as usize);
        let brace = slice(places.text, name, end).find('{');
        return vec![brace.map_or(end, |at| name + at + 1)];
    }
    if tree.is_settings() {
        return vec![match spot.key {
            Some(key) if value.is_collection() => end_of_header(places, key),
            Some(key) => end_with_quote(places, spot.value).max(places.end(key)),
            None => end_with_quote(places, spot.value),
        }];
    }
    let mark = spot.mark.unwrap_or(spot.start);
    match value.style {
        Style::Block => {
            let marks = [value.anchor, value.tag]
                .into_iter()
                .flatten()
                .map(|span| span.end as usize);
            vec![marks.fold(mark, usize::max)]
        }
        Style::Literal | Style::Folded => {
            let start = value.span.start as usize;
            let line = slice(places.text, start, line_end(places.text, start));
            let header = line.find([' ', '\t']).unwrap_or(line.len());
            vec![start + header]
        }
        Style::Flow if tree.line(value.span.start) < tree.line(value.span.end) => {
            vec![value.span.start as usize + 1, value.span.end as usize]
        }
        _ if places.is_absent(spot.value) => {
            let key = spot.key.map_or(spot.start, |key| places.end(key));
            vec![mark.max(key)]
        }
        _ => vec![mark.max(value.span.end as usize)],
    }
}

/// A place behind which only blanks, commas and comments stand, with its comments.
fn free<'p>(places: &'p Places, end: usize) -> Option<(usize, &'p [Comment])> {
    let line = line_end(places.text, end);
    is_rest(places, end, line).then(|| (end, places.comments_between(end, line)))
}

pub(super) fn has_comment(places: &Places, spot: &Spot) -> bool {
    let mut free = ends(places, spot).into_iter().filter_map(|end| free(places, end));
    free.any(|(_, comments)| !comments.is_empty())
}

/// The new comment of a value, `None` if it is there already.
pub(super) fn plan(
    places: &Places,
    spot: &Spot,
    path: &Path,
    change: &CommentChange,
    gap: &str,
) -> Result<Option<Plan>> {
    let (text, tree) = (places.text, places.tree);
    let free: Vec<_> = ends(places, spot)
        .into_iter()
        .filter_map(|end| free(places, end))
        .collect();
    let comments: Vec<&Comment> = free.iter().flat_map(|(_, comments)| comments.iter()).collect();
    let no_place = |message: String| Err(Problem::new("no-place", message, ""));
    match (comments.as_slice(), change) {
        ([_, _, ..], _) => {
            let message = format!("{path} has more than one comment beside it, so it is not clear which one is meant");
            Err(Problem::new("no-place", message, "change it in your editor"))
        }
        ([], CommentChange::Delete) => Ok(None),
        ([old], CommentChange::Delete) => {
            let start = blanks_before(text, old.span.start as usize);
            Ok(Some(Plan::new(start, old.span.end as usize, String::new(), Vec::new())))
        }
        ([old], CommentChange::Set(new) | CommentChange::Add(new)) => {
            let raw = tree.raw(old.span);
            let new = with_text(places, Some(raw), new)?;
            if new == raw.trim_end() {
                return Ok(None);
            }
            let comments = vec![new.clone()];
            Ok(Some(Plan::new(
                old.span.start as usize,
                old.span.end as usize,
                new,
                comments,
            )))
        }
        ([], CommentChange::Set(new) | CommentChange::Add(new)) => {
            if let Some(settings) = tree.settings() {
                let language = settings.language();
                return no_place(format!(
                    "many programs take a comment beside a value of {language} as a part of the value"
                ));
            }
            if tree.is_hcl() && tree.raw(places.node(spot.value).span).starts_with("<<") {
                return no_place(format!(
                    "{path} is a text over several lines, and its end has to stand alone"
                ));
            }
            let Some((end, _)) = free.first() else {
                return no_place(format!("behind {path}, something else follows on the same line"));
            };
            let at = line_end(text, *end);
            let has_blank = slice(text, *end, at).ends_with([' ', '\t']);
            let new = with_text(places, None, new)?;
            let gap = if has_blank { "" } else { gap };
            let comments = vec![new.clone()];
            Ok(Some(Plan::new(at, at, format!("{gap}{new}"), comments)))
        }
    }
}
