//! Compares a text with new comments with the old one: the same data, and no other comment is touched.

use crate::anchors::Unreadable;
use crate::change::Edit;
use crate::editor::read_again;
use crate::entries::Places;
use crate::expected::Checked;
use crate::problem::{Problem, Result};
use crate::proof::{difference, mistake};
use crate::text::Span;
use crate::tree::{Kind, NodeId, Style, Tree, Visit, Walk};
use std::collections::{HashMap, HashSet};

/// One place of the text that changes.
#[derive(Clone, Debug)]
pub(super) struct Plan {
    pub(super) edit: Edit,
    /// The comments that are in the new part then, `None` if the entry in it has its own.
    pub(super) comments: Option<Vec<String>>,
}

/// The keys and values that only one of the two texts has.
#[derive(Default, Debug)]
pub(super) struct Goes {
    pub(super) before: HashSet<NodeId>,
    pub(super) after: HashSet<NodeId>,
}

/// The new text, if it says the same as the old one.
pub(super) fn prove(places: &Places, plans: &[Plan], goes: &Goes) -> Result<(String, Checked)> {
    let edits: Vec<Edit> = plans.iter().map(|plan| plan.edit.clone()).collect();
    let text = places.edited(&edits)?;
    let after = read_again(&text, places.tree.syntax);
    let checked = compare(places.tree, &after, plans, goes)?;
    Ok((text, checked))
}

pub(super) fn compare(before: &Tree, after: &Tree, plans: &[Plan], goes: &Goes) -> Result<Checked> {
    if let Some(problem) = after.problems().first() {
        let message = format!("the file could not be read any more: {}", problem.message);
        return Err(Problem::new("other-data", message, ""));
    }
    if let Some(problem) = after.new_unreadable(&Unreadable::of(&[before])) {
        return Err(problem.without_place());
    }
    let nodes = same_data(before, after, goes)?;
    if doubts(before, &goes.before) != doubts(after, &goes.after) {
        return Err(other_data("programs would read another value in different ways"));
    }
    Ok(Checked {
        nodes,
        comments: same_comments(before, after, plans)?,
    })
}

fn other_data(message: &str) -> Problem {
    Problem::new("other-data", message, "nothing was written")
}

/// The nodes of a document without the ones that go.
struct Left<'goes, 'tree, 'text> {
    walk: Walk<'tree, 'text>,
    gone: &'goes HashSet<NodeId>,
}

impl Iterator for Left<'_, '_, '_> {
    type Item = Visit;

    fn next(&mut self) -> Option<Visit> {
        loop {
            match self.walk.next()? {
                Visit::Enter(id) if self.gone.contains(&id) => self.walk.leave_out(id),
                visit => return Some(visit),
            }
        }
    }
}

fn same_data(before: &Tree, after: &Tree, goes: &Goes) -> Result<usize> {
    let left = |tree, root, gone| Left {
        walk: Tree::walk(tree, root),
        gone,
    };
    let (old, new) = (before.documents(), after.documents());
    let is_first = old.is_empty() && new.len() == 1;
    if old.len() != new.len() && !is_first {
        return Err(other_data("the number of documents would change"));
    }
    let mut count = 0;
    // the same anchor can be there twice, and then the nearest one above an alias counts
    let (mut same, mut aliases) = (HashMap::new(), Vec::new());
    for (number, new) in new.iter().enumerate() {
        let old = old.get(number).and_then(|document| document.root);
        let (Some(old), Some(new)) = (old, new.root) else {
            // a text of only comments gets its first entry
            let is_all_new = new.root.is_none_or(|new| left(after, new, &goes.after).count() <= 2);
            if old.is_none() && is_all_new {
                continue;
            }
            return Err(other_data("the document would have other data"));
        };
        let mut old = left(before, old, &goes.before);
        let mut new = left(after, new, &goes.after);
        loop {
            match (old.next(), new.next()) {
                (None, None) => break,
                (Some(Visit::Enter(one)), Some(Visit::Enter(two))) => {
                    count += 1;
                    same.insert(one, two);
                    if before.node(one).kind == Kind::Alias {
                        aliases.push((one, two));
                    }
                    if is_filled(before, one, after, two, goes) {
                        new.walk.leave_out(two);
                    } else {
                        check_node((before, one), (after, two))?;
                    }
                }
                (Some(Visit::Leave(_)), Some(Visit::Leave(_))) => {}
                _ => return Err(other_data("another entry would come or go")),
            }
        }
    }
    let is_other = |(old, new): &(NodeId, NodeId)| {
        let old = before.anchors().target(*old);
        old.and_then(|old| same.get(&old).copied()) != after.anchors().target(*new)
    };
    if let Some((_, alias)) = aliases.iter().find(|alias| is_other(alias)) {
        let message = format!("the alias *{} would stand for another value", after.alias(*alias));
        return Err(other_data(&message));
    }
    Ok(count)
}

