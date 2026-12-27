//! Writes a file in another language, with the same data and with the comments that have a place there.
//!
//! The new text is read again, and its data has to be the one of the old file.

use crate::compare::decimal;
use crate::json;
use crate::lines::{is_first_on_line, lines};
use crate::path::{Path, Step};
use crate::problem::{Problem, Result};
use crate::proof::mistake;
use crate::reader::{Meaning, read};
use crate::second_opinion;
use crate::text::{line_start, on_one_line};
use crate::to_json::{JsonWriter, single_value};
use crate::toml::{for_new_file, is_toml_value, parse_toml, written_key};
use crate::tree::{Comment, Kind, NodeId, Style, Tree};
use crate::write::{Spot, double_quoted, is_unsafe, quoted_if_needed};
use crate::{Json, parse, parse_as};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

/// The language of a new file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// YAML that programs with 1.1 and with 1.2 read in the same way.
    Yaml,
    /// JSON without comments.
    Json,
    /// TOML with a header for each table.
    Toml,
}

/// A file in another language.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Converted {
    /// The new text.
    pub text: String,
    /// What the new language cannot hold, one sentence for each kind.
    pub lost: Vec<String>,
}

impl Target {
    /// `yaml`, `json` or `toml`.
    pub fn of_word(word: &str) -> Option<Target> {
        match word {
            "yaml" | "yml" => Some(Target::Yaml),
            "json" => Some(Target::Json),
            "toml" => Some(Target::Toml),
            _ => None,
        }
    }

    /// For a message.
    pub fn name(self) -> &'static str {
        match self {
            Target::Yaml => "YAML",
            Target::Json => "JSON",
            Target::Toml => "TOML",
        }
    }

    fn parse(self, text: &str) -> Tree<'_> {
        match self {
            Target::Yaml => parse(text),
            Target::Json => parse_as(text, Json::Plain),
            Target::Toml => parse_toml(text),
        }
    }
}

/// Deeper values would need too much room for their indentation.
const DEEPEST: usize = 100;
/// So many values can come from aliases, on top of ten for each letter of the file.
const MOST_VALUES: usize = 1 << 20;
const WIDEST: usize = 80;

#[derive(Clone, PartialEq, Debug)]
enum Value {
    Map(Vec<(String, Item)>),
    List(Vec<Item>),
    Text(String),
    /// With the digits of the file, as JSON writes it.
    Number(String),
    /// `inf`, `-inf` or `nan`.
    Endless(&'static str),
    Boolean(bool),
    Null,
    /// A date or a time as TOML writes it.
    Time(String),
}

#[derive(Clone, PartialEq, Debug)]
struct Item {
    value: Value,
    /// The comments above it without their marks. An empty text is an empty line.
    above: Vec<String>,
    beside: Option<String>,
    line: usize,
}

struct Reader<'tree, 'text> {
    tree: &'tree Tree<'text>,
    writer: JsonWriter<'tree>,
    /// Which comments belong to an entry, by its value.
    above: HashMap<NodeId, Vec<Comment>>,
    beside: HashMap<NodeId, Comment>,
    /// Where the entries start, by their values. Empty for a text that is only read to prove it.
    starts: HashMap<NodeId, usize>,
    left: usize,
    lost: Vec<String>,
    named: HashSet<String>,
    /// Only for a file that somebody wrote.
    has_notes: bool,
}

impl Tree<'_> {
    /// The data of this file in another language. Several documents and templates have no such form.
    pub fn convert(&self, target: Target) -> Result<Converted> {
        self.check()?;
        let stop = |code, message: &str, hint: &str| Err(Problem::new(code, message, hint));
        if self.is_template() {
            return stop(
                "template-action",
                "a template has no data before it runs",
                "convert its output",
            );
        }
        if self.is_hcl() {
            let message = "this is HCL, and its expressions have no form in another language";
            return stop("no-form", message, "confq get FILE '' --format json shows it as JSON");
        }
        if self.documents().len() > 1 {
            let message = format!(
                "this file has {} documents, and only one can be converted",
                self.documents().len()
            );
            return Err(Problem::new(
                "several-documents",
                message,
                "take them apart with confq split first",
            ));
        }
        let is_same = match target {
            Target::Yaml => !self.is_json() && !self.is_toml() && !self.is_settings(),
            Target::Json => self.syntax == crate::tree::Syntax::Json && self.comments().next().is_none(),
            Target::Toml => self.is_toml(),
        };
        if is_same {
            return stop("same-language", &format!("this file is {} already", target.name()), "");
        }
        let mut reader = Reader::new(self, true);
        let root = self
            .first_root()
            .ok_or_else(|| Problem::new("no-value", "there is no value in the file", ""))?;
        let bottom = reader.place_comments(root);
        let mut root = reader.item(root, 0)?;
        let mut lost = reader.lost;
        fit(&mut root, target, &Path::default(), &mut lost)?;
        let text = match target {
            Target::Yaml => in_yaml(&root, &bottom),
            Target::Json => in_json(&root.value, 0) + "\n",
            Target::Toml => in_toml(&root, &bottom)?,
        };
        let count = |lines: &[String]| lines.iter().filter(|line| !line.is_empty()).count();
        let before = comment_count(&root) + count(&bottom);
        let kept = prove(&root.value, &text, target)?;
        if before > kept {
            let what = if before == kept + 1 {
                "1 comment".to_string()
            } else {
                format!("{} comments", before - kept)
            };
            let reason = match target {
                Target::Json => "JSON has none",
                _ => "they have no place in brackets",
            };
            lost.push(format!("{what}, because {reason}"));
        }
        Ok(Converted { text, lost })
    }
}

