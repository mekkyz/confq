//! Moves an entry to another place, and the operations of a JSON Patch. The comments of an entry go with it.

use super::data::Data;
use super::delete::{delete_one, end_with_comments};
use super::edit::{
    Plan, Table, Target, Value, change, indent_of, insert, prove, root, set, set_value, start_with_comments,
};
use super::json::from_json;
use super::reader::parse_toml;
use super::rename::{keys_of, rename};
use super::scalar::written_key;
use super::{Origin, Statement};
use crate::change::{Action, Edit};
use crate::editor::{Done, ReadAs, SetOptions};
use crate::expected::Checked;
use crate::find::plural;
use crate::lines::{first_break, line_end, line_start_of_text, next_line, slice, text_start};
use crate::path::{Path, Position, Step};
use crate::problem::{Note, Problem, Result};
use crate::proof::mistake;
use crate::reader::Meaning;
use crate::suggest::path_of;
use crate::text::Span;
use crate::tree::{Kind, NodeId, Tree};

/// Moves the entry of a table to another path, as `confq move` does it.
pub(crate) fn move_entry(text: &str, path: &Path, to: &Path) -> Result<Done> {
    let tree = parse_toml(text).valid()?;
    let value = tree.find(0, path)?.value;
    let from = path_of(&tree, value);
    let cannot = |message: String| {
        let place = tree.place_of(value);
        let problem = Problem::new("wrong-move", message, "").at(place);
        problem.during(format!("{path} cannot be moved to {to}"))
    };
    if !from.steps().last().is_some_and(|step| step.as_key().is_some()) {
        let what = if from.is_empty() {
            "the whole document"
        } else {
            "an item of a list"
        };
        return Err(cannot(format!(
            "this is {what}, and only a key of a table can be moved"
        )));
    }
    let Some((around, Some(name))) = to.split_last().map(|(around, last)| (around, last.as_key())) else {
        return Err(cannot("the new place needs a key".into()));
    };
    let map = match tree.find(0, &around) {
        Ok(found) => found.value,
        Err(problem) if problem.is_missing() => {
            return Err(cannot(format!(
                "there is no table at {}, so it has to be written first",
                around.name()
            )));
        }
        Err(problem) => return Err(problem),
    };
    if tree.is_within(map, value) {
        return Err(cannot("this place is inside of it".into()));
    }
    if tree.node(map).kind != Kind::Map {
        return Err(cannot(format!("{} is no table", around.name())));
    }
    if Some(map) == tree.parent(value) {
        return rename(text, &[(0, from)], name);
    }
    if let Ok(there) = tree.find(0, to) {
        let line = tree.place_of(there.value).line;
        return Err(cannot(format!("{to} is there already, on line {line}")));
    }
    let to = path_of(&tree, map).join(Step::Key(name.to_string()));
    let (text, lost) = relocate(&tree, value, &to)?;
    if lost > 0 {
        let lost = plural(lost, "comment");
        return Err(cannot(format!("{lost} would have no place in the brackets there")));
    }
    done(text, vec![change(&from, Action::Move(to))], Vec::new())
}

fn done(text: String, changes: Vec<crate::Change>, notes: Vec<Note>) -> Result<Done> {
    let tree = parse_toml(&text).valid()?;
    let checked = Checked {
        nodes: Data::of(&tree, root(&tree)?).count(),
        comments: tree.all_comments().len(),
    };
    Ok(Done {
        text,
        checked,
        changes,
        notes,
    })
}

/// The new text, and how many comments had no place in it. The new place is one of the text without the value.
fn relocate(tree: &Tree, value: NodeId, to: &Path) -> Result<(String, usize)> {
    let from = path_of(tree, value);
    let mut expected = Data::of(tree, root(tree)?);
    let taken = expected.take(&from).ok_or_else(no_way)?;
    let to = &expected.exact(to);
    if !expected.put(to, taken) {
        return Err(Problem::new("no-such-key", format!("there is no place for {to}"), ""));
    }
    let mut around = value;
    while let Some(table) = tree.parent(around) {
        // as for delete, such a table has no line of its own that could stay
        let has_no_line = matches!(
            tree.origin(table),
            Some(Origin::Implied | Origin::Tables | Origin::Dotted)
        );
        let path = path_of(tree, table);
        if !has_no_line || path.is_empty() || !expected.is_empty_at(&path) || !expected.delete(&path) {
            break;
        }
        around = table;
    }
    let moving = Moving {
        tree,
        value,
        from,
        to,
        expected,
    };
    let ways: [&dyn Fn() -> Result<String>; 5] = [
        &|| moving.with_new_keys(),
        &|| moving.as_tables(),
        &|| moving.as_line(),
        &|| moving.as_dotted_lines(),
        &|| moving.as_value(),
    ];
    let mut first = None;
    for way in ways {
        match way().and_then(|text| Ok((moving.lost_comments(&text)?, text))) {
            Ok((0, text)) => return Ok((text, 0)),
            Ok((lost, text)) => {
                let is_better = first.as_ref().is_none_or(|(_, before)| lost < *before);
                first = is_better.then_some((text, lost)).or(first);
            }
            Err(_) => {}
        }
    }
    first.ok_or_else(no_way)
}

