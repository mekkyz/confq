//! What both sides did in the same way, put into the base. Then only the rest is left to merge.
//!
//! An entry that both sides added comes in with what is the same in both. Of a list or a text it can be all that one side did, if the
//! other one did that and more.

use super::edits::{DEEPEST, Entry, Version, starts_below};
use super::open::Open;
use crate::tree::{Kind, NodeId, Style};
use std::collections::HashMap;
use std::ops::Range;

/// The new base. What both sides added stands where the first of them has it. `None` if both sides did nothing in the same way, or if the texts have several documents.
pub(super) fn base_with_same(versions: [&Version; 3]) -> Option<String> {
    let mut roots = [None; 3];
    for (root, version) in roots.iter_mut().zip(versions) {
        *root = match version.tree.documents() {
            [] => None,
            [document] => document.root,
            _ => return None,
        };
    }
    let [base, ours, theirs] = versions;
    let is_nothing =
        |root: NodeId| base.tree.node(root).kind == Kind::Scalar && base.tree.raw(base.tree.node(root).span).is_empty();
    let [old, Some(our_root), Some(their_root)] = roots else {
        return None;
    };
    let mut writer = Writer {
        versions,
        lines: Vec::new(),
    };
    let old = old.filter(|root| !is_nothing(*root));
    // a new first entry comes below the `---`
    let tops = versions.map(|version| {
        let is_start = |line: &&str| **line == *"---" || line.starts_with("--- ");
        let is_free = |line: &&&str| line.is_empty() || line.starts_with(['#', '%', '-']);
        let start = version.lines.iter().take_while(is_free).position(is_start);
        start.map_or(0, |line| line + 1)
    });
    let starts = [
        base.lines.get(..tops[0])?,
        ours.lines.get(..tops[1])?,
        theirs.lines.get(..tops[2])?,
    ];
    let start = if starts[1] == starts[2] { starts[1] } else { starts[0] };
    writer.lines.extend(start);
    let Some(ends) = writer.block([old, Some(our_root), Some(their_root)], tops, 0) else {
        // a list without a key above it
        let old = old.map_or_else(|| Some(Chunks::default()), |old| whole(base, old))?;
        let side = side_with_all(&old, [&whole(ours, our_root)?, &whole(theirs, their_root)?])?;
        let other = if side == 0 { theirs } else { ours };
        return Some(other.text.into());
    };
    let rest = [
        base.lines.get(ends[0]..)?,
        ours.lines.get(ends[1]..)?,
        theirs.lines.get(ends[2]..)?,
    ];
    writer.lines.extend(if rest[1] == rest[2] { rest[1] } else { rest[0] });
    let is_new = writer.lines != base.lines;
    // an empty base says nothing about the last line break
    let ends = if base.lines.is_empty() {
        ours.ends()
    } else {
        base.ends()
    };
    is_new.then(|| ends.around(&writer.lines))
}

/// The items of a list without a key above it.
fn whole<'text>(version: &Version<'text>, root: NodeId) -> Option<Chunks<'text>> {
    chunks(version, root, 0..version.lines.len(), 0)
}

struct Writer<'version, 'text> {
    versions: [&'version Version<'text>; 3],
    lines: Vec<&'text str>,
}

/// An entry with the lines that belong to it.
struct Part<'version> {
    entry: Entry<'version>,
    /// Empty lines and comments that belong to no entry alone.
    free: Range<usize>,
    /// From its first comment.
    start: usize,
}

