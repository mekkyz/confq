//! The places that both sides changed in different ways, and a merge with a side for each of them.
//!
//! If somebody chooses ours at a place, theirs gets the lines of the base there, as if it had changed nothing. Then the merge and
//! its proof are the usual ones.

use super::edits::{DEEPEST, Entry, Name, Version, starts_below};
use super::same;
use crate::address::Address;
use crate::path::{Step, Typed};
use crate::tree::{Kind, NodeId};
use crate::witness::Side;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Something that both sides changed in different ways.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OpenPlace {
    /// The entry.
    pub place: Address,
    /// True if only its comment is open: the lines directly above its key, or what stands behind the key of a block.
    pub is_comment: bool,
    /// True for a list to which both sides only added items, so [`Side::Both`] can be chosen for it.
    pub can_take_both: bool,
    /// Where it is in the base, in ours and in theirs. An item of a list can have another number there than in `place`, which counts
    /// the items of the base.
    pub places: [Address; 3],
}

/// An open place with its lines in the base, in ours and in theirs. `None` if the entry is not there.
#[derive(Debug)]
pub(super) struct Open {
    pub(super) place: Address,
    pub(super) is_comment: bool,
    pub(super) lines: [Option<Range<usize>>; 3],
    pub(super) places: [Address; 3],
}

/// `None` if the texts have several documents, or if one of them is a single piece.
pub(super) fn find(versions: [&Version; 3]) -> Option<Vec<Open>> {
    find_places(versions, false)
}

/// Every place where both sides differ, also if only one of them is not as the base.
pub(super) fn find_differences(versions: [&Version; 3]) -> Option<Vec<Open>> {
    find_places(versions, true)
}

fn find_places(versions: [&Version; 3], with_all: bool) -> Option<Vec<Open>> {
    let [Some(base), Some(ours), Some(theirs)] = versions.map(|version| match version.tree.documents() {
        [document] => document.root,
        _ => None,
    }) else {
        return None;
    };
    let mut finder = Finder {
        versions,
        with_all,
        found: Vec::new(),
    };
    finder
        .compare([base, ours, theirs], [0; 3], &Default::default())
        .then_some(finder.found)
}

/// Ours and theirs with the new items of both at the places with this choice. `None` if one of these is no list where both sides only
/// added items.
pub(super) fn settle_both(versions: [&Version; 3], places: &[&Open]) -> Option<[String; 2]> {
    let [_, ours, theirs] = versions;
    let mut changes: [Vec<(Range<usize>, Vec<&str>)>; 2] = Default::default();
    for open in places {
        let lines = same::items_of_both(versions, open)?;
        let [_, one, two] = open.lines.clone();
        let [our_changes, their_changes] = &mut changes;
        our_changes.push((one?, lines.clone()));
        their_changes.push((two?, lines));
    }
    let [our_changes, their_changes] = changes;
    Some([ours.with(our_changes)?, theirs.with(their_changes)?])
}

/// The three texts after a choice for each place. `None` if the first key behind a dash would have to go.
pub(super) fn settle(versions: [&Version; 3], places: &[Open], sides: &[Side]) -> Option<[String; 3]> {
    let mut changes: [Vec<(Range<usize>, Vec<&str>)>; 3] = Default::default();
    let [base, ours, theirs] = versions;
    let [base_changes, ours_changes, theirs_changes] = &mut changes;
    for (open, side) in places.iter().zip(sides) {
        let [old, our_lines, their_lines] = open.lines.clone();
        let (other, lines, changes) = match side {
            Side::Ours => (theirs, their_lines, &mut *theirs_changes),
            Side::Theirs => (ours, our_lines, &mut *ours_changes),
            Side::Both => continue,
        };
        let is_item = matches!(
            open.place.0.last(),
            Some(Typed::Item { .. } | Typed::Step(Step::Index(_) | Step::NewItem))
        );
        let has_dash = |version: &Version, lines: &Range<usize>| !is_item && version.has_dash(lines.start);
        match (old, lines) {
            (Some(old), Some(lines)) if has_dash(base, &old) == has_dash(other, &lines) => {
                changes.push((lines, base.lines.get(old)?.to_vec()));
            }
            // without the entry in the base, the chosen side has a new one
            (Some(old), None) if !has_dash(base, &old) => base_changes.push((old, Vec::new())),
            (None, Some(lines)) if !has_dash(other, &lines) => changes.push((lines, Vec::new())),
            _ => return None,
        }
    }
    let [base_changes, ours_changes, theirs_changes] = changes;
    Some([
        base.with(base_changes)?,
        ours.with(ours_changes)?,
        theirs.with(theirs_changes)?,
    ])
}

/// The steps to an entry, as they are shown and as they are in each version.
#[derive(Default)]
struct Place {
    shown: Vec<Typed>,
    own: [Vec<Typed>; 3],
}

struct Finder<'version, 'text> {
    versions: [&'version Version<'text>; 3],
    with_all: bool,
    found: Vec<Open>,
}

/// Pairs what belongs to the base, to ours and to theirs.
fn zip<One, Two>([a, b, c]: [One; 3], [x, y, z]: [Two; 3]) -> [(One, Two); 3] {
    [(a, x), (b, y), (c, z)]
}