fn no_way() -> Problem {
    let message = "there is no way to write this value at its new place";
    Problem::new("no-way", message, "change it by hand")
}

struct Moving<'tree, 'text> {
    tree: &'tree Tree<'text>,
    value: NodeId,
    from: Path,
    /// A place in the data without the value.
    to: &'tree Path,
    expected: Data,
}

impl Moving<'_, '_> {
    /// Proves the new text. Every comment that is not lost has to be there as often as before, and none is new.
    fn lost_comments(&self, text: &str) -> Result<usize> {
        let failed = || {
            Problem::new(
                "other-data",
                "something outside of the change would be different",
                mistake(),
            )
        };
        let after = parse_toml(text).valid()?;
        if Data::of(&after, root(&after)?) != self.expected {
            return Err(failed());
        }
        let own = self.own_places();
        let words = |tree: &Tree, is_wanted: &dyn Fn(Span) -> bool| {
            let comments = tree.comments().filter(|comment| is_wanted(comment.span));
            comments
                .map(|comment| tree.raw(comment.span).trim_end().to_string())
                .collect::<Vec<_>>()
        };
        let new = words(&after, &|_| true);
        let is_own = |span: Span| own.iter().any(|place| place.contains(span));
        // the comments of all other places stay in their order
        let others = words(self.tree, &|span| !is_own(span));
        let mut rest = new.iter();
        if !others.iter().all(|comment| rest.any(|other| other == comment)) {
            return Err(failed());
        }
        let sorted = |mut words: Vec<String>| {
            words.sort_unstable();
            words
        };
        let (old, new) = (sorted(words(self.tree, &|_| true)), sorted(new));
        let mut left = old.iter();
        if !new.iter().all(|comment| left.any(|other| other == comment)) {
            return Err(failed());
        }
        Ok(old.len() - new.len())
    }

    /// Where the comments are that are about the value.
    fn own_places(&self) -> Vec<Span> {
        let (tree, node) = (self.tree, self.tree.node(self.value).span);
        if let Some(line) = self.own_lines() {
            return vec![line];
        }
        let tables = Table::all(tree);
        let own = tables.iter().filter_map(|table| {
            let header = table.header.filter(|header| tree.is_within(header.node, self.value))?;
            Some(Span::new(
                start_with_comments(tree, header.span),
                end_with_comments(tree, table.last_line()?),
            ))
        });
        let mut own: Vec<Span> = own.collect();
        own.extend(self.dotted_lines().map(|line| {
            let end = line_end(tree.text(), line.span.end as usize);
            Span::new(start_with_comments(tree, line.span), end)
        }));
        if own.is_empty() {
            // an item in brackets with its lines
            let around = tree.parent(self.value).map_or(node, |around| tree.node(around).span);
            let start = start_with_comments(tree, node).max(around.start as usize);
            let end = line_end(tree.text(), node.end as usize).min(around.end as usize);
            own.push(Span::new(start, end.max(node.end as usize)));
        }
        own
    }

    /// The line of a value with the comments above it.
    fn own_lines(&self) -> Option<Span> {
        let line = self.own_statement()?;
        let start = start_with_comments(self.tree, line.span);
        Some(Span::new(start, line_end(self.tree.text(), line.span.end as usize)))
    }

    fn own_statement(&self) -> Option<&Statement> {
        let mut lines = self.tree.statements().iter();
        lines.find(|line| !line.is_header && line.node == self.value)
    }