impl<'version, 'text> Writer<'version, 'text> {
    /// Writes the entries of three blocks that start behind the lines `tops`, and returns where they end. `None` if one is no block.
    fn block(&mut self, values: [Option<NodeId>; 3], tops: [usize; 3], depth: usize) -> Option<[usize; 3]> {
        let [base, ours, theirs] = self.versions;
        let [old, one, two] = values;
        let one_value = one?;
        let kind = ours.tree.node(one_value).kind;
        let is_other = |version: &Version, value: NodeId| version.tree.node(value).kind != kind;
        if depth > DEEPEST || is_other(theirs, two?) || old.is_some_and(|old| is_other(base, old)) {
            return None;
        }
        let old = match old {
            Some(old) => parts(base, old, tops[0])?,
            None => Vec::new(),
        };
        let (one, two) = (parts(ours, one?, tops[1])?, parts(theirs, two?, tops[2])?);
        let numbers = |parts: &[Part<'version>]| -> HashMap<_, usize> {
            let numbered = parts.iter().enumerate();
            numbered
                .map(|(number, part)| (part.entry.name.clone(), number))
                .collect()
        };
        let (in_old, in_one, in_two) = (numbers(&old), numbers(&one), numbers(&two));
        if kind == Kind::List {
            // nobody can say where the new ones of both sides belong
            let names = [&old, &one, &two].map(|parts| parts.iter().map(|part| &part.entry.name).collect::<Vec<_>>());
            let [old, one, two] = &names;
            if one != old && two != old && one != two {
                return None;
            }
        }
        // the items without names keep their numbers
        let has_numbers = ours.items.contains_key(&one_value);
        // the entries that both sides added stand behind the same neighbour as in ours
        let mut order: Vec<Option<usize>> = (0..old.len()).map(Some).collect();
        let mut added: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        let mut above = None;
        for (number, part) in one.iter().enumerate() {
            match in_old.get(&part.entry.name) {
                Some(place) if in_two.contains_key(&part.entry.name) => above = Some(*place),
                None if !has_numbers && in_two.contains_key(&part.entry.name) => {
                    added.entry(above).or_default().push(number)
                }
                _ => {}
            }
        }
        order.insert(0, None);
        for place in order {
            if let Some(place) = place {
                let part = old.get(place)?;
                let find = |numbers: &HashMap<_, usize>, parts: &'_ [Part<'version>]| -> Option<usize> {
                    numbers
                        .get(&part.entry.name)
                        .copied()
                        .filter(|number| *number < parts.len())
                };
                match (find(&in_one, &one), find(&in_two, &two)) {
                    (Some(first), Some(second)) => self.entry(Some(part), one.get(first)?, two.get(second)?, depth),
                    (None, None) if !has_numbers => {}
                    _ => {
                        self.lines.extend(base.lines.get(part.free.start..part.entry.last)?);
                    }
                }
            }
            for number in added.get(&place).into_iter().flatten() {
                let part = one.get(*number)?;
                self.entry(None, part, two.get(*in_two.get(&part.entry.name)?)?, depth);
            }
        }
        let end = |parts: &[Part], top| parts.last().map_or(top, |part| part.entry.last);
        Some([end(&old, tops[0]), end(&one, tops[1]), end(&two, tops[2])])
    }

    fn entry(&mut self, old: Option<&Part>, one: &Part, two: &Part, depth: usize) {
        let [base, ours, theirs] = self.versions;
        let before = self.lines.len();
        let lines =
            |version: &Version<'text>, range: Range<usize>| version.lines.get(range).unwrap_or_default().to_vec();
        let same = |old: Option<Range<usize>>, one: Range<usize>, two: Range<usize>| {
            let (one, two) = (lines(ours, one), lines(theirs, two));
            let old = old.map(|old| lines(base, old));
            if one == two { Some(one) } else { old }
        };
        let free = same(old.map(|old| old.free.clone()), one.free.clone(), two.free.clone());
        self.lines.extend(free.unwrap_or_default());
        let whole = |part: &Part| part.start..part.entry.last;
        let (our_lines, their_lines) = (lines(ours, whole(one)), lines(theirs, whole(two)));
        let old_lines = old.map(|old| lines(base, whole(old)));
        if our_lines == their_lines {
            return self.lines.extend(our_lines);
        }
        if let Some(old) = old_lines
            .as_ref()
            .filter(|old| **old == our_lines || **old == their_lines)
        {
            return self.lines.extend(old);
        }
        let start = self.lines.len();
        if self.inside(old, one, two, depth).is_some() {
            return;
        }
        self.lines.truncate(start);
        let chunks = |version: &Version<'text>, part: &Part| {
            chunks(version, part.entry.value, whole(part), part.entry.first + 1)
        };
        // without an old text, nobody can say if a line is missing in one or new in the other
        let is_list = ours.tree.node(one.entry.value).kind == Kind::List;
        let items = [
            old.map_or_else(|| is_list.then(Chunks::default), |old| chunks(base, old)),
            chunks(ours, one),
            chunks(theirs, two),
        ];
        let side = match &items {
            [Some(old), Some(one), Some(two)] => side_with_all(old, [one, two]),
            _ => None,
        };
        // the new base has what the other side did
        match (side, old_lines) {
            (Some(0), _) => self.lines.extend(their_lines),
            (Some(_), _) => self.lines.extend(our_lines),
            (None, Some(old)) => self.lines.extend(old),
            // neither the entry nor what stands above it
            (None, None) => self.lines.truncate(before),
        }
    }

    /// Writes an entry that is a block in all versions, or that is new or empty in the base.
    fn inside(&mut self, old: Option<&Part>, one: &Part, two: &Part, depth: usize) -> Option<()> {
        let [base, ours, theirs] = self.versions;
        let is_replaced = |(version, part): (&Version, Option<&Part>)| {
            part.is_some_and(|part| version.replaced.contains(&part.entry.value))
        };
        if [(base, old), (ours, Some(one)), (theirs, Some(two))]
            .into_iter()
            .any(is_replaced)
        {
            return None;
        }
        // where the first entry below it starts, with its comments
        let head = |version: &Version, part: &Part| {
            let below = version.entries(part.entry.value)?;
            let is_below = starts_below(&part.entry, &below);
            Some((is_below, part.entry.first + usize::from(is_below)))
        };
        let (our_head, their_head) = (head(ours, one)?, head(theirs, two)?);
        let is_empty = |part: &&Part| {
            let node = base.tree.node(part.entry.value);
            part.entry.last == part.entry.first + 1
                && match node.kind {
                    Kind::Scalar => base.tree.raw(node.span).is_empty(),
                    _ => node.style == Style::Flow && node.first.is_none(),
                }
        };
        let filled = old.filter(|part| !is_empty(part));
        let old_head = match filled {
            Some(old) => Some(head(base, old)?),
            None => None,
        };
        let is_below = our_head.0;
        if their_head.0 != is_below || old_head.is_some_and(|head| head.0 != is_below) {
            return None;
        }
        let part_of = |version: &Version<'text>, range: Range<usize>| version.lines.get(range).map(<[&str]>::to_vec);
        let mut take = |old: Option<Range<usize>>, one: Range<usize>, two: Range<usize>| -> Option<()> {
            let (one, two) = (part_of(ours, one)?, part_of(theirs, two)?);
            let taken = if one == two { one } else { part_of(base, old?)? };
            self.lines.extend(taken);
            Some(())
        };
        take(
            filled.map(|old| old.start..old.entry.first),
            one.start..one.entry.first,
            two.start..two.entry.first,
        )?;
        take(
            filled.zip(old_head).map(|(old, head)| old.entry.first..head.1),
            one.entry.first..our_head.1,
            two.entry.first..their_head.1,
        )?;
        let values = [
            filled.map(|old| old.entry.value),
            Some(one.entry.value),
            Some(two.entry.value),
        ];
        let tops = [old_head.map_or(0, |head| head.1), our_head.1, their_head.1];
        self.block(values, tops, depth + 1).map(drop)
    }
}

