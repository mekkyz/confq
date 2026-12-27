//! Puts a new entry in front of another one, and not at the end of its map or its list.

use super::{Done, Editor, InDocument, SetOptions, has_blank_lines, json_text, read_again};
use crate::change::{Action, Change, Edit};
use crate::entries::{Entry, Places};
use crate::expected::{Checked, Expected, Item};
use crate::lines::{is_first_on_line, is_line_start, line_start_of_text, next_line, skip_blanks, slice, spaces};
use crate::patch::{above_comments_in_brackets, place_before};
use crate::path::{Path, Position, Step};
use crate::problem::{Problem, Result};
use crate::proof::mistake;
use crate::put::{edit, no_way};
use crate::settings;
use crate::toml;
use crate::tree::{Kind, NodeId, Tree};
use crate::write::parse_value;
use std::collections::HashMap;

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
#[derive(Clone)]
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
    /// All steps of a path that leads through the new entry.
    fn whole(&self, path: &Path) -> Path {
        let place = self.place();
        let rest = path.steps().iter().skip(place.steps().len());
        place.steps().iter().chain(rest).cloned().collect()
    }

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

/// With more places than this, one after the other would take minutes.
const FEW: usize = 50;

impl Editor<'_> {
    /// Like [`Editor::set_at`] in several places, in all of them or in none.
    pub fn set_each_at(
        &mut self,
        targets: &[(usize, Path, Slot)],
        value: &str,
        options: SetOptions,
    ) -> InDocument<Vec<Path>> {
        if targets.len() > 1 {
            // one after the other is another way, and says which one it is
            let has_other_way = |problem: &Problem| problem.code == no_way().code || problem.hint == mistake();
            match self.set_together(targets, value, options) {
                Ok(Some(paths)) => return Ok(paths),
                Err((document, problem)) if targets.len() > FEW && !has_other_way(&problem) => {
                    return Err((document, problem));
                }
                _ => {}
            }
        }
        let before = self.clone();
        let mut paths = Vec::new();
        for (document, path, slot) in targets {
            match self.set_at(*document, path, value, options, Some(slot)) {
                Ok(path) => paths.push(path),
                Err(problem) => {
                    *self = before;
                    return Err((*document, problem));
                }
            }
        }
        Ok(paths)
    }

    /// `None` if it is not clear which text belongs to one of the entries.
    fn set_together(
        &mut self,
        targets: &[(usize, Path, Slot)],
        value: &str,
        options: SetOptions,
    ) -> InDocument<Option<Vec<Path>>> {
        let tree = self.tree().into_owned();
        let (mut last, mut others, mut order) = (Vec::new(), Vec::new(), Vec::new());
        for (number, (document, path, slot)) in targets.iter().enumerate() {
            let place = place_for(&tree, *document, path, slot).map_err(|problem| (*document, problem))?;
            match place {
                Some(place) => others.push((number, *document, path, place)),
                None => last.push((number, (*document, path.clone()))),
            }
        }
        let count = self.changes.len();
        let mut trial = self.clone();
        let mut paths = Vec::new();
        // the usual place is the last one
        if !last.is_empty() {
            let (numbers, places): (Vec<usize>, Vec<(usize, Path)>) = last.into_iter().unzip();
            trial.set_in_documents(&places, value, options)?;
            let after = trial.tree();
            paths.extend(
                places
                    .iter()
                    .map(|(document, path)| after.with_last_items(*document, path)),
            );
            order.extend(numbers);
        }
        if !others.is_empty() {
            order.extend(others.iter().map(|(number, ..)| *number));
            let Some(more) = trial.put_together(others, value, options)? else {
                return Ok(None);
            };
            paths.extend(more);
        }
        let changes = trial.changes.split_off(count);
        if changes.len() != targets.len() {
            return Ok(None);
        }
        let mut all: Vec<_> = order.into_iter().zip(paths.into_iter().zip(changes)).collect();
        all.sort_by_key(|(number, _)| *number);
        let (paths, changes): (Vec<Path>, Vec<Change>) = all.into_iter().map(|(_, both)| both).unzip();
        trial.changes.extend(changes);
        *self = trial;
        Ok(Some(paths))
    }

    /// The same for entries that are not the last ones. Each one has its number, its document, its path and its place.
    fn put_together(
        &mut self,
        targets: Vec<(usize, usize, &Path, (Path, Step, usize))>,
        value: &str,
        options: SetOptions,
    ) -> InDocument<Option<Vec<Path>>> {
        let mut trial = self.clone();
        let places: Vec<(usize, Path)> = targets
            .iter()
            .map(|(_, document, path, _)| (*document, (*path).clone()))
            .collect();
        trial.set_in_documents(&places, value, options)?;
        let first = places.first().map_or(0, |(document, _)| *document);
        let changes = trial.changes.get(self.changes.len()..).unwrap_or_default();
        if changes.len() != targets.len() {
            return Ok(None);
        }
        let (mut written, mut paths, mut names) = (Vec::new(), Vec::new(), HashMap::new());
        for ((_, document, path, (around, step, next)), change) in targets.into_iter().zip(changes) {
            let is_same = change.document == document && change.path.steps().starts_with(around.steps());
            let Action::Add(value) = &change.action else {
                return Ok(None);
            };
            if !is_same {
                return Ok(None);
            }
            let one = Written {
                text: trial.text.as_str(),
                around,
                step,
                next,
            };
            paths.push(one.whole(path));
            names.insert(change.path.to_string(), one.place().to_string());
            written.push((document, one, value.clone()));
        }
        let mut notes = trial.notes.get(self.notes.len()..).unwrap_or_default().to_vec();
        for note in &mut notes {
            // such as the number of a new block
            let end = note.message.find(" is a new ").unwrap_or(0);
            if let Some((old, rest)) = note.message.split_at_checked(end)
                && let Some(name) = names.get(old)
            {
                note.message = format!("{name}{rest}");
            }
        }
        let changes = written.iter().map(|(document, one, value)| Change {
            document: *document,
            path: one.place(),
            action: Action::Add(value.clone()),
        });
        let changes: Vec<Change> = changes.collect();
        let done = |(text, checked): (String, Checked)| Done {
            text,
            checked,
            changes: changes.clone(),
            notes: Vec::new(),
        };
        if self.original.dialect().is_none() && self.settings().is_none() {
            let put = |places: &Places| put_in_front(places, &written).map(done);
            self.step_in_documents(|places| put(places).map_err(|problem| (first, problem)))?;
        } else {
            let all: Vec<Written> = written.iter().map(|(_, one, _)| one.clone()).collect();
            let (dialect, settings) = (self.original.dialect(), self.settings());
            let put = |text: &str, _, _: &Path| {
                let put = match (dialect, settings) {
                    (Some(dialect), _) => toml::put_in_front(dialect, text, &all),
                    (None, Some(settings)) => settings::put_in_front(settings, text, &all),
                    (None, None) => Err(no_way()),
                };
                put.map(done)
            };
            self.step_in_lines(&[(first, Path::default())], put)?;
        }
        // their places are true already
        self.notes.extend(notes);
        Ok(Some(paths))
    }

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
            Some(slot) => place_for(&self.tree(), document, path, slot)?,
            None => None,
        };
        let Some((around, step, next)) = place else {
            self.set(document, path, value, options)?;
            return Ok(self.tree().with_last_items(document, path));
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
                toml::put_in_front(dialect, text, std::slice::from_ref(&written))
                    .map(|(text, checked)| change(text, checked))
            };
            self.step_in_lines(&[(document, path.clone())], put)
        } else if let Some(settings) = self.settings() {
            let put = |text: &str, _, _: &Path| {
                settings::put_in_front(settings, text, std::slice::from_ref(&written))
                    .map(|(text, checked)| change(text, checked))
            };
            self.step_in_lines(&[(document, path.clone())], put)
        } else {
            self.step_in_documents(|places| {
                let done = put_in_front(places, &[(document, written.clone(), value.clone())]);
                done.map(|(text, checked)| change(text, checked))
                    .map_err(|problem| (document, problem))
            })
        };
        done.map_err(|(_, problem)| problem.during(format!("{name} cannot be put there")))?;
        Ok(written.whole(path))
    }
}

