//! Puts a new entry of TOML or HCL in front of another one.

use super::Dialect;
use super::data::Data;
use super::edit::{Plan, entries_in_brackets, prove, root, start_with_comments};
use crate::change::Edit;
use crate::editor::{Written, names_in};
use crate::expected::Checked;
use crate::lines::{first_break, is_first_on_line, line_start_of_text, next_line, skip_blanks, slice};
use crate::path::Step;
use crate::problem::{Problem, Result};
use crate::proof::mistake;
use crate::put::no_way;
use crate::text::Span;
use crate::tree::{NodeId, Style, Tree};
use std::collections::{HashMap, HashSet};

/// All of them are in the same text.
pub(crate) fn put_in_front(dialect: Dialect, text: &str, all: &[Written]) -> Result<(String, Checked)> {
    let written = all.first().map_or("", |first| first.text);
    let (tree, after) = (dialect.parse(text).valid()?, dialect.parse(written).valid()?);
    let (lines, lines_after) = (AllLines::of(&tree), AllLines::of(&after));
    let mut expected = Data::of(&after, root(&after)?);
    let (mut edits, mut lists) = (Vec::new(), HashSet::new());
    for written in all {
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
        edits.push(if tree.node(old).style == Style::Flow {
            in_brackets((&tree, old, next), (&after, now, value)).ok_or_else(no_way)?
        } else {
            in_lines((&tree, &lines, next), (&after, &lines_after, value))?
        });
        if is_item {
            if !lists.insert(&written.around) {
                return Err(no_way());
            }
            let mut order: Vec<usize> = (0..values_after.len()).filter(|index| *index != new).collect();
            order.insert(written.next.min(order.len()), new);
            expected.reorder(&written.around, &order);
        }
    }
    edits.sort_by_key(|edit| edit.span);
    let plan = Plan {
        edits,
        notes: Vec::new(),
        changes: Vec::new(),
        expected,
    };
    let done = prove(&tree, plan)?;
    let result = dialect.parse(&done.text);
    // a line below another header would be a part of that table
    let is_right = |written: &Written| {
        let path = || written.around.join(written.step.clone());
        written.step == Step::NewItem || result.find(0, &path()).is_ok()
    };
    let count = |tree: &Tree| tree.comment_texts().count();
    if !all.iter().all(is_right) || count(&result) != count(&after) {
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

fn in_lines(
    (tree, lines, next): (&Tree, &AllLines, NodeId),
    (after, lines_after, new): (&Tree, &AllLines, NodeId),
) -> Result<Edit> {
    let (first, is_in_front_of_header) = lines.of_value(next).ok_or_else(no_way)?;
    let (own, has_header) = lines_after.of_value(new).ok_or_else(no_way)?;
    let is_below_header = lines.first_header.is_some_and(|header| header < first.start);
    if tree.is_toml() && !has_header && is_in_front_of_header && is_below_header {
        let message = "a key would be a part of the table above it";
        let hint = "in TOML, keys stand above the first table, --first puts one there";
        return Err(Problem::new("wrong-slot", message, hint));
    }
    let newline = first_break(tree.text());
    let line = line_start_of_text(after.text(), own.start as usize);
    let mut new = slice(after.text(), line, next_line(after.text(), own.end as usize)).to_string();
    if !new.ends_with('\n') {
        new.push_str(newline);
    }
    let at = start_with_comments(tree, first);
    let is_at_top = line_start_of_text(tree.text(), first.start as usize) == first.start as usize;
    let gap_above = slice(tree.text(), 0, at).trim_end_matches([' ', '\t']);
    // small blocks inside of another one often touch each other
    let stand_apart = tree.is_toml() || is_at_top || gap_above.ends_with("\n\n") || gap_above.ends_with("\r\n\r\n");
    if (has_header || is_in_front_of_header) && stand_apart {
        new.push_str(newline);
    }
    Ok(edit(at, new))
}

/// The lines that make up each value: one for a key, and all below the header for a table. A block of HCL is a statement around
/// the ones in it.
struct AllLines {
    /// True if one of the lines is a header.
    values: HashMap<NodeId, (Span, bool)>,
    first_header: Option<u32>,
}

impl AllLines {
    fn of(tree: &Tree) -> AllLines {
        let mut values: HashMap<NodeId, (Span, bool)> = HashMap::new();
        for line in tree.statements() {
            for id in std::iter::successors(Some(line.node), |id| tree.parent(*id)) {
                let (span, has_header) = values.entry(id).or_insert((line.span, false));
                span.start = span.start.min(line.span.start);
                span.end = span.end.max(line.span.end);
                *has_header |= line.is_header;
            }
        }
        let headers = tree.statements().iter().filter(|line| line.is_header);
        AllLines {
            values,
            first_header: headers.map(|line| line.span.start).min(),
        }
    }

    fn of_value(&self, id: NodeId) -> Option<(Span, bool)> {
        self.values.get(&id).copied()
    }
}

fn edit(at: usize, text: String) -> Edit {
    Edit {
        span: Span::new(at, at),
        text,
    }
}