fn parts<'version>(version: &'version Version, value: NodeId, top: usize) -> Option<Vec<Part<'version>>> {
    let mut at = top;
    let parts = version.entries(value)?.into_iter().map(|entry| {
        let start = version.comments_above(at, entry.first);
        let free = at..start;
        at = entry.last;
        Part { entry, free, start }
    });
    Some(parts.collect())
}

/// The lines of an item.
type Item<'text> = Vec<&'text str>;

/// The lines of a list or of a text over several lines, item by item.
#[derive(Default)]
struct Chunks<'text> {
    head: Vec<&'text str>,
    items: Vec<Vec<&'text str>>,
}

/// `lines` start with the first comment of the entry, and `first` is the line where its first item can be.
fn chunks<'text>(version: &Version<'text>, value: NodeId, lines: Range<usize>, first: usize) -> Option<Chunks<'text>> {
    let node = version.tree.node(value);
    let read = |range: Range<usize>| version.lines.get(range).map(<[&str]>::to_vec);
    let mut starts: Vec<usize> = match (node.kind, node.style) {
        (Kind::List, Style::Block) => {
            let first = |item: NodeId| version.line_of_dash(version.line_of(version.tree.node(item).outer_start));
            version.tree.children(value).map(first).collect()
        }
        (Kind::Scalar, Style::Literal) => (first..lines.end).collect(),
        _ => return None,
    };
    if starts.first().is_none_or(|start| *start < first) || !starts.is_sorted_by(|one, two| one < two) {
        return None;
    }
    if node.kind == Kind::List {
        let mut top = first;
        for start in &mut starts {
            let line = *start;
            *start = version.comments_above(top, line);
            top = line + 1;
        }
    }
    let ends = starts.iter().skip(1).copied().chain([lines.end]);
    let items = starts.iter().zip(ends).map(|(start, end)| read(*start..end));
    Some(Chunks {
        head: read(lines.start..*starts.first()?)?,
        items: items.collect::<Option<_>>()?,
    })
}

