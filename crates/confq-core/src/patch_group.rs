//! Makes many operations of a patch at once, because thousands of single steps take minutes.

use crate::assign::{Task, all_at_once};
use crate::change::{Action, Change};
use crate::delete::Going;
use crate::editor::{Done, Editor, NewEntry, Replacement, alias_notes, other_number_note};
use crate::entries::Places;
use crate::find::Found;
use crate::patch::{Operation, has_joined_lines, new_entry, read_operation, text_in_place};
use crate::path::{Position, Step};
use crate::problem::Note;
use crate::template;
use crate::tree::{Kind, NodeId, Tree};
use crate::write::parse_value;
use std::collections::{BTreeMap, HashSet};

/// So many operations are made one after the other, because then a message is about the right one.
const FEW: usize = 8;

/// Operations that do not depend on each other.
#[derive(Default)]
struct Group {
    tasks: Vec<Task>,
    /// The new entries of each map or list.
    added: BTreeMap<NodeId, Vec<NewEntry>>,
    /// Old values that go.
    changed: HashSet<NodeId>,
    /// The entries that go, as their map and their index.
    gone: HashSet<(NodeId, usize)>,
    keys: HashSet<(NodeId, String)>,
    changes: Vec<Change>,
    notes: Vec<Note>,
    /// How large the text can become in all.
    left: usize,
}

impl Editor<'_> {
    /// Makes the first operations with one proof if they do not depend on each other. Returns how many there are, and whether they
    /// are done. Otherwise, each of them needs a step of its own.
    pub(crate) fn patch_at_once(
        &mut self,
        document: usize,
        (tree, is_flow): (&Tree, bool),
        operations: &[NodeId],
        most: usize,
    ) -> (usize, bool) {
        let is_other = self.refuse_other_languages().is_err() || self.original().is_template();
        if operations.len() <= FEW || is_other {
            return (operations.len(), false);
        }
        let now = self.tree().into_owned();
        let places = Places::new(&now);
        let mut group = Group {
            left: most.saturating_sub(now.text().len()),
            ..Group::default()
        };
        let fits = |operation: &&NodeId| {
            let has_merge_key = tree.raw(tree.node(**operation).span).contains("<<");
            let operation = read_operation(tree, **operation).ok().filter(|_| !has_merge_key);
            // a note about the lines names the number of the operation
            let has_lines = |operation: &Operation| {
                let value = operation.value.filter(|_| is_flow);
                value.is_some_and(|value| has_joined_lines(tree, value))
            };
            let operation = operation.filter(|operation| !has_lines(operation));
            operation.is_some_and(|operation| group.add(&places, document, &operation).is_some())
        };
        let count = operations.iter().take_while(fits).count();
        if count <= FEW {
            // the next one can start a group too
            return (count + 1, false);
        }
        let Group {
            mut tasks,
            added,
            changes,
            notes,
            ..
        } = group;
        tasks.extend(
            added
                .into_iter()
                .map(|(collection, entries)| Task::Add(collection, entries)),
        );
        let Ok((edits, text, checked)) = all_at_once(&places, &mut tasks) else {
            return (count, false);
        };
        let done = Done {
            text,
            checked,
            changes,
            notes,
        };
        self.take_over(&edits, done);
        (count, true)
    }
}

