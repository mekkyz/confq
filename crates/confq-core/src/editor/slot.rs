//! Puts a new entry in front of another one, and not at the end of its map or its list.

use super::{Done, Editor, NewEntry, SetOptions, has_blank_lines, json_text, read_again};
use crate::change::{Action, Change};
use crate::entries::{Entry, Places};
use crate::expected::{Checked, Expected, Item};
use crate::lines::{is_first_on_line, is_line_start, line_start_of_text, next_line, skip_blanks, slice, spaces};
use crate::patch::{above_comments_in_brackets, place_before};
use crate::path::{Path, Position, Step};
use crate::problem::{Problem, Result};
use crate::put::{edit, no_way};
use crate::settings;
use crate::toml;
use crate::tree::{Kind, NodeId, Tree};
use crate::write::parse_value;

/// Where a new entry goes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Slot {
    /// In front of all others.
    First,
    /// In front of the entry at this path.
    Before(Path),
    /// Behind the entry at this path.
    After(Path),
}

/// A new entry as the usual step has written it, which is behind all others.
pub(crate) struct Written<'text> {
    /// The text with the new entry.
    pub(crate) text: &'text str,
    /// The map or the list of the entry.
    pub(crate) around: Path,
    /// The key of the new entry, or [`Step::NewItem`].
    pub(crate) step: Step,
    /// The number of the entry that comes next.
    pub(crate) next: usize,
}

impl Written<'_> {
    /// The path of the entry at its new place.
    fn place(&self) -> Path {
        self.around.join(match &self.step {
            Step::NewItem => Step::Index(self.next),
            step => step.clone(),
        })
    }
}

fn wrong(message: String, hint: &str) -> Problem {
    Problem::new("wrong-slot", message, hint)
}

impl Editor<'_> {
    /// Like [`Editor::set`] for something new, but also at another place than the last one. Returns its path.
    pub fn set_at(
        &mut self,
        document: usize,
        path: &Path,
        value: &str,
        options: SetOptions,
        slot: Option<&Slot>,
    ) -> Result<Path> {
        let place = match slot {
            Some(slot) => self.place_for(document, path, slot)?,
            None => None,
        };
        let Some((around, step, next)) = place else {
            self.set(document, path, value, options)?;
            let last = self.changes.last().map(|change| change.path.clone());
            let rest = path
                .steps()
                .iter()
                .skip(last.as_ref().map_or(0, |last| last.steps().len()));
            return Ok(last.unwrap_or_default().steps().iter().chain(rest).cloned().collect());
        };
        let mut trial = self.clone();
        trial.set(document, path, value, options)?;
        let is_new = |change: &Change| match &change.action {
            Action::Add(value) => Some(value.clone()),
            _ => None,
        };
        let changes = trial.changes.get(self.changes.len()..).unwrap_or_default();
        let value = changes.iter().find_map(is_new).ok_or_else(no_way)?;
        let mut notes = trial.notes.get(self.notes.len()..).unwrap_or_default().to_vec();
        let last = changes.last().map(|change| change.path.to_string()).unwrap_or_default();
        let written = Written {
            text: &trial.text,
            around,
            step,
            next,
        };
        let place = written.place();
        let name = place.to_string();
        for note in &mut notes {
            // such as the number of a new block
            if let Some(rest) = note.message.strip_prefix(&last).filter(|_| !last.is_empty()) {
                note.message = format!("{name}{rest}");
            }
        }
        let change = |text: String, checked: Checked| Done {
            text,
            checked,
            changes: vec![Change {
                document,
                path: place.clone(),
                action: Action::Add(value.clone()),
            }],
            notes: notes.clone(),
        };
        let done = if let Some(dialect) = self.original.dialect() {
            let put = |text: &str, _, _: &Path| {
                toml::put_in_front(dialect, text, &written).map(|(text, checked)| change(text, checked))
            };
            self.step_in_lines(&[(document, path.clone())], put)
        } else if let Some(settings) = self.settings() {
            let put = |text: &str, _, _: &Path| {
                settings::put_in_front(settings, text, &written).map(|(text, checked)| change(text, checked))
            };
            self.step_in_lines(&[(document, path.clone())], put)
        } else {
            self.step_in_documents(|places| {
                let done = put_in_front(places, document, &written, &value);
                done.map(|(text, checked)| change(text, checked))
                    .map_err(|problem| (document, problem))
            })
        };
        done.map_err(|(_, problem)| problem.during(format!("{name} cannot be put there")))?;
        let rest = path.steps().iter().skip(place.steps().len());
        Ok(place.steps().iter().chain(rest).cloned().collect())
    }

    /// The map or the list, the step of the new entry in it, and the number of the entry behind it. `None` if it is the last one.
    fn place_for(&self, document: usize, path: &Path, slot: &Slot) -> Result<Option<(Path, Step, usize)>> {
        let tree = self.tree();
        let steps = path.steps();
        let part = |depth: usize| -> Path { steps.iter().take(depth).cloned().collect() };
        let depth = match slot {
            Slot::First => (0..steps.len()).find(|depth| tree.find(document, &part(depth + 1)).is_err()),
            Slot::Before(other) | Slot::After(other) => {
                tree.find(document, other)?;
                let around = other.split_last().map(|(around, _)| around).unwrap_or_default();
                let depth = around.steps().len();
                let is_there = |depth: usize| tree.find(document, &part(depth)).is_ok();
                let is_beside = steps.len() > depth && steps.starts_with(around.steps());
                let is_deeper = steps.len() > depth + 1 && is_there(depth + 1) && !is_there(steps.len());
                if !is_beside || is_deeper || other.is_empty() {
                    let message = format!("{path} and {} are not in the same map or list", other.name());
                    return Err(wrong(
                        message,
                        "name an entry of the map or the list that gets the new one",
                    ));
                }
                (!is_there(depth + 1)).then_some(depth)
            }
        };
        let Some(depth) = depth else {
            let message = format!("{path} is there already, and only something new gets a place");
            return Err(wrong(message, "delete it first, or leave out the place"));
        };
        let around = part(depth);
        let Some(step) = steps.get(depth) else { return Ok(None) };
        let step = match step.as_position() {
            Some(Position::End) => Step::NewItem,
            _ => step.clone(),
        };
        let Ok(found) = tree.find(document, &around) else {
            // an empty file
            return Ok(None);
        };
        let collection = tree.resolve(found.value)?;
        let names = names_in(&tree, collection, step == Step::NewItem);
        let number_of = |other: &Path| -> Result<usize> {
            let found = tree.find(document, other)?.value;
            let number = names.iter().position(|value| *value == found);
            number.ok_or_else(|| {
                let message = format!("{other} comes from another place through an alias or <<");
                wrong(message, "name an entry that stands there itself")
            })
        };
        let next = match slot {
            Slot::First => 0,
            Slot::Before(other) => number_of(other)?,
            Slot::After(other) => number_of(other)? + 1,
        };
        Ok((next < names.len()).then_some((around, step, next)))
    }
}