/// Reads the new text again. Returns how many comments it has.
fn prove(expected: &Value, text: &str, target: Target) -> Result<usize> {
    let failed = |message: String| Problem::new("other-data", message, mistake());
    let tree = target.parse(text);
    if let Some(problem) = tree.problems().first() {
        return Err(failed(format!("the new text cannot be read: {}", problem.message)));
    }
    let root = tree
        .first_root()
        .ok_or_else(|| failed("the new text is empty".into()))?;
    let found = Reader::new(&tree, false).item(root, 0)?;
    if !is_same(expected, &found.value) {
        return Err(failed("the new text has other data".into()));
    }
    second_opinion::ask(&tree)?;
    Ok(tree.comments().count())
}

fn is_same(one: &Value, two: &Value) -> bool {
    match (one, two) {
        (Value::Map(one), Value::Map(two)) => {
            let known: HashMap<&str, &Value> = two.iter().map(|(key, item)| (key.as_str(), &item.value)).collect();
            one.len() == two.len()
                && one
                    .iter()
                    .all(|(key, item)| known.get(key.as_str()).is_some_and(|other| is_same(&item.value, other)))
        }
        (Value::List(one), Value::List(two)) => {
            one.len() == two.len() && one.iter().zip(two).all(|(one, two)| is_same(&one.value, &two.value))
        }
        (Value::Number(one), Value::Number(two)) => spelling(one) == spelling(two),
        _ => one == two,
    }
}

/// Equal for `1.10` and `1.1`, but not for `1` and `1.0`.
fn spelling(number: &str) -> String {
    if is_fraction(number) {
        format!("{}f", decimal(number, number.parse().unwrap_or_default()))
    } else {
        let digits = number.trim_start_matches('-');
        if digits == "0" { "0".into() } else { number.into() }
    }
}

fn is_fraction(number: &str) -> bool {
    number.contains(['.', 'e', 'E'])
}

fn comment_count(item: &Item) -> usize {
    let own = item.above.iter().filter(|line| !line.is_empty()).count() + usize::from(item.beside.is_some());
    own + match &item.value {
        Value::Map(entries) => entries.iter().map(|(_, item)| comment_count(item)).sum(),
        Value::List(items) => items.iter().map(comment_count).sum(),
        _ => 0,
    }
}

