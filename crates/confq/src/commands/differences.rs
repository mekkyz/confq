//! What is different between the data of a document before and after an expression.

use crate::expression::Data;
use confq_core::{Path, Step, json};
use std::collections::{HashMap, HashSet};

/// One change that leads from the old data to the new one.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Difference {
    /// Where it is in the old document. A new item is at the end of its list.
    pub(super) place: Path,
    /// Where it is in the new one, `None` if it is gone.
    pub(super) after: Option<Path>,
    pub(super) what: What,
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum What {
    Set(Data),
    Add(Data),
    Delete,
    /// Items come in the middle of a list or change their order, so all of it is written again.
    NewOrder(Data),
}

impl Difference {
    /// The new data, `None` for a value that goes.
    pub(super) fn data(&self) -> Option<&Data> {
        match &self.what {
            What::Set(data) | What::Add(data) | What::NewOrder(data) => Some(data),
            What::Delete => None,
        }
    }

    pub(super) fn is_new(&self) -> bool {
        matches!(self.what, What::Add(_))
    }
}

/// The differences in the order of the old document, and what is new in a map or a list behind the others of it.
pub(super) fn differences(old: &Data, new: &Data) -> Vec<Difference> {
    let mut found = Vec::new();
    compare(old, new, (&Path::default(), &Path::default()), &mut found);
    found
}

/// The same for equal data. The digits of a number count, and the order of a map does not.
pub(super) fn as_known(data: &Data) -> String {
    match data {
        Data::Number(digits) if is_zero(digits) => "0".into(),
        Data::List(items) => format!("[{}]", items.iter().map(as_known).collect::<Vec<_>>().join(",")),
        Data::Map(entries) => {
            let entry = |(name, value): &(String, Data)| format!("{}:{}", json::string(name), as_known(value));
            let mut entries: Vec<String> = entries.iter().map(entry).collect();
            entries.sort_unstable();
            format!("{{{}}}", entries.join(","))
        }
        _ => data.to_json(),
    }
}

/// A number with other digits is another one here, so that 1.10 becomes 1.1 if somebody asks for it.
fn is_same(old: &Data, new: &Data) -> bool {
    match (old, new) {
        // both languages write it in their own way
        (Data::Number(old), Data::Number(new)) => old == new || [old, new].iter().all(|one| is_zero(one)),
        (Data::Map(old), Data::Map(_)) => {
            let is_there = |(name, value): &(String, Data)| new.get(name).is_some_and(|new| is_same(value, new));
            new.inside().count() == old.len() && old.iter().all(is_there)
        }
        (Data::List(old), Data::List(new)) => {
            old.len() == new.len() && old.iter().zip(new).all(|(old, new)| is_same(old, new))
        }
        _ => old == new,
    }
}

fn is_zero(number: &str) -> bool {
    matches!(number, "0" | "-0")
}

fn compare(old: &Data, new: &Data, (place, after): (&Path, &Path), found: &mut Vec<Difference>) {
    match (old, new) {
        (Data::Map(old), Data::Map(new)) => {
            let new_values: HashMap<_, _> = new.iter().map(|(name, value)| (name, value)).collect();
            for (name, value) in old {
                let step = Step::Key(name.clone());
                let place = place.join(step.clone());
                match new_values.get(name) {
                    Some(new) => compare(value, new, (&place, &after.join(step)), found),
                    None => found.push(Difference {
                        place,
                        after: None,
                        what: What::Delete,
                    }),
                }
            }
            let old_names: HashMap<_, _> = old.iter().map(|(name, _)| (name, ())).collect();
            for (name, value) in new.iter().filter(|(name, _)| !old_names.contains_key(name)) {
                let step = Step::Key(name.clone());
                found.push(Difference {
                    place: place.join(step.clone()),
                    after: Some(after.join(step)),
                    what: What::Add(value.clone()),
                });
            }
        }
        (Data::List(old), Data::List(new)) => compare_lists(old, new, (place, after), found),
        _ if is_same(old, new) => {}
        _ => found.push(Difference {
            place: place.clone(),
            after: Some(after.clone()),
            what: What::Set(new.clone()),
        }),
    }
}

/// An old item with its new one, or one of them alone.
type Pair = (Option<usize>, Option<usize>);

