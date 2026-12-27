//! Puts a new entry of TOML or HCL in front of another one.

use super::data::Data;
use super::edit::{Plan, entries_in_brackets, prove, root, start_with_comments};
use super::{Dialect, Statement};
use crate::change::Edit;
use crate::editor::{Written, names_in};
use crate::expected::Checked;
use crate::lines::{first_break, is_first_on_line, line_start_of_text, next_line, skip_blanks, slice};
use crate::path::{Path, Step};
use crate::problem::{Problem, Result};
use crate::proof::mistake;
use crate::put::no_way;
use crate::text::Span;
use crate::tree::{NodeId, Style, Tree};

pub(crate) fn put_in_front(dialect: Dialect, text: &str, written: &Written) -> Result<(String, Checked)> {
    let (tree, after) = (dialect.parse(text).valid()?, dialect.parse(written.text).valid()?);
    let is_item = written.step == Step::NewItem;
    let around = |tree: &Tree| Ok(tree.find(0, &written.around)?.value);
    let (old, now): (NodeId, NodeId) = (around(&tree)?, around(&after)?);
    let (values, values_after) = (names_in(&tree, old, is_item), names_in(&after, now, is_item));
    let next = *values.get(written.next).ok_or_else(no_way)?;
    let new = if is_item {
        // a list of requirements can be in order, so the new one is not always the last one
        let is_same = |(one, two): &(&NodeId, &NodeId)| Data::of(&tree, **one) == Data::of(&after, **two);
        values.iter().zip(&values_after).take_while(is_same).count()
    } else {
        let path = written.around.join(written.step.clone());
        let found = after.find(0, &path)?.value;
        values_after
            .iter()
            .position(|value| *value == found)
            .ok_or_else(no_way)?
    };
    let value = *values_after.get(new).ok_or_else(no_way)?;
    let edit = if tree.node(old).style == Style::Flow {
        in_brackets((&tree, old, next), (&after, now, value)).ok_or_else(no_way)?
    } else {
        in_lines((&tree, next), (&after, value))?
    };
    let mut expected = Data::of(&after, root(&after)?);
    if is_item {
        let mut order: Vec<usize> = (0..values_after.len()).filter(|index| *index != new).collect();
        order.insert(written.next.min(order.len()), new);
        expected.reorder(&written.around, &order);
    }
    let plan = Plan {
        edits: vec![edit],
        notes: Vec::new(),
        changes: Vec::new(),
        expected,
    };
    let done = prove(&tree, plan)?;
    let result = dialect.parse(&done.text);
    let is_there = |tree: &Tree, path: &Path| tree.find(0, path).is_ok();
    // a line below another header would be a part of that table
    let is_right = is_item || is_there(&result, &written.around.join(written.step.clone()));
    let count = |tree: &Tree| tree.comment_texts().count();
    if !is_right || count(&result) != count(&after) {
        return Err(Problem::new(
            "other-comment",
            "a comment would be lost or changed",
            mistake(),
        ));
    }
    Ok((done.text, done.checked))
}

fn in_brackets(
    (tree, around, next): (&Tree, NodeId, NodeId),
    (after, around_after, new): (&Tree, NodeId, NodeId),
) -> Option<Edit> {
    let span_of = |tree: &Tree, around, wanted| {
        let mut entries = entries_in_brackets(tree, around).into_iter();
        entries.find(|(_, value)| *value == wanted).map(|(span, _)| span)
    };
    let (span, piece) = (span_of(tree, around, next)?, span_of(after, around_after, new)?);
    let (text, start) = (tree.text(), span.start as usize);
    let piece = after.raw(piece);
    if !is_first_on_line(text, start) {
        return Some(edit(start, format!("{piece}, ")));
    }
    let line = line_start_of_text(text, start);
    let margin = slice(text, line, skip_blanks(text, line));
    let at = start_with_comments(tree, span);
    Some(edit(at, format!("{margin}{piece},{}", first_break(text))))
}

fn in_lines((tree, next): (&Tree, NodeId), (after, new): (&Tree, NodeId)) -> Result<Edit> {
    let (first, own) = (
        span_of_lines(tree, next).ok_or_else(no_way)?,
        span_of_lines(after, new).ok_or_else(no_way)?,
    );
    let has_header = |tree: &Tree, id| lines_of(tree, id).any(|line| line.is_header);
    let has_headers = [has_header(after, new), has_header(tree, next)];
    let mut above = tree.statements().iter().filter(|line| line.span.start < first.start);
    if tree.is_toml() && has_headers == [false, true] && above.any(|line| line.is_header) {
        let message = "a key would be a part of the table above it";
        let hint = "in TOML, keys stand above the first table, --first puts one there";
        return Err(Problem::new("wrong-slot", message, hint));
    }
    let newline = first_break(tree.text());
    let line = line_start_of_text(after.text(), own.start as usize);
    let mut lines = slice(after.text(), line, next_line(after.text(), own.end as usize)).to_string();
    if !lines.ends_with('\n') {
        lines.push_str(newline);
    }
    let at = start_with_comments(tree, first);
    let is_at_top = line_start_of_text(tree.text(), first.start as usize) == first.start as usize;
    let gap_above = slice(tree.text(), 0, at).trim_end_matches([' ', '\t']);
    // small blocks inside of another one often touch each other
    let stand_apart = tree.is_toml() || is_at_top || gap_above.ends_with("\n\n") || gap_above.ends_with("\r\n\r\n");
    if has_headers.contains(&true) && stand_apart {
        lines.push_str(newline);
    }
    Ok(edit(at, lines))
}

/// A block of HCL is a statement around the ones in it.
fn span_of_lines(tree: &Tree, id: NodeId) -> Option<Span> {
    let spans = || lines_of(tree, id).map(|line| line.span);
    let (start, end) = (
        spans().map(|span| span.start).min()?,
        spans().map(|span| span.end).max()?,
    );
    Some(Span { start, end })
}

/// The lines that make up a value: one for a key, and all below the header for a table.
fn lines_of<'tree>(tree: &'tree Tree, id: NodeId) -> impl Iterator<Item = &'tree Statement> {
    let lines = tree.statements().iter();
    lines.filter(move |line| tree.is_within(line.node, id))
}

fn edit(at: usize, text: String) -> Edit {
    Edit {
        span: Span::new(at, at),
        text,
    }
}