impl Finder<'_, '_> {
    /// Compares the entries of three blocks, which start behind the lines `tops`. False if one of them is no block or too deep.
    fn compare(&mut self, values: [NodeId; 3], tops: [usize; 3], place: &Place) -> bool {
        if place.shown.len() > DEEPEST {
            return false;
        }
        let values = zip(self.versions, values);
        let kinds = values.map(|(version, value)| version.tree.node(value).kind);
        let [base, Some(ours), Some(theirs)] = values.map(|(version, value)| version.entries(value)) else {
            return false;
        };
        let [base_kind, kind, their_kind] = kinds;
        // both sides can put something into an empty entry
        let [(old, value), ..] = values;
        let is_empty = base_kind == Kind::Scalar && old.tree.raw(old.tree.node(value).span).is_empty();
        if kind != their_kind || kind != base_kind && !is_empty || base.is_none() && !is_empty {
            return false;
        }
        let base = base.unwrap_or_default();
        // no side of a single item says where the new ones of both sides belong
        let names = [&base, &ours, &theirs].map(|entries| entries.iter().map(|entry| &entry.name).collect::<Vec<_>>());
        let [old, one, two] = &names;
        if kind == Kind::List && !self.with_all && one != old && two != old && one != two {
            return false;
        }
        let lists = [&base, &ours, &theirs];
        let numbers = lists.map(|entries| {
            let numbered = entries.iter().enumerate();
            numbered
                .map(|(number, entry)| (&entry.name, number))
                .collect::<HashMap<_, _>>()
        });
        let mut known = HashSet::new();
        for entry in base.iter().chain(&ours).chain(&theirs) {
            let name = &entry.name;
            if !known.insert(name) {
                continue;
            }
            let place = Place {
                shown: [&place.shown[..], &[name.step(kind)]].concat(),
                own: zip(place.own.each_ref(), numbers.each_ref()).map(|(place, numbers)| {
                    // a name leads to the same item in all of them
                    let step = match (name, numbers.get(name)) {
                        (Name::Word(_), _) | (_, None) => name.step(kind),
                        (_, Some(number)) => Typed::Step(Step::Index(*number)),
                    };
                    [&place[..], &[step]].concat()
                }),
            };
            let blocks = zip(zip(self.versions, tops), zip(lists, numbers.each_ref()));
            let parts = blocks.map(|((version, top), (entries, numbers))| {
                let number = *numbers.get(name)?;
                let above = number.checked_sub(1).and_then(|above| entries.get(above));
                let entry = entries.get(number)?;
                let start = version.comments_above(above.map_or(top, |above| above.last), entry.first);
                Some((start, entry))
            });
            self.entry(parts, &place);
        }
        true
    }

    /// Compares an entry of three texts. Each one comes with the line of its first comment.
    fn entry(&mut self, parts: [Option<(usize, &Entry)>; 3], place: &Place) {
        let [Some(base), Some(ours), Some(theirs)] = parts else {
            let lines = parts.map(|part| part.map(|(start, entry)| start..entry.last));
            self.lines(lines, place, false);
            return;
        };
        let parts = [base, ours, theirs];
        self.lines(parts.map(|(start, entry)| Some(start..entry.first)), place, true);
        let entries = parts.map(|(_, entry)| entry);
        // from the key to the first entry below it
        let heads = zip(self.versions, entries).map(|(version, entry)| {
            if version.replaced.contains(&entry.value) {
                return None;
            }
            if version.is_empty(entry) {
                return Some((true, entry.last, entry.last));
            }
            let below = version.entries(entry.value)?;
            let is_below = starts_below(entry, &below);
            let top = entry.first + usize::from(is_below);
            Some((is_below, top, version.comments_above(top, below.first()?.first)))
        });
        if let [Some(base), Some(ours), Some(theirs)] = heads
            && base.0 == ours.0
            && base.0 == theirs.0
        {
            let before = self.found.len();
            let heads = [base, ours, theirs];
            let lines = zip(entries, heads).map(|(entry, (_, _, end))| Some(entry.first..end));
            self.lines(lines, place, true);
            if self.compare(entries.map(|entry| entry.value), heads.map(|(_, top, _)| top), place) {
                return;
            }
            self.found.truncate(before);
        }
        self.lines(entries.map(|entry| Some(entry.first..entry.last)), place, false);
    }

    /// The place is open if both sides have other lines than the base, and not the same ones.
    fn lines(&mut self, lines: [Option<Range<usize>>; 3], place: &Place, is_comment: bool) {
        let texts = zip(self.versions, lines.clone());
        let [base, ours, theirs] = texts.map(|(version, lines)| version.lines.get(lines?));
        if ours != theirs && (self.with_all || ours != base && theirs != base) {
            self.found.push(Open {
                place: Address(place.shown.clone()),
                is_comment,
                lines,
                places: place.own.clone().map(Address),
            });
        }
    }
}

impl Version<'_> {
    /// The first of the comments directly above this line, but not above `top`.
    pub(super) fn comments_above(&self, top: usize, line: usize) -> usize {
        let is_comment = |number: &usize| {
            let line = self.lines.get(*number).map(|line| line.trim_start());
            line.is_some_and(|line| line.starts_with('#'))
        };
        let count = (top..line).rev().take_while(is_comment).count();
        line - count
    }

    fn has_dash(&self, line: usize) -> bool {
        let line = self.lines.get(line).map(|line| line.trim_start());
        line.is_some_and(|line| line.starts_with("- "))
    }

    /// This text with other lines at these places.
    pub(super) fn with(&self, mut changes: Vec<(Range<usize>, Vec<&str>)>) -> Option<String> {
        changes.sort_by_key(|(lines, _)| lines.start);
        let mut lines = Vec::with_capacity(self.lines.len());
        let mut at = 0;
        for (old, new) in changes {
            lines.extend(self.lines.get(at..old.start)?);
            lines.extend(new);
            at = old.end;
        }
        lines.extend(self.lines.get(at..)?);
        Some(self.ends().around(&lines))
    }
}
