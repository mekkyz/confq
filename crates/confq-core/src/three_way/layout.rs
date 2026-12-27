//! The changes of one side, put into the text of the other one. The layout stays the one of this text, so it can be on one line, or
//! have another indentation than the base.

use super::edits::{DEEPEST, Version};
use super::open::Open;
use crate::tree::{Kind, NodeId, Style, Tree};
use std::collections::HashMap;
use std::ops::Range;

/// A value in its text.
type Value<'tree, 'text> = (&'tree Tree<'text>, NodeId);

/// Longer texts are not compared in this way.
const LONGEST: usize = 500_000;
/// More changes of one side than this are left to git.
const MOST_CHANGES: usize = 2_000;

/// Ours and theirs with both changes at each place where they fit together: another value and another comment behind it, or other
/// entries in brackets. `None` if there is no such place.
pub(super) fn merge_places(versions: [&Version; 3], places: &[Open]) -> Option<[String; 2]> {
    if versions.iter().any(|version| is_deep(&version.tree)) {
        return None;
    }
    let mut changes: [Vec<(Range<usize>, String)>; 2] = Default::default();
    for open in places.iter().filter(|open| !open.is_comment) {
        let Some(([_, one, two], merged)) = merge_place(versions, open) else {
            continue;
        };
        let [our_changes, their_changes] = &mut changes;
        our_changes.push((one, merged.clone()));
        their_changes.push((two, merged));
    }
    let [our_changes, their_changes] = &changes;
    let [_, ours, theirs] = versions;
    if our_changes.is_empty() {
        return None;
    }
    Some([ours.with(lines_of(our_changes))?, theirs.with(lines_of(their_changes))?])
}

/// True if the values stand in more levels than the proof reads.
fn is_deep(tree: &Tree) -> bool {
    let roots = tree.documents().iter().filter_map(|document| document.root);
    let mut open: Vec<_> = roots.map(|root| (root, 0)).collect();
    while let Some((node, depth)) = open.pop() {
        if depth > DEEPEST {
            return true;
        }
        open.extend(tree.children(node).map(|below| (below, depth + 1)));
    }
    false
}

fn lines_of(changes: &[(Range<usize>, String)]) -> Vec<(Range<usize>, Vec<&str>)> {
    let changes = changes.iter();
    changes.map(|(old, new)| (old.clone(), new.lines().collect())).collect()
}

/// The lines of an open place in all three texts, and the ones that they become.
fn merge_place(versions: [&Version; 3], open: &Open) -> Option<([Range<usize>; 3], String)> {
    let [Some(old), Some(one), Some(two)] = open.lines.clone() else {
        return None;
    };
    let mut values = [None; 3];
    for ((value, version), place) in values.iter_mut().zip(versions).zip(&open.places) {
        let path = version.tree.locate(0, place).ok()?;
        let found = version.tree.find(0, &path).ok()?.value;
        let node = version.tree.node(found);
        let is_block = matches!(node.style, Style::Block | Style::Literal | Style::Folded);
        *value = (!is_block).then_some((&version.tree, found));
    }
    let [base, ours, theirs] = versions;
    let texts = [(base, old.clone()), (ours, one.clone()), (theirs, two.clone())];
    let [Some(old_range), Some(our_range), Some(their_range)] = texts.map(|(version, lines)| version.part(lines))
    else {
        return None;
    };
    let [old_value, our_value, their_value] = values;
    let values = [
        (old_value?, old_range),
        (our_value?, our_range),
        (their_value?, their_range),
    ];
    Some(([old, one, two], merge(values)?))
}

/// The whole text after both changes. `None` if they do not fit together, or if both sides changed the layout.
pub(super) fn merge_whole(versions: [&Version; 3]) -> Option<String> {
    let is_large = |version: &&Version| version.text.len() > LONGEST || is_deep(&version.tree);
    if versions.iter().any(is_large) {
        return None;
    }
    let mut roots = [None; 3];
    for (root, version) in roots.iter_mut().zip(versions) {
        let [document] = version.tree.documents() else {
            return None;
        };
        *root = document.root;
    }
    let [base, ours, theirs] = versions;
    let [old, one, two] = roots;
    let whole = |version: &Version| 0..version.tree.text().len();
    let values = [
        ((&base.tree, old?), whole(base)),
        ((&ours.tree, one?), whole(ours)),
        ((&theirs.tree, two?), whole(theirs)),
    ];
    let mark = |version: &Version| version.text.len() - version.tree.text().len();
    let is_same_start = mark(base) == mark(ours) && mark(base) == mark(theirs);
    let merged = merge(values).filter(|_| is_same_start)?;
    Some(ours.text.get(..mark(ours))?.to_string() + &merged)
}