/// True for a key without a value that gets its entries back.
fn is_filled(before: &Tree, old: NodeId, after: &Tree, new: NodeId, goes: &Goes) -> bool {
    let old = before.node(old);
    let mut children = after.children(new).peekable();
    old.kind == Kind::Scalar
        && old.style == Style::Empty
        && old.tag.is_none()
        && after.node(new).is_collection()
        && children.peek().is_some()
        && children.all(|child| goes.after.contains(&child))
}

fn check_node((before, old): (&Tree, NodeId), (after, new): (&Tree, NodeId)) -> Result<()> {
    if let Some(message) = difference(before, old, after, new, false) {
        return Err(other_data(&message));
    }
    let (one, two) = (before.node(old), after.node(new));
    let is_block_text = matches!(one.style, Style::Literal | Style::Folded);
    if one.is_collection() || is_block_text && before.value(old) == after.value(new) {
        return Ok(());
    }
    if one.style == two.style && before.raw(one.outer()) == after.raw(two.outer()) {
        return Ok(());
    }
    Err(other_data("another value would change"))
}

/// Why programs do not agree on the values of a `.env` or INI file, in the order of the text.
fn doubts(tree: &Tree, gone: &HashSet<NodeId>) -> Vec<&'static str> {
    let is_gone = |start: u32| {
        gone.iter()
            .any(|id| tree.node(*id).outer().range().contains(&(start as usize)))
    };
    let doubts = tree.doubts_of_settings().into_iter();
    doubts
        .filter(|(start, _)| !is_gone(*start))
        .map(|(_, doubt)| doubt)
        .collect()
}

/// All comments outside of the changed places are the same, and the new ones have the text that was asked for.
fn same_comments(before: &Tree, after: &Tree, plans: &[Plan]) -> Result<usize> {
    let changed = |message| Err(Problem::new("other-comment", message, mistake()));
    let mut plans: Vec<&Plan> = plans.iter().collect();
    plans.sort_by_key(|plan| plan.edit.span);
    let old: Vec<Span> = plans.iter().map(|plan| plan.edit.span).collect();
    let (mut added, mut removed) = (0, 0);
    let mut new = Vec::new();
    for plan in &plans {
        let start = plan.edit.span.start as usize + added - removed;
        new.push(Span::new(start, start + plan.edit.text.len()));
        added += plan.edit.text.len();
        removed += plan.edit.span.len();
    }
    let place_in = |places: &[Span], span: Span| {
        let next = places.partition_point(|place| place.start <= span.start);
        let last = next.checked_sub(1)?;
        places.get(last).filter(|place| place.contains(span)).map(|_| last)
    };
    let mut inside: Vec<Vec<&str>> = vec![Vec::new(); plans.len()];
    let mut others = Vec::new();
    for comment in after.all_comments() {
        let raw = after.raw(comment.span);
        match place_in(&new, comment.span).and_then(|place| inside.get_mut(place)) {
            Some(found) => found.push(raw),
            None => others.push(raw),
        }
    }
    let kept = before
        .all_comments()
        .iter()
        .filter(|comment| place_in(&old, comment.span).is_none());
    let kept: Vec<&str> = kept.map(|comment| before.raw(comment.span)).collect();
    if kept != others {
        return changed("another comment would be lost or changed");
    }
    for (plan, found) in plans.iter().zip(&inside) {
        if plan.comments.as_ref().is_some_and(|wanted| wanted != found) {
            return changed("a new comment would have another text");
        }
    }
    Ok(after.all_comments().len())
}
