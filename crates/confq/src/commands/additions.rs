//! What single flags change at the places of a step, such as `--if-missing`, and new items with a name.

use super::changes::{Changing, Work};
use super::one_file::Count;
use super::targets::Seen;
use crate::command_line::Call;
use crate::failure::{Failure, Message, Result};
use crate::output::{plural, say_note};
use crate::places::Wanted;
use confq_core::suggest::address_without_typing_mistakes;
use confq_core::{Editor, Kind, NodeId, Path, Position, ReadAs, SetOptions, Step, Tree, Visit};
use std::collections::HashSet;

/// A document and a path in it.
type Place = (usize, Path);

impl Changing<'_> {
    /// Adds each `[name=new]` that a list does not have, with only this key. Returns the paths of the keys.
    pub(super) fn add_items(&self, work: &Work, editor: &mut Editor) -> Result<Vec<Place>> {
        let Work::Set { wanted, value, form } = work else {
            return Ok(Vec::new());
        };
        // in several files, an object without this item is another one, and nobody wants the item in all of them
        let can_add = self.request.options.creates_path && !self.is_one_of_several;
        let Some(address) = wanted.address().filter(|_| can_add) else {
            return Ok(Vec::new());
        };
        let mut added = Vec::new();
        for (list, key, name, _) in address.named_items() {
            let text = editor.text().to_string();
            let now = self.tree.read_again(&text);
            let new = list.with_new_item();
            let find = Work::Set {
                wanted: Wanted::Path {
                    typed: new.to_string(),
                    address: new,
                },
                value: value.clone(),
                form: *form,
            };
            let mut count = Count::new(self.request);
            // no path of the call has this number
            let places = self.find(usize::MAX, &find, Some(&now), editor, &mut Seen::default(), &mut count)?;
            let mut ways: Vec<(ReadAs, Vec<Place>)> = Vec::new();
            for (document, place) in places {
                let Some((list, _)) = place.split_last() else { continue };
                let Some(read_as) = way_for_new_name(&now, document, &list, (&key, &name)) else {
                    continue;
                };
                let path = place.join(Step::Key(key.clone()));
                match ways.iter_mut().find(|(way, _)| *way == read_as) {
                    Some((_, places)) => places.push((document, path)),
                    None => ways.push((read_as, vec![(document, path)])),
                }
            }
            for (read_as, places) in ways {
                let options = SetOptions {
                    read_as,
                    creates_path: true,
                };
                if let Some(slot) = &self.request.rules.slot {
                    added.extend(self.set_at((&now, slot), work, places, &name, options, editor)?);
                    continue;
                }
                let result = editor.set_in_documents(&places, &name, options).map(drop);
                result.map_err(|problem| self.cannot_set(&now, work, &places, problem))?;
                let after = self.tree.read_again(editor.text());
                let exact = |(document, path): Place| (document, after.with_last_items(document, &path));
                added.extend(places.into_iter().map(exact));
            }
        }
        Ok(added)
    }

    /// Stops if a value that is a whole new item has another name than its path says.
    pub(super) fn check_items(&self, work: &Work, added: &[Place], editor: &Editor) -> Result<()> {
        let Some(address) = work.wanted().address().filter(|_| !added.is_empty()) else {
            return Ok(());
        };
        let items = address.named_items();
        let Some((_, key, name, _)) = items.last().filter(|(.., has_more)| !has_more) else {
            return Ok(());
        };
        let now = self.tree.read_again(editor.text());
        let has_name = |(document, path): &Place| {
            let value = now.find(*document, path).and_then(|found| now.resolve(found.value));
            value.is_ok_and(|value| now.value(value) == *name)
        };
        if added.iter().all(has_name) {
            return Ok(());
        }
        let message = format!("the new item at {address} needs the key {key} with this value");
        let failure = Failure::new(message).in_file(self.source.shown_name());
        Err(failure.tip(format!(
            "write all of the item as VALUE, such as {{{key}: ..., image: ...}}, or name a key in it: {address}.image"
        )))
    }

    /// With `--if-missing`, only the places where nothing is yet, and the others. What this step has `added` has only a name.
    pub(super) fn only_missing(
        &self,
        (now, added): (&Tree, &[Place]),
        places: Vec<Place>,
        (value, options): (&str, SetOptions),
        editor: &Editor,
    ) -> Result<(Vec<Place>, Vec<Place>)> {
        if !self.request.rules.if_missing {
            return Ok((places, Vec::new()));
        }
        let is_new = |step: &Step| step.as_position() == Some(Position::End);
        let with_item = |(_, path): &&Place| path.steps().iter().any(is_new);
        let items: Vec<Place> = places.iter().filter(with_item).cloned().collect();
        let written = |places: &[Place]| {
            let mut trial = editor.clone();
            // whatever stops here also stops the change itself
            let is_done = trial.set_in_documents(places, value, options).is_ok();
            is_done.then(|| trial.text().to_string())
        };
        let all = written(&items);
        let after = all.as_ref().map(|text| now.read_again(text));
        let (mut missing, mut there) = (Vec::new(), Vec::new());
        for (document, path) in places {
            let is_only_a_name = added.iter().any(|(other, name)| {
                let item = name.split_last().map(|(item, _)| item);
                *other == document && item.as_ref() == Some(&path)
            });
            let is_there = match path.steps().iter().position(is_new) {
                _ if is_only_a_name => false,
                None => match now.find(document, &path) {
                    Ok(_) => true,
                    Err(problem) if problem.is_missing() => false,
                    Err(problem) => return Err(Failure::from(problem).in_file(self.source.shown_name())),
                },
                Some(depth) => {
                    let list: Path = path.steps().iter().take(depth).cloned().collect();
                    after
                        .as_ref()
                        .is_some_and(|after| has_twin(now, after, document, &list))
                }
            };
            if is_there { &mut there } else { &mut missing }.push((document, path));
        }
        Ok((missing, there))
    }

    pub(super) fn say_there(&self, places: &[Place]) {
        let name = self.source.shown_name();
        let is_item = |path: &Path| path.steps().contains(&Step::NewItem);
        match places {
            _ if self.is_one_of_several => {}
            [] => {}
            [(_, path)] if is_item(path) => {
                let steps = path.steps().iter().take_while(|step| **step != Step::NewItem);
                let list: Path = steps.cloned().collect();
                say_note(format!("{name}: {list} has this item already"));
            }
            [(_, path)] => say_note(format!("{name}: {path} is there already and stays as it is")),
            _ => say_note(format!(
                "{name}: {} are there already and stay as they are",
                plural(places.len(), "value")
            )),
        }
    }

    /// With `--override`, writes the keys that a map only has from `<<` into the map itself. Returns the other places.
    pub(super) fn set_over_merge_keys(
        &self,
        (now, work): (&Tree, &Work),
        places: Vec<Place>,
        value: &str,
        options: SetOptions,
        editor: &mut Editor,
    ) -> Result<Vec<Place>> {
        if !self.request.rules.overrides {
            return Ok(places);
        }
        let is_merged = |(document, path): &Place| now.map_with_merge_key(*document, path).is_some();
        let (merged, others): (Vec<_>, Vec<_>) = places.into_iter().partition(is_merged);
        // an earlier place can be in a map that a later one takes in
        for (document, path) in merged.iter().rev() {
            let result = editor.set_over_merge_key(*document, path, value, options).map(drop);
            result.map_err(|problem| self.cannot_set(now, work, &merged, (*document, problem)))?;
        }
        Ok(others)
    }

    /// With `--if-exists`, a path that is not there is only a note, unless it is most likely a mistake.
    pub(super) fn or_nothing(&self, work: &Work, found: Result<Vec<Place>>) -> Result<Vec<Place>> {
        let is_asked = self.request.rules.if_exists && matches!(work, Work::Delete { .. });
        match found {
            Err(failure) if is_asked && can_be_gone(&failure) && !self.lacks_document(&failure) => {
                let Some(address) = work.wanted().address() else {
                    return Err(failure);
                };
                check_typing(self.call, self.tree, work, &failure)?;
                // the note about a path with a star comes at the end
                if !work.has_star() {
                    let name = self.source.shown_name();
                    say_note(format!("{name}: there is nothing at {address}, so nothing to delete"));
                }
                Ok(Vec::new())
            }
            found => found,
        }
    }

    /// True if `--document` names one that is not there.
    fn lacks_document(&self, failure: &Failure) -> bool {
        let is_about_it = |one: &Message| one.cause.code == "no-such-document";
        self.request.choice.has_document() && failure.messages.iter().any(is_about_it)
    }

    /// With `--deep`, also the maps inside of the ones that are named.
    pub(super) fn with_deeper(&self, places: Vec<Place>) -> Vec<Place> {
        if !self.request.rules.is_deep {
            return places;
        }
        let tree = self.tree;
        let mut known = HashSet::new();
        let mut found = Vec::new();
        for (document, path) in places {
            let Ok(top) = tree.find(document, &path).map(|found| found.value) else {
                continue;
            };
            let mut walk = tree.walk(top);
            while let Some(visit) = walk.next() {
                let Visit::Enter(id) = visit else { continue };
                if tree.bare_action(id).is_some() {
                    walk.leave_out(id);
                    continue;
                }
                if tree.node(id).kind != Kind::Map || is_in_order(tree, id) || !known.insert(id) {
                    continue;
                }
                let place = tree.locate_value(id);
                // a key that is a map or a list has no path
                if tree.find(place.0, &place.1).is_ok_and(|found| found.value == id) {
                    found.push(place);
                }
            }
        }
        found
    }
}