impl Group {
    /// `None` if the operation needs the text after the ones before it, and then nothing is added.
    fn add(&mut self, places: &Places, document: usize, operation: &Operation) -> Option<()> {
        let (tree, path) = (places.tree, &operation.path);
        let (around, step) = path.split_last()?;
        let map = tree
            .find(document, &around)
            .ok()
            .filter(|found| found.alias.is_none())?
            .value;
        let is_inside = |node: NodeId| {
            let around = std::iter::successors(Some(node), |node| tree.parent(*node));
            around.into_iter().any(|around| self.changed.contains(&around))
        };
        if is_inside(map) || !places.node(map).is_collection() {
            return None;
        }
        let is_map = places.node(map).kind == Kind::Map;
        let old = tree.find(document, path).ok();
        if old
            .as_ref()
            .is_some_and(|old| old.alias.is_some() || self.is_around(tree, old.value))
        {
            return None;
        }
        let (name, value) = (operation.name.as_str(), operation.value);
        let change = |action| Change {
            document,
            path: path.clone(),
            action,
        };
        match (name, value, old) {
            ("replace", Some(value), Some(old)) => self.replace(places, operation, value, &old)?,
            ("add", Some(value), Some(old)) if is_map => self.replace(places, operation, value, &old)?,
            ("add", Some(value), None) => {
                let key = is_map.then(|| step.as_key().map(str::to_string));
                let key = match key {
                    Some(key) => Some(key?),
                    None if step.as_position() == Some(Position::End) => None,
                    None => return None,
                };
                if key.is_none() && is_map || self.gone.iter().any(|(owner, _)| *owner == map) {
                    return None;
                }
                let is_new = key.as_ref().is_none_or(|key| self.keys.insert((map, key.clone())));
                if !is_new || tree.entry(map, key.as_deref().unwrap_or_default()).is_err() && is_map {
                    return None;
                }
                let text = operation.written(places, value).ok()?;
                let left = self.left.checked_sub(text.len())?;
                let entries = self.added.entry(map).or_default();
                let count = places.entries(map).len() + entries.len();
                let entry = new_entry(places, map, key.clone(), &text);
                places.follow(map, None, Some((count, &entry.value)));
                entries.push(entry);
                self.left = left;
                let path = if key.is_some() {
                    path.clone()
                } else {
                    around.join(Step::Index(count))
                };
                self.changes.push(Change {
                    path,
                    ..change(Action::Add(text))
                });
                self.add_notes(places, alias_notes(places, map, key.as_deref()));
                self.notes.extend(other_number_note(places, operation.tree, value));
            }
            ("remove", _, Some(old)) if is_map => {
                let going = Going::new(places, old.value)?;
                let index = going.entry.index;
                let mut beside = [index.checked_sub(1), Some(index + 1)].into_iter().flatten();
                let is_beside = beside.any(|index| self.gone.contains(&(map, index)));
                let count = self.gone.iter().filter(|(owner, _)| *owner == map).count();
                if is_beside || self.added.contains_key(&map) || count + 2 > places.entries(map).len() {
                    return None;
                }
                self.add_notes(places, going.notes(places, path));
                places.follow(map, Some(old.value), None);
                self.gone.insert((map, index));
                self.changed.insert(old.value);
                self.tasks.push(Task::Delete(old.value));
                self.changes.push(change(Action::Delete));
            }
            _ => return None,
        }
        Some(())
    }

    /// Nothing is said about an alias that an operation before this one has replaced.
    fn add_notes(&mut self, places: &Places, notes: Vec<Note>) {
        let is_there = |note: &Note| {
            let at = note.place.map_or(0, |place| place.offset);
            let mut gone = self.changed.iter().map(|id| places.node(*id).span.range());
            !gone.any(|span| span.contains(&at))
        };
        self.notes.extend(notes.into_iter().filter(is_there));
    }

    /// True if something in this value changes already.
    fn is_around(&self, tree: &Tree, value: NodeId) -> bool {
        if tree.node(value).first.is_none() {
            return self.changed.contains(&value) || self.added.contains_key(&value);
        }
        let touched = self.changed.iter().chain(self.added.keys());
        let span = tree.node(value).span;
        touched
            .into_iter()
            .any(|node| *node == value || span.contains(tree.node(*node).span))
    }

    fn replace(&mut self, places: &Places, operation: &Operation, value: NodeId, old: &Found) -> Option<()> {
        let node = places.node(old.value);
        // a map keeps what is the same in it
        if node.is_collection() && node.first.is_some()
            || template::target(places, node.document as usize, &operation.path).is_err()
        {
            return None;
        }
        let text = operation.written(places, value).ok()?;
        let text = text_in_place(places, old.value, &text);
        if parse_value(&text, places.tree.syntax).comments().next().is_some() {
            return None;
        }
        self.left = self.left.checked_sub(text.len())?;
        let entry = places.entry_of(old.value)?;
        places.follow(entry.owner, Some(old.value), Some((entry.index, &text)));
        self.add_notes(places, alias_notes(places, old.value, None));
        self.changed.insert(old.value);
        self.changes.push(Change {
            document: node.document as usize,
            path: operation.path.clone(),
            action: Action::Replace(text.clone()),
        });
        self.notes.extend(other_number_note(places, operation.tree, value));
        self.tasks.push(Task::Replace(Replacement::as_written(old.value, text)));
        Some(())
    }
}