/// The lines of a list with the new items of ours and then the ones of theirs at each place. `None` if one side did more than to add
/// items.
pub(super) fn items_of_both<'text>(versions: [&Version<'text>; 3], open: &Open) -> Option<Vec<&'text str>> {
    let mut lists = [None, None, None];
    for (((list, version), lines), place) in lists.iter_mut().zip(versions).zip(&open.lines).zip(&open.places) {
        let Some(lines) = lines.clone() else {
            // a new list has no old items
            *list = Some(Chunks::default());
            continue;
        };
        let path = version.tree.locate(0, place).ok()?;
        let value = version.tree.find(0, &path).ok()?.value;
        let is_list = version.tree.node(value).kind == Kind::List;
        let own = version.lines.get(lines.clone())?;
        let comments = own.iter().take_while(|line| line.trim_start().starts_with('#')).count();
        let first = lines.start + comments + 1;
        *list = chunks(version, value, lines, first).filter(|_| is_list);
    }
    let [Some(old), Some(ours), Some(theirs)] = lists else {
        return None;
    };
    if open.is_comment || ours.head != theirs.head {
        return None;
    }
    // items with another indentation would be no list together
    let blanks = |items: &[Item]| {
        let line = items.first()?.first()?;
        Some(line.len() - line.trim_start().len())
    };
    if blanks(&ours.items) != blanks(&theirs.items) {
        return None;
    }
    let (ours_new, theirs_new) = (gaps(&old.items, &ours.items)?, gaps(&old.items, &theirs.items)?);
    let mut items: Vec<Item> = Vec::new();
    let mut old_items = old.items.iter();
    for (ours, theirs) in ours_new.into_iter().zip(theirs_new) {
        items.extend(one_by_one(ours, theirs)?);
        items.extend(old_items.next().cloned());
    }
    // an item that both sides added is meant once
    let mut counts: HashMap<&Item, [usize; 3]> = HashMap::new();
    for (number, items) in [&ours.items, &theirs.items, &items].into_iter().enumerate() {
        for item in items {
            let count = counts.entry(item).or_default().get_mut(number);
            count.into_iter().for_each(|count| *count += 1);
        }
    }
    let is_once = counts.values().all(|[ours, theirs, all]| all == ours.max(theirs));
    if !is_once || has_same_name(&ours.items, &theirs.items) {
        return None;
    }
    Some(ours.head.into_iter().chain(items.into_iter().flatten()).collect())
}

