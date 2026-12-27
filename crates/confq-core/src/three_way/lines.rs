//! TOML, `.env` and INI as a block of YAML, so that they are merged and proved in the same way.
//!
//! Each section is a map and each key an entry. A line stays a line, except the last bracket of a list over several lines. Every value
//! is a text in quotes, but lists and tables in brackets are written as in YAML, so that their entries can be compared too. What YAML
//! cannot say, such as the blanks around `=`, stands behind a `#`. [`write`] has to make the same text out of it again, byte for byte.

use super::json::Block;
use crate::address::Address;
use crate::language::Language;
use crate::path::{Step, Typed};
use crate::text::BYTE_ORDER_MARK;
use crate::tree::{Kind, NodeId, Tree};
use std::collections::HashMap;
use std::ops::Range;

/// One level in the block.
const LEVEL: &str = "  ";
/// Behind it stands the rest of the first line of a value over several lines.
const LONG: &str = " #\"";
/// Behind it stands the indentation of the items of a list, and a comma if the last item has one.
const LIST: &str = " #[";
/// Behind a key of INI without a `=`.
const NO_VALUE: &str = " #-";
/// Fields that name one of several tables with the same heading, such as `[[bin]]`.
const NAMES: [&str; 6] = ["name", "id", "path", "module", "package", "url"];

/// The error is the number of the first line that has no place in a block, counted from 0.
pub(super) fn read(text: &str, language: Language) -> Result<Block, usize> {
    let whole = text;
    let text = whole.strip_prefix(BYTE_ORDER_MARK).unwrap_or(whole);
    let tree = language.parse(text);
    let mut reader = Reader {
        text,
        starts: starts_of(text),
        is_toml: tree.is_toml(),
        entries: HashMap::new(),
        written: Vec::new(),
        numbers: Vec::new(),
        is_in_section: false,
        tables: Vec::new(),
    };
    if !reader.is_toml {
        reader.find_entries(&tree);
    }
    let mut number = 0;
    while number < reader.starts.len() {
        number = reader.line(number).ok_or(number)?;
    }
    let line_break = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut block = reader.written.join(line_break);
    if text.ends_with('\n') {
        block.push_str(line_break);
    }
    if whole.len() != text.len() {
        block.insert_str(0, BYTE_ORDER_MARK);
    }
    let again = write(&block).unwrap_or_default();
    if again == whole {
        return Ok(Block {
            text: block,
            lines: reader.numbers,
            indentation: String::new(),
        });
    }
    let same = whole
        .split('\n')
        .zip(again.split('\n'))
        .take_while(|(old, new)| old == new);
    Err(same.count())
}

/// Where each line starts.
fn starts_of(text: &str) -> Vec<usize> {
    let lines = text.split_inclusive('\n').scan(0, |at, line| {
        let start = *at;
        *at += line.len();
        Some(start)
    });
    lines.collect()
}

struct Reader<'a> {
    text: &'a str,
    starts: Vec<usize>,
    is_toml: bool,
    /// The keys and the values of a file without a tree of its own here, by the line of the key.
    entries: HashMap<usize, (Range<usize>, Range<usize>)>,
    written: Vec<String>,
    /// The line of the text for each line of the block.
    numbers: Vec<usize>,
    is_in_section: bool,
    /// The headings of the lists of tables that are open, with the name of the last table in them.
    tables: Vec<(String, String)>,
}

impl<'a> Reader<'a> {
    fn find_entries(&mut self, tree: &Tree) {
        let Some(root) = tree.first_root() else { return };
        let mut open: Vec<NodeId> = vec![root];
        while let Some(map) = open.pop() {
            for (key, value) in tree.entries(map) {
                if tree.node(value).kind == Kind::Map {
                    open.push(value);
                    continue;
                }
                let [key, value] = [key, value].map(|node| tree.node(node).span.range());
                self.entries.insert(self.line_at(key.start), (key, value));
            }
        }
    }