/// The map or the list, the step of the new entry in it, and the number of the entry behind it. `None` if it is the last one.
fn place_for(tree: &Tree, document: usize, path: &Path, slot: &Slot) -> Result<Option<(Path, Step, usize)>> {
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
    let names = names_in(tree, collection, step == Step::NewItem);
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

impl Tree<'_> {
    /// The path with the number of the last item for each `[+]`, for a text in which the new item is there.
    pub fn with_last_items(&self, document: usize, path: &Path) -> Path {
        let mut place = Path::default();
        for step in path.steps() {
            let around = self.find(document, &place).and_then(|found| self.resolve(found.value));
            let list = around.ok().filter(|_| step.as_position() == Some(Position::End));
            let count = list.map(|list| names_in(self, list, true).len());
            place = place.join(match count {
                Some(count) => Step::Index(count.saturating_sub(1)),
                None => step.clone(),
            });
        }
        place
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
fn put_in_front(places: &Places, all: &[(usize, Written, String)]) -> Result<(String, Checked)> {
    let Some((_, first, _)) = all.first() else {
        return Err(no_way());
    };
    let after = read_again(first.text, places.tree.syntax);
    let after = Places::new(&after);
    let values: Vec<String> = all.iter().map(|(.., value)| json_text(places, value)).collect();
    let values: Vec<Tree> = values
        .iter()
        .map(|value| parse_value(value, places.tree.syntax))
        .collect();
    let mut expected = Expected::like(places);
    let mut edits = Vec::new();
    for ((document, written, _), value) in all.iter().zip(&values) {
        let (next, edit) = edit_in_front((places, &after), *document, written)?;
        let first = next.key.unwrap_or(next.value);
        if let Some(key) = written.step.as_key() {
            expected.insert_before(first, Item::Key(key));
        }
        expected.insert_before(first, Item::whole(value));
        expected.comments.extend(value.comment_texts());
        edits.push(edit);
    }
    expected.prove(places, &edits)
}

/// The entry that comes next, and the new text in front of it.
fn edit_in_front((places, after): (&Places, &Places), document: usize, written: &Written) -> Result<(Entry, Edit)> {
    let find = |tree: &Tree| tree.resolve(tree.find(document, &written.around)?.value);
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
        return Ok((*next, edit(at, at, format!("{piece},{gap}"))));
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
    Ok((*next, edit(at, at, lines)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_named;

    const TEXTS: [(&str, &str); 16] = [
        (
            "a.yml",
            "# top\na: 1 # one\n# two\nb:\n  - x\n  # y\n  - y\nc: {d: 1, e: [1, 2]}\n",
        ),
        (
            "a.yml",
            "a:\n\n  - b: 1\n    c: 2\n\n  - b: 2\n\nd: |\n  text\n\ne: x\n",
        ),
        ("a.yml", "l:\n- - 1\n  - 2\n- |+\n  a\n\n- &x b\n- *x"),
        ("a.yml", "a: 1\r\nb:\r\n  - 1\r\n  - 2\r\n"),
        ("a.yml", "---\na: 1\n# end\n...\n---\nb: 1\n"),
        ("a.yml", "{\n  a: \"x\",\n  l: [{\n    b: \"y\",\n  }],\n}\n"),
        ("a.yml", "? k\n: v\n\"q r\": [\n  1, # one\n  2 # two\n]\n"),
        ("a.json", "{\n  \"a\": 1,\n  \"b\": [\n    {\"c\": 1},\n    2\n  ]\n}\n"),
        ("a.json", "{\"a\": [1, 2], \"b\": {\"c\": 1}}"),
        (
            "a.jsonc",
            "{\n  // a\n  \"a\": 1, // one\n\n  /* b */\n  \"b\": [1, /* two */ 2],\n}\n",
        ),
        (
            "a.toml",
            "# top\nt = 1\nl = [1, 2]\n\n# p\n[p]\na = 1 # one\n# b\nb = { c = 1, d = 2 }\n\n[[q]]\nn = 1\n\n[[q]]\nn = 2\n",
        ),
        ("a.toml", "l = [\r\n  1, # one\r\n  # two\r\n  2\r\n]\r\nm = 1\r\n"),
        (
            "a.tf",
            "# v\nv \"a\" {\n  x = 1\n  # y\n  y = [1, 2]\n}\n\nr \"b\" \"c\" {\n  t {\n    n = 1\n  }\n  t {\n    n = 2\n  }\n}\n",
        ),
        ("a.ini", "; top\n[a]\nx = 1\n# y\ny = 2\n\n[b]\nz[] = 1\nz[] = 2\n"),
        (".env", "# top\n\nA=1\n# b\nexport B='2'\n"),
        (
            ".gitconfig",
            "[user]\n\tname = a\n\temail = b\n[remote \"o\"]\n\tfetch = 1\n\tfetch = 2\n",
        ),
    ];

    /// Every map and list with something in it, with its path.
    fn collections(tree: &Tree) -> Vec<(usize, Path, NodeId)> {
        let nodes = tree.roots().flat_map(|root| tree.below(root));
        let filled = nodes.filter(|id| tree.node(*id).is_collection() && tree.children(*id).next().is_some());
        let place = |id| {
            let (document, path) = tree.locate_value(id);
            (document, path, id)
        };
        filled.map(place).collect()
    }

    /// The data of a value as one text.
    fn data(tree: &Tree, id: NodeId) -> String {
        let id = tree.resolve(id).unwrap_or(id);
        match tree.node(id).kind {
            Kind::Map => {
                let entry = |(key, value)| format!("{}: {}", tree.value(key), data(tree, value));
                format!("{{{}}}", tree.entries(id).map(entry).collect::<Vec<_>>().join(", "))
            }
            Kind::List => {
                let items: Vec<_> = tree.children(id).map(|item| data(tree, item)).collect();
                format!("[{}]", items.join(", "))
            }
            _ => tree.value(id).into_owned(),
        }
    }

    #[test]
    fn a_new_entry_fits_at_every_place_of_every_format() {
        let (mut count, mut refused) = (0, Vec::new());
        for (name, text) in TEXTS {
            let tree = parse_named(name, text).valid().unwrap();
            for (document, path, id) in collections(&tree) {
                let is_list = tree.node(id).kind == Kind::List;
                let step = if is_list {
                    Step::NewItem
                } else {
                    Step::Key("new".into())
                };
                let values = names_in(&tree, id, is_list);
                for (next, value) in values.iter().enumerate() {
                    let other = tree.locate_value(*value).1;
                    let slots = [
                        Slot::Before(other.clone()),
                        if next == 0 { Slot::First } else { Slot::Before(other) },
                    ];
                    for slot in slots {
                        let mut editor = Editor::new(&tree).unwrap();
                        let options = SetOptions::default();
                        let result = editor.set_at(document, &path.join(step.clone()), "77", options, Some(&slot));
                        count += 1;
                        let place = match result {
                            Ok(place) => place,
                            Err(problem) => {
                                assert_eq!(editor.text(), text);
                                // such as a number in place of a block
                                let mut plain = Editor::new(&tree).unwrap();
                                if plain.set(document, &path.join(step.clone()), "77", options).is_ok() {
                                    refused.push(format!("{name} {path} {slot:?}: {}", problem.message));
                                }
                                continue;
                            }
                        };
                        let changed = editor
                            .finish()
                            .unwrap_or_else(|problem| panic!("{name} {path} {slot:?}: {problem}"));
                        let after = parse_named(name, &changed.text).valid().unwrap();
                        let wrong = || format!("{name} {path} {slot:?}\n{}", changed.text);
                        let found = after.find(document, &place).unwrap().value;
                        assert_eq!(after.value(found), "77", "{}", wrong());
                        let owner = after.find(document, &path).unwrap().value;
                        let mut all: Vec<String> = values.iter().map(|value| data(&tree, *value)).collect();
                        all.insert(next, "77".into());
                        let now: Vec<_> = names_in(&after, owner, is_list)
                            .iter()
                            .map(|id| data(&after, *id))
                            .collect();
                        assert_eq!(now, all, "{}", wrong());
                        // the old text is there in one piece before and one behind
                        let same =
                            |one: &str, two: &str| one.bytes().zip(two.bytes()).take_while(|(a, b)| a == b).count();
                        let reversed = |text: &str| text.chars().rev().collect::<String>();
                        let start = same(text, &changed.text);
                        let end = same(&reversed(text), &reversed(&changed.text));
                        assert!(start + end >= text.len(), "{}", wrong());
                    }
                }
            }
        }
        // a key cannot go between two tables of TOML
        let is_known = |line: &&String| line.contains("a key would be a part of the table above it");
        let others: Vec<_> = refused.iter().filter(|line| !is_known(line)).collect();
        assert!(count > 100 && others.is_empty(), "{count} {others:#?}");
    }
}