    /// The keys of the new place, without the numbers of lists on its way.
    fn new_keys(&self) -> Vec<String> {
        self.to
            .steps()
            .iter()
            .filter_map(Step::as_key)
            .map(written_key)
            .collect()
    }

    /// The edit that gives a header or a longer key the start of the new path. `count` keys lead to the value.
    fn new_start(&self, line: &Statement, new: &[String]) -> Option<Edit> {
        let below = keys_of(self.tree, line)
            .take_while(|(_, value)| *value != self.value && self.tree.is_within(*value, self.value))
            .count();
        let last = line.keys.len().checked_sub(below + 1)?;
        let (first, last) = (line.keys.first()?, line.keys.get(last)?);
        Some(Edit {
            span: Span {
                start: first.start,
                end: last.end,
            },
            text: new.join("."),
        })
    }

    /// The headers get another name, and all lines stay where they are.
    fn with_new_keys(&self) -> Result<String> {
        let tree = self.tree;
        if self.to.steps().last().is_some_and(|step| step.as_key().is_none()) {
            return Err(no_way());
        }
        let new = self.new_keys();
        let mut edits = Vec::new();
        for line in tree
            .statements()
            .iter()
            .filter(|line| tree.is_within(line.node, self.value))
        {
            if line.is_header {
                edits.push(self.new_start(line, &new).ok_or_else(no_way)?);
            }
        }
        if edits.is_empty() {
            return Err(no_way());
        }
        let expected = self.expected.clone();
        self.prove(edits, expected)
    }

    fn prove(&self, edits: Vec<Edit>, expected: Data) -> Result<String> {
        let plan = Plan {
            edits,
            notes: Vec::new(),
            changes: Vec::new(),
            expected,
        };
        prove(self.tree, plan).map(|done| done.text)
    }

    /// The tables of the value with all their lines go behind the last one of the new place, or in front of an item.
    fn as_tables(&self) -> Result<String> {
        let tree = self.tree;
        let text = tree.text();
        let new = self.new_keys();
        let is_item = self.to.steps().last().is_some_and(|step| step.as_key().is_none());
        let tables = Table::all(tree);
        let is_own = |table: &Table| {
            table
                .header
                .is_some_and(|header| tree.is_within(header.node, self.value))
        };
        let mut runs: Vec<Vec<&Table>> = Vec::new();
        let mut was_own = false;
        for table in &tables {
            match (is_own(table), runs.last_mut()) {
                (true, Some(run)) if was_own => run.push(table),
                (true, _) => runs.push(vec![table]),
                _ => {}
            }
            was_own = is_own(table);
        }
        let (mut blocks, mut cuts) = (Vec::new(), Vec::new());
        for run in runs {
            let (first, last) = run.first().zip(run.last()).ok_or_else(no_way)?;
            let header = first.header.ok_or_else(no_way)?;
            let start = start_with_comments(tree, header.span);
            let end = end_with_comments(tree, last.last_line().ok_or_else(no_way)?);
            let mut block = String::new();
            let mut at = start;
            for header in run.iter().filter_map(|table| table.header) {
                let edit = self.new_start(header, &new).ok_or_else(no_way)?;
                let is_first = header.node == self.value;
                let (mut from, mut to) = (edit.span.start as usize, edit.span.end as usize);
                let mut name = edit.text;
                if is_first {
                    (from, to) = (header.span.start as usize, header.span.end as usize);
                    name = if is_item {
                        format!("[[{name}]]")
                    } else {
                        format!("[{name}]")
                    };
                }
                block.push_str(slice(text, at, from));
                block.push_str(&name);
                at = to;
            }
            block.push_str(slice(text, at, end));
            blocks.push(block.trim_end_matches(['\n', '\r']).to_string());
            // the empty lines behind it go too
            let rest = slice(text, end, text.len());
            let gap = rest.len() - rest.trim_start_matches(['\n', '\r']).len();
            cuts.push(Edit {
                span: Span::new(start, end + gap),
                text: String::new(),
            });
        }
        if blocks.is_empty() {
            return Err(no_way());
        }
        let newline = first_break(text);
        let without = crate::change::apply(text, &cuts)?;
        let kept = without.trim_end_matches(['\n', '\r']);
        let without = if kept.len() < without.len() && !kept.is_empty() {
            format!("{kept}{newline}")
        } else {
            without
        };
        let gap = newline.repeat(2);
        let block = blocks.join(&gap);
        let after = parse_toml(&without).valid()?;
        let (around, last) = self.to.split_last().ok_or_else(no_way)?;
        let around = after.find(0, &around)?.value;
        let tables = Table::all(&after);
        let before = last.as_position().and_then(|position| match position {
            Position::At(index) => after.children(around).nth(index),
            Position::End => None,
        });
        let within = |table: &&Table, id| table.header.is_some_and(|header| after.is_within(header.node, id));
        if let Some(next) = before {
            let next = tables
                .iter()
                .find(|table| within(table, next))
                .and_then(|table| table.header);
            let at = start_with_comments(&after, next.ok_or_else(no_way)?.span);
            return Ok(format!(
                "{}{block}{gap}{}",
                slice(&without, 0, at),
                slice(&without, at, without.len())
            ));
        }
        let last = tables
            .iter()
            .rfind(|table| Some(around) == after.first_root() || within(table, around));
        let end = last.map_or(without.len(), Table::end_without_blanks);
        let before = if end == text_start(&without) { "" } else { gap.as_str() };
        let behind = slice(&without, end, without.len());
        let behind = if behind.is_empty() { newline } else { behind };
        Ok(format!("{}{before}{block}{behind}", slice(&without, 0, end)))
    }

