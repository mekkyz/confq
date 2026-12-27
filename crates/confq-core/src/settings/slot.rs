//! Puts a new name or a new section in front of another one.

use super::change::{all_lines, check_rest, comments_above};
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

pub(crate) fn put_in_front(settings: Settings, text: &str, written: &Written) -> Result<(String, Checked)> {
    let (tree, after) = (
        parse_settings(text, settings).valid()?,
        parse_settings(written.text, settings).valid()?,
    );
    let (reading, reading_after) = (settings.read(text)?, settings.read(written.text)?);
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
    let newline = first_break(text);
    let mut lines = after.raw(span).trim_end_matches(['\n', '\r']).to_string() + newline;
    if after.node(new).kind == Kind::Map {
        lines.push_str(newline);
    }
    let done = apply(text, &[edit(Span::new(at, at), lines)])?;
    let is_new = |entry: &Entry| span.contains(entry.span);
    let mut expected = all_lines(settings, &reading_after, |_, entry| !is_new(entry));
    let added = all_lines(settings, &reading_after, |_, entry| is_new(entry));
    let added = added
        .into_iter()
        .take(reading_after.entries.iter().filter(|entry| is_new(entry)).count());
    let before = reading
        .entries
        .iter()
        .filter(|entry| (entry.span.start as usize) < at)
        .count();
    expected.splice(before..before, added);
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
