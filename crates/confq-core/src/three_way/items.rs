//! Which items of a list without names belong together in the three versions.
//!
//! If both sides kept their number and their order, an item is known by its place. Otherwise it is known by what it is about, such as
//! the action of a step without its version.

use super::edits::{DEEPEST, Name, Version};
use crate::tree::{Kind, NodeId, Style};
use std::collections::{HashMap, HashSet};

/// These say what an item is, the first one that it has. A step can get a name on one side, and another one can keep its name while
/// its command changes, so both orders are tried.
const FIELDS: [[&str; 10]; 2] = [
    [
        "id", "uses", "run", "name", "key", "path", "alias", "title", "host", "repo",
    ],
    [
        "name", "id", "uses", "run", "key", "path", "alias", "title", "host", "repo",
    ],
];

/// Finds the items in all lists that are in all three versions.
pub(super) fn pair(versions: &mut [Version; 3]) {
    let mut found: [Found; 3] = Default::default();
    let [base, ours, theirs] = versions.each_ref().map(|version| version.tree.documents());
    if base.len() == ours.len() && base.len() == theirs.len() {
        for ((base, ours), theirs) in base.iter().zip(ours).zip(theirs) {
            if let (Some(base), Some(ours), Some(theirs)) = (base.root, ours.root, theirs.root) {
                walk(versions.each_ref(), [base, ours, theirs], &mut found, 0);
            }
        }
    }
    for (version, found) in versions.iter_mut().zip(found) {
        version.items = found.items;
        version.replaced = found.replaced;
    }
}

#[derive(Default)]
struct Found {
    items: HashMap<NodeId, Vec<Name<'static>>>,
    replaced: HashSet<NodeId>,
}

fn walk(versions: [&Version; 3], values: [NodeId; 3], found: &mut [Found; 3], depth: usize) {
    let [base, ours, theirs] = versions;
    let [old, our_value, their_value] = values;
    let nodes = [
        base.tree.node(old),
        ours.tree.node(our_value),
        theirs.tree.node(their_value),
    ];
    let kind = nodes[0].kind;
    if depth > DEEPEST || nodes.iter().any(|node| node.kind != kind || node.style != Style::Block) {
        return;
    }
    let entries = [base.entries(old), ours.entries(our_value), theirs.entries(their_value)];
    if let [Some(base), Some(ours), Some(theirs)] = &entries {
        let [ours, theirs] = [ours, theirs].map(|entries| {
            let entries = entries.iter().map(|entry| (&entry.name, entry.value));
            entries.collect::<HashMap<_, _>>()
        });
        let same = base.iter().filter_map(|entry| {
            let (ours, theirs) = (ours.get(&entry.name)?, theirs.get(&entry.name)?);
            Some([entry.value, *ours, *theirs])
        });
        let same: Vec<_> = same.collect();
        same.into_iter()
            .for_each(|values| walk(versions, values, found, depth + 1));
        return;
    }
    if kind != Kind::List {
        return;
    }
    let Some((lists, [base, ours, theirs])) = best(versions, values) else {
        return;
    };
    for (own, (name, _)) in lists[0].iter().zip(&base) {
        let same = |names: &Names, items: &[NodeId]| {
            let is_same = |(other, is_replaced): &(Name, bool)| other == name && !is_replaced;
            items.get(names.iter().position(is_same)?).copied()
        };
        if let (Some(ours), Some(theirs)) = (same(&ours, &lists[1]), same(&theirs, &lists[2])) {
            walk(versions, [*own, ours, theirs], found, depth + 1);
        }
    }
    // the item of the base is one piece too, if one side has another one there
    let is_replaced = |name: &Name| {
        [&ours, &theirs]
            .into_iter()
            .flatten()
            .any(|(other, is_replaced)| *is_replaced && other == name)
    };
    let base: Names = base
        .into_iter()
        .map(|(name, _)| (name.clone(), is_replaced(&name)))
        .collect();
    for (((found, names), items), value) in found.iter_mut().zip([base, ours, theirs]).zip(&lists).zip(values) {
        let replaced = items.iter().zip(&names).filter(|(_, (_, is_replaced))| *is_replaced);
        found.replaced.extend(replaced.map(|(item, _)| *item));
        let names = names.into_iter().map(|(name, _)| name);
        found.items.insert(value, names.collect());
    }
}

/// The items of three lists with their names. The first way to know them that leaves no conflict counts, or the first one at all.
fn best(versions: [&Version; 3], lists: [NodeId; 3]) -> Option<([Vec<NodeId>; 3], [Names; 3])> {
    let [base, ours, theirs] = versions;
    let [old, one, two] = lists;
    let mut first = None;
    for fields in &FIELDS {
        let items = [
            Item::all(base, old, fields),
            Item::all(ours, one, fields),
            Item::all(theirs, two, fields),
        ];
        for find in [by_place, by_content] {
            let Some(names) = find(&items) else { continue };
            let has_conflict = has_conflict(&items, &names);
            let nodes = items
                .each_ref()
                .map(|items| items.iter().map(|item| item.node).collect());
            if !has_conflict {
                return Some((nodes, names));
            }
            first = first.or(Some((nodes, names)));
        }
    }
    first
}

/// True if both sides changed which items there are, or if they changed an item that is another one on one side.
fn has_conflict([base, ours, theirs]: &[Vec<Item>; 3], [old, one, two]: &[Names; 3]) -> bool {
    let is_same = |one: &Names, two: &Names| one.iter().map(|(name, _)| name).eq(two.iter().map(|(name, _)| name));
    if !is_same(one, old) || !is_same(two, old) {
        return !is_same(one, old) && !is_same(two, old) && !is_same(one, two);
    }
    let texts = base.iter().zip(ours).zip(theirs);
    texts
        .zip(one.iter().zip(two))
        .any(|(((base, one), two), (first, second))| {
            (first.1 || second.1) && one.text != base.text && two.text != base.text && one.text != two.text
        })
}