/// The lines of a comment without its marks.
fn words_of(comment: &str) -> Vec<String> {
    let block = comment.strip_prefix("/*").and_then(|rest| rest.strip_suffix("*/"));
    let Some(block) = block else {
        let words = comment
            .strip_prefix("//")
            .or_else(|| comment.strip_prefix(['#', ';', '!']));
        return vec![format!("#{}", words.unwrap_or(comment).trim_end())];
    };
    let line = |line: &str| line.trim().trim_start_matches('*').trim().to_string();
    let words = block.lines().map(line).filter(|line| !line.is_empty());
    words.map(|line| format!("# {line}")).collect()
}

/// True if the line above this place is empty.
fn has_gap_above(text: &str, at: usize) -> bool {
    let start = line_start(text, at);
    let above = text.get(..start).unwrap_or_default();
    let last = lines(above).last();
    last.is_some_and(|line| line.trim().is_empty())
}

/// The empty line above `[a.b]` belongs in front of `a`, which has no line of its own.
fn without_first_gap(mut value: Value) -> (Value, bool) {
    let first = match &mut value {
        Value::Map(entries) => entries.first_mut().map(|(_, item)| item),
        Value::List(items) => items.first_mut(),
        _ => None,
    };
    let gap = first.filter(|first| first.above.first().is_some_and(String::is_empty));
    let has_gap = gap.map(|first| first.above.remove(0)).is_some();
    (value, has_gap)
}

struct Entry {
    value: NodeId,
    around: Option<usize>,
    start: usize,
    end: usize,
}

impl<'tree, 'text> Reader<'tree, 'text> {
    fn new(tree: &'tree Tree<'text>, has_notes: bool) -> Reader<'tree, 'text> {
        Reader {
            tree,
            writer: JsonWriter::new(tree),
            above: HashMap::new(),
            beside: HashMap::new(),
            left: MOST_VALUES + 10 * tree.text().len(),
            starts: HashMap::new(),
            lost: Vec::new(),
            named: HashSet::new(),
            has_notes,
        }
    }

    /// Gives each comment to an entry. Returns the ones below the last one.
    fn place_comments(&mut self, root: NodeId) -> Vec<String> {
        let tree = self.tree;
        let entries = entries_below(tree, root);
        let line = |at: usize| tree.line(u32::try_from(at).unwrap_or(u32::MAX));
        self.starts = entries.iter().map(|entry| (entry.value, entry.start)).collect();
        let mut on_line: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut ends_on: HashMap<usize, Vec<usize>> = HashMap::new();
        for (number, entry) in entries.iter().enumerate() {
            on_line.entry(line(entry.start)).or_default().push(number);
            ends_on.entry(line(entry.end)).or_default().push(number);
        }
        let mut bottom = Vec::new();
        for comment in tree.comments() {
            let at = comment.span.start as usize;
            // the outer ones of these entries
            let outer = |all: Option<&Vec<usize>>| {
                let is_before = |number: &&usize| entries.get(**number).is_some_and(|entry| entry.start < at);
                let all: BTreeSet<usize> = all.into_iter().flatten().filter(is_before).copied().collect();
                let is_outer = |number: &&usize| {
                    let around = entries.get(**number).and_then(|entry| entry.around);
                    around.is_none_or(|around| !all.contains(&around))
                };
                let mut found = *all.iter().rfind(is_outer)?;
                // in - name: x # c, the comment is about the key and not about the item
                loop {
                    let entry = entries.get(found)?;
                    let mut below = all.iter().rev();
                    let next =
                        below.find(|number| entries.get(**number).is_some_and(|below| below.around == Some(found)));
                    match next.filter(|_| tree.node(entry.value).style == Style::Block) {
                        Some(next) => found = *next,
                        None => return Some(entry),
                    }
                }
            };
            if !comment.has_own_line {
                let here = line(at);
                let entry = outer(on_line.get(&here)).or_else(|| outer(ends_on.get(&here)));
                let is_single = words_of(tree.raw(comment.span)).len() == 1;
                if let Some(entry) = entry.filter(|entry| is_single && !self.beside.contains_key(&entry.value)) {
                    self.beside.insert(entry.value, comment);
                    continue;
                }
            }
            let next = entries.partition_point(|entry| entry.start < at);
            match entries.get(next) {
                Some(entry) => self.above.entry(entry.value).or_default().push(comment),
                None => {
                    if has_gap_above(tree.text(), at) {
                        bottom.push(String::new());
                    }
                    bottom.extend(words_of(tree.raw(comment.span)));
                }
            }
        }
        bottom
    }

