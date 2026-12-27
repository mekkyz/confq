//! Puts a new name or a new section in front of another one.

use super::change::{all_lines, check_rest, comments_above, line_of};
use super::tree::{is_at, parse_settings};
use super::{Entry, Reading, Section, Settings, edit};
use crate::change::apply;
use crate::editor::{Written, names_in};
use crate::expected::Checked;
use crate::lines::{first_break, is_line_start, line_start_of_text, next_line};
use crate::path::{Path, Step};
use crate::problem::Result;
use crate::put::no_way;
use crate::suggest::path_of;
use crate::text::Span;
use crate::tree::{Kind, NodeId, Tree};

/// All of them are in the same text.
pub(crate) fn put_in_front(settings: Settings, text: &str, all: &[Written]) -> Result<(String, Checked)> {
    let written = all.first().map_or("", |first| first.text);
    let (tree, after) = (
        parse_settings(text, settings).valid()?,
        parse_settings(written, settings).valid()?,
    );
    let (reading, reading_after) = (settings.read(text)?, settings.read(written)?);
    let newline = first_break(text);
    let mut edits = Vec::new();
    // the new entries, and the number of the old one that comes behind them
    let mut added = Vec::new();
    for written in all {
        let is_item = written.step == Step::NewItem;
        let around = tree.find(0, &written.around)?.value;
        let next = names_in(&tree, around, is_item).get(written.next).copied();
        let next = next.ok_or_else(no_way)?;
        let new = if is_item {
            let list = after.find(0, &written.around)?.value;
            after.children(list).last().ok_or_else(no_way)?
        } else {
            after.find(0, &written.around.join(written.step.clone()))?.value
        };
        let start = lines_of(settings, (&tree, &reading), next).ok_or_else(no_way)?.start as usize;
        let at = comments_above(settings, text, start).unwrap_or(start);
        let span = lines_of(settings, (&after, &reading_after), new).ok_or_else(no_way)?;
        let mut lines = after.raw(span).trim_end_matches(['\n', '\r']).to_string() + newline;
        if after.node(new).kind == Kind::Map {
            lines.push_str(newline);
        }
        edits.push(edit(Span::new(at, at), lines));
        let before = reading
            .entries
            .partition_point(|entry| (entry.span.start as usize) < at);
        added.push((before, span));
    }
    edits.sort_by_key(|edit| edit.span);
    added.sort_unstable();
    let is_twice = |pair: &[(usize, Span)]| matches!(pair, [(one, _), (two, _)] if one == two);
    if added.windows(2).any(is_twice) {
        return Err(no_way());
    }
    let done = apply(text, &edits)?;
    let mut spans: Vec<Span> = added.iter().map(|(_, span)| *span).collect();
    spans.sort_unstable();
    let is_new = |entry: &Entry| {
        let next = spans.partition_point(|span| span.start <= entry.span.start);
        let span = next.checked_sub(1).and_then(|last| spans.get(last));
        span.is_some_and(|span| span.contains(entry.span))
    };
    let old = all_lines(settings, &reading_after, |_, entry| !is_new(entry));
    let mut old = old.into_iter();
    let (mut expected, mut count) = (Vec::new(), 0);
    for (before, span) in added {
        expected.extend(old.by_ref().take(before - count));
        count = before;
        let entries = reading_after.entries.iter().filter(|entry| span.contains(entry.span));
        expected.extend(entries.map(|entry| line_of(settings, &reading_after, entry)));
    }
    expected.extend(old);
    check_rest(settings, &done, &expected)?;
    let result = parse_settings(&done, settings).valid()?;
    let nodes = result.first_root().map_or(0, |root| result.below(root).count());
    let comments = result.all_comments().len();
    if comments != tree.all_comments().len() {
        return Err(no_way());
    }
    Ok((done, Checked { nodes, comments }))
}

/// The lines of a name with its value, or of a section with its header.
fn lines_of(settings: Settings, (tree, reading): (&Tree, &Reading), id: NodeId) -> Option<Span> {
    let text = reading.text;
    if tree.node(id).kind == Kind::Map {
        let path = path_of(tree, id);
        let names = |section: &Section| -> Path {
            let names = settings.names_of(section.name).into_iter();
            names.map(|(_, name)| Step::Key(name)).collect()
        };
        let section = reading.sections.iter().find(|section| names(section) == path)?;
        let start = line_start_of_text(text, section.name_span.start as usize);
        let mut others = reading.sections.iter().map(|other| other.start);
        let stop = others.find(|other| *other > section.start).unwrap_or(text.len());
        let spans = reading.entries.iter().map(|entry| entry.span);
        let own = spans.filter(|span| (start..stop).contains(&(span.start as usize)));
        let last = own.map(|span| end_of_lines(text, span)).max();
        return Some(Span::new(start, last.unwrap_or(section.end)));
    }
    let first = tree.children(id).next().unwrap_or(id);
    let start = tree.node(first).span.start;
    let entry = reading.entries.iter().find(|entry| is_at(entry, start))?;
    let start = line_start_of_text(text, entry.span.start as usize);
    Some(Span::new(start, end_of_lines(text, entry.span)))
}

/// In a file of git, the line break is a part of the entry already.
fn end_of_lines(text: &str, entry: Span) -> usize {
    let end = entry.end as usize;
    let is_whole = !entry.is_empty() && is_line_start(text, end);
    if is_whole { end } else { next_line(text, end) }
}
