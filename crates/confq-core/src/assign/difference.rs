//! Finds out what is different between the data of a file and new data for the same place.

use super::meaning::{GivenAs, Meanings, Meant, Rules, whole};
use super::pairs::{Items, order_of};
use crate::reader::Meaning;
use crate::tree::{Kind, NodeId, Tree};
use std::collections::{HashMap, HashSet};

/// Aliases can lead in circles, so a comparison stops after so many values.
const MOST_COMPARED: usize = 2_000_000;

/// One thing to do. Old nodes are in the file and new ones in the new data.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Difference {
    /// Another value for the old node.
    Replace(NodeId, NodeId),
    /// New keys with their values, or new items, behind the last entry of a map or a list.
    Add(NodeId, Vec<(Option<NodeId>, NodeId)>),
    /// New items in front of the one with this index.
    Insert(NodeId, usize, Vec<NodeId>),
    /// The items of a list in their new order, by their old index.
    Order(NodeId, Vec<usize>),
    /// The entry with this value goes.
    Delete(NodeId),
}

impl Difference {
    /// The value of the file whose text changes.
    fn node(&self) -> NodeId {
        match self {
            Difference::Replace(node, _)
            | Difference::Add(node, _)
            | Difference::Insert(node, ..)
            | Difference::Order(node, _)
            | Difference::Delete(node) => *node,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Differences {
    pub(super) list: Vec<Difference>,
    /// Which new map or list belongs to an old one.
    pub(super) partners: HashMap<NodeId, NodeId>,
}

impl Differences {
    /// Without the ones that an alias is in the way of, if its anchor changes too. The alias may have the right value afterwards.
    /// `None` if there are no such ones, or nothing else.
    pub(super) fn before_aliases(&self, tree: &Tree) -> Option<Differences> {
        if tree.anchors().are_unused() {
            return None;
        }
        let mut changing = HashSet::new();
        for one in &self.list {
            let node = one.node();
            // nothing gets a new value from an anchor that goes
            let first = match one {
                Difference::Delete(_) => tree.parent(node),
                _ => Some(node),
            };
            mark(tree, first, &mut changing);
        }
        let document = tree.node(self.list.first()?.node()).document as usize;
        let mut waiting = HashSet::new();
        for id in tree.below(tree.documents().get(document)?.root?) {
            let target = tree.anchors().target(id);
            // an anchor stands before its aliases, so another alias in it is known already
            if target.is_some_and(|target| changing.contains(&target) || waiting.contains(&target)) {
                mark(tree, Some(id), &mut waiting);
            }
        }
        let waits = |one: &Difference| match one {
            Difference::Delete(node) => tree.parent(*node).is_some_and(|around| waiting.contains(&around)),
            _ => waiting.contains(&one.node()),
        };
        let list: Vec<Difference> = self.list.iter().filter(|one| !waits(one)).cloned().collect();
        (!list.is_empty() && list.len() < self.list.len()).then(|| Differences {
            list,
            partners: self.partners.clone(),
        })
    }
}

/// A value and everything around it.
fn mark(tree: &Tree, first: Option<NodeId>, marked: &mut HashSet<NodeId>) {
    let mut next = first;
    while let Some(id) = next.filter(|id| marked.insert(*id)) {
        next = tree.parent(id);
    }
}

pub(super) struct Comparison<'c> {
    pub(super) old: &'c Tree<'c>,
    pub(super) new: &'c Tree<'c>,
    pub(super) old_meant: Meant,
    pub(super) new_meant: &'c Meant,
    pub(super) rules: &'c Rules,
    /// False if the items of a list cannot change their places with their comments.
    pub(super) can_move: bool,
}

impl<'c> Comparison<'c> {
    /// `None` if there is too much.
    pub(super) fn new(
        (old, old_root): (&'c Tree<'c>, NodeId),
        (new, new_meant): (&'c Tree<'c>, &'c Meant),
        (meanings, rules): (&mut Meanings, &'c Rules),
        can_move: bool,
    ) -> Option<Comparison<'c>> {
        Some(Comparison {
            old,
            new,
            old_meant: meanings.read(old, old_root, rules)?,
            new_meant,
            rules,
            can_move,
        })
    }

    pub(super) fn has_same_number(&self, old: NodeId, new: NodeId) -> bool {
        let number = self.old_meant.number(old);
        number.is_some() && number == self.new_meant.number(new)
    }

    /// Everything that is different. `None` if the whole value has to be replaced.
    pub(super) fn differences(&self, old: NodeId, new: NodeId) -> Option<Differences> {
        let mut found = Differences::default();
        let mut open = vec![(old, new)];
        while let Some((one, other)) = open.pop() {
            if self.has_same_number(one, other) || !self.has_same_anchor(one, other) {
                if !self.has_same_number(one, other) {
                    found.list.push(Difference::Replace(one, other));
                }
                continue;
            }
            let filled = |tree: &Tree, id| tree.node(id).first.is_some() && !tree.node(id).has_action;
            let both_filled = filled(self.old, one) && filled(self.new, other);
            let kinds = (self.old.node(one).kind, self.new.node(other).kind);
            let before = found.list.len();
            let inside = match kinds {
                (Kind::Map, Kind::Map) if both_filled => self.entries(one, other, &mut found.list),
                (Kind::List, Kind::List) if both_filled && self.has_same_tag(one, other) => {
                    Some(self.items(one, other, &mut found.list))
                }
                _ if self.is_same(one, other) => continue,
                _ => None,
            };
            match inside {
                Some(inside) => {
                    found.partners.insert(one, other);
                    open.extend(inside);
                }
                None if one == old => return None,
                None => {
                    found.list.truncate(before);
                    found.list.push(Difference::Replace(one, other));
                }
            }
        }
        Some(found)
    }

    /// New data without an anchor keeps the one of the file.
    fn has_same_anchor(&self, old: NodeId, new: NodeId) -> bool {
        let is_root = self.new.parent(new).is_none();
        is_root
            || self
                .new
                .anchor(new)
                .is_none_or(|anchor| self.old.anchor(old) == Some(anchor))
    }

    /// Two values with the same data, also if one of them says a little more, such as a tag that JSON cannot have.
    pub(super) fn is_same(&self, old: NodeId, new: NodeId) -> bool {
        let mut open = vec![(old, new)];
        let mut count = 0;
        while let Some((old, new)) = open.pop() {
            count += 1;
            if count > MOST_COMPARED {
                return false;
            }
            if self.has_same_number(old, new) {
                continue;
            }
            if self.new.node(new).kind == Kind::Alias {
                let is_same = self.old.node(old).kind == Kind::Alias && self.old.alias(old) == self.new.alias(new);
                if is_same {
                    continue;
                }
                return false;
            }
            let Ok(old) = self.old.resolve(old) else { return false };
            let (before, after) = (self.old.node(old), self.new.node(new));
            if before.has_action || after.has_action || !self.has_same_anchor(old, new) || !self.has_same_tag(old, new)
            {
                return false;
            }
            match (before.kind, after.kind) {
                (Kind::Scalar, Kind::Scalar) if self.is_same_scalar(old, new) => {}
                (Kind::List, Kind::List) => {
                    let (old, new): (Vec<_>, Vec<_>) =
                        (self.old.children(old).collect(), self.new.children(new).collect());
                    if old.len() != new.len() {
                        return false;
                    }
                    open.extend(old.into_iter().zip(new));
                }
                (Kind::Map, Kind::Map) => {
                    let (Some(mut old), Some(new)) = (self.all_entries(old), self.new_entries(new)) else {
                        return false;
                    };
                    for (key, _, value) in new {
                        match old.remove(&key) {
                            Some(other) => open.push((other, value)),
                            None => return false,
                        }
                    }
                    if !old.is_empty() {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        true
    }

    fn has_same_tag(&self, old: NodeId, new: NodeId) -> bool {
        !self.new.has_own_tag(new) || self.old.explicit_tag(old) == self.new.explicit_tag(new)
    }

    fn is_same_scalar(&self, old: NodeId, new: NodeId) -> bool {
        if self.old.has_own_tag(old) || self.new.has_own_tag(new) {
            let is_text = self.new.has_own_tag(new) || self.new.is_tagged(new, "str");
            return is_text && self.old.value(old) == self.new.value(new);
        }
        // a script can write 1.0 as 1
        let numbers = (self.old.reading(old).yaml12, self.new.reading(new).yaml12);
        let is_data = self.rules.given.is_data();
        matches!(numbers, (Meaning::Float(old), Meaning::Integer(Some(new))) if is_data && whole(old) == Some(new))
    }

    /// The own keys of a map in their order. `None` if one of them is there twice.
    fn own_entries(&self, tree: &Tree, meant: &Meant, map: NodeId) -> Option<Vec<(usize, NodeId, NodeId)>> {
        let mut known = HashSet::new();
        let entries = tree.entries(map);
        let entries = entries.filter(|(key, _)| self.rules.has_merge_keys || !tree.is_merge_key(*key));
        entries
            .map(|(key, value)| {
                let number = meant.number(key)?;
                known.insert(number).then_some((number, key, value))
            })
            .collect()
    }

    fn new_entries(&self, map: NodeId) -> Option<Vec<(usize, NodeId, NodeId)>> {
        self.own_entries(self.new, self.new_meant, map)
    }

    /// Also the ones that `<<` brings.
    fn all_entries(&self, map: NodeId) -> Option<HashMap<usize, NodeId>> {
        let own = self.own_entries(self.old, &self.old_meant, map)?;
        let mut all: HashMap<usize, NodeId> = own.into_iter().map(|(key, _, value)| (key, value)).collect();
        for (key, value) in self.old_meant.merged(map) {
            all.entry(*key).or_insert(*value);
        }
        Some(all)
    }

    /// The pairs of values that stay. `None` if the map has to be replaced as a whole.
    fn entries(&self, old: NodeId, new: NodeId, found: &mut Vec<Difference>) -> Option<Vec<(NodeId, NodeId)>> {
        if !self.has_same_tag(old, new) || self.old_meant.is_unclear(old) {
            return None;
        }
        let own = self.own_entries(self.old, &self.old_meant, old)?;
        let wanted = self.new_entries(new)?;
        let merged = self.old_meant.merged(old);
        let names: HashMap<usize, NodeId> = wanted.iter().map(|(key, _, value)| (*key, *value)).collect();
        // a key that << brings cannot be taken away here
        if merged.iter().any(|(key, _)| !names.contains_key(key)) {
            return None;
        }
        let mut pairs = Vec::new();
        for (key, _, value) in &own {
            match names.get(key) {
                Some(new) => pairs.push((*value, *new)),
                None => found.push(Difference::Delete(*value)),
            }
        }
        if self.rules.given == GivenAs::OrderedData && self.can_move {
            let places: HashMap<usize, usize> = wanted.iter().enumerate().map(|(at, (key, ..))| (*key, at)).collect();
            let partners: Vec<_> = own.iter().map(|(key, ..)| places.get(key).copied()).collect();
            // every entry counts, also << between them
            let has_all = self.old.entries(old).count() == own.len();
            if let Some(order) = order_of(&partners).filter(|_| has_all) {
                found.push(Difference::Order(old, order));
                return Some(pairs);
            }
        }
        if pairs.is_empty() && merged.is_empty() {
            // nothing stays
            return None;
        }
        let known: HashSet<usize> = own.iter().map(|(key, ..)| *key).collect();
        let mut brought: HashMap<usize, NodeId> = HashMap::new();
        for (key, value) in merged {
            brought.entry(*key).or_insert(*value);
        }
        let is_there = |key: &usize, value: NodeId| {
            known.contains(key) || brought.get(key).is_some_and(|brought| self.is_same(*brought, value))
        };
        let added = wanted.iter().filter(|(key, _, value)| !is_there(key, *value));
        let added: Vec<_> = added.map(|(_, key, value)| (Some(*key), *value)).collect();
        if !added.is_empty() {
            found.push(Difference::Add(old, added));
        }
        Some(pairs)
    }

    fn items(&self, old: NodeId, new: NodeId, found: &mut Vec<Difference>) -> Vec<(NodeId, NodeId)> {
        let items = Items::of(self, old, new);
        let (mut pairs, mut gone) = (Vec::new(), Vec::new());
        for (item, partner) in items.old.iter().zip(&items.partners) {
            match partner.and_then(|partner| items.new.get(partner)) {
                Some(partner) => pairs.push((*item, *partner)),
                None => gone.push(Difference::Delete(*item)),
            }
        }
        if let Some(order) = order_of(&items.partners) {
            // the places of new items are only known when the others are in their order
            found.push(Difference::Order(old, order));
            return pairs;
        }
        found.extend(gone);
        for (index, added) in items.added() {
            found.push(match index {
                Some(index) => Difference::Insert(old, index, added),
                None => Difference::Add(old, added.into_iter().map(|item| (None, item)).collect()),
            });
        }
        pairs
    }
}