    fn item(&mut self, id: NodeId, depth: usize) -> Result<Item> {
        let tree = self.tree;
        let place = tree.place_of(id);
        let above = self.above.remove(&id).unwrap_or_default();
        let mut lines = Vec::new();
        for comment in &above {
            if has_gap_above(tree.text(), comment.span.start as usize) {
                lines.push(String::new());
            }
            lines.extend(words_of(tree.raw(comment.span)));
        }
        // written out again, it has no gap of its own
        let has_gap = |start: usize| is_first_on_line(tree.text(), start) && has_gap_above(tree.text(), start);
        if self.starts.remove(&id).is_some_and(has_gap) {
            lines.push(String::new());
        }
        let beside = self.beside.remove(&id);
        let beside = beside.and_then(|comment| words_of(tree.raw(comment.span)).into_iter().next());
        let value = tree.resolve(id)?;
        if self.has_notes {
            self.name_lost(id, value);
        }
        let too_large = || Problem::new("too-large", "aliases make this file too large", "").at(place);
        self.left = self.left.checked_sub(1).ok_or_else(too_large)?;
        if depth > DEEPEST {
            let message = format!("more than {DEEPEST} maps and lists are in each other, or an anchor contains itself");
            return Err(Problem::new("too-deep", message, "").at(place));
        }
        let value = match tree.node(value).kind {
            Kind::Map => {
                let mut entries = Vec::new();
                for (key, value) in self.writer.entries_with_merged(value)? {
                    entries.push((key, self.item(value, depth + 1)?));
                }
                Value::Map(entries)
            }
            Kind::List => {
                let items = tree.children(value).map(|item| self.item(item, depth + 1));
                Value::List(items.collect::<Result<_>>()?)
            }
            _ => self.single(value),
        };
        let (value, has_gap) = match tree.is_toml() {
            true => without_first_gap(value),
            false => (value, false),
        };
        if has_gap && lines.is_empty() {
            lines.push(String::new());
        }
        Ok(Item {
            value,
            above: lines,
            beside,
            line: place.line,
        })
    }

    fn single(&self, id: NodeId) -> Value {
        let tree = self.tree;
        let text = tree.value(id).into_owned();
        let reading = tree.reading(id);
        let has_tag = tree.explicit_tag(id).is_some();
        let endless = |number: f64| match number {
            _ if number.is_nan() => Value::Endless("nan"),
            _ if number > 0.0 => Value::Endless("inf"),
            _ => Value::Endless("-inf"),
        };
        let has_digits = text.contains(|letter: char| letter.is_ascii_digit());
        match tree.meaning_in_toml(id).unwrap_or(reading.yaml12) {
            Meaning::Float(number) if !number.is_finite() && !has_digits => return endless(number),
            Meaning::Date if tree.is_toml() => return Value::Time(text),
            _ => {}
        }
        // YAML has dates only for programs with 1.1
        if !tree.is_toml() && !has_tag && reading.yaml11 == Meaning::Date && is_toml_value(&text) {
            return Value::Time(text);
        }
        let written = single_value(tree, id);
        match written.as_str() {
            "null" => Value::Null,
            "true" => Value::Boolean(true),
            "false" => Value::Boolean(false),
            _ if written.starts_with('"') => Value::Text(text),
            _ => Value::Number(written),
        }
    }

