//! Finds the items of an old list again in a new one: by equal data, then by a name, then by their place.

use super::difference::Comparison;
use super::meaning::Meant;
use crate::sequence::{common, longest_increasing};
use crate::tree::{Kind, NodeId, Tree};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::ops::Range;

pub(super) struct Items {
    pub(super) old: Vec<NodeId>,
    pub(super) new: Vec<NodeId>,
    /// The index of the new item for each old one, `None` if it goes.
    pub(super) partners: Vec<Option<usize>>,
    is_taken: Vec<bool>,
}

impl Items {
    pub(super) fn of(comparison: &Comparison, old: NodeId, new: NodeId) -> Items {
        let (old, new): (Vec<_>, Vec<_>) = (
            comparison.old.children(old).collect(),
            comparison.new.children(new).collect(),
        );
        let mut items = Items {
            partners: vec![None; old.len()],
            is_taken: vec![false; new.len()],
            old,
            new,
        };
        let same = items.equal_in_order(comparison);
        for (one, other) in &same {
            items.join(*one, *other);
        }
        let mut gaps = Vec::new();
        let mut start = (0, 0);
        for (one, other) in same.into_iter().chain([(items.old.len(), items.new.len())]) {
            gaps.push((start.0..one, start.1..other));
            start = (one + 1, other + 1);
        }
        if comparison.can_move {
            let number = |id| comparison.old_meant.number(id);
            items.join_unique(number, |id| comparison.new_meant.number(id));
        }
        for key in items.naming_keys(comparison) {
            let name = |tree: &Tree, item| name_of(tree, item, &key);
            items.join_unique(|id| name(comparison.old, id), |id| name(comparison.new, id));
        }
        for (old, new) in gaps {
            items.join_in_order(comparison, old, new);
        }
        if !comparison.can_move {
            items.keep_only_what_stays();
        }
        items
    }

    /// The items that are the same on both sides, from the first to the last one.
    fn equal_in_order(&self, comparison: &Comparison) -> Vec<(usize, usize)> {
        let old: Vec<_> = self.old.iter().map(|id| comparison.old_meant.number(*id)).collect();
        let new: Vec<_> = self.new.iter().map(|id| comparison.new_meant.number(*id)).collect();
        // if items only came or only went, nothing else has to be looked for
        if let Some(pairs) = one_in_other(&new, &old) {
            return pairs.into_iter().map(|(new, old)| (old, new)).collect();
        }
        one_in_other(&old, &new).unwrap_or_else(|| common(&old, &new))
    }

    fn join(&mut self, old: usize, new: usize) {
        if let (Some(partner), Some(is_taken)) = (self.partners.get_mut(old), self.is_taken.get_mut(new)) {
            *partner = Some(new);
            *is_taken = true;
        }
    }

    /// Joins the open items whose name is there once on both sides.
    fn join_unique<Name: Eq + Hash>(
        &mut self,
        old_name: impl Fn(NodeId) -> Option<Name>,
        new_name: impl Fn(NodeId) -> Option<Name>,
    ) {
        let open = |is_open: &dyn Fn(usize) -> bool, items: &[NodeId], name: &dyn Fn(NodeId) -> Option<Name>| {
            let mut found: HashMap<Name, Option<usize>> = HashMap::new();
            for (index, item) in items.iter().enumerate().filter(|(index, _)| is_open(*index)) {
                if let Some(name) = name(*item) {
                    let known = found.entry(name).and_modify(|index| *index = None);
                    known.or_insert(Some(index));
                }
            }
            found
        };
        let old = open(&|index| self.partners.get(index) == Some(&None), &self.old, &old_name);
        let mut new = open(&|index| self.is_taken.get(index) == Some(&false), &self.new, &new_name);
        for (name, index) in old {
            if let Some((old, new)) = index.zip(new.remove(&name).flatten()) {
                self.join(old, new);
            }
        }
    }

    /// The keys that can name an item, the usual ones first. The last one is any other whose value is there only once.
    fn naming_keys(&self, comparison: &Comparison) -> Vec<String> {
        let usual = ["name", "id", "key"].map(String::from);
        let first = self.old.iter().find(|id| comparison.old.node(**id).kind == Kind::Map);
        let keys = first.into_iter().flat_map(|id| comparison.old.entries(*id));
        let keys = keys.map(|(key, _)| comparison.old.value(key).into_owned());
        let other = keys.filter(|key| !usual.contains(key)).find(|key| {
            let all_differ = |tree: &Tree, items: &[NodeId]| {
                let mut known = HashSet::new();
                items
                    .iter()
                    .all(|item| name_of(tree, *item, key).is_some_and(|(_, name)| known.insert(name)))
            };
            all_differ(comparison.old, &self.old) && all_differ(comparison.new, &self.new)
        });
        usual.into_iter().chain(other).collect()
    }

    /// Joins what is left between two items that are the same.
    fn join_in_order(&mut self, comparison: &Comparison, old: Range<usize>, new: Range<usize>) {
        let mut open = new
            .filter(|index| self.is_taken.get(*index) == Some(&false))
            .collect::<Vec<_>>();
        open.reverse();
        for index in old {
            if self.partners.get(index) != Some(&None) {
                continue;
            }
            let Some(next) = open.last().copied() else { return };
            if let (Some(one), Some(other)) = (self.old.get(index), self.new.get(next))
                && is_alike(comparison, *one, *other)
            {
                self.join(index, next);
                open.pop();
            }
        }
    }