/// True if a path or a condition leads to nothing. Every other problem of a file has a code.
pub(super) fn can_be_gone(failure: &Failure) -> bool {
    let is_missing = |one: &Message| one.cause.is_missing || one.cause.code.is_empty();
    !failure.is_wrong_use && !failure.messages.is_empty() && failure.messages.iter().all(is_missing)
}

/// Passes the failure on if a key of the path has a typing mistake.
pub(super) fn check_typing(call: &Call, tree: &Tree, work: &Work, failure: &Failure) -> Result<()> {
    let Wanted::Path { typed, address } = work.wanted() else {
        return Err(failure.clone());
    };
    match address_without_typing_mistakes(tree, address) {
        Some(right) => Err(failure.clone().only_tip(call.did_you_mean(typed, &right.to_string()))),
        None => Ok(()),
    }
}

/// How the name of a new item is read, `None` if the list has the item already or takes none.
fn way_for_new_name(tree: &Tree, document: usize, list: &Path, (key, name): (&str, &str)) -> Option<ReadAs> {
    let Ok(found) = tree.find(document, list) else {
        return Some(ReadAs::LikeBefore);
    };
    let list = tree.resolve(found.value).ok()?;
    let items: Vec<NodeId> = match tree.node(list).kind {
        Kind::List => tree.children(list).collect(),
        // a single block of HCL
        Kind::Map if tree.is_hcl() => vec![list],
        Kind::Scalar if tree.is_tagged(list, "null") => Vec::new(),
        _ => return None,
    };
    let mut types = HashSet::new();
    for item in items {
        let map = tree.resolve(item).ok()?;
        if tree.node(map).kind != Kind::Map {
            return None;
        }
        let mut names = tree
            .entries(map)
            .filter(|(own, _)| tree.key_name(*own).is_some_and(|own| own == key));
        let Some((_, value)) = names.next() else { continue };
        let value = tree.resolve(value).ok()?;
        if tree.node(value).kind == Kind::Scalar && tree.value(value) == name {
            return None;
        }
        types.insert(tree.type_name(value));
    }
    let is_text = types.len() == 1 && types.contains("str");
    Some(if is_text { ReadAs::Text } else { ReadAs::LikeBefore })
}

