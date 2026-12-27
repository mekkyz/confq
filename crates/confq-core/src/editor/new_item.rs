//! Adds items to a list in front of another one.

use super::first_proven;
use super::new_entry::{NewEntry, comma_after, entry_text, flow_pieces, has_blank_lines, in_form_of_file, trees_of};
use crate::change::Edit;
use crate::delete::{comments_of, end_of_top_comment};
use crate::entries::{Entry, Places};
use crate::expected::{Checked, Expected, Item};
use crate::lines::{is_first_on_line, is_line_start, line_end, line_start_of_text, skip_blanks, slice, spaces};
use crate::problem::Result;
use crate::put::{Site, Way, edit, no_way, with_value};
use crate::tree::{NodeId, Tree};

/// The items stand in front of the one with this index then.
pub(crate) fn insert_before(
    places: &Places,
    list: NodeId,
    index: usize,
    items: &[NewEntry],
) -> Result<(String, Checked)> {
    let items = in_form_of_file(places, items);
    let trees = trees_of(places, &items);
    let mut expected = Expected::like(places);
    expect_items(&mut expected, places, (list, index), &trees);
    first_proven(places, &expected, |way| item_edits(places, list, index, &items, way))
}

pub(crate) fn expect_items<'t>(
    expected: &mut Expected<'t>,
    places: &Places<'t>,
    (list, index): (NodeId, usize),
    trees: &'t [Tree<'t>],
) {
    let Some(next) = places.entries(list).get(index).copied() else {
        return;
    };
    for tree in trees {
        expected.insert_before(next.value, Item::whole(tree));
        expected.comments.extend(tree.comment_texts());
    }
}

/// Writes items in front of another one, without a proof.
pub(crate) fn item_edits(
    places: &Places,
    list: NodeId,
    index: usize,
    items: &[NewEntry],
    way: Way,
) -> Result<Vec<Edit>> {
    let entries = places.entries(list);
    let Some(next) = entries.get(index) else {
        return Err(no_way());
    };
    let text = places.text;
    if places.is_flow(list) {
        let at = if places.tree.is_json() {
            above_comments_in_brackets(places, &entries, next)
        } else {
            next.start
        };
        let line = line_start_of_text(text, at);
        let margin = slice(text, line, skip_blanks(text, line));
        let gap = if is_first_on_line(text, at) {
            format!("{}{}", places.newline, slice(text, line, at))
        } else {
            " ".into()
        };
        let pieces = flow_pieces(places, (list, margin), items, way)?;
        let written: String = pieces.iter().map(|piece| format!("{piece},{gap}")).collect();
        return Ok(vec![edit(at, at, written)]);
    }
    let column = places.column(next.start);
    let gap = if has_blank_lines(places, &entries) {
        places.newline
    } else {
        ""
    };
    let mut written = String::new();
    for item in items {
        let site = Site {
            parent_column: Some(column),
            indent: column + 2,
            is_in_list: true,
            key_comment: String::new(),
            newline: places.newline,
        };
        let line = with_value((&item.value, places.tree.syntax), way, false, |value| {
            Ok(entry_text(None, value, site))
        })?;
        written.push_str(&format!("{line}{}{gap}", places.newline));
    }
    let at = place_before(places, &entries, next);
    if is_line_start(text, at) || at == line_start_of_text(text, at) {
        return Ok(vec![edit(at, at, written)]);
    }
    // the first item of a nested list is on the line of a dash
    let written = written.trim_start_matches(' ');
    Ok(vec![edit(at, at, format!("{written}{}", spaces(column)))])
}

/// In front of an entry in the brackets of JSON, and of the comments that belong to it.
pub(crate) fn above_comments_in_brackets(places: &Places, entries: &[Entry], next: &Entry) -> usize {
    let mut at = next.start;
    for comment in comments_of(places, entries, next.index, false).iter().rev() {
        let (start, end) = (comment.span.start as usize, comment.span.end as usize);
        if end <= at && comma_after(places, end, at).is_none() {
            at = start;
        }
    }
    at
}

/// Above the item and the comments directly on top of it.
pub(crate) fn place_before(places: &Places, entries: &[Entry], next: &Entry) -> usize {
    let text = places.text;
    if !is_first_on_line(text, next.start) {
        return next.start;
    }
    let from = places.comment_range(entries, next.index).start as usize;
    let mut at = line_start_of_text(text, next.start);
    if end_of_top_comment(places, next).is_some() {
        return at;
    }
    for comment in places.comments_between(from, next.start).iter().rev() {
        let start = comment.span.start as usize;
        if !comment.has_own_line || places.has_blank_line(line_end(text, start), at.max(start)) {
            break;
        }
        at = line_start_of_text(text, start);
    }
    at
}