    fn line_at(&self, at: usize) -> usize {
        self.starts.partition_point(|start| *start <= at).saturating_sub(1)
    }

    /// The text of a line without its line break.
    fn content(&self, number: usize) -> &'a str {
        let start = self.starts.get(number).copied().unwrap_or(self.text.len());
        let line = self.text.get(start..).and_then(|rest| rest.lines().next());
        line.unwrap_or_default()
    }

    fn add(&mut self, number: usize, line: String) {
        self.numbers.push(number);
        self.written.push(line);
    }

    fn is_comment(&self, line: &str) -> bool {
        let line = line.trim_start();
        line.starts_with('#') || !self.is_toml && line.starts_with(';')
    }

    fn indentation(&self) -> &'static str {
        if self.is_in_section { LEVEL } else { "" }
    }

    /// Reads what starts in this line, and returns the number of the next one.
    fn line(&mut self, number: usize) -> Option<usize> {
        let line = self.content(number);
        if line.trim().is_empty() {
            self.add(number, line.into());
            return Some(number + 1);
        }
        if self.is_comment(line) {
            let mut below = (number..self.starts.len()).map(|number| self.content(number));
            let next = below.find(|line| !line.trim().is_empty() && !self.is_comment(line));
            // a comment above a heading belongs to it
            let blanks = if next.is_some_and(|next| next.starts_with('[')) {
                ""
            } else {
                self.indentation()
            };
            self.add(number, format!("{blanks}#{line}"));
            return Some(number + 1);
        }
        if line.starts_with('[') {
            let end = heading_end(line)?;
            let (heading, behind) = line.split_at_checked(end)?;
            let name = self.table_name(heading, number)?;
            self.is_in_section = true;
            self.add(
                number,
                format!("{}:{}", quoted(&format!("{heading}{name}")), comment(behind)?),
            );
            return Some(number + 1);
        }
        if self.is_toml {
            self.toml_entry(number, line)
        } else {
            self.entry(number, line)
        }
    }

    /// What tells a table in a list of tables apart, and the ones below it, such as ` name=web`.
    fn table_name(&mut self, heading: &str, number: usize) -> Option<String> {
        if !self.is_toml {
            return Some(String::new());
        }
        let path = heading.trim_matches(['[', ']', ' ']).to_string();
        self.tables
            .retain(|(known, _)| path == *known || path.starts_with(&format!("{known}.")));
        if !heading.starts_with("[[") {
            let around = self.tables.last();
            return Some(around.map_or(String::new(), |(_, name)| name.clone()));
        }
        let below = (number + 1..self.starts.len()).map(|number| self.content(number));
        let below: Vec<_> = below.take_while(|line| !line.starts_with('[')).collect();
        let name = NAMES.iter().find_map(|field| {
            let value = below.iter().find_map(|line| {
                let rest = line.strip_prefix(field)?.trim_start().strip_prefix('=')?.trim_start();
                let end = string_end(rest).filter(|_| !rest.starts_with("\"\"\"") && !rest.starts_with("'''"))?;
                rest.get(1..end - 1)
            });
            value.map(|value| format!(" {field}={value}"))
        })?;
        let around = self.tables.iter().rfind(|(known, _)| *known != path);
        let name = around.map_or(String::new(), |(_, name)| name.clone()) + &name;
        self.tables.retain(|(known, _)| *known != path);
        self.tables.push((path, name.clone()));
        Some(name)
    }

    fn entry(&mut self, number: usize, line: &str) -> Option<usize> {
        let (key, value) = self.entries.get(&number)?.clone();
        let start = *self.starts.get(number)?;
        let name = self.text.get(start..key.end)?;
        if name.starts_with([' ', '\t']) {
            return None;
        }
        let last = self.line_at(value.end.max(key.end));
        let end = start + line.len();
        let blanks = self.indentation();
        let name = quoted(name);
        if value.is_empty() && key.end == end {
            self.add(number, format!("{blanks}{name}:{NO_VALUE}"));
            return Some(number + 1);
        }
        if last > number {
            return self.long(number, last, &name, self.text.get(key.end..end)?);
        }
        let text = self.text.get(key.end..value.start.max(key.end))?;
        let joint = joint_of(text, '=').or_else(|| joint_of(text, ':'))?;
        let raw = self.text.get(value.clone())?;
        let behind = comment(self.text.get(value.end.max(key.end + text.len())..end)?)?;
        self.add(number, format!("{blanks}{name}: {}{joint}{behind}", quoted(raw)));
        Some(number + 1)
    }

    /// Writes the lines below the key as a text. `behind` stands behind the key.
    fn long(&mut self, number: usize, last: usize, name: &str, behind: &str) -> Option<usize> {
        let blanks = self.indentation();
        self.add(number, format!("{blanks}{name}: |2{LONG}{behind}"));
        for number in number + 1..=last {
            let line = self.content(number);
            let blanks = if line.is_empty() {
                String::new()
            } else {
                format!("{blanks}{LEVEL}")
            };
            self.add(number, format!("{blanks}{line}"));
        }
        Some(last + 1)
    }

    fn toml_entry(&mut self, number: usize, line: &str) -> Option<usize> {
        let start = *self.starts.get(number)?;
        if line.starts_with([' ', '\t']) {
            return None;
        }
        let sign = sign_at(line)?;
        let key = line.get(..sign)?.trim_end();
        let rest = line.get(sign + 1..)?;
        let value = sign + 1 + (rest.len() - rest.trim_start().len());
        let joint = joint_of(line.get(key.len()..value)?, '=')?;
        let end = value_end(self.text, start + value)?;
        let last = self.line_at(end);
        let name = quoted(key);
        let start_of_entry = format!("{}{name}:", self.indentation());
        if last == number {
            let raw = self.text.get(start + value..end)?;
            let behind = comment(line.get(end - start..)?)?;
            self.add(
                number,
                format!("{start_of_entry} {}{joint}{behind}", value_in_yaml(raw)),
            );
            return Some(number + 1);
        }
        if let Some((items, sign)) = self.items(number, last, line.get(value..)?) {
            self.add(number, format!("{start_of_entry}{joint}{sign}"));
            for (number, item) in (number + 1..).zip(items) {
                self.add(number, item);
            }
            return Some(last + 1);
        }
        // what stands behind the end is a part of the text too
        self.long(number, last, &name, line.get(key.len()..)?)
    }

    /// The lines of a list with each item on a line of its own, and what is the same for all of them.
    fn items(&self, number: usize, last: usize, first: &str) -> Option<(Vec<String>, String)> {
        if first != "[" || self.content(last) != "]" || last <= number + 1 {
            return None;
        }
        let blanks = format!("{}{LEVEL}", self.indentation());
        let mut indentation = None;
        let mut has_comma = Some(true);
        let mut items = Vec::new();
        for number in number + 1..last {
            let line = self.content(number);
            let rest = line.trim_start_matches(' ');
            if rest.is_empty() {
                items.push(line.to_string());
                continue;
            }
            if rest.starts_with('#') {
                items.push(format!("{blanks}#{line}"));
                continue;
            }
            let own = line.len() - rest.len();
            // each item but the last one needs a comma
            if *indentation.get_or_insert(own) != own || has_comma == Some(false) {
                return None;
            }
            let end = value_end(rest, 0)?;
            let (raw, behind) = rest.split_at_checked(end)?;
            let without_comma = behind.strip_prefix(',');
            has_comma = Some(without_comma.is_some());
            let behind = comment(without_comma.unwrap_or(behind))?;
            items.push(format!("{blanks}- {}{behind}", value_in_yaml(raw)));
        }
        let comma = if has_comma? { "," } else { "" };
        Some((items, format!("{LIST}{}{comma}", indentation?)))
    }
}

