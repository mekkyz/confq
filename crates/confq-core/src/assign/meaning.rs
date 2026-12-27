//! Gives equal data the same number, so that two values are compared at once however large they are.

use crate::editor::ReadAs;
use crate::reader::Meaning;
use crate::tree::{Kind, NodeId, Tree, Visit};
use std::collections::{HashMap, HashSet};

/// Merge keys inside of merged maps can grow without limit.
const MOST_MERGED: usize = 1_000_000;

/// How much of the form of new data counts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GivenAs {
    /// Only the values count, as in JSON from a script: `1.1` is the same as `1.10`.
    Data,
    /// The same, and the keys of a map have an order.
    OrderedData,
    /// Somebody typed it. A number counts as it is written, and an ambiguous word such as `no` is a text.
    Typed,
    /// As typed, and an ambiguous word without quotes is meant like that.
    Yaml,
}

impl GivenAs {
    pub(super) fn is_data(self) -> bool {
        matches!(self, GivenAs::Data | GivenAs::OrderedData)
    }

    pub(crate) fn of(read_as: ReadAs) -> GivenAs {
        match read_as {
            ReadAs::Data => GivenAs::Data,
            ReadAs::OrderedData => GivenAs::OrderedData,
            ReadAs::LikeBefore | ReadAs::Text => GivenAs::Typed,
            ReadAs::Yaml => GivenAs::Yaml,
        }
    }
}

/// What counts when old and new data are compared. The new data decides, because it can say more or less than the file.
#[derive(Clone, Debug)]
pub(super) struct Rules {
    pub(super) given: GivenAs,
    /// The new data has a fraction such as `1.0`, so its writer can tell it from 1.
    has_whole_fractions: bool,
    /// The new data has tags such as `!Ref`. Without any, the ones of the file stay.
    has_tags: bool,
    /// The new data has `<<` itself. Without any, a map in the file has the keys that `<<` brings.
    pub(super) has_merge_keys: bool,
    /// Aliases of the new data that lead to anchors of the file.
    aliases: HashSet<String>,
    /// Anchors that the new data brings.
    anchors: HashSet<String>,
}

impl Rules {
    pub(super) fn of(new: &Tree, root: NodeId, given: GivenAs) -> Rules {
        let below = || new.below(root);
        let is_whole_fraction = |id: NodeId| match new.reading(id).yaml12 {
            Meaning::Float(number) => number.fract() == 0.0 && new.raw(new.node(id).span).contains('.'),
            _ => false,
        };
        let is_open = |id: &NodeId| new.node(*id).kind == Kind::Alias && new.anchors().target(*id).is_none();
        Rules {
            given,
            has_whole_fractions: below().any(is_whole_fraction),
            has_tags: given == GivenAs::Yaml || below().any(|id| new.has_own_tag(id)),
            has_merge_keys: below().any(|id| new.entries(id).any(|(key, _)| new.is_merge_key(key))),
            aliases: below().filter(is_open).map(|id| new.alias(id).to_string()).collect(),
            // the one of the whole value is the old one or a new one, and the caller has looked at it
            anchors: below()
                .filter(|id| *id != root)
                .filter_map(|id| new.anchor(id).map(str::to_string))
                .collect(),
        }
    }
}

/// The data of a value without its style. Maps and lists refer to other meanings by number.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
enum Shape {
    Text(String),
    /// A word that somebody typed without quotes on purpose, although programs do not agree on it.
    Word(String),
    Null,
    Boolean(bool),
    /// As it is written.
    Number(String),
    Integer(i128),
    /// The bits of a fraction.
    Fraction(u64),
    Tagged(String, String),
    Map(Option<String>, Vec<(usize, usize)>),
    List(Option<String>, Vec<usize>),
    Alias(String),
    Anchored(String, usize),
    /// Equal to nothing else, such as an alias inside of its own anchor.
    Own(u32),
}

/// The numbers of all data in both trees.
#[derive(Debug, Default)]
pub(super) struct Meanings {
    known: HashMap<Shape, usize>,
    count_of_own: u32,
}

/// The keys of a map that come from other maps, each with the value there.
type Merged = Vec<(usize, NodeId)>;

/// The meaning of each node of one tree.
#[derive(Debug, Default)]
pub(super) struct Meant {
    numbers: HashMap<NodeId, usize>,
    merged: HashMap<NodeId, Merged>,
    /// Maps with a `<<` that brings no map.
    without_map: HashSet<NodeId>,
}

impl Meant {
    /// `None` for a node that was not looked at.
    pub(super) fn number(&self, id: NodeId) -> Option<usize> {
        self.numbers.get(&id).copied()
    }

    /// True if nobody can say which keys the map has.
    pub(super) fn is_unclear(&self, map: NodeId) -> bool {
        self.without_map.contains(&map)
    }

    /// What `<<` brings to a map, also keys that the map has itself.
    pub(super) fn merged(&self, map: NodeId) -> &[(usize, NodeId)] {
        self.merged.get(&map).map(Vec::as_slice).unwrap_or_default()
    }
}

impl Meanings {
    fn add(&mut self, shape: Shape) -> usize {
        let next = self.known.len();
        *self.known.entry(shape).or_insert(next)
    }

    fn own(&mut self) -> usize {
        self.count_of_own += 1;
        self.add(Shape::Own(self.count_of_own))
    }