/// The parts of the texts around these values, after both changes.
fn merge([base, ours, theirs]: [(Value<'_, '_>, Range<usize>); 3]) -> Option<String> {
    let with = |(text, range): &(Value<'_, '_>, Range<usize>), side: Value<'_, '_>| {
        let mut edits = Edits {
            tree: text.0,
            found: Vec::new(),
        };
        edits.apply(text.1, base.0, side)?;
        edits.write(range.clone())
    };
    // a side that did nothing else than to change some values
    let has_old_layout =
        |side: &(Value<'_, '_>, Range<usize>)| with(&base, side.0).as_deref() == side.0.0.text().get(side.1.clone());
    let of_ours = has_old_layout(&theirs).then(|| with(&ours, theirs.0)).flatten();
    of_ours.or_else(|| has_old_layout(&ours).then(|| with(&theirs, ours.0))?)
}

/// The changes of a text.
struct Edits<'tree, 'text> {
    tree: &'tree Tree<'text>,
    found: Vec<(Range<usize>, String)>,
}

impl<'text> Edits<'_, 'text> {
    fn write(mut self, range: Range<usize>) -> Option<String> {
        if self.found.len() > MOST_CHANGES {
            return None;
        }
        self.found.sort_by_key(|(range, _)| (range.start, range.end));
        let mut written = String::new();
        let mut at = range.start;
        for (old, new) in self.found {
            written.push_str(self.tree.text().get(at..old.start)?);
            written.push_str(&new);
            at = old.end;
        }
        written.push_str(self.tree.text().get(at..range.end)?);
        Some(written)
    }

    /// Does to this value what the side did to the one of the base.
    fn apply(&mut self, value: NodeId, base: Value<'_, 'text>, side: Value<'_, 'text>) -> Option<()> {
        let own = (self.tree, value);
        if is_same(base, side) || is_same(own, side) {
            return Some(());
        }
        let nodes = [own, base, side].map(|(tree, value)| tree.node(value));
        let is_plain = |tree: &Tree, value: NodeId| tree.node(value).outer_start == tree.node(value).span.start;
        let can_open = [own, base, side].iter().all(|(tree, value)| is_plain(tree, *value));
        if can_open && nodes.iter().all(|node| node.kind == Kind::Map && node.first.is_some()) {
            return self.map(value, base, side);
        }
        if can_open && nodes.iter().all(|node| node.kind == Kind::List) {
            let items = [own, base, side].map(|(tree, value)| tree.children(value).collect::<Vec<_>>());
            let [own_items, old_items, new_items] = items;
            if own_items.len() == old_items.len() && old_items.len() == new_items.len() {
                let mut items = own_items.iter().zip(&old_items).zip(&new_items);
                return items.try_for_each(|((own, old), new)| self.apply(*own, (base.0, *old), (side.0, *new)));
            }
        }
        let new = raw(side)?;
        let is_one_line = |text: &str| !text.contains('\n') && !text.is_empty();
        let old = raw(own)?;
        // a block starts below its key, and another value would stand there too
        let is_block = self.tree.node(value).style == Style::Block;
        (is_same(own, base) && !is_block && is_one_line(new) && is_one_line(old)).then(|| {
            let node = self.tree.node(value);
            let range = node.outer_start as usize..node.span.end as usize;
            self.found.push((range, new.to_string()));
        })
    }

    fn map(&mut self, value: NodeId, base: Value<'_, 'text>, side: Value<'_, 'text>) -> Option<()> {
        let own = Entries::all((self.tree, value))?;
        let (old, new) = (Entries::all(base)?, Entries::all(side)?);
        let is_flow = self.tree.node(value).style == Style::Flow;
        for entry in &old.list {
            let mine = own.find(entry.key);
            match (mine, new.find(entry.key)) {
                (Some(mine), Some(new)) => self.apply(mine.value, (base.0, entry.value), (side.0, new.value))?,
                (None, Some(new)) if !is_same((base.0, entry.value), (side.0, new.value)) => return None,
                (Some(mine), None) => {
                    if !is_flow || !is_same((self.tree, mine.value), (base.0, entry.value)) {
                        return None;
                    }
                    self.take_out(&own, mine)?;
                }
                (None, _) => {}
            }
        }
        let mut above: Option<&Entry> = None;
        for entry in &new.list {
            let mine = own.find(entry.key);
            if old.find(entry.key).is_some() {
                above = mine.or(above);
                continue;
            }
            match mine {
                Some(mine) if is_same((self.tree, mine.value), (side.0, entry.value)) => {}
                Some(_) => return None,
                None if is_flow => self.put_in(&own.list, above, side.0.text().get(entry.range.clone())?)?,
                None => return None,
            }
        }
        Some(())
    }

    /// What stands between two entries, which can only be blanks and a comma.
    fn between(&self, one: &Entry, two: &Entry) -> Option<String> {
        let text = self.tree.text().get(one.range.end..two.range.start)?;
        let is_clear = text.chars().filter(|letter| *letter == ',').count() == 1
            && text.chars().all(|letter| letter == ',' || letter.is_ascii_whitespace());
        is_clear.then(|| text.to_string())
    }

    fn take_out(&mut self, own: &Entries, entry: &Entry) -> Option<()> {
        let place = *own.places.get(entry.key)?;
        let own = &own.list;
        let range = if let Some(next) = own.get(place + 1) {
            self.between(entry, next)?;
            entry.range.start..next.range.start
        } else {
            let last = own.get(place.checked_sub(1)?)?;
            self.between(last, entry)?;
            last.range.end..entry.range.end
        };
        // two neighbours that both go have one separator less than this takes
        let is_apart = self.found.len() < MOST_CHANGES
            && self
                .found
                .iter()
                .all(|(other, _)| other.end <= range.start || other.start >= range.end);
        is_apart.then(|| self.found.push((range, String::new())))
    }

    fn put_in(&mut self, own: &[Entry], above: Option<&Entry>, new: &str) -> Option<()> {
        let [first, second, ..] = own else {
            return None;
        };
        let separator = self.between(first, second)?;
        if new.contains('\n') {
            return None;
        }
        let (at, text) = match above {
            Some(above) => (above.range.end, separator + new),
            None => (first.range.start, new.to_string() + &separator),
        };
        let is_apart =
            self.found.len() < MOST_CHANGES && self.found.iter().all(|(other, _)| other.end <= at || other.start >= at);
        is_apart.then(|| self.found.push((at..at, text)))
    }
}