/// The place behind a heading such as `[a."b]"]`.
fn heading_end(line: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(rest) = line.get(at..).filter(|rest| !rest.is_empty()) {
        if rest.starts_with(['"', '\'']) {
            at += string_end(rest)?;
        } else if rest.starts_with(']') {
            return Some(
                at + if line.starts_with("[[") {
                    rest.strip_prefix("]]").map(|_| 2)?
                } else {
                    1
                },
            );
        } else {
            at += rest.chars().next()?.len_utf8();
        }
    }
    None
}

/// The place of the `=` behind a key.
fn sign_at(line: &str) -> Option<usize> {
    let mut at = 0;
    loop {
        let rest = line.get(at..)?;
        match rest.chars().next()? {
            '=' => return Some(at),
            '"' | '\'' => at += string_end(rest)?,
            letter => at += letter.len_utf8(),
        }
    }
}

/// The place behind a string at the start, also one over several lines.
fn string_end(text: &str) -> Option<usize> {
    for quote in ["\"\"\"", "'''"] {
        if let Some(rest) = text.strip_prefix(quote) {
            let mut at = 0;
            loop {
                let rest = rest.get(at..)?;
                if rest.starts_with(quote) {
                    // up to two more quotes belong to the text
                    let more = rest.len() - rest.trim_start_matches(quote.chars().next()?).len();
                    return Some(quote.len() + at + more);
                }
                let letter = rest.chars().next()?;
                at += letter.len_utf8();
                if letter == '\\' && quote.starts_with('"') {
                    at += rest.get(1..)?.chars().next()?.len_utf8();
                }
            }
        }
    }
    let quote = text.chars().next().filter(|first| ['"', '\''].contains(first))?;
    let mut is_escaped = false;
    for (at, letter) in text.char_indices().skip(1) {
        match letter {
            '\n' => return None,
            _ if is_escaped => is_escaped = false,
            '\\' if quote == '"' => is_escaped = true,
            _ if letter == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

/// The place behind the value that starts here.
fn value_end(text: &str, start: usize) -> Option<usize> {
    let mut at = start;
    let mut depth = 0_usize;
    loop {
        let rest = text.get(at..)?;
        let Some(first) = rest.chars().next() else {
            return (depth == 0 && at > start).then_some(at);
        };
        match first {
            '"' | '\'' => at += string_end(rest)?,
            '[' | '{' => {
                depth += 1;
                at += 1;
            }
            ']' | '}' if depth > 0 => {
                depth -= 1;
                at += 1;
            }
            '#' if depth > 0 => at += rest.find('\n')?,
            _ if depth > 0 => at += first.len_utf8(),
            _ => {
                // a number, a word or a date, which can have a blank in it
                let end = rest.find(['#', ',', '\n', '\r', ']', '}']).unwrap_or(rest.len());
                let end = rest.get(..end)?.trim_end().len();
                return (end > 0).then_some(at + end);
            }
        }
        if depth == 0 {
            return Some(at);
        }
    }
}

/// The blanks around the sign between a key and its value, as ` #=1,1`. Nothing for the usual ones.
fn joint_of(text: &str, sign: char) -> Option<String> {
    let (before, behind) = text.split_once(sign)?;
    let is_blank = |text: &str| text.chars().all(|letter| letter == ' ');
    if !is_blank(before) || !is_blank(behind) {
        return None;
    }
    Some(match (sign, before.len(), behind.len()) {
        ('=', 1, 1) => String::new(),
        (sign, before, behind) => format!(" #{sign}{before},{behind}"),
    })
}

/// A comment behind a value with a `#` in front of it. `None` for anything else.
fn comment(behind: &str) -> Option<String> {
    let text = behind.trim_start_matches([' ', '\t']);
    let blanks = behind.get(..behind.len() - text.len())?;
    match text {
        "" => Some(blanks.into()),
        _ if text.starts_with(['#', ';']) && !blanks.is_empty() => Some(format!("{blanks}#{text}")),
        _ => None,
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The text in single quotes at the start, and what stands behind it.
fn unquoted(text: &str) -> Option<(String, &str)> {
    let mut rest = text.strip_prefix('\'')?;
    let mut found = String::new();
    loop {
        let (part, behind) = rest.split_once('\'')?;
        found.push_str(part);
        match behind.strip_prefix('\'') {
            Some(more) => {
                found.push('\'');
                rest = more;
            }
            None => return Some((found, behind)),
        }
    }
}

/// A list or a table in brackets as YAML writes it, and every other value as a text.
fn value_in_yaml(raw: &str) -> String {
    let flow = exchanged(raw, " = ", ": ").filter(|flow| from_yaml(flow).as_deref() == Some(raw));
    flow.unwrap_or_else(|| quoted(raw))
}

fn from_yaml(flow: &str) -> Option<String> {
    exchanged(flow, ": ", " = ")
}

/// The same list or table with another sign between its keys and values. `None` if it has the new one already, or a comment.
fn exchanged(raw: &str, old: &str, new: &str) -> Option<String> {
    if !raw.starts_with(['[', '{']) || raw.contains('\n') {
        return None;
    }
    let mut written = String::with_capacity(raw.len());
    let mut open = Vec::new();
    let mut at = 0;
    while let Some(rest) = raw.get(at..).filter(|rest| !rest.is_empty()) {
        let first = rest.chars().next()?;
        let length = match first {
            '"' | '\'' if rest.starts_with("\"\"\"") || rest.starts_with("'''") => return None,
            '"' | '\'' => string_end(rest)?,
            _ => first.len_utf8(),
        };
        match first {
            '[' | '{' => open.push(first),
            ']' | '}' => drop(open.pop()?),
            '#' => return None,
            _ => {}
        }
        if rest.starts_with(new) || matches!(first, '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`' | '?') {
            return None;
        }
        if open.last() == Some(&'{') && rest.starts_with(old) {
            written.push_str(new);
            at += old.len();
            continue;
        }
        written.push_str(rest.get(..length)?);
        at += length;
    }
    open.is_empty().then_some(written)
}

/// A list over several lines that is written.
struct List {
    /// In front of its items in the block.
    level: usize,
    indentation: usize,
    has_last_comma: bool,
    /// The line of its last item, and the place for a comma in it.
    last: Option<(usize, usize)>,
}

struct Writer {
    lines: Vec<String>,
    /// Empty lines that come behind the end of a list, if it ends there.
    blank: Vec<String>,
    list: Option<List>,
    /// The level of the text that is written.
    text: Option<usize>,
}

/// Makes the text out of a block again. `None` if it cannot come from [`read`].
pub(super) fn write(block: &str) -> Option<String> {
    let mark = block.strip_prefix(BYTE_ORDER_MARK);
    let text = mark.unwrap_or(block);
    let mut writer = Writer {
        lines: Vec::new(),
        blank: Vec::new(),
        list: None,
        text: None,
    };
    for line in text.lines() {
        writer.line(line)?;
    }
    writer.close()?;
    writer.flush();
    let line_break = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut written = writer.lines.join(line_break);
    if text.ends_with('\n') {
        written.push_str(line_break);
    }
    if mark.is_some() {
        written.insert_str(0, BYTE_ORDER_MARK);
    }
    Some(written)
}

impl Writer {
    fn flush(&mut self) {
        self.lines.append(&mut self.blank);
    }

    /// Ends the list, if one is open.
    fn close(&mut self) -> Option<()> {
        if let Some(list) = self.list.take() {
            let last = list.last?;
            if list.has_last_comma {
                self.add_comma(last)?;
            }
            self.lines.push("]".into());
        }
        Some(())
    }

    fn add_comma(&mut self, (line, at): (usize, usize)) -> Option<()> {
        self.lines.get_mut(line).map(|line| line.insert(at, ','))
    }

    fn line(&mut self, line: &str) -> Option<()> {
        let rest = line.trim_start_matches(' ');
        let level = line.len() - rest.len();
        if let Some(least) = self.text.filter(|least| line.is_empty() || level >= *least) {
            self.lines.push(line.get(least..).unwrap_or_default().into());
            return Some(());
        }
        self.text = None;
        if rest.trim().is_empty() {
            self.blank.push(line.into());
            return Some(());
        }
        if let Some(list) = self.list.as_ref().filter(|list| level >= list.level) {
            let (last, indentation) = (list.last, list.indentation);
            self.flush();
            if let Some(comment) = rest.strip_prefix('#') {
                self.lines.push(comment.into());
                return Some(());
            }
            let (value, behind) = value_of(rest.strip_prefix("- ")?)?;
            if let Some(last) = last {
                self.add_comma(last)?;
            }
            let start = " ".repeat(indentation) + &value;
            let place = (self.lines.len(), start.len());
            self.lines.push(start + &shown(behind)?);
            self.list.as_mut()?.last = Some(place);
            return Some(());
        }
        self.close()?;
        self.flush();
        if let Some(comment) = rest.strip_prefix('#') {
            self.lines.push(comment.into());
            return Some(());
        }
        let (key, behind) = unquoted(rest)?;
        let behind = behind.strip_prefix(':')?;
        self.lines.push(if key.starts_with('[') {
            key.get(..heading_end(&key)?)?.to_string() + &shown(behind)?
        } else if behind == NO_VALUE {
            key
        } else if let Some(first) = behind.strip_prefix(" |2").and_then(|rest| rest.strip_prefix(LONG)) {
            self.text = Some(level + LEVEL.len());
            key + first
        } else if behind.starts_with(" #") {
            let (joint, rest) = joint(behind)?;
            let sign = rest.strip_prefix(LIST)?;
            self.list = Some(List {
                level: level + LEVEL.len(),
                indentation: sign.trim_end_matches(',').parse().ok()?,
                has_last_comma: sign.ends_with(','),
                last: None,
            });
            key + &joint + "["
        } else {
            let (value, rest) = value_of(behind.strip_prefix(' ')?)?;
            let (joint, rest) = joint(rest)?;
            key + &joint + &value + &shown(rest)?
        });
        Some(())
    }
}

/// A value of the text, and what stands behind it in the block.
fn value_of(text: &str) -> Option<(String, &str)> {
    if text.starts_with('\'') {
        return unquoted(text);
    }
    let (value, behind) = text.split_at_checked(value_end(text, 0)?)?;
    Some((from_yaml(value)?, behind))
}

/// What stands between a key and its value, and the rest of the line. See [`joint_of`].
fn joint(behind: &str) -> Option<(String, &str)> {
    let Some(sign) = behind.strip_prefix(" #").filter(|sign| sign.starts_with(['=', ':'])) else {
        return Some((" = ".into(), behind));
    };
    let (sign, numbers) = sign.split_at_checked(1)?;
    let digits = |text: &str| text.len() - text.trim_start_matches(|letter: char| letter.is_ascii_digit()).len();
    let (before, rest) = numbers.split_at_checked(digits(numbers))?;
    let rest = rest.strip_prefix(',')?;
    let (after, rest) = rest.split_at_checked(digits(rest))?;
    // a line of a real file has fewer
    const MOST: usize = 1000;
    let blanks = |count: &str| Some(" ".repeat(count.parse().ok().filter(|count| *count <= MOST)?));
    Some((blanks(before)? + sign + &blanks(after)?, rest))
}

/// The comment behind an entry without its `#`.
fn shown(behind: &str) -> Option<String> {
    let comment = behind.trim_start_matches([' ', '\t']);
    let blanks = behind.get(..behind.len() - comment.len())?;
    match comment {
        "" => Some(blanks.into()),
        _ => Some(format!("{blanks}{}", comment.strip_prefix('#')?)),
    }
}

/// The address in the file for one in the block, such as `dependencies.serde` for `"[dependencies]".serde`.
pub(super) fn address(address: &Address, is_toml: bool) -> Address {
    let mut steps = Vec::new();
    for (number, typed) in address.0.iter().enumerate() {
        let Typed::Step(Step::Key(key)) = typed else {
            steps.push(typed.clone());
            continue;
        };
        let key = key.strip_prefix("export ").filter(|_| !is_toml).unwrap_or(key);
        let Some(end) = heading_end(key).filter(|_| number == 0 && key.starts_with('[')) else {
            steps.extend(keys(key, is_toml).into_iter().map(as_step));
            continue;
        };
        let (heading, name) = key.split_at_checked(end).unwrap_or((key, ""));
        let path = heading.trim_start_matches('[').trim_end_matches(']').trim();
        let parts = keys(path, is_toml);
        // the name belongs to the list of tables, which is above a table such as `[bin.metadata]`
        let place = if heading.starts_with("[[") {
            parts.len()
        } else {
            parts.len().saturating_sub(1)
        };
        for (number, part) in (1..).zip(parts) {
            steps.push(as_step(part));
            if let Some((key, value)) = name.trim_start().split_once('=').filter(|_| number == place) {
                steps.push(Typed::Item {
                    key: key.into(),
                    value: value.into(),
                });
            }
        }
    }
    Address(steps)
}

fn as_step(key: String) -> Typed {
    Typed::Step(Step::Key(key))
}

/// The parts of a key with dots.
fn keys(text: &str, is_toml: bool) -> Vec<String> {
    if !is_toml {
        return vec![text.into()];
    }
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        let start = rest.trim_start();
        let end = string_end(start).or_else(|| start.find('.')).unwrap_or(start.len());
        let (key, behind) = start.split_at_checked(end).unwrap_or((start, ""));
        found.push(key.trim_end().trim_matches(['"', '\'']).to_string());
        match behind.trim_start().strip_prefix('.') {
            Some(more) => rest = more,
            None => return found,
        }
    }
}

/// A message about the block with the addresses of the file in it.
pub(super) fn message(text: &str, is_toml: bool) -> String {
    let mut written = String::with_capacity(text.len());
    let mut rest = text;
    // a heading is always in quotes, because of its brackets
    while let Some(start) = rest.find("\"[") {
        let (before, quoted) = rest.split_at_checked(start).unwrap_or((rest, ""));
        written.push_str(before);
        let end = string_end(quoted).map_or(1, |end| end + steps_end(quoted.get(end..).unwrap_or_default()));
        let (heading, behind) = quoted.split_at_checked(end).unwrap_or((quoted, ""));
        match heading.parse::<Address>() {
            Ok(found) if end > 1 => written.push_str(&address(&found, is_toml).to_string()),
            _ => written.push_str(heading),
        }
        rest = behind;
    }
    written + rest
}

/// The end of the steps behind the first one of an address in a sentence.
fn steps_end(text: &str) -> usize {
    let mut at = 0;
    while let Some(rest) = text.get(at..) {
        let step = rest.strip_prefix('.');
        let length = match (step, rest.starts_with('[')) {
            (Some(key), _) if key.starts_with('"') => string_end(key),
            (Some(key), _) => key.find([' ', '.', '[', ',', ')']).or(Some(key.len())),
            (None, true) => rest.find(']'),
            (None, false) => None,
        };
        match length.filter(|length| *length > 0) {
            Some(length) => at += length + 1,
            None => break,
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARGO: &str = "# all\n[package]\nname = \"shop\"  # x\nversion=\"1\"\nkeywords = [\"a\", \"b\"]\n\n[dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\n\"a.b\" = '1'\n";

    fn block(name: &str, text: &str) -> String {
        let read = read(text, Language::of_name(name));
        read.map_or_else(|line| format!("line {}", line + 1), |block| block.text)
    }

    #[test]
    fn a_block_has_each_line_and_makes_the_same_text() {
        for (name, text, wanted) in [
            (
                "a.toml",
                "a = 1\n\n# x\n[b.c]  # y\nd = { e = \"f = g\", h = [1, 2] }\ni   = 'j'\n",
                "'a': '1'\n\n## x\n'[b.c]':  ## y\n  'd': { e: \"f = g\", h: [1, 2] }\n  'i': '''j''' #=3,1\n",
            ),
            (
                "a.toml",
                "a = [\n    \"b\",  # c\n    # d\n    \"e\",\n]\n\nf = [\n  1,\n  2\n]\n",
                "'a': #[4,\n  - '\"b\"'  ## c\n  #    # d\n  - '\"e\"'\n\n'f': #[2\n  - '1'\n  - '2'\n",
            ),
            (
                "a.toml",
                "a = \"\"\"\nb = 1\n\n  c\"\"\"\nd = 1\n",
                "'a': |2 #\" = \"\"\"\n  b = 1\n\n    c\"\"\"\n'd': '1'\n",
            ),
            (
                "a.toml",
                "[[bin]]\npath = 'p'\nname = \"x\"\n[bin.y]\nz = 1\n[w]\n",
                "'[[bin]] name=x':\n  'path': '''p'''\n  'name': '\"x\"'\n'[bin.y] name=x':\n  'z': '1'\n'[w]':\n",
            ),
            (
                ".env",
                "# x\nexport A=1\nB=\"it's\" # y\nC=\n",
                "## x\n'export A': '1' #=0,0\n'B': '\"it''s\"' #=0,0 ## y\n'C': '' #=0,0\n",
            ),
            (
                "a.ini",
                "; x\na = 1\n[b c]\nd: 2 ; y\ne\nf =\n  1\n  2\n",
                "#; x\n'a': '1'\n'[b c]':\n  'd': '2' #:0,1 #; y\n  'e': #-\n  'f': |2 #\" =\n      1\n      2\n",
            ),
        ] {
            let found = block(name, text);
            assert_eq!(found, wanted);
            assert_eq!(write(&found).as_deref(), Some(text));
        }
        assert_eq!(write(&block("Cargo.toml", CARGO)).as_deref(), Some(CARGO));
    }

    #[test]
    fn a_line_without_a_place_is_named() {
        for (name, text, line) in [
            ("a.toml", "a = 1\n  b = 1\n", 2),
            ("a.toml", "a = 1\r\nb = 1\n", 2),
            ("a.toml", "[[a]]\nb = 1\n", 1),
            ("a.toml", "a\t= 1\n", 1),
        ] {
            assert_eq!(block(name, text), format!("line {line}"), "{text:?}");
        }
    }

    #[test]
    fn an_address_is_the_one_of_the_file() {
        for (block, file) in [
            ("\"[dependencies]\".serde.version", "dependencies.serde.version"),
            ("\"[a.'b.c']\"", "a.\"b.c\""),
            ("\"[[bin]] name=x\".path", "bin[name=x].path"),
            ("\"[bin.y] name=x\".z", "bin[name=x].y.z"),
            ("\"a.b\"[0]", "a.b[0]"),
        ] {
            let address = address(&block.parse().unwrap(), true);
            assert_eq!(address.to_string(), file);
        }
        let told = message("both sides changed \"[a.b]\".c (line 3 of the base)", true);
        assert_eq!(told, "both sides changed a.b.c (line 3 of the base)");
        let told = message("\"[a]\".\"\\\"b c\\\"\"[0].d would be lost", true);
        assert_eq!(told, "a.\"b c\"[0].d would be lost");
    }
}