    /// `key = value` with the comments above and behind it.
    fn as_line(&self) -> Result<String> {
        let tree = self.tree;
        let text = tree.text();
        let line = self.own_statement().ok_or_else(no_way)?;
        let start = line_start_of_text(text, line.span.start as usize);
        let above = slice(text, start_with_comments(tree, line.span), start);
        let behind = slice(text, line.span.end as usize, line_end(text, line.span.end as usize)).trim_end();
        let new = self.as_value()?;
        let after = parse_toml(&new).valid()?;
        let node = after.find(0, &found_again(&after, self.to)?)?.value;
        let mut lines = after.statements().iter();
        let line = lines
            .find(|line| line.node == node && !line.is_header)
            .ok_or_else(no_way)?;
        let start = line_start_of_text(&new, line.span.start as usize);
        let end = line.span.end as usize;
        let indent = indent_of(&new, start);
        let above = crate::lines::lines(above).map(|line| format!("{indent}{}", line.trim_start_matches([' ', '\t'])));
        Ok(format!(
            "{}{}{}{behind}{}",
            slice(&new, 0, start),
            above.collect::<String>(),
            slice(&new, start, end),
            slice(&new, end, new.len())
        ))
    }

    /// The lines `a.b = 1` that make up the table `a`.
    fn dotted_lines(&self) -> impl Iterator<Item = &Statement> {
        let tree = self.tree;
        let is_dotted = tree.origin(self.value) == Some(Origin::Dotted);
        let lines = tree.statements().iter().filter(move |_| is_dotted);
        lines.filter(|line| !line.is_header && tree.is_within(line.node, self.value))
    }

    /// The same lines at the end of another table, with the comments of each one.
    fn as_dotted_lines(&self) -> Result<String> {
        let tree = self.tree;
        let text = tree.text();
        let (around, last) = self.to.split_last().ok_or_else(no_way)?;
        let name = [written_key(last.as_key().ok_or_else(no_way)?)];
        let newline = first_break(text);
        let (mut block, mut cuts) = (String::new(), Vec::new());
        for line in self.dotted_lines() {
            let start = start_with_comments(tree, line.span);
            let end = line_end(text, line.span.end as usize);
            let key = self.new_start(line, &name).ok_or_else(no_way)?;
            block.push_str(newline);
            block.push_str(slice(text, start, key.span.start as usize));
            block.push_str(&key.text);
            block.push_str(slice(text, key.span.end as usize, end));
            cuts.push(Edit {
                span: Span::new(start, next_line(text, end)),
                text: String::new(),
            });
        }
        if cuts.is_empty() {
            return Err(no_way());
        }
        let without = crate::change::apply(text, &cuts)?;
        let after = parse_toml(&without).valid()?;
        let around = after.find(0, &around)?.value;
        let tables = Table::all(&after);
        let own = tables.iter().find(|table| match table.header {
            Some(header) => header.node == around,
            None => Some(around) == after.first_root(),
        });
        let end = own.and_then(Table::last_line).ok_or_else(no_way)?;
        let behind = slice(&without, end, without.len());
        let behind = if behind.is_empty() { newline } else { behind };
        Ok(format!("{}{block}{behind}", slice(&without, 0, end)))
    }