    /// Looks at a value and everything below it. `None` if there is too much.
    pub(super) fn read(&mut self, tree: &Tree, root: NodeId, rules: &Rules) -> Option<Meant> {
        let mut meant = Meant::default();
        // an alias can lead out of the value, and its anchor comes before it
        let has_aliases = !tree.anchors().are_unused();
        let first = has_aliases.then(|| tree.documents().get(tree.node(root).document as usize)?.root);
        let first = first.flatten().unwrap_or(root);
        for visit in tree.walk(first) {
            let id = match visit {
                Visit::Enter(id) if tree.node(id).is_collection() => continue,
                Visit::Enter(id) | Visit::Leave(id) => id,
            };
            let mut number = self.number(tree, id, &mut meant, rules)?;
            if let Some(anchor) = tree.anchor(id).filter(|anchor| rules.anchors.contains(*anchor)) {
                number = self.add(Shape::Anchored(anchor.to_string(), number));
            }
            meant.numbers.insert(id, number);
        }
        Some(meant)
    }

    fn number(&mut self, tree: &Tree, id: NodeId, meant: &mut Meant, rules: &Rules) -> Option<usize> {
        let node = tree.node(id);
        let tag = || tree.explicit_tag(id).filter(|_| rules.has_tags && tree.has_own_tag(id));
        Some(match node.kind {
            _ if node.has_action => self.own(),
            Kind::Scalar => {
                let shape = scalar(tree, id, rules);
                self.add(shape)
            }
            Kind::Alias => {
                let name = tree.alias(id);
                let target = tree.anchors().target(id).and_then(|target| meant.number(target));
                match target {
                    _ if rules.aliases.contains(name) => self.add(Shape::Alias(name.to_string())),
                    Some(target) => target,
                    None => self.own(),
                }
            }
            Kind::List => {
                let items = tree.children(id).map(|item| meant.number(item));
                let items: Vec<usize> = items.collect::<Option<_>>()?;
                self.add(Shape::List(tag(), items))
            }
            Kind::Map => {
                let mut merged = Merged::new();
                let mut entries: HashMap<usize, usize> = HashMap::new();
                let mut order = Vec::new();
                for (key, value) in tree.entries(id) {
                    if rules.given.is_data()
                        && let Some(name) = tree.key_name(key)
                    {
                        // JSON has only texts as keys
                        let name = self.add(Shape::Text(name.into_owned()));
                        meant.numbers.insert(key, name);
                    }
                    if !rules.has_merge_keys && tree.is_merge_key(key) {
                        let maps = tree.merged_maps(value);
                        let list = tree.resolve(value).unwrap_or(value);
                        let is_list = tree.node(list).kind == Kind::List;
                        let wanted = if is_list { tree.children(list).count().max(1) } else { 1 };
                        if maps.len() < wanted {
                            meant.without_map.insert(id);
                            return Some(self.own());
                        }
                        for map in maps {
                            let own = tree.entries(map).filter(|(key, _)| !tree.is_merge_key(*key));
                            merged.extend(own.filter_map(|(key, value)| Some((meant.number(key)?, value))));
                            merged.extend_from_slice(meant.merged(map));
                        }
                        if merged.len() > MOST_MERGED {
                            return None;
                        }
                        continue;
                    }
                    let (key, value) = (meant.number(key)?, meant.number(value)?);
                    order.push((key, value));
                    if entries.insert(key, value).is_some() {
                        // nobody knows which of two equal keys counts
                        return Some(self.own());
                    }
                }
                for (key, value) in &merged {
                    let value = meant.number(*value)?;
                    entries.entry(*key).or_insert(value);
                }
                if !merged.is_empty() {
                    meant.merged.insert(id, merged);
                }
                if rules.given != GivenAs::OrderedData {
                    order = entries.into_iter().collect();
                    order.sort_unstable();
                }
                self.add(Shape::Map(tag(), order))
            }
        })
    }
}

fn scalar(tree: &Tree, id: NodeId, rules: &Rules) -> Shape {
    let text = tree.value(id).into_owned();
    if tree.has_own_tag(id) {
        return match tree.explicit_tag(id).filter(|_| rules.has_tags) {
            Some(tag) => Shape::Tagged(tag, text),
            None => Shape::Text(text),
        };
    }
    let is = |name| tree.is_tagged(id, name);
    if is("null") {
        return Shape::Null;
    }
    let reading = tree.reading(id);
    match reading.yaml12 {
        Meaning::Boolean(value) if is("bool") => Shape::Boolean(value),
        Meaning::Integer(_) | Meaning::Float(_) if !rules.given.is_data() => Shape::Number(text),
        Meaning::Integer(Some(number)) => Shape::Integer(number),
        Meaning::Integer(None) => Shape::Number(text),
        Meaning::Float(number) => match whole(number).filter(|_| !rules.has_whole_fractions) {
            Some(whole) => Shape::Integer(whole),
            None => Shape::Fraction(number.to_bits()),
        },
        _ if rules.given == GivenAs::Yaml && reading.yaml11 != Meaning::Text => Shape::Word(text),
        _ => Shape::Text(text),
    }
}

/// The whole number that a fraction such as `1.0` is.
pub(super) fn whole(number: f64) -> Option<i128> {
    // more digits than this are not exact any more
    const LARGEST: f64 = 9_007_199_254_740_992.0;
    #[expect(clippy::cast_possible_truncation, reason = "a whole number of this size fits")]
    (number.fract() == 0.0 && number.abs() <= LARGEST).then_some(number as i128)
}