/// An entry of a map with its place in the text.
struct Entry<'text> {
    /// With its quotes.
    key: &'text str,
    value: NodeId,
    range: Range<usize>,
}

/// The entries of a map, and where each key is in them.
struct Entries<'text> {
    list: Vec<Entry<'text>>,
    places: HashMap<&'text str, usize>,
}

impl<'text> Entries<'text> {
    /// `None` if a key is no word or is there twice.
    fn all((tree, map): Value<'_, 'text>) -> Option<Entries<'text>> {
        let entries = tree.entries(map).map(|(key, value)| {
            let (start, end) = (tree.node(key), tree.node(value));
            let key = raw((tree, key)).filter(|_| start.kind == Kind::Scalar)?;
            Some(Entry {
                key,
                value,
                range: start.outer_start as usize..start.span.end.max(end.span.end) as usize,
            })
        });
        let list: Vec<_> = entries.collect::<Option<_>>()?;
        let places: HashMap<_, _> = list
            .iter()
            .enumerate()
            .map(|(place, entry)| (entry.key, place))
            .collect();
        (places.len() == list.len()).then_some(Entries { list, places })
    }

    fn find(&self, key: &str) -> Option<&Entry<'text>> {
        self.list.get(*self.places.get(key)?)
    }
}

/// The text of a value, with its anchor and its tag.
fn raw<'text>((tree, value): Value<'_, 'text>) -> Option<&'text str> {
    let node = tree.node(value);
    tree.text().get(node.outer_start as usize..node.span.end as usize)
}

/// True for the same data in the same words. The layout and the order of the keys can be another one.
fn is_same(one: Value, two: Value) -> bool {
    let nodes = [one, two].map(|(tree, value)| tree.node(value));
    let [first, second] = nodes;
    let has_property = nodes.iter().any(|node| node.outer_start != node.span.start);
    if first.kind != second.kind || !first.is_collection() || has_property {
        return raw(one) == raw(two);
    }
    if first.kind == Kind::Map {
        let (Some(ours), Some(theirs)) = (Entries::all(one), Entries::all(two)) else {
            return raw(one) == raw(two);
        };
        return ours.list.len() == theirs.list.len()
            && ours.list.iter().all(|entry| {
                let other = theirs.find(entry.key);
                other.is_some_and(|other| is_same((one.0, entry.value), (two.0, other.value)))
            });
    }
    let (mut ours, mut theirs) = (one.0.children(one.1), two.0.children(two.1));
    loop {
        match (ours.next(), theirs.next()) {
            (None, None) => return true,
            (Some(ours), Some(theirs)) if is_same((one.0, ours), (two.0, theirs)) => {}
            _ => return false,
        }
    }
}