    /// Anchors, tags and merge keys have no form in the data.
    fn name_lost(&mut self, id: NodeId, value: NodeId) {
        let tree = self.tree;
        let mut add = |message: String| {
            if self.named.insert(message.clone()) {
                self.lost.push(message);
            }
        };
        let line = |id| tree.place_of(id).line;
        if let Some(anchor) = tree.anchor(id) {
            let anchor = on_one_line(anchor);
            add(format!(
                "the anchor &{anchor} on line {}, its value is written out at each alias",
                line(id)
            ));
        }
        if let Some(tag) = tree.explicit_tag(value).filter(|tag| tag != "!") {
            let tag = tag
                .strip_prefix("tag:yaml.org,2002:")
                .map_or(tag.clone(), |tag| format!("!!{tag}"));
            add(format!("the tag {} on line {}", on_one_line(&tag), line(value)));
        }
        let reading = tree.reading(value);
        let is_word = tree.node(value).is_plain() && !tree.is_json() && !tree.is_settings();
        if is_word && !reading.is_rare && !reading.yaml11.is_same(reading.yaml12) && reading.yaml11 != Meaning::Date {
            let word = on_one_line(&tree.value(value)).into_owned();
            let line = line(value);
            add(format!(
                "what programs with YAML 1.1 read for {word} on line {line}, this is the value of YAML 1.2"
            ));
        }
        if tree.node(value).kind != Kind::Map || tree.is_toml() || tree.is_settings() {
            return;
        }
        for (key, _) in tree.entries(value) {
            let is_text = tree.reading(key).yaml12 == Meaning::Text && !tree.node(key).is_collection();
            if tree.is_merge_key(key) {
                add(format!(
                    "the merge key << on line {}, its entries are written out",
                    line(key)
                ));
            } else if !tree.is_json() && !is_text {
                let name = on_one_line(tree.raw(tree.node(key).span)).into_owned();
                add(format!(
                    "the type of the key {name} on line {}, which is a text now",
                    line(key)
                ));
            }
        }
    }
}

/// All entries of the file in the order of the text.
fn entries_below(tree: &Tree, root: NodeId) -> Vec<Entry> {
    let mut found = Vec::new();
    let mut open = vec![(root, None)];
    let headers = tree.header_starts();
    let start_at = |value: NodeId, before: NodeId| {
        let header = headers.get(&value).copied();
        header.unwrap_or(tree.node(before).outer_start as usize)
    };
    let mut raw: Vec<(NodeId, Option<NodeId>, usize, usize)> = Vec::new();
    while let Some((id, around)) = open.pop() {
        let mut add = |value: NodeId, start: usize| {
            raw.push((value, around, start, tree.node(value).span.end as usize));
            open.push((value, Some(value)));
        };
        if tree.node(id).kind == Kind::Map {
            for (key, value) in tree.entries(id) {
                add(value, start_at(value, key));
            }
        } else if tree.node(id).kind == Kind::List {
            for item in tree.children(id) {
                add(item, start_at(item, item));
            }
        }
    }
    // an outer one starts first, or where its first entry does
    raw.sort_by_key(|(_, _, start, end)| (*start, std::cmp::Reverse(*end)));
    let numbers: HashMap<NodeId, usize> = raw
        .iter()
        .enumerate()
        .map(|(number, entry)| (entry.0, number))
        .collect();
    for (value, around, start, end) in raw {
        found.push(Entry {
            value,
            around: around.and_then(|around| numbers.get(&around).copied()),
            start,
            end,
        });
    }
    found
}

