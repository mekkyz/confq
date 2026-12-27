//! The data of a document outside of an expression, read from JSON.

use super::json::DEEPEST;
use confq_core::{Kind, NodeId, Tree, json, parse_only_json};

/// A number keeps its digits, and a map its order.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Data {
    Null,
    Boolean(bool),
    Number(String),
    Text(String),
    List(Vec<Data>),
    Map(Vec<(String, Data)>),
}

/// How deep the brackets of a JSON text are.
fn levels(text: &str) -> usize {
    let (mut depth, mut most, mut is_in_text, mut is_escaped) = (0usize, 0, false, false);
    for byte in text.bytes() {
        match byte {
            _ if is_escaped => is_escaped = false,
            b'\\' if is_in_text => is_escaped = true,
            b'"' => is_in_text = !is_in_text,
            b'[' | b'{' if !is_in_text => {
                depth += 1;
                most = most.max(depth);
            }
            b']' | b'}' if !is_in_text => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    most
}

impl Data {
    /// `None` for what is no JSON, and for more levels than a result can have.
    pub(crate) fn read(text: &str) -> Option<Data> {
        if levels(text) > DEEPEST + 1 {
            return None;
        }
        let tree = parse_only_json(text);
        let root = tree.documents().first()?.root?;
        tree.problems().is_empty().then(|| Data::of(&tree, root))
    }

    fn of(tree: &Tree, id: NodeId) -> Data {
        match tree.node(id).kind {
            Kind::List => Data::List(tree.children(id).map(|item| Data::of(tree, item)).collect()),
            Kind::Map => {
                let entry = |(key, value)| (tree.value(key).into_owned(), Data::of(tree, value));
                Data::Map(tree.entries(id).map(entry).collect())
            }
            Kind::Scalar | Kind::Alias => {
                let word = tree.value(id).into_owned();
                match word.as_str() {
                    _ if !tree.node(id).is_plain() => Data::Text(word),
                    "null" => Data::Null,
                    "true" => Data::Boolean(true),
                    "false" => Data::Boolean(false),
                    _ => Data::Number(word),
                }
            }
        }
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Data> {
        match self {
            Data::Map(entries) => entries.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Data::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn is_single(&self) -> bool {
        !matches!(self, Data::List(_) | Data::Map(_))
    }

    /// The items or the values.
    pub(crate) fn inside(&self) -> Box<dyn Iterator<Item = &Data> + '_> {
        match self {
            Data::List(items) => Box::new(items.iter()),
            Data::Map(entries) => Box::new(entries.iter().map(|(_, value)| value)),
            _ => Box::new(std::iter::empty()),
        }
    }

    /// On one line and without blanks, as the results of an expression.
    pub(crate) fn to_json(&self) -> String {
        let list = |parts: Vec<String>, open: char, close: char| format!("{open}{}{close}", parts.join(","));
        match self {
            Data::Null => "null".into(),
            Data::Boolean(value) => value.to_string(),
            Data::Number(digits) => digits.clone(),
            Data::Text(text) => json::string(text),
            Data::List(items) => list(items.iter().map(Data::to_json).collect(), '[', ']'),
            Data::Map(entries) => {
                let entry = |(key, value): &(String, Data)| format!("{}:{}", json::string(key), value.to_json());
                list(entries.iter().map(entry).collect(), '{', '}')
            }
        }
    }

    /// The same data. The order of a map and the digits of a number do not count.
    pub(crate) fn is_same(&self, other: &Data) -> bool {
        match (self, other) {
            (Data::Number(one), Data::Number(two)) => {
                one == two || one.parse::<f64>().is_ok_and(|one| two.parse() == Ok(one))
            }
            (Data::List(one), Data::List(two)) => {
                one.len() == two.len() && one.iter().zip(two).all(|(one, two)| one.is_same(two))
            }
            (Data::Map(one), Data::Map(two)) => {
                let names: std::collections::HashMap<_, _> = two.iter().map(|(name, value)| (name, value)).collect();
                let is_there =
                    |(name, value): &(String, Data)| names.get(name).is_some_and(|other| value.is_same(other));
                one.len() == two.len() && one.iter().all(is_there)
            }
            _ => self == other,
        }
    }
}