/// The values of all entries. In HCL, a single block is a list of one.
pub(crate) fn names_in(tree: &Tree, collection: NodeId, is_list: bool) -> Vec<NodeId> {
    match tree.node(collection).kind {
        Kind::Map if is_list && tree.is_hcl() => vec![collection],
        Kind::Map => tree.entries(collection).map(|(_, value)| value).collect(),
        Kind::List => tree.children(collection).collect(),
        Kind::Scalar | Kind::Alias => Vec::new(),
    }
}

/// Takes the lines that the usual step has written, so that the entry looks the same at every place.
fn put_in_front(places: &Places, document: usize, written: &Written, value: &str) -> Result<(String, Checked)> {
    let find = |tree: &Tree| tree.resolve(tree.find(document, &written.around)?.value);
    let after = read_again(written.text, places.tree.syntax);
    let after = Places::new(&after);
    let (owner, owner_after) = (find(places.tree)?, find(after.tree)?);
    let (entries, entries_after) = (places.entries(owner), after.entries(owner_after));
    let is_new = |entry: &&Entry| match written.step.as_key() {
        Some(name) => entry
            .key
            .is_some_and(|key| after.tree.key_name(key).is_some_and(|key| key == name)),
        None => entry.index + 1 == entries_after.len(),
    };
    let new = entries_after.iter().rev().find(is_new).ok_or_else(no_way)?;
    let next = entries.get(written.next).ok_or_else(no_way)?;
    let value = json_text(places, value);
    let value = parse_value(&value, places.tree.syntax);
    let mut expected = Expected::like(places);
    let first = next.key.unwrap_or(next.value);
    let entry = NewEntry {
        key: written.step.as_key().map(str::to_string),
        value: String::new(),
    };
    if let Some(key) = &entry.key {
        expected.insert_before(first, Item::Key(key));
    }
    expected.insert_before(first, Item::whole(&value));
    expected.comments.extend(value.comment_texts());
    let (text, end) = (places.text, after.end(new.value));
    if places.is_flow(owner) {
        let at = if places.tree.is_json() {
            above_comments_in_brackets(places, &entries, next)
        } else {
            next.start
        };
        let line = line_start_of_text(text, at);
        let gap = if is_first_on_line(text, at) {
            format!("{}{}", places.newline, slice(text, line, skip_blanks(text, line)))
        } else {
            " ".into()
        };
        let piece = slice(after.text, new.start, end);
        return expected.prove(places, &[edit(at, at, format!("{piece},{gap}"))]);
    }
    let end = if is_line_start(after.text, end) && end > new.start {
        end
    } else {
        next_line(after.text, end)
    };
    let mut lines = slice(after.text, new.start, end).to_string();
    if !lines.ends_with(['\n', '\r']) {
        lines.push_str(places.newline);
    }
    if has_blank_lines(places, &entries) {
        lines.push_str(places.newline);
    }
    let (at, margin) = (place_before(places, &entries, next), spaces(places.column(next.start)));
    let is_line = is_line_start(text, at) || at == line_start_of_text(text, at);
    let lines = if is_line {
        format!("{margin}{lines}")
    } else {
        // the first entry is on the line of a dash
        format!("{lines}{margin}")
    };
    expected.prove(places, &[edit(at, at, lines)])
}