/// Takes away what the language cannot hold, and names it.
fn fit(item: &mut Item, target: Target, path: &Path, lost: &mut Vec<String>) -> Result<()> {
    let line = item.line;
    let place = || format!("{} (line {line})", path.name());
    match &mut item.value {
        Value::Map(entries) => {
            for (key, item) in entries.iter_mut() {
                fit(item, target, &path.join(Step::Key(key.clone())), lost)?;
            }
            if target == Target::Toml {
                entries.retain(|(key, item)| {
                    let is_null = item.value == Value::Null;
                    if is_null {
                        let path = path.join(Step::Key(key.clone()));
                        lost.push(format!("the key {path} (line {}), because TOML has no null", item.line));
                    }
                    !is_null
                });
            }
        }
        Value::List(items) => {
            for (number, item) in items.iter_mut().enumerate() {
                fit(item, target, &path.join(Step::Index(number)), lost)?;
            }
            if target == Target::Toml && items.iter().any(|item| item.value == Value::Null) {
                let message = format!("the list {} has a null, and TOML has none", place());
                return Err(Problem::new("no-null", message, "give it another value first"));
            }
        }
        Value::Time(text) if target == Target::Json => {
            lost.push(format!("the type of the date {}, which is a text now", place()));
            item.value = Value::Text(std::mem::take(text));
        }
        // 07:32:00 is a number for programs with YAML 1.1
        Value::Time(text) if target == Target::Yaml && read(text).yaml11 != Meaning::Date => {
            lost.push(format!("the type of the time {}, which is a text now", place()));
            item.value = Value::Text(std::mem::take(text));
        }
        Value::Endless(word) if target == Target::Json => {
            let message = format!("{} is {word}, and JSON has no such number", place());
            return Err(Problem::new("no-form", message, "give it another value first"));
        }
        Value::Number(number) if target == Target::Toml && !is_fraction(number) && number.parse::<i64>().is_err() => {
            let message = format!(
                "the number {} is larger than 64 bits, and TOML has none so large",
                place()
            );
            return Err(Problem::new(
                "no-form",
                message,
                "put it in quotes first, then it is a text",
            ));
        }
        _ => {}
    }
    Ok(())
}

fn in_json(value: &Value, depth: usize) -> String {
    let (indent, end) = ("  ".repeat(depth + 1), "  ".repeat(depth));
    match value {
        Value::Map(entries) if !entries.is_empty() => {
            let line = |(key, item): &(String, Item)| {
                format!("{indent}{}: {}", json::string(key), in_json(&item.value, depth + 1))
            };
            let lines: Vec<String> = entries.iter().map(line).collect();
            format!("{{\n{}\n{end}}}", lines.join(",\n"))
        }
        Value::List(items) if !items.is_empty() => {
            let line = |item: &Item| format!("{indent}{}", in_json(&item.value, depth + 1));
            let lines: Vec<String> = items.iter().map(line).collect();
            format!("[\n{}\n{end}]", lines.join(",\n"))
        }
        Value::Map(_) => "{}".into(),
        Value::List(_) => "[]".into(),
        Value::Text(text) | Value::Time(text) => json::string(text),
        Value::Number(number) => number.clone(),
        Value::Endless(word) => json::string(word),
        Value::Boolean(value) => value.to_string(),
        Value::Null => "null".into(),
    }
}

/// Adds the comments above an entry. Two empty lines in a row become one, and none is the first line.
fn write_above(written: &mut String, above: &[String], indent: &str) {
    for line in above {
        let is_needless = written.is_empty() || written.ends_with("\n\n");
        if !line.is_empty() {
            let _ = writeln!(written, "{indent}{line}");
        } else if !is_needless {
            written.push('\n');
        }
    }
}

fn in_yaml(root: &Item, bottom: &[String]) -> String {
    let mut written = String::new();
    match &root.value {
        value if is_block(value) => write_block(&mut written, value, 0),
        value => {
            written.push_str(&single_in_yaml(value, 0));
            written.push('\n');
        }
    }
    write_above(&mut written, bottom, "");
    written
}

/// True for a map or a list with something in it.
fn is_block(value: &Value) -> bool {
    match value {
        Value::Map(entries) => !entries.is_empty(),
        Value::List(items) => !items.is_empty(),
        _ => false,
    }
}

