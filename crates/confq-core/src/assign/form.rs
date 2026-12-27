//! Decides how a new value is written, so that it looks like the entries beside it.

use super::meaning::GivenAs;
use crate::change::apply;
use crate::editor::is_text;
use crate::entries::Places;
use crate::lines::{line_start_of_text, skip_blanks, slice, spaces, with_breaks};
use crate::path::Path;
use crate::put::edit;
use crate::reader::Meaning;
use crate::tree::{Kind, NodeId, Style, Tree};
use crate::write::{Braces, Words, double_quoted, in_braces, in_lines, is_json, literal, parse_plain, single_quoted};
use std::collections::{BTreeMap, HashSet};
use std::mem::discriminant;
use std::rc::Rc;

/// Where a new value comes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Beside {
    /// The map or the list, `None` for a whole document.
    pub(crate) around: Option<NodeId>,
    /// What is there now, `None` for a new entry.
    pub(crate) old: Option<NodeId>,
    /// True if new maps come between this one and the value, so that it has no neighbours yet.
    pub(crate) is_deeper: bool,
    /// True if this is the place that somebody named, and not one inside of its value.
    pub(crate) is_target: bool,
}

impl Beside {
    pub(crate) fn of(places: &Places, old: NodeId) -> Beside {
        Beside {
            around: places.tree.parent(old),
            old: Some(old),
            is_deeper: false,
            is_target: false,
        }
    }

    pub(crate) fn target(places: &Places, old: NodeId) -> Beside {
        Beside {
            is_target: true,
            ..Beside::of(places, old)
        }
    }

