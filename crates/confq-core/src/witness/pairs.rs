//! Which items of a list without names belong together, from the data alone.

use super::data::{Data, ItemName, Known, titles};
use std::collections::{HashMap, HashSet};

/// These say what an item is, the first one that it has. A step can get a name on one side, and another one can keep its name.
const FIELDS: [[&str; 10]; 2] = [
    [
        "id", "uses", "run", "name", "key", "path", "alias", "title", "host", "repo",
    ],
    [
        "name", "id", "uses", "run", "key", "path", "alias", "title", "host", "repo",
    ],
];

/// Gives the items of the base, of both sides and of another text their names, in each list where they are clear.
pub(super) fn pair(texts: [&mut Vec<Data>; 4]) {
    let count = texts[0].len();
    // documents that change places belong together by their titles
    let is_other =
        |documents: &&mut Vec<Data>| documents.len() != count || count > 1 && titles(documents) != titles(texts[0]);
    if texts.iter().any(is_other) {
        return;
    }
    let [base, ours, theirs, other] = texts;
    for (((base, ours), theirs), other) in base.iter_mut().zip(ours).zip(theirs).zip(other) {
        walk([base, ours, theirs, other]);
    }
}

fn walk(data: [&mut Data; 4]) {
    if data.iter().all(|data| data.tag().is_none() && data.entries().is_some()) {
        let [base, ours, theirs, other] = data.map(Data::entries_mut);
        let (Some(base), Some(ours), Some(theirs), Some(other)) = (base, ours, theirs, other) else {
            return;
        };
        for (key, ours) in ours {
            let (Some(theirs), Some(other)) = (theirs.get_mut(key), other.get_mut(key)) else {
                continue;
            };
            match base.get_mut(key) {
                Some(base) => walk([base, ours, theirs, other]),
                None => walk_new([ours, theirs, other]),
            }
        }
        return;
    }
    let is_list = |data: &&mut Data| matches!(data, Data::List { tag: None, items, .. } if !items.is_empty());
    if !data.iter().all(is_list) {
        return;
    }
    let names = data.each_ref().map(|data| data.item_names());
    let names = match names {
        [Some(base), Some(ours), Some(theirs), Some(other)] => [base, ours, theirs, other],
        _ => {
            let lists = data.each_ref().map(|data| data.items());
            let mut ways = FIELDS
                .iter()
                .flat_map(|fields| [(by_place as Way, fields), (by_content, fields)]);
            match ways.find_map(|(find, fields)| find(lists, fields)) {
                Some(names) => names,
                None => return,
            }
        }
    };
    let is_piece = names[1] != names[0] && names[2] != names[0] && names[1] != names[2];
    let [Some(base), Some(ours), Some(theirs), Some(other)] = data.map(Data::list_mut) else {
        return;
    };
    if is_piece {
        for known in [base.1, ours.1, theirs.1, other.1] {
            *known = Known::Piece;
        }
        return;
    }
    let [base_names, our_names, their_names, other_names] = &names;
    let places = [our_names, their_names, other_names].map(|names| {
        let numbered = names.iter().enumerate();
        numbered.map(|(place, name)| (name, place)).collect::<HashMap<_, _>>()
    });
    for (name, item) in base_names.iter().zip(base.0) {
        let [Some(one), Some(two), Some(three)] = places.each_ref().map(|places| places.get(name).copied()) else {
            continue;
        };
        if let (Some(one), Some(two), Some(three)) =
            (ours.0.get_mut(one), theirs.0.get_mut(two), other.0.get_mut(three))
        {
            walk([item, one, two, three]);
        }
    }
    for (known, names) in [base.1, ours.1, theirs.1, other.1].into_iter().zip(names) {
        *known = Known::Names(names);
    }
}

/// The same for what both sides added. A list with other items on each side is one piece.
fn walk_new(data: [&mut Data; 3]) {
    let names = data.each_ref().map(|data| data.item_names());
    if data.iter().all(|data| data.tag().is_none() && data.entries().is_some()) {
        if let [Some(ours), Some(theirs), Some(other)] = data.map(Data::entries_mut) {
            for (key, ours) in ours {
                if let (Some(theirs), Some(other)) = (theirs.get_mut(key), other.get_mut(key)) {
                    walk_new([ours, theirs, other]);
                }
            }
        }
    } else if names[0] != names[1] {
        for (_, known) in data.into_iter().filter_map(Data::list_mut) {
            *known = Known::Piece;
        }
    }
}