fn compare_lists(old: &[Data], new: &[Data], (place, after): (&Path, &Path), found: &mut Vec<Difference>) {
    let is_number = |data: &Data| matches!(data, Data::Number(_));
    let has_only_numbers = old.len() == new.len() && old.iter().chain(new).all(is_number);
    let mut pairs = pairs(old, new);
    if has_only_numbers && !is_other_order(old, new) {
        // [1, 2] and [2, 3] have more likely grown by one than lost the first item
        pairs = (0..old.len()).map(|number| (Some(number), Some(number))).collect();
    }
    let last_old = pairs.iter().rposition(|(old, _)| old.is_some());
    let is_new_in_middle = pairs
        .iter()
        .enumerate()
        .any(|(number, (old, _))| old.is_none() && last_old.is_some_and(|last| number < last));
    if is_new_in_middle || goes_and_comes(old, new, &pairs) {
        found.push(Difference {
            place: place.clone(),
            after: Some(after.clone()),
            what: What::NewOrder(Data::List(new.to_vec())),
        });
        return;
    }
    for pair in pairs {
        match pair {
            (Some(one), Some(two)) => {
                let (Some(old), Some(new)) = (old.get(one), new.get(two)) else {
                    continue;
                };
                let places = (&place.join(Step::Index(one)), &after.join(Step::Index(two)));
                compare(old, new, places, found);
            }
            (Some(one), None) => found.push(Difference {
                place: place.join(Step::Index(one)),
                after: None,
                what: What::Delete,
            }),
            (None, Some(two)) => found.extend(new.get(two).map(|value| Difference {
                place: place.join(Step::NewItem),
                after: Some(after.join(Step::Index(two))),
                what: What::Add(value.clone()),
            })),
            (None, None) => {}
        }
    }
}

/// True if an item goes and the same one, or one with its name, comes at the end.
fn goes_and_comes(old: &[Data], new: &[Data], pairs: &[Pair]) -> bool {
    let come = pairs.iter().filter(|(old, _)| old.is_none());
    let mut come = come.filter_map(|(_, number)| new.get((*number)?)).peekable();
    if come.peek().is_none() {
        return false;
    }
    let come: HashSet<String> = come.flat_map(names).collect();
    let mut go = pairs.iter().filter(|(_, new)| new.is_none());
    go.any(|(number, _)| {
        let item = number.and_then(|number| old.get(number));
        item.is_some_and(|item| names(item).iter().any(|name| come.contains(name)))
    })
}

/// The data of an item, and its name if it has one.
fn names(item: &Data) -> Vec<String> {
    let name = |key: &&str| Some(format!("{key} {}", as_known(item.get(key)?)));
    let name = ["name", "id", "key"].iter().find_map(name);
    [as_known(item)].into_iter().chain(name).collect()
}

/// True for the same numbers at other places.
fn is_other_order(old: &[Data], new: &[Data]) -> bool {
    let sorted = |items: &[Data]| {
        let mut digits: Vec<String> = items.iter().map(Data::to_json).collect();
        digits.sort();
        digits
    };
    old != new && sorted(old) == sorted(new)
}

/// Finds the new item for each old one, with as little change as possible.
fn pairs(old: &[Data], new: &[Data]) -> Vec<Pair> {
    /// For longer lists, only equal items are looked for.
    const MOST: usize = 4_000_000;
    let same_start = old.iter().zip(new).take_while(|(old, new)| is_same(old, new)).count();
    let rest = old.len().min(new.len()) - same_start;
    let from_end = old.iter().rev().zip(new.iter().rev()).take(rest);
    let same_end = from_end.take_while(|(old, new)| is_same(old, new)).count();
    let part = |items: &[Data]| same_start..items.len() - same_end;
    let (old_part, new_part) = (part(old), part(new));
    let mut pairs: Vec<Pair> = (0..same_start).map(|number| (Some(number), Some(number))).collect();
    let items = (
        old.get(old_part.clone()).unwrap_or_default(),
        new.get(new_part.clone()).unwrap_or_default(),
    );
    let inside = if old_part.len().saturating_mul(new_part.len()) > MOST {
        roughly_aligned(items.0, items.1)
    } else {
        aligned(items.0, items.1)
    };
    let inside = inside.into_iter();
    pairs.extend(inside.map(|(one, two)| (one.map(|one| one + old_part.start), two.map(|two| two + new_part.start))));
    pairs.extend((0..same_end).map(|number| (Some(old_part.end + number), Some(new_part.end + number))));
    pairs
}

