//! `confq validate --fix`: repairs that need no question. After each of them, the file is compared again.

use super::repairs::{SureChange, sure_changes};
use crate::input::Source;
use confq_core::lint::Finding;
use confq_core::schema::Rule;
use confq_core::{Editor, ReadAs, SetOptions, Tree};
use std::collections::HashSet;

/// A text with fewer findings than before.
pub(super) struct Fixed {
    pub(super) source: Source,
    pub(super) findings: Vec<Finding<Rule>>,
}

/// `None` if nothing can be repaired. `compare` gives the findings in a new text, `None` if it cannot be compared any more.
pub(super) fn fixed(
    source: &Source,
    tree: &Tree,
    findings: &[Finding<Rule>],
    compare: impl Fn(&Source, &Tree) -> Option<Vec<Finding<Rule>>>,
) -> Option<Fixed> {
    let try_out = |tree: &Tree, changes: &[SureChange]| {
        let source = Source {
            name: source.name.clone(),
            text: changed(tree, changes)?,
            ..Source::default()
        };
        let findings = compare(&source, &source.any_tree().ok()?)?;
        Some(Fixed { source, findings })
    };
    let changes = sure_changes(tree, findings);
    if changes.is_empty() {
        return None;
    }
    let all = try_out(tree, &changes).filter(|fixed| fixed.findings.len() + changes.len() <= findings.len());
    if all.is_some() {
        return all;
    }
    // one of them is not what was meant, so each has to prove itself
    let mut refused = HashSet::new();
    let mut best: Option<Fixed> = None;
    loop {
        let left = best.as_ref().map_or(findings, |best| &best.findings);
        let next = {
            let new = best.as_ref().map(|best| best.source.any_tree());
            let tree = match &new {
                Some(Ok(new)) => new,
                Some(Err(_)) => return best,
                None => tree,
            };
            let mut changes = sure_changes(tree, left).into_iter();
            let Some(change) = changes.find(|change| !refused.contains(change)) else {
                break;
            };
            let new = try_out(tree, std::slice::from_ref(&change)).filter(|new| new.findings.len() < left.len());
            if new.is_none() {
                refused.insert(change);
            }
            new
        };
        best = next.or(best);
    }
    best
}

/// `None` if one of the changes cannot be made.
fn changed(tree: &Tree, changes: &[SureChange]) -> Option<String> {
    let mut editor = Editor::new(tree).ok()?;
    for change in changes {
        let place = (change.document, change.path.clone());
        if change.is_key {
            editor.rename(&[place], &change.new).ok()?;
        } else {
            let options = SetOptions {
                read_as: ReadAs::Text,
                ..SetOptions::default()
            };
            editor.set(place.0, &place.1, &change.new, options).ok()?;
        }
    }
    Some(editor.finish().ok()?.text)
}