    /// Only the value, written on its own at the new place.
    fn as_value(&self) -> Result<String> {
        let text = delete_one(super::Dialect::Toml, self.tree.text(), &self.from)?.text;
        put(&text, self.to, new_value(self.tree, self.value)?)
    }
}

/// The value of a table without its headers.
fn in_brackets(tree: &Tree, id: NodeId) -> String {
    let is_written = matches!(tree.origin(id), None | Some(Origin::Inline));
    if is_written && !tree.node(id).is_collection() || tree.origin(id) == Some(Origin::Inline) {
        return tree.raw(tree.node(id).span).to_string();
    }
    if tree.node(id).kind == Kind::List {
        let items: Vec<_> = tree.children(id).map(|item| in_brackets(tree, item)).collect();
        return format!("[{}]", items.join(", "));
    }
    let entry = |(key, value)| format!("{} = {}", written_key(&tree.value(key)), in_brackets(tree, value));
    let entries: Vec<_> = tree.entries(id).map(entry).collect();
    match entries.as_slice() {
        [] => "{}".into(),
        entries => format!("{{ {} }}", entries.join(", ")),
    }
}

fn new_value(tree: &Tree, id: NodeId) -> Result<Value> {
    let is_table = !matches!(tree.origin(id), None | Some(Origin::Inline));
    let mut value = Value::read(&in_brackets(tree, id), first_break(tree.text()))?;
    value.has_free_form = is_table;
    Ok(value)
}

/// Follows the `add` operation for a value at a path whose table or list is there.
fn put(text: &str, path: &Path, value: Value) -> Result<String> {
    let tree = parse_toml(text).valid()?;
    let whole = || {
        let message = "the whole document cannot be replaced in TOML";
        Problem::new("wrong-path", message, "name a key in it")
    };
    let (around, last) = path.split_last().ok_or_else(whole)?;
    let found = tree.find(0, &around)?.value;
    match (tree.node(found).kind, last.as_position(), last.as_key()) {
        (Kind::List, Some(position), _) => {
            let count = tree.children(found).count();
            let place = match position {
                Position::At(index) => index,
                Position::End => count,
            };
            insert(text, &path_of(&tree, found), place, value)
        }
        (Kind::Map, _, Some(key)) => set_value(text, &path_of(&tree, found).join(Step::Key(key.into())), &value),
        (Kind::List, None, _) => Err(Problem::new(
            "not-a-map",
            format!("{} is a list, and its items have numbers", around.name()),
            "- is the place behind the last one",
        )
        .at(tree.place_of(found))),
        _ => Err(Problem::new("not-a-map", format!("{} is no table", around.name()), "").at(tree.place_of(found))),
    }
}