    /// Leaves out the pairs that would have to change their places.
    fn keep_only_what_stays(&mut self) {
        let partners: Vec<usize> = self.partners.iter().copied().flatten().collect();
        let mut stays = longest_increasing(&partners).into_iter();
        for partner in &mut self.partners {
            if partner.is_some() && stays.next() != Some(true) {
                *partner = None;
            }
        }
        self.is_taken.fill(false);
        for partner in self.partners.iter().flatten() {
            if let Some(is_taken) = self.is_taken.get_mut(*partner) {
                *is_taken = true;
            }
        }
    }

    /// The new items, each group with the old index in front of which it stands. `None` for the end.
    pub(super) fn added(&self) -> Vec<(Option<usize>, Vec<NodeId>)> {
        let old_of: HashMap<usize, usize> = self
            .partners
            .iter()
            .enumerate()
            .filter_map(|(old, new)| Some(((*new)?, old)))
            .collect();
        let mut groups = Vec::new();
        let mut open = Vec::new();
        for (index, item) in self.new.iter().enumerate() {
            match old_of.get(&index) {
                Some(old) if !open.is_empty() => groups.push((Some(*old), std::mem::take(&mut open))),
                Some(_) => {}
                None => open.push(*item),
            }
        }
        if !open.is_empty() {
            groups.push((None, open));
        }
        groups
    }
}

/// The old indexes in the new order, from the new index of each old entry. `None` if everything that stays is in order.
pub(super) fn order_of(partners: &[Option<usize>]) -> Option<Vec<usize>> {
    if partners.iter().flatten().is_sorted() {
        return None;
    }
    let pairs = partners.iter().enumerate();
    let mut kept: Vec<(usize, usize)> = pairs.filter_map(|(old, new)| Some(((*new)?, old))).collect();
    kept.sort_unstable();
    let mut kept = kept.into_iter().map(|(_, old)| old);
    // what goes later stays where it is
    let place = |(index, partner): (usize, &Option<usize>)| match partner {
        Some(_) => kept.next().unwrap_or(index),
        None => index,
    };
    Some(partners.iter().enumerate().map(place).collect())
}

/// The places of all items of a short list in a long one, if they are there in the same order.
fn one_in_other(short: &[Option<usize>], long: &[Option<usize>]) -> Option<Vec<(usize, usize)>> {
    if short.len() > long.len() {
        return None;
    }
    let mut rest = long.iter().enumerate();
    let place = |(index, wanted): (usize, &Option<usize>)| {
        let (other, _) = rest.find(|(_, other)| *other == wanted)?;
        Some((index, other))
    };
    short.iter().enumerate().map(place).collect()
}

/// The kind of thing and its name, for an item of a list. An object of Kubernetes has its name in `metadata`.
fn name_of(tree: &Tree, item: NodeId, key: &str) -> Option<(String, String)> {
    let single = |map: NodeId, key: &str| {
        let value = value_of(tree, map, key)?;
        let text = tree.value(value);
        (tree.node(value).kind == Kind::Scalar && !text.is_empty()).then(|| text.into_owned())
    };
    if let Some(name) = single(item, key) {
        return Some((key.to_string(), name));
    }
    let metadata = value_of(tree, item, "metadata").filter(|_| key == "name")?;
    let kind = single(item, "kind").unwrap_or_default();
    let namespace = single(metadata, "namespace").unwrap_or_default();
    Some((format!("{kind} in {namespace}"), single(metadata, "name")?))
}

/// The value of a key that is there once.
fn value_of(tree: &Tree, map: NodeId, key: &str) -> Option<NodeId> {
    let map = tree.resolve(map).ok()?;
    let mut found = tree.entries(map).filter(|(name, _)| tree.value(*name) == key);
    let (_, value) = found.next()?;
    tree.resolve(value).ok().filter(|_| found.next().is_none())
}

/// False for two items of another kind, and for two with other names that have little in common.
fn is_alike(comparison: &Comparison, old: NodeId, new: NodeId) -> bool {
    let (tree, other) = (comparison.old, comparison.new);
    let old = tree.resolve(old).unwrap_or(old);
    if tree.node(old).kind != other.node(new).kind {
        return false;
    }
    let is_named = |tree: &Tree, id| ["name", "id", "key"].iter().any(|key| name_of(tree, id, key).is_some());
    if !is_named(tree, old) || !is_named(other, new) {
        return true;
    }
    let pair = |meant: &Meant, (key, value)| Some((meant.number(key)?, meant.number(value)?));
    let known: HashSet<_> = tree
        .entries(old)
        .filter_map(|entry| pair(&comparison.old_meant, entry))
        .collect();
    let same = other.entries(new).filter_map(|entry| pair(comparison.new_meant, entry));
    let count = other.entries(new).count().max(known.len());
    same.filter(|pair| known.contains(pair)).count() * 2 >= count
}