fn write_block(written: &mut String, value: &Value, depth: usize) {
    let indent = "  ".repeat(depth);
    match value {
        Value::Map(entries) => {
            for (key, item) in entries {
                write_above(written, &item.above, &indent);
                let key = quoted_if_needed(key, Spot::Key);
                // a long key needs a mark of its own
                let is_long = key.len() > crate::parser::LONGEST_KEY / 4;
                let start = if is_long { format!("? {key}\n{indent}") } else { key };
                let _ = write!(written, "{indent}{start}:");
                write_value(written, item, depth + 1);
            }
        }
        Value::List(items) => {
            for item in items {
                write_above(written, &item.above, &indent);
                // the first key stands behind the dash
                if let (Value::Map(entries), None) = (&item.value, &item.beside)
                    && entries.first().is_some_and(|(_, first)| first.above.is_empty())
                {
                    let mut inside = String::new();
                    write_block(&mut inside, &item.value, depth + 1);
                    let _ = write!(written, "{indent}- {}", inside.trim_start_matches(' '));
                    continue;
                }
                let _ = write!(written, "{indent}-");
                write_value(written, item, depth + 1);
            }
        }
        _ => {}
    }
}

fn write_value(written: &mut String, item: &Item, depth: usize) {
    let beside = item
        .beside
        .as_ref()
        .map(|beside| format!(" {beside}"))
        .unwrap_or_default();
    if is_block(&item.value) {
        let _ = writeln!(written, "{beside}");
        write_block(written, &item.value, depth);
        return;
    }
    let value = single_in_yaml(&item.value, depth);
    let (first, rest) = value
        .split_once('\n')
        .map_or((value.as_str(), None), |(first, rest)| (first, Some(rest)));
    let _ = writeln!(written, " {first}{beside}");
    if let Some(rest) = rest {
        let _ = writeln!(written, "{rest}");
    }
}

fn single_in_yaml(value: &Value, depth: usize) -> String {
    match value {
        Value::Map(_) => "{}".into(),
        Value::List(_) => "[]".into(),
        Value::Null => "null".into(),
        Value::Boolean(value) => value.to_string(),
        Value::Endless(word) => word.replace("inf", ".inf").replace("nan", ".nan"),
        Value::Time(text) => text.clone(),
        Value::Number(number) => number_in_yaml(number),
        Value::Text(text) => text_in_yaml(text, depth),
    }
}

/// Programs with YAML 1.1 need a dot and a sign in `1.0e+5`.
fn number_in_yaml(number: &str) -> String {
    let Some((digits, exponent)) = number.split_once(['e', 'E']) else {
        return number.into();
    };
    let dot = if digits.contains('.') { "" } else { ".0" };
    let sign = if exponent.starts_with(['+', '-']) { "" } else { "+" };
    format!("{digits}{dot}e{sign}{exponent}")
}

fn text_in_yaml(text: &str, depth: usize) -> String {
    let content = text.strip_suffix('\n').unwrap_or(text);
    let has_odd_line = |line: &str| line.ends_with([' ', '\t']) || line.starts_with('\t');
    let is_block = content.contains('\n')
        && !content.starts_with([' ', '\n'])
        && !content.ends_with('\n')
        && !content.split('\n').any(has_odd_line)
        && !text.contains(|letter: char| is_unsafe(letter) || letter == '\r' || letter == '\u{85}');
    if !is_block {
        return if text.contains('\n') {
            double_quoted(text)
        } else {
            quoted_if_needed(text, Spot::Value)
        };
    }
    let indent = "  ".repeat(depth.max(1));
    let line = |line: &str| {
        if line.is_empty() {
            String::new()
        } else {
            format!("{indent}{line}")
        }
    };
    let lines: Vec<String> = content.split('\n').map(line).collect();
    let mark = if text.ends_with('\n') { "|" } else { "|-" };
    format!("{mark}\n{}", lines.join("\n"))
}

fn in_toml(root: &Item, bottom: &[String]) -> Result<String> {
    let Value::Map(entries) = &root.value else {
        let message = "TOML is always a map, and this file has another value at its top";
        return Err(Problem::new("not-a-map", message, "put it below a key first"));
    };
    let mut written = String::new();
    write_table(&mut written, entries, &mut Vec::new());
    write_above(&mut written, bottom, "");
    Ok(written)
}