/// One operation of a JSON Patch, whose value is in another tree.
pub(crate) enum Operation<'patch> {
    Test(&'patch Tree<'patch>, NodeId),
    Remove,
    Replace(&'patch Tree<'patch>, NodeId),
    Add(&'patch Tree<'patch>, NodeId),
    Copy(&'patch Path),
    Move(&'patch Path),
}

pub(crate) fn operate(text: &str, path: &Path, operation: &Operation) -> Result<Done> {
    let tree = parse_toml(text).valid()?;
    match operation {
        Operation::Test(json, value) => {
            let found = tree.find(0, path)?.value;
            if is_equal(&tree, found, json, *value) {
                return done(text.to_string(), Vec::new(), Vec::new());
            }
            let message = format!("{} has another value than the test wants", path.name());
            Err(Problem::new("test-failed", message, "nothing was changed").at(tree.place_of(found)))
        }
        Operation::Remove => {
            if path.is_empty() {
                let message = "the whole document cannot be removed";
                return Err(Problem::new("wrong-path", message, "name a key or an item in it"));
            }
            let found = path_of(&tree, tree.find(0, path)?.value);
            let removed = delete_one(super::Dialect::Toml, text, &found)?;
            Ok(Done {
                changes: vec![change(&found, Action::Delete)],
                ..removed
            })
        }
        Operation::Replace(json, value) => {
            tree.find(0, path)?;
            replace(text, path, json, *value)
        }
        Operation::Add(json, value) if is_replaced(&tree, path) => replace(text, path, json, *value),
        Operation::Add(json, value) => added(&tree, path, from_patch(&tree, json, *value)?),
        Operation::Copy(from) => {
            let value = tree.find(0, from)?.value;
            let value = new_value(&tree, value)?;
            if is_replaced(&tree, path) {
                return in_place_of(text, path, &value.text);
            }
            added(&tree, path, value)
        }
        Operation::Move(from) => {
            let value = tree.find(0, from)?.value;
            let own = path_of(&tree, value);
            if *from == path {
                return done(text.to_string(), Vec::new(), Vec::new());
            }
            if path.steps().starts_with(from.steps()) {
                return Err(Problem::new(
                    "wrong-patch",
                    format!("{from} cannot be moved into itself"),
                    "",
                ));
            }
            let place = tree.place_of(value);
            let gone = vec![change(&own, Action::Delete)];
            // the path is one of the text without the value
            let now = before_removal(&own, path);
            if is_replaced(&tree, &now) {
                let there = tree.find(0, &now)?.value;
                if tree.is_within(value, there) {
                    let new = new_value(&tree, value)?;
                    let mut replaced = in_place_of(text, &now, &new.text)?;
                    replaced.changes.splice(0..0, gone);
                    return Ok(replaced);
                }
                let without = delete_one(super::Dialect::Toml, text, &path_of(&tree, there))?;
                let mut moved = operate(&without.text, path, operation)?;
                moved.notes.splice(0..0, note_gone(&tree, &without.text, path));
                return Ok(moved);
            }
            let (new, lost) = relocate(&tree, value, path)?;
            let verb = if lost == 1 { "does" } else { "do" };
            let note = (lost > 0).then(|| {
                let lost = plural(lost, "comment");
                Note::new(format!("{lost} at {from} {verb} not move with it")).at(place)
            });
            let mut moved = finished(path, new, note.into_iter().collect())?;
            moved.changes.splice(0..0, gone);
            Ok(moved)
        }
    }
}

/// The path in the text that still has the item in front of the others.
fn before_removal(gone: &Path, path: &Path) -> Path {
    let depth = gone.steps().len().saturating_sub(1);
    let around = gone.steps().get(..depth).unwrap_or_default();
    let is_near = |(one, two): (&Step, &Step)| match two.as_position() {
        Some(Position::At(index)) if matches!(one, Step::Index(_)) => *one == Step::Index(index),
        _ => one.as_key() == two.as_key(),
    };
    let is_same_list = path.steps().len() > depth + 1 && around.iter().zip(path.steps()).all(is_near);
    let steps =
        path.steps()
            .iter()
            .enumerate()
            .map(|(number, step)| match (gone.steps().get(depth), step.as_position()) {
                (Some(Step::Index(gone)), Some(Position::At(index)))
                    if is_same_list && number == depth && index >= *gone =>
                {
                    Step::Index(index + 1)
                }
                _ => step.clone(),
            });
    steps.collect()
}

/// True for a key that is there. An item of a list gets the new one in front of it.
fn is_replaced(tree: &Tree, path: &Path) -> bool {
    let is_item = |found: &crate::find::Found| {
        let around = tree.parent(found.value);
        around.is_some_and(|around| tree.node(around).kind == Kind::List)
    };
    tree.find(0, path).is_ok_and(|found| !is_item(&found))
}

fn replace(text: &str, path: &Path, json: &Tree, value: NodeId) -> Result<Done> {
    let new = from_json(json, value)?;
    in_place_of(text, path, &new).or_else(|problem| {
        // a table with headers cannot become a number where it stands
        let tree = parse_toml(text).valid()?;
        let own = path_of(&tree, tree.find(0, path).map_err(|_| problem.clone())?.value);
        let without = delete_one(super::Dialect::Toml, text, &own).map_err(|_| problem.clone())?;
        let notes = note_gone(&tree, &without.text, path);
        let new = put(&without.text, &own, from_patch(&tree, json, value)?).map_err(|_| problem)?;
        let mut done = finished(&own, new, notes.into_iter().collect())?;
        for change in &mut done.changes {
            if let Action::Add(value) = &change.action {
                change.action = Action::Replace(value.clone());
            }
        }
        Ok(done)
    })
}

/// The comments that went with the old value.
fn note_gone(tree: &Tree, without: &str, path: &Path) -> Option<Note> {
    let left = parse_toml(without).all_comments().len();
    let count = tree.all_comments().len().saturating_sub(left);
    let verb = if count == 1 { "is" } else { "are" };
    (count > 0).then(|| Note::new(format!("{} at the old {path} {verb} gone", plural(count, "comment"))))
}

/// Gives a value that is there a new one, which is TOML.
fn in_place_of(text: &str, path: &Path, value: &str) -> Result<Done> {
    let target = Target { number: 0, path, value };
    let options = SetOptions {
        read_as: ReadAs::Yaml,
        creates_path: false,
    };
    let round = set(text, &[target], options).map_err(|(_, problem)| problem)?;
    let round = round.ok_or_else(no_way)?;
    let (changes, notes): (_, Vec<_>) = round.done.into_iter().map(|(_, change, notes)| (change, notes)).unzip();
    Ok(Done {
        text: round.text,
        checked: round.checked,
        changes,
        notes: notes.concat(),
    })
}

/// A map or a list gets headers if it is written so in a new file.
fn from_patch(tree: &Tree, json: &Tree, value: NodeId) -> Result<Value> {
    let mut new = Value::read(&from_json(json, value)?, first_break(tree.text()))?;
    new.has_free_form = json.node(value).is_collection();
    Ok(new)
}

fn added(tree: &Tree, path: &Path, value: Value) -> Result<Done> {
    let new = put(tree.text(), path, value).map_err(|problem| match problem.code {
        // set would add what is missing
        "no-such-key" | "no-such-item" if problem.hint.is_empty() => Problem {
            hint: "add makes only the last part of a path".into(),
            ..problem
        },
        _ => problem,
    })?;
    finished(path, new, Vec::new())
}

/// The new text with the change that says what is at the new place.
fn finished(path: &Path, text: String, notes: Vec<Note>) -> Result<Done> {
    let after = parse_toml(&text).valid()?;
    let node = after.find(0, &found_again(&after, path)?)?.value;
    let new = change(&path_of(&after, node), Action::Add(in_brackets(&after, node)));
    done(text, vec![new], notes)
}

/// `-` and `[+]` have a number in the new text.
fn found_again(after: &Tree, path: &Path) -> Result<Path> {
    let (around, last) = path.split_last().ok_or_else(no_way)?;
    if last.as_position() != Some(Position::End) || last.as_key().is_some() && after.find(0, path).is_ok() {
        return Ok(path.clone());
    }
    let count = after.children(after.find(0, &around)?.value).count();
    Ok(around.join(Step::Index(count.saturating_sub(1))))
}

fn is_equal(tree: &Tree, one: NodeId, json: &Tree, two: NodeId) -> bool {
    match (tree.node(one).kind, json.node(two).kind) {
        (Kind::Map, Kind::Map) => {
            let same = |(key, value): (NodeId, NodeId)| {
                let name = json.value(key);
                let mut entries = tree.entries(one);
                entries.any(|(other, own)| tree.value(other) == name && is_equal(tree, own, json, value))
            };
            tree.entries(one).count() == json.entries(two).count() && json.entries(two).all(same)
        }
        (Kind::List, Kind::List) => {
            tree.children(one).count() == json.children(two).count()
                && tree
                    .children(one)
                    .zip(json.children(two))
                    .all(|(own, other)| is_equal(tree, own, json, other))
        }
        (Kind::Scalar, Kind::Scalar) => is_same_value(tree, one, json, two),
        _ => false,
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "only used to compare a whole number with a fraction"
)]
fn is_same_value(tree: &Tree, one: NodeId, json: &Tree, two: NodeId) -> bool {
    let other = json.reading(two).yaml12;
    match (tree.meaning_in_toml(one), other) {
        (Some(Meaning::Integer(Some(one))), Meaning::Integer(Some(two))) => one == two,
        (Some(Meaning::Boolean(one)), Meaning::Boolean(two)) => one == two,
        (Some(Meaning::Float(one)), Meaning::Float(two)) => one == two,
        (Some(Meaning::Float(one)), Meaning::Integer(Some(two))) => one == two as f64,
        (Some(Meaning::Integer(Some(one))), Meaning::Float(two)) => one as f64 == two,
        // JSON has a date only as a text
        (Some(Meaning::Text | Meaning::Date), Meaning::Text | Meaning::Date) => tree.value(one) == json.value(two),
        _ => false,
    }
}