struct Item<'a> {
    node: NodeId,
    /// The field that says what it is, and its value without a version.
    about: (String, String),
    text: &'a str,
}

/// The name of each item, and if it is another one than the base has there.
type Names = Vec<(Name<'static>, bool)>;

impl<'a> Item<'a> {
    fn all(version: &Version<'a>, list: NodeId, fields: &[&str]) -> Vec<Item<'a>> {
        let tree = &version.tree;
        let item = |node: NodeId| {
            let text = tree.raw(tree.node(node).span).trim_end();
            let is_single = |id: NodeId| tree.node(id).kind == Kind::Scalar;
            let entries: Vec<_> = tree
                .entries(node)
                .filter(|(key, value)| is_single(*key) && is_single(*value))
                .collect();
            let field = |wanted: &str| entries.iter().find(|(key, _)| tree.value(*key) == wanted);
            let first = || {
                let (key, _) = tree.entries(node).next()?;
                entries.first().filter(|(first, _)| *first == key)
            };
            let known = fields.iter().find_map(|name| field(name)).or_else(first);
            let about = known.map(|(key, value)| {
                let (key, value) = (tree.value(*key), tree.value(*value));
                let value = if key == "uses" { without_version(&value) } else { &value };
                (key.to_string(), value.to_string())
            });
            Item {
                node,
                about: about.unwrap_or_else(|| (String::new(), text.into())),
                text,
            }
        };
        tree.children(list).map(item).collect()
    }
}

/// `actions/checkout` for `actions/checkout@v4`.
fn without_version(action: &str) -> &str {
    action.split_once('@').map_or(action, |(name, _)| name)
}

/// Each item has the number that it has in the base. `None` if an item could have been moved, added or taken out.
fn by_place(lists: &[Vec<Item>; 3]) -> Option<[Names; 3]> {
    let [base, ours, theirs] = lists;
    if base.is_empty() || base.len() != ours.len() || base.len() != theirs.len() {
        return None;
    }
    let mut old: HashMap<_, Vec<usize>> = HashMap::new();
    for (number, item) in base.iter().enumerate() {
        old.entry(&item.about).or_default().push(number);
    }
    let names = |side: &[Item]| -> Option<Names> {
        let kept: HashSet<_> = side.iter().map(|item| &item.about).collect();
        let is_replaced = |(one, two): (&Item, &Item)| {
            let is_other = one.about != two.about;
            let is_clear = !is_other || !old.contains_key(&two.about) && !kept.contains(&one.about);
            is_clear.then_some(is_other)
        };
        // of several items about the same only one can have changed, and nobody can tell equal ones apart
        let is_changed =
            |number: &&usize| base.get(**number).map(|item| item.text) != side.get(**number).map(|item| item.text);
        let are_different = |items: &[Item], numbers: &[usize]| {
            let texts: HashSet<_> = numbers
                .iter()
                .map(|number| items.get(*number).map(|item| item.text))
                .collect();
            texts.len() == numbers.len()
        };
        let is_clear = |numbers: &Vec<usize>| match numbers.iter().filter(is_changed).count() {
            0 => true,
            1 => are_different(base, numbers) && are_different(side, numbers),
            _ => numbers.len() == 1,
        };
        let flags: Vec<_> = base.iter().zip(side).map(is_replaced).collect::<Option<_>>()?;
        old.values().all(is_clear).then(|| {
            let flags = flags.into_iter().enumerate();
            flags.map(|(number, flag)| (Name::Number(number), flag)).collect()
        })
    };
    let (our_names, their_names) = (names(ours)?, names(theirs)?);
    // the same new item at two places would be there twice
    let new = |side: &[Item], names: &Names| -> HashMap<(String, String), usize> {
        let new = side.iter().zip(names).enumerate().filter(|(_, (_, (_, flag)))| *flag);
        new.map(|(number, (item, _))| (item.about.clone(), number)).collect()
    };
    let (our_new, their_new) = (new(ours, &our_names), new(theirs, &their_names));
    let is_at_same_place = |(about, number): (&_, &usize)| their_new.get(about).is_none_or(|other| other == number);
    let own = (0..base.len()).map(|number| (Name::Number(number), false)).collect();
    our_new
        .iter()
        .all(is_at_same_place)
        .then_some([own, our_names, their_names])
}

/// Each item has the number of the one in the base that is about the same. `None` if two items of a list are about the same.
fn by_content(lists: &[Vec<Item>; 3]) -> Option<[Names; 3]> {
    let is_clear = |items: &Vec<Item>| {
        let different: HashSet<_> = items.iter().map(|item| &item.about).collect();
        !items.is_empty() && different.len() == items.len()
    };
    let [base, ..] = lists;
    if !lists.iter().all(is_clear) {
        return None;
    }
    let old: HashMap<_, _> = base
        .iter()
        .enumerate()
        .map(|(number, item)| (&item.about, number))
        .collect();
    let name = |item: &Item| {
        let (key, value) = &item.about;
        let new = || Name::New {
            key: key.clone(),
            value: value.clone(),
        };
        (
            old.get(&item.about).map_or_else(new, |number| Name::Number(*number)),
            false,
        )
    };
    Some(lists.each_ref().map(|items| items.iter().map(name).collect()))
}
