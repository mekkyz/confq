//! Writes comments at values, and switches entries off and on. Whatever comes out is compared with the old text, so the data stays the same.

mod beside;
mod off;
mod on;
mod proof;
mod spot;
#[cfg(test)]
mod tests;
mod words;

use crate::change::{Action, Change};
use crate::editor::{Done, Editor, InDocument, read_again};
use crate::entries::Places;
use crate::json_comments;
use crate::parser::Json;
use crate::path::Path;
use crate::problem::{Problem, Result};
use crate::text::Span;
use crate::tree::{Syntax, Tree};
use proof::{Goes, Plan};
use spot::Spot;
use std::collections::BTreeMap;

/// Where a comment stands.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CommentPlace {
    /// On lines of its own, directly above the entry.
    Above,
    /// On the line of the value.
    Beside,
}

/// What happens to a comment.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CommentChange {
    /// It gets this text, or is new. The text has no `#`, and only above it can have several lines.
    Set(String),
    /// These lines come below the ones that are above the entry already.
    Add(String),
    /// It goes.
    Delete,
}

impl CommentChange {
    /// Refuses a text that would end the comment, or that no program takes.
    pub fn check(&self, place: CommentPlace) -> Result<()> {
        words::check(place, self)
    }
}

impl Editor<'_> {
    /// Changes the comments at these places, all of them or none. Returns the places where the text is another one now.
    pub fn comment(
        &mut self,
        places: &[(usize, Path)],
        place: CommentPlace,
        change: &CommentChange,
    ) -> InDocument<Vec<(usize, Path)>> {
        let first = places.first().map_or(0, |(document, _)| *document);
        change.check(place).map_err(|problem| (first, problem))?;
        let mut changed = Vec::new();
        self.comment_step(first, |here| {
            check_language(here, !matches!(change, CommentChange::Delete)).map_err(|problem| (first, problem))?;
            if let CommentChange::Set(text) | CommentChange::Add(text) = change {
                check_action(here, text).map_err(|problem| (first, problem))?;
            }
            let gap = beside::usual_gap(here);
            // several paths can lead to one line, such as an item and its first key
            let mut plans: BTreeMap<Span, Plan> = BTreeMap::new();
            for (document, path) in places {
                let in_document = |problem| (*document, problem);
                let spot = Spot::find(here, *document, path).map_err(in_document)?;
                let plan = match place {
                    CommentPlace::Above => words::above(here, &spot, path, (change, places.len() > 1)),
                    CommentPlace::Beside => beside::plan(here, &spot, path, change, gap),
                };
                let Some(plan) = plan.map_err(in_document)? else {
                    continue;
                };
                changed.push((*document, path.clone()));
                plans.insert(plan.edit.span, plan);
            }
            let plans: Vec<Plan> = plans.into_values().collect();
            let (text, checked) = proof::prove(here, &plans, &Goes::default()).map_err(|problem| (first, problem))?;
            if !matches!(change, CommentChange::Delete) {
                let after = read_again(&text, here.tree.syntax);
                let after = Places::new(&after);
                for (document, path) in &changed {
                    check_seen(&after, *document, path, place).map_err(|problem| (*document, problem))?;
                }
            }
            Ok((text, checked, changes(&changed, &Action::Comment)))
        })?;
        Ok(changed)
    }

    /// Turns entries with everything in them into comments, all of them or none.
    pub fn switch_off(&mut self, places: &[(usize, Path)]) -> InDocument<Vec<(usize, Path)>> {
        let first = places.first().map_or(0, |(document, _)| *document);
        let mut done = Vec::new();
        self.comment_step(first, |here| {
            check_language(here, true).map_err(|problem| (first, problem))?;
            let (text, checked, gone) = off::switch_off(here, places)?;
            done = gone;
            Ok((text, checked, changes(&done, &Action::SwitchOff)))
        })?;
        Ok(done)
    }

    /// Turns the comment lines with the entry of this path back into data. False if it is there already and no comment has it.
    pub fn switch_on(&mut self, document: usize, path: &Path) -> Result<bool> {
        let mut is_changed = false;
        let step = self.comment_step(document, |here| {
            let in_document = |problem| (document, problem);
            let Some((text, checked)) = on::by_path(here, document, path).map_err(in_document)? else {
                return Ok((here.text.to_string(), Default::default(), Vec::new()));
            };
            is_changed = true;
            Ok((text, checked, changes(&[(document, path.clone())], &Action::SwitchOn)))
        });
        step.map_err(|(_, problem)| problem)?;
        Ok(is_changed)
    }

    /// The same for many paths at once. The ones that are there or that no comment has are left out. `None` if they have to be switched
    /// on one after the other.
    pub fn switch_on_all(&mut self, places: &[(usize, Path)]) -> Option<Vec<(usize, Path)>> {
        let mut done = Vec::new();
        let step = self.comment_step(0, |here| {
            let one_by_one = || (0, Problem::new("no-switched-off", "", ""));
            let revived = on::by_paths(here, places).ok_or_else(one_by_one)?;
            done = revived.places;
            Ok((revived.text, revived.checked, changes(&done, &Action::SwitchOn)))
        });
        step.ok().map(|()| done)
    }

    /// The same for the entry that starts on this line, counted from 1. Returns its place.
    pub fn switch_on_line(&mut self, line: usize) -> Result<(usize, Path)> {
        let mut place = (0, Path::default());
        let step = self.comment_step(0, |here| {
            let revived = on::by_line(here, line).map_err(|problem| (0, problem))?;
            place = revived.places.into_iter().next().unwrap_or_default();
            Ok((
                revived.text,
                revived.checked,
                changes(std::slice::from_ref(&place), &Action::SwitchOn),
            ))
        });
        step.map_err(|(_, problem)| problem)?;
        Ok(place)
    }

    fn comment_step(
        &mut self,
        first: usize,
        change: impl FnOnce(&Places) -> InDocument<(String, crate::expected::Checked, Vec<Change>)>,
    ) -> InDocument<()> {
        self.step_in_any_language(|places| {
            let (text, checked, changes) = change(places)?;
            check_reading(places.tree, &text).map_err(|problem| (first, problem))?;
            Ok(Done {
                text,
                checked,
                changes,
                notes: Vec::new(),
            })
        })
    }
}