/// The new items of ours and then the ones of theirs. What both added keeps its place between them. `None` if the order is not clear.
fn one_by_one<'text>(ours: &[Item<'text>], theirs: &[Item<'text>]) -> Option<Vec<Item<'text>>> {
    let mut found = Vec::new();
    let mut rest = theirs;
    let mut own = Vec::new();
    for item in ours {
        let Some(place) = rest.iter().position(|other| other == item) else {
            own.push(item.clone());
            continue;
        };
        let (before, behind) = rest.split_at_checked(place)?;
        found.append(&mut own);
        found.extend(before.iter().cloned());
        found.push(item.clone());
        rest = behind.get(1..)?;
    }
    found.append(&mut own);
    found.extend(rest.iter().cloned());
    Some(found)
}

/// True if both sides have an item with the same `name` or `id`, and these are not the same.
fn has_same_name(ours: &[Item], theirs: &[Item]) -> bool {
    let name = |item: &Item| {
        let words = item.iter().map(|line| line.trim_start_matches(['-', ' ']));
        let mut names = words.filter(|line| line.starts_with("name:") || line.starts_with("id:"));
        names.next().map(String::from)
    };
    let known: HashMap<_, _> = theirs.iter().filter_map(|item| Some((name(item)?, item))).collect();
    ours.iter()
        .any(|item| name(item).is_some_and(|name| known.get(&name).is_some_and(|other| *other != item)))
}

/// The new items in front of each old one and behind the last one. `None` if an old one is gone.
fn gaps<'items, 'text>(
    old: &[Vec<&'text str>],
    new: &'items [Vec<&'text str>],
) -> Option<Vec<&'items [Vec<&'text str>]>> {
    let mut found = Vec::new();
    let mut rest = new;
    for item in old {
        let (before, behind) = rest.split_at_checked(rest.iter().position(|other| other == item)?)?;
        found.push(before);
        rest = behind.get(1..)?;
    }
    found.push(rest);
    Some(found)
}

/// The side that has everything that the other one did, 0 for ours and 1 for theirs.
fn side_with_all(old: &Chunks, [one, two]: [&Chunks; 2]) -> Option<usize> {
    if one.head != two.head {
        return None;
    }
    // with another indentation, the same item has other lines
    let [old, one, two] = [&old.items, &one.items, &two.items].map(|items| without_indentation(items));
    let sides = [has_all(&old, &two, &one), has_all(&old, &one, &two)];
    sides.iter().position(|has_all| *has_all)
}

fn without_indentation<'text>(items: &[Vec<&'text str>]) -> Vec<Vec<&'text str>> {
    let blanks_of = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let items = items.iter().map(|item| {
        let blanks = item.first().map_or(0, |line| blanks_of(line));
        let lines = item
            .iter()
            .map(|line| line.get(blanks.min(blanks_of(line))..).unwrap_or(line));
        lines.collect()
    });
    items.collect()
}

/// True if `other` has everything that `one` added, nothing that it took out, and the same order. `one` may not have
/// moved an old item.
fn has_all(base: &[Vec<&str>], one: &[Vec<&str>], other: &[Vec<&str>]) -> bool {
    let mut counts: HashMap<&[&str], [usize; 3]> = HashMap::new();
    for (number, items) in [base, one, other].into_iter().enumerate() {
        for item in items {
            let count = counts.entry(item).or_default().get_mut(number);
            count.into_iter().for_each(|count| *count += 1);
        }
    }
    // which of several equal ones it was is not clear
    let is_kept = |[old, own, more]: &[usize; 3]| own == old || own.max(old).max(more) == &1 && more == own;
    // another order of the old items would be lost without a word
    let has_order = |items: &[Vec<&str>], others: &[Vec<&str>], places: [usize; 2]| {
        let is_shared = |item: &&Vec<&str>| {
            let counts = counts.get(item.as_slice());
            counts.is_some_and(|counts| {
                places
                    .iter()
                    .all(|place| counts.get(*place).is_some_and(|count| *count > 0))
            })
        };
        items.iter().filter(is_shared).eq(others.iter().filter(is_shared))
    };
    counts.values().all(is_kept) && has_order(one, other, [1, 2]) && has_order(base, one, [0, 1])
}