/// Keeps the items that are the same, and takes the others in their order.
fn roughly_aligned(old: &[Data], new: &[Data]) -> Vec<Pair> {
    let places = |items: &[Data]| {
        let mut places: HashMap<String, Vec<usize>> = HashMap::new();
        for (number, item) in items.iter().enumerate().rev() {
            places.entry(item.to_json()).or_default().push(number);
        }
        places
    };
    // the last number of each list is the next place
    let (mut in_old, mut in_new) = (places(old), places(new));
    let is_later = |places: &mut HashMap<String, Vec<usize>>, item: Option<&Data>, from: usize| {
        let Some(places) = item.and_then(|item| places.get_mut(&item.to_json())) else {
            return false;
        };
        while places.last().is_some_and(|place| *place < from) {
            places.pop();
        }
        !places.is_empty()
    };
    let (mut one, mut two, mut pairs) = (0, 0, Vec::new());
    while one < old.len() && two < new.len() {
        let is_same = old
            .get(one)
            .zip(new.get(two))
            .is_some_and(|(old, new)| is_same(old, new));
        let is_new_later = !is_same && is_later(&mut in_old, new.get(two), one);
        let is_old_later = !is_same && is_later(&mut in_new, old.get(one), two);
        let pair = match (is_new_later, is_old_later) {
            // the old item goes, and the new one waits for its own
            (true, _) => (Some(one), None),
            (false, true) => (None, Some(two)),
            _ => (Some(one), Some(two)),
        };
        one += usize::from(pair.0.is_some());
        two += usize::from(pair.1.is_some());
        pairs.push(pair);
    }
    pairs.extend((one..old.len()).map(|one| (Some(one), None)));
    pairs.extend((two..new.len()).map(|two| (None, Some(two))));
    pairs
}

const COST_OF_ONE_ALONE: u32 = 4;

/// How much is different: nothing for the same, and more than for two items alone if they have nothing in common.
fn cost(old: &Data, new: &Data) -> u32 {
    if is_same(old, new) {
        return 0;
    }
    match (old, new) {
        (Data::Map(entries), Data::Map(_)) => {
            let names = ["name", "id", "key"].into_iter();
            let mut names = names.filter_map(|name| Some((old.get(name)?, new.get(name)?)));
            match names.next() {
                Some((old, new)) if is_same(old, new) => 1,
                Some(_) => 7,
                None if entries
                    .iter()
                    .any(|(name, value)| new.get(name).is_some_and(|new| is_same(value, new))) =>
                {
                    2
                }
                None => 7,
            }
        }
        (Data::List(_), Data::List(_)) => 6,
        _ if old.is_single() && new.is_single() => 7,
        _ => 8,
    }
}