fn changes(places: &[(usize, Path)], action: &Action) -> Vec<Change> {
    let change = |(document, path): &(usize, Path)| Change {
        document: *document,
        path: path.clone(),
        action: action.clone(),
    };
    places.iter().map(change).collect()
}

/// A template also runs what stands in a comment.
fn check_action(places: &Places, text: &str) -> Result<()> {
    if !places.tree.is_template() || !["{{", "{%", "{#"].iter().any(|mark| text.contains(mark)) {
        return Ok(());
    }
    let message = "this is a template, and an action in a comment would still run";
    Err(Problem::new(
        "template-action",
        message,
        "write it into the template yourself",
    ))
}

/// Most programs refuse JSON with a comment.
fn check_language(places: &Places, is_new: bool) -> Result<()> {
    let tree = places.tree;
    if tree.syntax == Syntax::JsonLines {
        let message = "each line of this file is a JSON value of its own, and no program reads a comment there";
        return Err(Problem::new("no-comments-in-json", message, ""));
    }
    let is_json = tree.is_json() || tree.json != Json::Never && crate::write::is_json(places);
    let takes_them = matches!(tree.json, Json::WithComments | Json::Json5) || tree.syntax == Syntax::Json5;
    if !is_new || !is_json || takes_them || !places.comments.is_empty() {
        return Ok(());
    }
    let message = "this is JSON without comments, and most programs refuse a JSON file with one";
    let hint = "if its program reads comments, write the first one in your editor, or give the file the ending .jsonc";
    Err(Problem::new("no-comments-in-json", message, hint))
}

/// A new comment can make another language or a template of a text.
fn check_reading(before: &Tree, text: &str) -> Result<()> {
    if text == before.text() {
        return Ok(());
    }
    json_comments::check(before, text, &[])?;
    let again = before.read_again(text);
    // the editor reads the text as what the whole file was
    if again.syntax == before.syntax || before.read_again(before.text()).syntax != before.syntax {
        return Ok(());
    }
    let message = "with this comment, the file would be read in another way";
    Err(Problem::new(
        "other-reading",
        message,
        "write the comment without {{ and {%",
    ))
}

/// Whoever asks for the comments of the value has to see the new one.
fn check_seen(places: &Places, document: usize, path: &Path, place: CommentPlace) -> Result<()> {
    let spot = Spot::find(places, document, path)?;
    let is_there = match place {
        CommentPlace::Above => !spot.comments_above(places).is_empty(),
        CommentPlace::Beside => beside::has_comment(places, &spot),
    };
    if is_there {
        return Ok(());
    }
    let message = format!("a comment there would not belong to {path}");
    Err(Problem::new("no-place", message, ""))
}