/// The keys with a value first, because all lines below a header belong to it.
fn write_table(written: &mut String, entries: &[(String, Item)], path: &mut Vec<String>) {
    let (tables, own): (Vec<_>, Vec<_>) = entries.iter().partition(|(_, item)| has_header(&item.value));
    for (key, item) in own {
        write_above(written, &item.above, "");
        let before = format!("{} = ", written_key(key));
        let value = value_in_toml(&item.value, before.len());
        let beside = item
            .beside
            .as_ref()
            .map(|beside| format!(" {beside}"))
            .unwrap_or_default();
        let _ = writeln!(written, "{before}{value}{beside}");
    }
    for (key, item) in tables {
        path.push(written_key(key));
        match &item.value {
            Value::Map(entries) => write_header(written, item, &[], entries, path, false),
            Value::List(items) => {
                let mut above = item.above.as_slice();
                for table in items {
                    if let Value::Map(entries) = &table.value {
                        write_header(written, table, above, entries, path, true);
                    }
                    above = &[];
                }
            }
            _ => {}
        }
        path.pop();
    }
}

fn write_header(
    written: &mut String,
    table: &Item,
    above: &[String],
    entries: &[(String, Item)],
    path: &mut Vec<String>,
    is_item: bool,
) {
    let has_own = entries.is_empty() || entries.iter().any(|(_, item)| !has_header(&item.value));
    let has_comment = table.beside.is_some() || table.above.iter().chain(above).any(|line| !line.is_empty());
    if is_item || has_own || has_comment {
        write_above(written, &[String::new()], "");
        write_above(written, above, "");
        write_above(written, &table.above, "");
        // the gap belongs above the comment
        let name = path.join(".");
        let header = if is_item {
            format!("[[{name}]]")
        } else {
            format!("[{name}]")
        };
        let beside = table
            .beside
            .as_ref()
            .map(|beside| format!(" {beside}"))
            .unwrap_or_default();
        let _ = writeln!(written, "{header}{beside}");
    }
    write_table(written, entries, path);
}

/// True for a map, and for a list that has only maps.
fn has_header(value: &Value) -> bool {
    let is_map = |value: &Value| matches!(value, Value::Map(_));
    match value {
        Value::List(items) => !items.is_empty() && items.iter().all(|item| is_map(&item.value)),
        value => is_map(value),
    }
}

fn value_in_toml(value: &Value, before: usize) -> String {
    match value {
        Value::Map(entries) => {
            let entry =
                |(key, item): &(String, Item)| format!("{} = {}", written_key(key), value_in_toml(&item.value, 0));
            let entries: Vec<String> = entries.iter().map(entry).collect();
            if entries.is_empty() {
                "{}".into()
            } else {
                format!("{{ {} }}", entries.join(", "))
            }
        }
        Value::List(items) => {
            let has_comment = items
                .iter()
                .any(|item| item.beside.is_some() || item.above.iter().any(|line| !line.is_empty()));
            let written: Vec<String> = items.iter().map(|item| value_in_toml(&item.value, 0)).collect();
            let line = format!("[{}]", written.join(", "));
            if !has_comment && (before + line.len() <= WIDEST || items.len() < 2) {
                return line;
            }
            let mut lines = "[\n".to_string();
            for (item, value) in items.iter().zip(written) {
                write_above(&mut lines, &item.above, "  ");
                let beside = item
                    .beside
                    .as_ref()
                    .map(|beside| format!(" {beside}"))
                    .unwrap_or_default();
                let _ = writeln!(lines, "  {value},{beside}");
            }
            lines + "]"
        }
        Value::Text(text) => for_new_file(text),
        Value::Number(number) => number.clone(),
        Value::Endless(word) => (*word).to_string(),
        Value::Boolean(value) => value.to_string(),
        Value::Time(text) => text.clone(),
        // `fit` has taken them out
        Value::Null => "\"\"".into(),
    }
}