/// True if the new item of a list is equal to another one.
fn has_twin(before: &Tree, after: &Tree, document: usize, list: &Path) -> bool {
    let items = |tree: &Tree| {
        let found = tree.find(document, list).and_then(|found| tree.resolve(found.value));
        match found {
            // a single block of HCL is the only item
            Ok(list) if tree.is_hcl() && tree.node(list).kind == Kind::Map => vec![list],
            Ok(list) => tree.children(list).collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        }
    };
    let (old, new) = (items(before), items(after));
    if new.len() <= old.len() {
        return false;
    }
    // a list in order can get it in the middle
    let is_same = |(one, two): &(&NodeId, &NodeId)| before.has_equal(**one, (after, **two));
    let at = old.iter().zip(&new).take_while(is_same).count();
    let Some(added) = new.get(at) else { return false };
    let mut others = new.iter().enumerate().filter(|(index, _)| *index != at);
    others.any(|(_, other)| after.has_equal(*added, (after, *other)))
}

fn is_in_order(tree: &Tree, map: NodeId) -> bool {
    let keys = tree.entries(map).filter(|(key, _)| !tree.is_merge_key(*key));
    let names: Vec<_> = keys.filter_map(|(key, _)| tree.key_name(key)).collect();
    names.is_sorted()
}
