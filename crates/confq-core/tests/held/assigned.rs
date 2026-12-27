//! New data for a place writes only what is different: the file has the new data then, and what stays keeps its bytes.

use super::changes::lines_around_stay;
use super::*;
use confq_core::json::string;
use confq_core::reader::Meaning;
use confq_core::{Changed, Editor, Span};
use std::cell::Cell;

/// Which place gets new data, and what is new in it.
const COUNT_OF_NUMBERS: usize = 24;

thread_local! {
    /// How many inputs had a place to change, and how many of those did change.
    static COUNT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Returns how many files had a place to change, and how many of them did change.
pub fn everyday_files(judges: &[Judge], count: usize) -> (usize, usize) {
    let mut numbers = random::Numbers(random::start() + 31);
    for _ in 0..count {
        let mut input: Vec<u8> = (0..COUNT_OF_NUMBERS).map(|_| numbers.below(256) as u8).collect();
        input.extend(random::Maker::new(&mut numbers).file().bytes());
        assigned(judges, &input);
    }
    COUNT.get()
}

/// The data as a program sees it, read here and not by the library.
#[derive(Clone, Debug)]
enum Data {
    Null,
    Boolean(bool),
    Number(f64),
    Text(String),
    List(Vec<Data>),
    /// In any order.
    Map(Vec<(String, Data)>),
}

impl PartialEq for Data {
    fn eq(&self, other: &Data) -> bool {
        match (self, other) {
            (Data::Null, Data::Null) => true,
            (Data::Boolean(one), Data::Boolean(other)) => one == other,
            (Data::Number(one), Data::Number(other)) => one == other || one.is_nan() && other.is_nan(),
            (Data::Text(one), Data::Text(other)) => one == other,
            (Data::List(one), Data::List(other)) => one == other,
            (Data::Map(one), Data::Map(other)) => {
                one.len() == other.len()
                    && one.iter().all(|(key, value)| {
                        let same = other.iter().find(|(name, _)| name == key);
                        same.is_some_and(|(_, other)| value == other)
                    })
            }
            _ => false,
        }
    }
}

impl Data {
    /// `None` for what JSON cannot have, such as a list as a key.
    fn read(tree: &Tree, id: NodeId) -> Option<Data> {
        let id = tree.resolve(id).ok()?;
        let node = tree.node(id);
        if node.has_action {
            return None;
        }
        Some(match node.kind {
            Kind::List => Data::List(
                tree.children(id)
                    .map(|item| Data::read(tree, item))
                    .collect::<Option<_>>()?,
            ),
            Kind::Map => {
                let mut own: Vec<(String, Data)> = Vec::new();
                let mut merged = Vec::new();
                for (key, value) in tree.entries(id) {
                    if tree.is_merge_key(key) {
                        let Data::Map(entries) = Data::read(tree, value)? else {
                            return None;
                        };
                        merged.extend(entries);
                        continue;
                    }
                    let key = tree
                        .resolve(key)
                        .ok()
                        .filter(|key| tree.node(*key).kind == Kind::Scalar)?;
                    let name = tree.value(key).into_owned();
                    if own.iter().any(|(other, _)| *other == name) {
                        return None;
                    }
                    own.push((name, Data::read(tree, value)?));
                }
                for (name, value) in merged {
                    if own.iter().all(|(other, _)| *other != name) {
                        own.push((name, value));
                    }
                }
                Data::Map(own)
            }
            _ => match tree.tag(id).strip_prefix("tag:yaml.org,2002:") {
                Some("null") => Data::Null,
                Some("bool") => Data::Boolean(tree.reading(id).yaml12 == Meaning::Boolean(true)),
                Some("int" | "float") => match tree.reading(id).yaml12 {
                    Meaning::Integer(Some(number)) => Data::Number(number as f64),
                    Meaning::Float(number) if number.is_finite() => Data::Number(number),
                    _ => return None,
                },
                _ => Data::Text(tree.value(id).into_owned()),
            },
        })
    }

    fn json(&self) -> String {
        match self {
            Data::Null => "null".into(),
            Data::Boolean(value) => value.to_string(),
            Data::Number(value) => value.to_string(),
            Data::Text(value) => string(value),
            Data::List(items) => format!("[{}]", items.iter().map(Data::json).collect::<Vec<_>>().join(", ")),
            Data::Map(entries) => {
                let entries = entries
                    .iter()
                    .map(|(key, value)| format!("{}: {}", string(key), value.json()));
                format!("{{{}}}", entries.collect::<Vec<_>>().join(", "))
            }
        }
    }

    fn count(&self) -> usize {
        1 + match self {
            Data::List(items) => items.iter().map(Data::count).sum(),
            Data::Map(entries) => entries.iter().map(|(_, value)| value.count()).sum(),
            _ => 0,
        }
    }

    /// The value with this number, counted from the top.
    fn nth(&mut self, number: usize) -> Option<&mut Data> {
        let Some(mut left) = number.checked_sub(1) else {
            return Some(self);
        };
        let below: Vec<&mut Data> = match self {
            Data::List(items) => items.iter_mut().collect(),
            Data::Map(entries) => entries.iter_mut().map(|(_, value)| value).collect(),
            _ => Vec::new(),
        };
        for one in below {
            let count = one.count();
            if left < count {
                return one.nth(left);
            }
            left -= count;
        }
        None
    }
}

fn new_value(decisions: &mut Decisions) -> Data {
    let text = |text: &str| Data::Text(text.into());
    match decisions.below(10) {
        0 => Data::Null,
        1 => Data::Boolean(decisions.below(2) == 0),
        2 => Data::Number([1.0, 1.1, 0.0, -3.5][decisions.below(4)]),
        3 => Data::List(vec![text("x"), Data::Number(2.0)]),
        4 => Data::Map(vec![
            ("k".into(), text("no")),
            ("m".into(), Data::List(vec![Data::Null])),
        ]),
        5 => Data::Map(vec![("name".into(), text("new")), ("v".into(), Data::Number(1.0))]),
        6 => Data::List(Vec::new()),
        _ => text(decisions.pick(&[
            "new",
            "no",
            "22:22",
            "a: b",
            " #x",
            "",
            "1.10",
            "one\ntwo\n",
            "it's",
            "~",
            "ü",
        ])),
    }
}

/// Changes, adds, takes away or moves something.
fn change(data: &mut Data, decisions: &mut Decisions) {
    let number = decisions.below(data.count().min(256));
    let Some(place) = data.nth(number) else { return };
    let (how, at) = (decisions.below(6), decisions.below(256));
    match (place, how) {
        (Data::List(items), 0 | 1) => items.insert(at % (items.len() + 1), new_value(decisions)),
        (Data::List(items), 2) if items.len() > 1 => drop(items.remove(at % items.len())),
        (Data::List(items), 3 | 4) if items.len() > 1 => {
            let item = items.remove(at % items.len());
            items.insert(decisions.below(items.len() + 1), item);
        }
        (Data::Map(entries), 0..=2) => {
            let name = decisions.pick(&["new", "no", "a b", "1.10", "image"]);
            if entries.iter().all(|(key, _)| key != name) {
                entries.push((name.into(), new_value(decisions)));
            }
        }
        (Data::Map(entries), 3 | 4) if entries.len() > 1 => drop(entries.remove(at % entries.len())),
        (place, _) if number > 0 => *place = new_value(decisions),
        _ => {}
    }
}

/// The text of each entry that is the same in both maps, with the comment behind it.
fn kept<'t>(
    tree: &'t Tree,
    id: NodeId,
    (wanted, path): (&Data, &str),
    goes_on: bool,
    found: &mut Vec<(String, &'t str, Option<&'t str>)>,
) {
    let Data::Map(entries) = wanted else { return };
    if tree.node(id).kind != Kind::Map || tree.entries(id).any(|(key, _)| tree.is_merge_key(key)) {
        return;
    }
    for (key, value) in tree.entries(id) {
        let name = tree.value(key);
        let Some((_, wanted)) = entries.iter().find(|(other, _)| *other == name) else {
            continue;
        };
        let here = format!("{path}/{name}");
        let is_same = Data::read(tree, value).as_ref() == Some(wanted);
        if is_same {
            let end = tree.node(value).span.end;
            let text = tree.raw(Span {
                start: tree.node(key).outer_start,
                end,
            });
            // block text ends below its last line
            let comment = tree
                .comment_behind(end as usize)
                .filter(|_| !text.ends_with(['\n', '\r']));
            found.push((here.clone(), text.trim_end(), comment));
        }
        if goes_on || !is_same {
            kept(tree, value, (wanted, &here), goes_on, found);
        }
    }
}

