//! Adds many new keys to one map at once, because one step for each of them reads the whole text again.

use super::together::{FEW, Remarks};
use super::{Addition, Done, Editor, Given, SetStep, find_gap};
use crate::assign::{Task, all_at_once};
use crate::entries::Places;
use crate::expected::Checked;
use crate::path::{Path, Step};
use crate::tree::{Kind, NodeId, Tree};
use std::collections::{BTreeMap, HashMap, HashSet};

impl Editor<'_> {
    /// Returns what is done, by the number of its place. The others need a step of their own, which also finds each mistake.
    pub(super) fn add_new_keys(&mut self, step: &SetStep, values: &[Given]) -> Remarks {
        let is_possible = step.places.len() > FEW && !self.original.is_template() && !self.text.contains("<<");
        if !is_possible {
            return Remarks::new();
        }
        let tree = self.tree().into_owned();
        let places = Places::new(&tree).with_moves(&self.moves);
        let mut maps = maps_with_new_keys(&tree, &step.places);
        maps.retain(|_, numbers| numbers.len() > FEW);
        let mut remarks = Remarks::new();
        let mut tasks = Vec::new();
        for (map, numbers) in maps {
            let addition = |number: &usize| {
                let (document, path) = step.places.get(*number)?;
                let value = values.get(*number).or(values.first())?;
                let problem = tree.find(*document, path).err()?;
                let gap = find_gap(&places, *document, path, problem).ok()?;
                let is_right = value.quoted.is_none() && gap.collection == Some(map);
                let new = is_right.then(|| Addition::new(&places, (*document, path), gap, None, value, step.options));
                Some((*number, new?.ok()?))
            };
            let Some(new) = numbers.iter().map(addition).collect::<Option<Vec<_>>>() else {
                continue;
            };
            let mut entries = Vec::new();
            for (number, new) in new {
                entries.push(new.entry);
                let mut notes = new.notes;
                for note in &mut notes {
                    note.place = note.place.map(|place| self.moves.true_place(place));
                }
                let done = Done {
                    text: String::new(),
                    checked: Checked::default(),
                    changes: vec![new.change],
                    notes,
                };
                remarks.insert(number, done);
            }
            tasks.push(Task::Add(map, entries));
        }
        if tasks.is_empty() {
            return Remarks::new();
        }
        let Ok((edits, text, checked)) = all_at_once(&places, &mut tasks) else {
            return Remarks::new();
        };
        self.moves.add(&self.text, &edits);
        self.text = text;
        self.checked += checked;
        remarks
    }
}

/// The numbers of all places that are a new key of a map, if nothing else changes the map.
fn maps_with_new_keys(tree: &Tree, places: &[(usize, Path)]) -> BTreeMap<NodeId, Vec<usize>> {
    let all: HashSet<(usize, &[Step])> = places
        .iter()
        .map(|(document, path)| (*document, path.steps()))
        .collect();
    let is_in_another = |(document, path): &(usize, Path)| {
        let steps = path.steps();
        (0..steps.len()).any(|depth| {
            steps
                .get(..depth)
                .is_some_and(|around| all.contains(&(*document, around)))
        })
    };
    if all.len() < places.len() || places.iter().any(is_in_another) {
        return BTreeMap::new();
    }
    let mut maps: BTreeMap<NodeId, Vec<usize>> = BTreeMap::new();
    let mut known: HashMap<(usize, Path), Option<NodeId>> = HashMap::new();
    let mut others = HashSet::new();
    for (number, (document, path)) in places.iter().enumerate() {
        if tree.find(*document, path).is_ok() {
            continue;
        }
        let Some((around, step)) = path.split_last() else {
            continue;
        };
        let map = *known.entry((*document, around.clone())).or_insert_with(|| {
            let found = tree
                .find(*document, &around)
                .ok()
                .filter(|found| found.alias.is_none())?;
            let node = tree.node(found.value);
            (node.kind == Kind::Map && node.first.is_some()).then_some(found.value)
        });
        match map {
            Some(map) if step.as_key().is_some() => maps.entry(map).or_default().push(number),
            Some(map) => drop(others.insert(map)),
            // a map that is new as well comes into one that is there
            None => others.extend(nearest(tree, *document, path)),
        }
    }
    maps.retain(|map, _| !others.contains(map));
    maps
}

/// The last map or list on the way that is there.
fn nearest(tree: &Tree, document: usize, path: &Path) -> Option<NodeId> {
    let part = |depth: usize| -> Path { path.steps().iter().take(depth).cloned().collect() };
    let mut depths = (0..path.steps().len()).rev();
    depths.find_map(|depth| Some(tree.find(document, &part(depth)).ok()?.value))
}