/// The cheapest way from the old items to the new ones.
fn aligned(old: &[Data], new: &[Data]) -> Vec<Pair> {
    let width = new.len() + 1;
    let costs: Vec<Vec<u32>> = old
        .iter()
        .map(|old| new.iter().map(|new| cost(old, new)).collect())
        .collect();
    // the cost of the rest from each place on
    let mut rest = vec![vec![0u32; width]; old.len() + 1];
    let at = |rest: &[Vec<u32>], one: usize, two: usize| rest.get(one).and_then(|row| row.get(two)).copied();
    let cost_of = |one: usize, two: usize| costs.get(one).and_then(|row| row.get(two)).copied();
    let ways = |rest: &[Vec<u32>], one: usize, two: usize| {
        let both = cost_of(one, two).and_then(|cost| Some(cost + at(rest, one + 1, two + 1)?));
        let only_old = at(rest, one + 1, two).map(|cost| cost + COST_OF_ONE_ALONE);
        let only_new = at(rest, one, two + 1).map(|cost| cost + COST_OF_ONE_ALONE);
        [both, only_old, only_new]
    };
    for one in (0..=old.len()).rev() {
        for two in (0..=new.len()).rev() {
            let least = ways(&rest, one, two).into_iter().flatten().min().unwrap_or(0);
            if let Some(place) = rest.get_mut(one).and_then(|row| row.get_mut(two)) {
                *place = least;
            }
        }
    }
    let (mut one, mut two, mut pairs) = (0, 0, Vec::new());
    while one < old.len() || two < new.len() {
        let ways = ways(&rest, one, two);
        let least = ways.iter().flatten().min().copied();
        // an item that goes comes first, so that new ones stay together at the end
        let way = ways.iter().position(|way| way.is_some() && *way == least);
        let pair = match way {
            Some(0) => (Some(one), Some(two)),
            Some(1) => (Some(one), None),
            _ => (None, Some(two)),
        };
        one += usize::from(pair.0.is_some());
        two += usize::from(pair.1.is_some());
        pairs.push(pair);
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(old: &str, new: &str) -> Vec<String> {
        let [old, new] = [old, new].map(|text| Data::read(text).unwrap());
        let one = |difference: &Difference| {
            let after = difference
                .after
                .as_ref()
                .map(|path| format!(" -> {path}"))
                .unwrap_or_default();
            let data = difference.data().map(Data::to_json).unwrap_or_default();
            let what = match difference.what {
                What::Set(_) => "set",
                What::Add(_) => "add",
                What::Delete => "delete",
                What::NewOrder(_) => "order",
            };
            format!("{what} {}{after} {data}", difference.place)
                .trim_end()
                .to_string()
        };
        differences(&old, &new).iter().map(one).collect()
    }

    #[test]
    fn only_what_is_different_is_found() {
        for (old, new, expected) in [
            (r#"{"a": 1, "b": [1, 2]}"#, r#"{"b": [1, 2], "a": 1}"#, vec![]),
            (r#"{"a": 1.10}"#, r#"{"a": 1.1}"#, vec!["set a -> a 1.1"]),
            (r#"{"a": -0}"#, r#"{"a": 0}"#, vec![]),
            (
                r#"{"a": 1, "c": 2}"#,
                r#"{"b": {}, "c": "2"}"#,
                vec!["delete a", "set c -> c \"2\"", "add b -> b {}"],
            ),
            ("[1, 2, 3]", "[1, 9, 3]", vec!["set [1] -> [1] 9"]),
            ("[1, 2, 3]", "[1, 3]", vec!["delete [1]"]),
            (
                r#"["a", "b", "c"]"#,
                r#"["b", "c", "d"]"#,
                vec!["delete [0]", "add [+] -> [2] \"d\""],
            ),
            ("[1, 2]", "[2, 3]", vec!["set [0] -> [0] 2", "set [1] -> [1] 3"]),
            ("[1, 2]", "[1, 2, 3, 4]", vec!["add [+] -> [2] 3", "add [+] -> [3] 4"]),
            ("[1, 2, 3]", "[3, 1, 2]", vec!["order  ->  [3,1,2]"]),
            ("[1, 2]", "[0, 1, 2]", vec!["order  ->  [0,1,2]"]),
            (
                r#"["a", {"b": 1, "c": 2}, "d"]"#,
                r#"["d", "x", {"c": 2, "b": 1}]"#,
                vec![r#"order  ->  ["d","x",{"c":2,"b":1}]"#],
            ),
            (
                r#"["a", "b", "c"]"#,
                r#"["b", "c", "a"]"#,
                vec![r#"order  ->  ["b","c","a"]"#],
            ),
            (
                r#"[{"name": "a", "v": 1}, {"name": "b", "v": 1}, {"name": "c", "v": 1}]"#,
                r#"[{"name": "b", "v": 2}, {"name": "c", "v": 1}]"#,
                vec!["delete [0]", "set [1].v -> [0].v 2"],
            ),
            ("[]", "[1]", vec!["add [+] -> [0] 1"]),
            ("[1]", "[]", vec!["delete [0]"]),
            ("{}", "[]", vec!["set  ->  []"]),
        ] {
            assert_eq!(shown(old, new), expected, "{old} {new}");
        }
    }

    #[test]
    fn long_lists_are_quick() {
        let list = |count: usize| Data::List((0..count).map(|number| Data::Number(number.to_string())).collect());
        let start = std::time::Instant::now();
        assert_eq!(differences(&list(100_000), &list(99_999)).len(), 1);
        let reversed: Vec<Data> = match list(5000) {
            Data::List(items) => items.into_iter().rev().collect(),
            _ => Vec::new(),
        };
        assert!(!differences(&list(5000), &Data::List(reversed)).is_empty());
        let every_second: Vec<Data> = match list(20_000) {
            Data::List(items) => items.into_iter().step_by(2).collect(),
            _ => Vec::new(),
        };
        let found = differences(&list(20_000), &Data::List(every_second));
        assert!(found.len() == 10_000 && found.iter().all(|step| step.what == What::Delete));
        assert!(start.elapsed().as_secs() < 10);
    }
}