pub fn assigned(judges: &[Judge], input: &[u8]) {
    let Some((numbers, [text])) = parts::<COUNT_OF_NUMBERS, 1>(input) else {
        return;
    };
    let numbers = numbers.map(|number| number as u8);
    let mut decisions = Decisions(numbers.iter());
    let tree = yaml(text);
    if !tree.problems().is_empty() {
        return;
    }
    let is_filled = |target: &Target| tree.children(target.node).next().is_some();
    let all: Vec<Target> = targets(&tree).into_iter().filter(is_filled).collect();
    let Some(target) = all.get(decisions.below(all.len())) else {
        return;
    };
    let Some(old) = Data::read(&tree, target.node) else {
        return;
    };
    let mut new = old.clone();
    for _ in 0..decisions.below(5) {
        change(&mut new, &mut decisions);
    }
    let json = new.json();
    let what = format!("{} becomes {json} in\n{text:?}", target.path);
    let (tried, done) = COUNT.get();
    COUNT.set((tried + 1, done));
    let Some(changed) = assign(&tree, target, &json, &what) else {
        return;
    };
    COUNT.set((tried + 1, done + 1));
    let what = format!("{what}\nbecame\n{:?}", changed.text);
    if new == old {
        assert_eq!(changed.text, text, "nothing is different, {what}");
        return;
    }
    let after = yaml(&changed.text);
    assert!(after.problems().is_empty(), "{:?}, {what}", after.problems());
    let found = after.find(target.document, &target.path).unwrap().value;
    assert_eq!(Data::read(&after, found).as_ref(), Some(&new), "{what}");
    lines_around_stay(&tree, target.node, &changed.text, &what);
    let mut before = Vec::new();
    kept(&tree, target.node, (&new, ""), false, &mut before);
    let mut now = Vec::new();
    kept(&after, found, (&new, ""), true, &mut now);
    // a map can only be replaced as a whole if << brings a key that has to go
    let has_links = tree
        .below(target.node)
        .any(|id| tree.node(id).kind == Kind::Alias || tree.anchor(id).is_some());
    // a last text without a line break gets another mark behind its | if something comes below it
    let is_open = |entry: &str| !text.ends_with(['\n', '\r']) && text.ends_with(entry);
    for (path, text, comment) in before.iter().filter(|(_, entry, _)| !has_links && !is_open(entry)) {
        let same = now.iter().find(|(other, ..)| other == path);
        assert_eq!(
            same.map(|(_, text, comment)| (*text, *comment)),
            Some((*text, *comment)),
            "{path}, {what}"
        );
    }
    for (number, (judge, old)) in fair(judges, text).into_iter().enumerate() {
        let Some(new) = documents(judge, &changed.text) else {
            panic!("judge {number} cannot read the new text, {what}");
        };
        assert_eq!(old.len(), new.len(), "{what}");
        for (document, (old, new)) in old.iter().zip(&new).enumerate() {
            let at = (document == target.document).then_some(target.place.as_slice());
            changes::same(old, new, at, &what, &mut |_, _| {});
        }
    }
    // the same data again changes nothing
    let after = yaml(&changed.text);
    let again = assign(&after, target, &json, &what).unwrap_or_else(|| panic!("the second time is refused, {what}"));
    assert_eq!(again.text, changed.text, "the second time changes something, {what}");
}

/// `None` if another place needs an anchor that would go.
fn assign(tree: &Tree, target: &Target, json: &str, what: &str) -> Option<Changed> {
    let mut editor = Editor::new(tree).unwrap();
    if let Err(problem) = editor.assign(target.document, &target.path, json) {
        assert_eq!(editor.text(), tree.text(), "a refused step has changed something");
        let is_known = matches!(
            problem.code,
            "lost-anchor" | "other-data" | "through-alias" | "unknown-alias"
        );
        assert!(is_known, "{problem}, {what}");
        return None;
    }
    match editor.finish() {
        Ok(changed) => Some(changed),
        Err(problem) if problem.code == "merge-without-map" => None,
        Err(problem) => panic!("{problem}, {what}"),
    }
}