/// What an item is about. An item that does not say it is only the same as an equal one.
#[derive(PartialEq, Eq, Hash, Debug)]
enum About<'data> {
    Field(&'data str, &'data str),
    Data(&'data Data),
}

/// True if the items of each group are about the same, all of them known by the same fields, such as the same action with another
/// version.
pub(super) fn are_same_items<const COUNT: usize>(groups: &[[&Data; COUNT]]) -> bool {
    FIELDS.iter().any(|fields| {
        groups.iter().all(|group| {
            let mut known = group.iter().map(|item| item.about(fields));
            let first = known.next().flatten();
            first.is_some() && known.all(|about| about == first)
        })
    })
}

type Way = fn([&[Data]; 4], &[&'static str]) -> Option<[Vec<ItemName>; 4]>;

fn about<'data>(item: &'data Data, fields: &[&'static str]) -> About<'data> {
    item.about(fields)
        .map_or(About::Data(item), |(key, value)| About::Field(key, value))
}

/// Each item has the number that it has in the base. `None` if an item could have been moved, added or taken out, or if both sides
/// put different ones in its place.
fn by_place(lists: [&[Data]; 4], fields: &[&'static str]) -> Option<[Vec<ItemName>; 4]> {
    let [base, sides @ .., other] = lists;
    if lists.iter().any(|items| items.len() != base.len()) {
        return None;
    }
    let old: Vec<_> = base.iter().map(|item| about(item, fields)).collect();
    let mut places: HashMap<&About, Vec<usize>> = HashMap::new();
    for (number, about) in old.iter().enumerate() {
        places.entry(about).or_default().push(number);
    }
    // a new item, with its place
    let mut new: HashMap<About, usize> = HashMap::new();
    for side in sides {
        let own: Vec<_> = side.iter().map(|item| about(item, fields)).collect();
        let kept: HashSet<_> = own.iter().collect();
        let is_changed = |number: &&usize| base.get(**number) != side.get(**number);
        // of several items about the same only one can have changed, and nobody can tell equal ones apart
        for numbers in places.values().filter(|numbers| numbers.len() > 1) {
            let count = numbers.iter().filter(is_changed).count();
            let are_different = |items: &[Data]| {
                let different: HashSet<_> = numbers.iter().map(|number| items.get(*number)).collect();
                different.len() == numbers.len()
            };
            if count > 1 || count == 1 && !(are_different(base) && are_different(side)) {
                return None;
            }
        }
        for (one, two) in old.iter().zip(&own) {
            if one != two && (places.contains_key(two) || kept.contains(one)) {
                return None;
            }
        }
        let others = old.iter().zip(own).enumerate().filter(|(_, (one, two))| *one != two);
        for (number, (_, about)) in others {
            if new.insert(about, number).is_some_and(|known| known != number) {
                return None;
            }
        }
    }
    let [ours, theirs] = sides;
    let is_clear = |((base, one), two): ((&Data, &Data), &Data)| {
        let is_same_item = about(base, fields) == about(one, fields) && about(base, fields) == about(two, fields);
        is_same_item || one == base || two == base || one == two
    };
    let numbers = || (0..other.len()).map(ItemName::Number).collect();
    let is_right = base.iter().zip(ours).zip(theirs).all(is_clear);
    is_right.then(|| [numbers(), numbers(), numbers(), numbers()])
}

/// Each item has the number of the one in the base that is about the same. `None` if two items of a list are about the same, or if
/// both sides changed which ones there are.
fn by_content(lists: [&[Data]; 4], fields: &[&'static str]) -> Option<[Vec<ItemName>; 4]> {
    let mut old = HashMap::new();
    for (number, item) in lists[0].iter().enumerate() {
        old.insert(about(item, fields), number);
    }
    let names = lists.map(|items| {
        let different: HashSet<_> = items.iter().map(|item| about(item, fields)).collect();
        let names = items.iter().map(|item| {
            let about = about(item, fields);
            if let Some(number) = old.get(&about) {
                return Some(ItemName::Number(*number));
            }
            match about {
                About::Field(key, value) => Some(ItemName::New {
                    key: key.into(),
                    value: value.into(),
                }),
                About::Data(_) => None,
            }
        });
        let names: Option<Vec<_>> = names.collect();
        names.filter(|_| different.len() == items.len())
    });
    let [Some(base), Some(ours), Some(theirs), Some(other)] = names else {
        return None;
    };
    // both sides changed which items there are
    let is_clear = ours == base || theirs == base || ours == theirs;
    is_clear.then_some([base, ours, theirs, other])
}