    pub(crate) fn new_in(around: NodeId) -> Beside {
        Beside {
            around: Some(around),
            old: None,
            is_deeper: false,
            is_target: false,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum NewText {
    /// The text itself, which gets the quotes of the old one.
    Text(String),
    /// As it stands in the file.
    Written(String),
}

/// What the text of a new value has to be in the file.
pub(crate) fn text_of(places: &Places, beside: Beside, (new, id): (&Tree, NodeId), given: GivenAs) -> Option<NewText> {
    let node = new.node(id);
    let braces = Braces::of(places, beside.around);
    if node.kind == Kind::Scalar && new.is_tagged(id, "str") && node.tag.is_none() && node.anchor.is_none() {
        return Some(word(places, beside, (new, id), given, braces));
    }
    let raw = || slice(new.text(), node.outer().start as usize, node.span.end as usize).to_string();
    if !node.is_collection() {
        let written = match braces {
            _ if raw().is_empty() => "null".into(),
            Braces::Json | Braces::JsonInYaml => in_braces(new, id, braces)?,
            _ => raw(),
        };
        return Some(NewText::Written(written));
    }
    if node.first.is_none() || braces != Braces::Yaml {
        let written = in_braces(new, id, braces)?;
        let document = beside.around.map(|around| places.node(around).document as usize);
        let form = document.map(|document| places.json_form(document));
        let form = form.filter(|_| braces.is_json() && node.first.is_some());
        let form = form.filter(|form| {
            let beside = has_lines_beside(places, beside, node.kind, false);
            beside.unwrap_or_else(|| form.has_lines(node.kind))
        });
        let written = form.map_or(written.clone(), |form| form.spread(&written));
        return Some(NewText::Written(with_breaks(&written, places.newline)));
    }
    let is_typed = !given.is_data();
    let written = if is_typed && node.style == Style::Block {
        // the first line needs the indentation of the others
        let start = node.outer().start as usize;
        let column = start - line_start_of_text(new.text(), start);
        spaces(column) + &raw()
    } else {
        let is_in_brackets = beside.around.is_some_and(|around| places.is_flow(around));
        let is_block = has_lines_beside(places, beside, node.kind, is_typed).unwrap_or(!is_typed) && !is_in_brackets;
        let words = if is_typed { Words::AsTyped } else { Words::Chosen };
        let in_lines = is_block.then(|| in_lines(new, id, words)).flatten();
        in_lines.or_else(|| if is_typed { Some(raw()) } else { in_one_line(new, id) })?
    };
    let written = if given == GivenAs::Typed {
        with_clear_words(&written)
    } else {
        written
    };
    Some(NewText::Written(with_breaks(&written, places.newline)))
}

/// In brackets, without the quotes that only JSON needs.
fn in_one_line(new: &Tree, id: NodeId) -> Option<String> {
    let lines = in_lines(new, id, Words::Chosen);
    let short = lines.and_then(|lines| {
        let tree = parse_plain(&lines);
        in_braces(&tree, tree.first_root()?, Braces::Yaml)
    });
    short.or_else(|| in_braces(new, id, Braces::Yaml))
}

fn word(places: &Places, beside: Beside, (new, id): (&Tree, NodeId), given: GivenAs, braces: Braces) -> NewText {
    let (node, text) = (new.node(id), new.value(id));
    let raw = new.raw(node.span);
    let is_one_line = !raw.contains(['\n', '\r']);
    if braces.is_json() || given.is_data() && beside.old.is_some_and(|old| is_text(places, old)) {
        return NewText::Text(text.into_owned());
    }
    let is_typed = !given.is_data();
    let is_folded = matches!(node.style, Style::Literal | Style::Folded);
    if given == GivenAs::Yaml && node.is_plain() && is_one_line || is_typed && !is_one_line && !is_folded {
        return NewText::Written(raw.into());
    }
    let is_in_brackets = beside.around.is_some_and(|around| places.is_flow(around));
    if is_folded && !is_in_brackets {
        let has_number = raw
            .lines()
            .next()
            .is_some_and(|header| header.contains(|sign: char| sign.is_ascii_digit()));
        return NewText::Written(if has_number { literal(&text) } else { raw.into() });
    }
    // without its tag, YAML that somebody typed says that the tag has to go
    let keeps_tag = |old: NodeId| given != GivenAs::Yaml || places.node(old).tag.is_none();
    if beside.old.is_some_and(|old| is_text(places, old) && keeps_tag(old)) {
        return NewText::Text(text.into_owned());
    }
    let is_quoted = matches!(node.style, Style::Single | Style::Double);
    let follows = is_one_line && !(is_typed && is_quoted);
    if let Some(quoted) = quotes_beside(places, beside, &text).filter(|_| follows) {
        return NewText::Written(quoted);
    }
    if is_typed && is_one_line && (is_quoted || means_the_same_beside(places, beside, new, id)) {
        return NewText::Written(raw.into());
    }
    NewText::Text(text.into_owned())
}

/// The text in the quotes that all single values beside it have.
pub(crate) fn quotes_beside(places: &Places, beside: Beside, text: &str) -> Option<String> {
    match Neighbours::of(places, beside).quotes? {
        Style::Single if !text.contains(['\n', '\r']) => Some(single_quoted(text)),
        Style::Double => Some(double_quoted(text)),
        _ => None,
    }
}

/// True for a word that no program reads as something else, and for one such as `no` in place of `yes` or beside it.
fn means_the_same_beside(places: &Places, beside: Beside, new: &Tree, id: NodeId) -> bool {
    let reading = new.reading(id);
    if !is_unclear(reading.yaml11, reading.yaml12) {
        return true;
    }
    let is_alike = |other: Meaning| discriminant(&other) == discriminant(&reading.yaml11);
    match beside.old.filter(|old| !places.is_absent(*old)) {
        Some(old) => places.node(old).is_plain() && is_alike(places.tree.reading(old).yaml11),
        None => Neighbours::of(places, beside).unclear.iter().copied().any(is_alike),
    }
}

/// True for a text such as `no` or `22:22`, which programs with YAML 1.1 read as something else. A date is meant as one.
pub(crate) fn is_unclear(yaml11: Meaning, yaml12: Meaning) -> bool {
    yaml12 == Meaning::Text && !matches!(yaml11, Meaning::Text | Meaning::Date)
}

/// Quotes around each unclear word of a typed value. A key stays as it is.
fn with_clear_words(value: &str) -> String {
    let tree = parse_plain(value);
    let Some(root) = tree.first_root() else {
        return value.into();
    };
    let mut keys = HashSet::new();
    let mut edits = Vec::new();
    for id in tree.below(root) {
        keys.extend(tree.entries(id).map(|(key, _)| key));
        let (node, reading) = (tree.node(id), tree.reading(id));
        if node.is_plain() && node.tag.is_none() && !keys.contains(&id) && is_unclear(reading.yaml11, reading.yaml12) {
            let quoted = double_quoted(&tree.value(id));
            edits.push(edit(node.span.start as usize, node.span.end as usize, quoted));
        }
    }
    apply(value, &edits).unwrap_or_else(|_| value.into())
}

fn is_filled(places: &Places, id: NodeId, kind: Kind) -> bool {
    let node = places.node(id);
    node.kind == kind && node.first.is_some() && !node.has_action
}

fn has_lines(places: &Places, id: NodeId) -> bool {
    places.tree.raw(places.node(id).span).contains(['\n', '\r'])
}

/// What the entries of a map or a list look like, each one by its index.
#[derive(Clone, Debug, Default)]
pub(crate) struct Looks {
    /// The single values in single quotes, in double quotes, and all others.
    styles: [usize; 3],
    /// What programs with YAML 1.1 make of words such as `no`. A few are enough.
    unclear: BTreeMap<usize, Meaning>,
    /// Maps and lists with something in them, and whether they have lines of their own.
    filled: [BTreeMap<usize, bool>; 2],
}

/// What one of them looks like.
#[derive(Clone, Copy, Debug)]
enum Look {
    Single(Style, Option<Meaning>),
    Filled(Kind, bool),
    Empty,
}

impl Look {
    fn of(places: &Places, id: NodeId) -> Look {
        let node = places.node(id);
        if node.kind != Kind::Scalar {
            let is_filled = is_filled(places, id, node.kind);
            return if is_filled {
                Look::Filled(node.kind, has_own_lines(places, id))
            } else {
                Look::Empty
            };
        }
        let is_quoted = matches!(node.style, Style::Single | Style::Double) && node.tag.is_none();
        let reading = places.tree.reading(id);
        let is_unclear = is_unclear(reading.yaml11, reading.yaml12);
        Look::Single(
            if is_quoted { node.style } else { Style::Plain },
            is_unclear.then_some(reading.yaml11),
        )
    }
}

fn number_of_style(style: Style) -> usize {
    match style {
        Style::Single => 0,
        Style::Double => 1,
        _ => 2,
    }
}

impl Looks {
    pub(crate) fn of(places: &Places, around: NodeId) -> Looks {
        let mut found = Looks::default();
        for entry in places.entries(around).iter() {
            found.add(entry.index, Look::of(places, entry.value));
        }
        found
    }

    fn add(&mut self, index: usize, look: Look) {
        match look {
            Look::Single(style, meaning) => {
                if let Some(count) = self.styles.get_mut(number_of_style(style)) {
                    *count += 1;
                }
                let is_same = |known: &&Meaning| Some(discriminant(*known)) == meaning.as_ref().map(discriminant);
                // one of the two can be the value that goes
                if self.unclear.values().filter(is_same).count() < 2 {
                    self.unclear.extend(meaning.map(|meaning| (index, meaning)));
                }
            }
            Look::Filled(kind, has_lines) => {
                if let Some(filled) = self.filled.get_mut(number_of(kind)) {
                    filled.insert(index, has_lines);
                }
            }
            Look::Empty => {}
        }
    }

    fn take_away(&mut self, index: usize, look: Look) {
        if let Look::Single(style, _) = look
            && let Some(count) = self.styles.get_mut(number_of_style(style))
        {
            *count = count.saturating_sub(1);
        }
        self.unclear.remove(&index);
        for filled in &mut self.filled {
            filled.remove(&index);
        }
    }

    /// For several changes at once: the next one has the neighbours that the ones before it make.
    pub(crate) fn follow(&mut self, places: &Places, old: Option<NodeId>, new: Option<(usize, &Places)>) {
        let entry = old.and_then(|old| places.entry_of(old));
        if let Some(entry) = entry {
            self.take_away(entry.index, Look::of(places, entry.value));
        }
        if let Some((index, value)) = new
            && let Some(root) = value.tree.first_root()
        {
            self.add(index, Look::of(value, root));
        }
    }
}

fn has_own_lines(places: &Places, id: NodeId) -> bool {
    if places.is_flow(id) && is_json(places) {
        has_lines(places, id)
    } else {
        places.is_block_collection(id)
    }
}

/// What the entries beside a new value look like.
#[derive(Clone, Debug, Default)]
pub(crate) struct Neighbours {
    /// All of them are texts in these quotes.
    quotes: Option<Style>,
    /// What programs with YAML 1.1 make of words such as `no`.
    unclear: Vec<Meaning>,
    last: [Option<bool>; 2],
}

fn number_of(kind: Kind) -> usize {
    usize::from(kind == Kind::List)
}

impl Neighbours {
    pub(crate) fn new(places: &Places, beside: Beside) -> Neighbours {
        let Some(around) = beside.around.filter(|_| !beside.is_deeper) else {
            return Neighbours::default();
        };
        let looks = places.looks(around);
        let own = beside.old.and_then(|old| places.entry_of(old)).map(|entry| entry.index);
        let mut styles = looks.styles;
        if let Some(Look::Single(style, _)) = beside.old.map(|old| Look::of(places, old))
            && let Some(count) = styles.get_mut(number_of_style(style))
        {
            *count = count.saturating_sub(1);
        }
        let is_other = |index: &usize| Some(*index) != own;
        let last = |filled: &BTreeMap<usize, bool>| {
            let mut others = filled.iter().rev().filter(|(index, _)| is_other(index));
            others.next().map(|(_, has_lines)| *has_lines)
        };
        let [maps, lists] = &looks.filled;
        let unclear = looks.unclear.iter().filter(|(index, _)| is_other(index));
        Neighbours {
            quotes: match styles {
                [count, 0, 0] if count > 0 => Some(Style::Single),
                [0, count, 0] if count > 0 => Some(Style::Double),
                _ => None,
            },
            unclear: unclear.map(|(_, meaning)| *meaning).collect(),
            last: [last(maps), last(lists)],
        }
    }

    /// Before the first change of a call. A piece of the text does not show all of them.
    pub(crate) fn of_target(places: &Places, document: usize, path: &Path) -> Neighbours {
        let beside = match places.tree.find(document, path) {
            Ok(found) => Some(Beside::of(places, found.value)),
            Err(_) => {
                let around = path
                    .split_last()
                    .and_then(|(around, _)| places.tree.find(document, &around).ok());
                around.map(|found| Beside::new_in(found.value))
            }
        };
        beside.map(|beside| Neighbours::new(places, beside)).unwrap_or_default()
    }

    fn of(places: &Places, beside: Beside) -> Rc<Neighbours> {
        let kept = places.neighbours.as_ref().filter(|_| beside.is_target);
        kept.map_or_else(|| Rc::new(Neighbours::new(places, beside)), Rc::clone)
    }

    fn last(&self, kind: Kind) -> Option<bool> {
        self.last.get(number_of(kind)).copied().flatten()
    }
}

/// True if the values beside the new one have a line for each entry. `None` without such a value.
fn has_lines_beside(places: &Places, beside: Beside, kind: Kind, is_typed: bool) -> Option<bool> {
    let is_filled = |old: &NodeId| places.node(*old).first.is_some() && (!is_typed || places.node(*old).kind == kind);
    let old = beside.old.filter(is_filled);
    old.map(|id| has_own_lines(places, id))
        .or_else(|| Neighbours::of(places, beside).last(kind))
}

/// How a JSON file writes maps and lists.
#[derive(Clone, Debug, Default)]
pub(crate) struct JsonForm {
    step: String,
    /// Whether the first map and the first list inside of the document have lines of their own.
    first: [Option<bool>; 2],
    /// False if a list of single values stays on one line.
    has_long_lists: bool,
}

impl JsonForm {
    pub(crate) fn of(places: &Places, document: usize) -> JsonForm {
        let tree = places.tree;
        let Some(root) = places.root(document).filter(|_| is_json(places)) else {
            return JsonForm::default();
        };
        let blanks = |at: usize| {
            let line = places.line_start(at);
            slice(places.text, line, skip_blanks(places.text, line))
        };
        let first = places.entries(root).first().map(|entry| blanks(entry.start));
        let step = first.and_then(|first| first.strip_prefix(blanks(places.start(root))));
        let has_words = |id: NodeId| tree.children(id).all(|item| !places.node(item).is_collection());
        let mut form = JsonForm {
            step: step.filter(|step| !step.is_empty()).unwrap_or("  ").into(),
            first: [None; 2],
            has_long_lists: true,
        };
        for id in tree.below(root).filter(|id| *id != root) {
            let kind = places.node(id).kind;
            if !is_filled(places, id, kind) {
                continue;
            }
            let has_lines = has_lines(places, id);
            form.has_long_lists &= has_lines || kind != Kind::List || !has_words(id);
            if let Some(first) = form.first.get_mut(number_of(kind)) {
                first.get_or_insert(has_lines);
            }
        }
        form
    }

    fn has_lines(&self, kind: Kind) -> bool {
        self.first.get(number_of(kind)).copied().flatten() == Some(true)
    }
}

impl JsonForm {
    /// Gives each entry of JSON on one line a line of its own.
    fn spread(&self, json: &str) -> String {
        let mut written = String::new();
        // for each open bracket, whether its entries have lines
        let mut open: Vec<bool> = Vec::new();
        let (mut is_in_text, mut is_escaped) = (false, false);
        let mut rest = json;
        while let Some(sign) = rest.chars().next() {
            let behind = rest.get(sign.len_utf8()..).unwrap_or_default();
            rest = behind;
            if is_in_text {
                written.push(sign);
                is_in_text = is_escaped || sign != '"';
                is_escaped = !is_escaped && sign == '\\';
                continue;
            }
            let line = |depth: usize| format!("\n{}", self.step.repeat(depth));
            match sign {
                '{' | '[' => {
                    written.push(sign);
                    let end = behind.find(['{', '[', ']', '}']);
                    let is_flat = end
                        .and_then(|end| behind.get(end..))
                        .is_some_and(|end| end.starts_with(']'));
                    let is_empty = behind.starts_with(['}', ']']);
                    let has_lines = !is_empty && !(sign == '[' && is_flat && !self.has_long_lists);
                    open.push(has_lines);
                    if has_lines {
                        written.push_str(&line(open.len()));
                    }
                }
                '}' | ']' => {
                    if open.pop() == Some(true) {
                        written.push_str(&line(open.len()));
                    }
                    written.push(sign);
                }
                ',' if open.last() == Some(&true) => {
                    written.push(sign);
                    written.push_str(&line(open.len()));
                    rest = rest.trim_start_matches(' ');
                }
                _ => {
                    is_in_text = sign == '"';
                    written.push(sign);
                }
            }
        }
        written
    }
}
