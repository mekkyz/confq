//! Turns comment lines back into the entry that is in them.

use super::proof::{Goes, Plan, compare};
use super::spot::{Spot, brackets_around, children, comma_behind};
use crate::editor::read_again;
use crate::entries::Places;
use crate::expected::Checked;
use crate::lines::{is_line_start, line_end, line_start_of_text, next_line, slice};
use crate::path::{Path, Step};
use crate::problem::{Problem, Result};
use crate::second_opinion;
use crate::text::{Span, line_start};
use crate::toml::Dialect;
use crate::tree::{Comment, Kind, NodeId, Style, Syntax, Tree};
use std::collections::BTreeMap;

/// More lines than this are hardly one entry.
const MOST_LINES: usize = 2000;

/// A text with one more entry.
pub(super) struct Revived {
    /// In the order of the text.
    pub(super) places: Vec<(usize, Path)>,
    pub(super) text: String,
    pub(super) checked: Checked,
}

/// `None` if the entry is there already and no comment has it.
pub(super) fn by_path(places: &Places, document: usize, path: &Path) -> Result<Option<(String, Checked)>> {
    let last = path.steps().last();
    let is_there = places.tree.find(document, path).is_ok();
    let Some(last) = last.filter(|last| !matches!(last, Step::NewItem)) else {
        let message = "only a key or an item with its number can be switched on";
        return Err(Problem::new("wrong-path", message, ""));
    };
    let region = region(places, document, path);
    let mut found: Vec<(usize, Revived)> = Vec::new();
    let mut reason = None;
    for (number, comment) in places.comments.iter().enumerate() {
        if !region.contains(comment.span) || !can_have(places, comment, last) {
            continue;
        }
        let line = places.tree.line(comment.span.start);
        if is_there && last.as_key().is_some() {
            if lines_of(places, number).iter().any(|lines| lines.has_key(places, last)) {
                let old = places.tree.find(document, path)?;
                let old = places.tree.first_line_of(&old);
                let message = format!(
                    "{path} is there already on line {old}, so the one in the comment on line {line} cannot come too"
                );
                return Err(Problem::new("is-on", message, "switch that one off first"));
            }
            continue;
        }
        match switch_on(places, number) {
            Ok(done) if is_at(&done, places, document, path) => {
                if is_inside(places, number) {
                    let message = "it belongs to the switched-off entry above it";
                    let place = places.tree.place(comment.span.start);
                    let problem = Problem::new("inside-switched-off", message, "").at(place);
                    reason.get_or_insert((line, problem));
                } else {
                    found.push((line, done));
                }
            }
            Ok(_) => {}
            Err(problem) => {
                let has_key = || lines_of(places, number).iter().any(|lines| lines.has_key(places, last));
                if last.as_key().is_some() && has_key() {
                    reason.get_or_insert((line, problem));
                }
            }
        }
    }
    match (found.len(), reason) {
        (0, _) if is_there => Ok(None),
        (0, Some((line, problem))) => Err(problem.during(format!("the comment on line {line} cannot become {path}"))),
        (0, None) => {
            let message = format!("no comment here has a switched-off {path}");
            Err(Problem::new("no-switched-off", message, ""))
        }
        (1, _) => Ok(found.pop().map(|(_, done)| (done.text, done.checked))),
        _ => {
            let lines: Vec<String> = found.iter().map(|(line, _)| line.to_string()).collect();
            let message = format!("{path} is in the comments on the lines {}", lines.join(" and "));
            let first = found.first().and_then(|(line, _)| {
                let mut comments = places
                    .comments
                    .iter()
                    .map(|comment| places.tree.place(comment.span.start));
                comments.find(|place| place.line == *line)
            });
            let problem = Problem::new("several-switched-off", message, "");
            Err(match first {
                Some(place) => problem.at(place),
                None => problem,
            })
        }
    }
}

pub(super) fn by_line(places: &Places, line: usize) -> Result<Revived> {
    let is_here = |comment: &Comment| comment.has_own_line && places.tree.line(comment.span.start) == line;
    match places.comments.iter().position(is_here) {
        Some(number) => switch_on(places, number),
        None => {
            let message = format!("line {line} is no comment");
            Err(Problem::new(
                "no-switched-off",
                message,
                "name the first line of the switched-off entry",
            ))
        }
    }
}

/// `services[1]` and `services.1` can be the same place.
fn is_at(done: &Revived, places: &Places, document: usize, path: &Path) -> bool {
    let after = read_again(&done.text, places.tree.syntax);
    let value = |document, path: &Path| after.find(document, path).ok().filter(|found| found.alias.is_none());
    let [(own, exact)] = done.places.as_slice() else {
        return false;
    };
    let same = value(document, path).zip(value(*own, exact));
    *own == document && same.is_some_and(|(one, two)| one.value == two.value)
}

/// True for a line of a longer entry that is switched off, such as `c = 3` below `[d]`.
fn is_inside(places: &Places, number: usize) -> bool {
    const FARTHEST: usize = 200;
    let Some(own) = places.comments.get(number) else {
        return false;
    };
    let mut line = places.tree.line(own.span.start);
    for above in (number.saturating_sub(FARTHEST)..number).rev() {
        let Some(comment) = places.comments.get(above) else {
            return false;
        };
        let here = places.tree.line(comment.span.start);
        if !comment.has_own_line || here + 1 != line {
            return false;
        }
        line = here;
        let covers = |lines: &Lines| lines.end > own.span.start as usize;
        if lines_of(places, above).iter().any(covers) {
            return true;
        }
    }
    false
}

/// Where the comments of a map in YAML can be. Other files are searched as a whole.
fn region(places: &Places, document: usize, path: &Path) -> Span {
    let tree = places.tree;
    let whole = match tree.documents().len() {
        0 | 1 => Span::new(0, places.text.len()),
        _ => places.region(document).span,
    };
    let around = path
        .split_last()
        .map(|(around, _)| around)
        .filter(|around| !around.is_empty());
    let around = around.and_then(|around| tree.find(document, &around).ok());
    let Some(around) = around.filter(|_| tree.dialect().is_none() && !tree.is_settings()) else {
        return whole;
    };
    let start = places
        .start(around.value)
        .min(around.key.map_or(usize::MAX, |key| places.start(key)));
    let mut here = Some(around.value);
    while let Some(id) = here {
        if let Some(next) = tree.node(id).next {
            return Span::new(start, places.start(next));
        }
        here = tree.parent(id);
    }
    Span::new(start, whole.end as usize)
}

/// Saves the longer look at each comment without this name.
fn can_have(places: &Places, comment: &Comment, last: &Step) -> bool {
    let raw = places.tree.raw(comment.span);
    let is_line = comment.has_own_line && !raw.starts_with("/*");
    is_line
        && match last.as_key() {
            Some(key) => raw.contains(key) || raw.contains('\\'),
            None => true,
        }
}

/// Comment lines without their signs, which are one entry together.
struct Lines {
    start: usize,
    end: usize,
    /// With the old line breaks.
    text: String,
    /// What stands around the text so that it can be read alone.
    before: &'static str,
    behind: &'static str,
}

/// How the entries around a comment are written.
#[derive(Clone, Copy)]
struct Around {
    brackets: Option<NodeId>,
    before: &'static str,
    behind: &'static str,
}

impl Around {
    fn of(places: &Places, at: usize) -> Around {
        let tree = places.tree;
        let brackets = brackets_around(tree, at);
        let is_map = brackets.map(|id| tree.node(id).kind == Kind::Map);
        let (before, behind) = match (is_map, tree.dialect()) {
            (None, _) => ("", ""),
            (Some(true), None) => ("{\n", "\n}"),
            (Some(false), None) => ("[\n", "\n]"),
            (Some(true), Some(_)) => ("x = {\n", "\n}\n"),
            (Some(false), Some(_)) => ("x = [\n", "\n]\n"),
        };
        Around {
            brackets,
            before,
            behind,
        }
    }
}

impl Lines {
    fn whole(&self) -> String {
        format!("{}{}{}", self.before, self.text, self.behind)
    }

    fn has_key(&self, places: &Places, last: &Step) -> bool {
        let whole = self.whole();
        let tree = read_again(&whole, places.tree.syntax);
        let entry = only_entry(&tree, !self.before.is_empty());
        match entry {
            Some((Some(key), _)) => Some(&*tree.value(key)) == last.as_key(),
            // the number of an item is known only when it is there
            Some((None, _)) => last.as_key().is_none(),
            None => false,
        }
    }
}

/// The only entry of a text that has no other one.
fn only_entry(tree: &Tree, is_in_brackets: bool) -> Option<(Option<NodeId>, NodeId)> {
    let [document] = tree.documents() else { return None };
    let root = document.root.filter(|_| tree.problems().is_empty())?;
    let only = |around: NodeId| match children(tree, around).as_slice() {
        [only] if tree.node(around).is_collection() => Some(*only),
        _ => None,
    };
    if is_in_brackets {
        return match tree.dialect() {
            Some(_) => only(only(root)?.1),
            None => only(root),
        };
    }
    // a block of HCL comes after the ones in it
    let first = tree.statements().iter().min_by_key(|statement| statement.span.start);
    let Some(first) = first.filter(|_| tree.dialect().is_some()) else {
        let (key, value) = only(root)?;
        let is_section = tree.is_settings() && tree.node(value).is_collection();
        // a header of git can have two names
        let headers = tree
            .text()
            .lines()
            .filter(|line| line.trim_start().starts_with('['))
            .count();
        return (!is_section || headers == 1).then_some((key, value));
    };
    // `a` and `b` in `[a.b]` have nothing else in them
    let (mut key, mut here) = (None, root);
    while here != first.node {
        (key, here) = only(here)?;
    }
    Some((key, here))
}

/// The lines below a comment that belong to the same entry, without the signs. Both `# a` and `#a` are tried.
fn lines_of(places: &Places, number: usize) -> Vec<Lines> {
    let Some(first) = places.comments.get(number) else {
        return Vec::new();
    };
    let raw = places.tree.raw(first.span);
    let sign = ["//", "#", ";"].into_iter().find(|sign| raw.starts_with(sign));
    let Some(sign) = sign else { return Vec::new() };
    let around = Around::of(places, first.span.start as usize);
    let signs = [format!("{sign} "), sign.to_string()];
    signs
        .iter()
        .filter_map(|start| longest(places, number, (sign, start), around))
        .collect()
}

fn longest(places: &Places, number: usize, (sign, start): (&str, &str), around: Around) -> Option<Lines> {
    let text = places.text;
    let first = places.comments.get(number)?;
    let from = line_start_of_text(text, first.span.start as usize);
    let blanks = slice(text, from, first.span.start as usize);
    let (mut own, mut end) = (String::new(), from);
    let (mut best, mut good) = (None, None);
    let mut empty = Vec::new();
    let rest = places.comments.get(number..)?.iter().take(MOST_LINES);
    for comment in rest {
        let line = line_start_of_text(text, comment.span.start as usize);
        let is_next = line == from || is_line_start(text, line) && next_line(text, line_start(text, end)) == line;
        let raw = places.tree.raw(comment.span);
        let bare = match raw.strip_prefix(start) {
            _ if raw.trim_end() == sign && raw.len() == sign.len() => Some(""),
            bare => bare,
        };
        let is_alike = comment.has_own_line && slice(text, line, comment.span.start as usize) == blanks;
        let Some(bare) = bare.filter(|_| is_next && is_alike && comment.span.end as usize == line_end(text, line))
        else {
            break;
        };
        own.push_str(slice(text, end, line));
        if !bare.is_empty() {
            own.push_str(blanks);
            own.push_str(bare);
        }
        end = comment.span.end as usize;
        let lines = Lines {
            start: from,
            end,
            text: own.clone(),
            before: around.before,
            behind: around.behind,
        };
        if bare.trim().is_empty() {
            empty.push(lines);
            continue;
        }
        match look(places, &lines) {
            Look::Whole => {
                best = Some(lines);
                good = Some(());
                empty.clear();
            }
            Look::TooMany if good.is_some() => break,
            Look::TooMany | Look::Open => {}
        }
    }
    let best = best?;
    // empty lines at the end only count behind |+
    let is_behind = |lines: &Lines| lines.start == best.start && lines.end > best.end;
    let longer = empty.into_iter().rfind(is_behind);
    match longer {
        Some(longer) if has_more_text(places, &best, &longer) => Some(longer),
        _ => Some(best),
    }
}

enum Look {
    /// One entry that ends on the last line.
    Whole,
    /// More lines can make it one.
    Open,
    TooMany,
}

fn look(places: &Places, lines: &Lines) -> Look {
    let whole = lines.whole();
    let tree = read_again(&whole, places.tree.syntax);
    // our reader of HCL takes some words of a sentence as an expression
    if !tree.problems().is_empty() || second_opinion::mistake(&tree).is_some() {
        return Look::Open;
    }
    let is_in_brackets = !lines.before.is_empty();
    let Some((key, value)) = only_entry(&tree, is_in_brackets) else {
        return Look::TooMany;
    };
    if tree.is_hcl() && key.is_none() && is_word_of_sentence(tree.raw(tree.node(value).span)) {
        return Look::Open;
    }
    let inside = Places::new(&tree);
    let Some(spot) = Spot::of(&inside, key, value) else {
        return Look::Open;
    };
    let last = lines.before.len() + lines.text.rfind(['\n', '\r']).map_or(0, |at| at + 1);
    let first = lines.before.len();
    let is_first = line_start_of_text(&whole, spot.start) == first;
    match spot.lines(&inside, &Path::default()) {
        Ok((_, end)) if is_first && end >= last => Look::Whole,
        _ => Look::Open,
    }
}

/// True for `in`, and for an item such as `see below` that goes over a line without brackets or quotes around it.
fn is_word_of_sentence(item: &str) -> bool {
    let is_closed = item.contains(['[', '{', '(', '"']) || item.starts_with("<<");
    matches!(item, "in" | "for" | "if") || !is_closed && item.contains(['\n', '\r'])
}

fn has_more_text(places: &Places, short: &Lines, long: &Lines) -> bool {
    let value = |lines: &Lines| {
        let whole = lines.whole();
        let tree = read_again(&whole, places.tree.syntax);
        let (_, value) = only_entry(&tree, !lines.before.is_empty())?;
        let inside = Places::new(&tree);
        let leaf = inside.last_leaf(value);
        inside.keeps_empty_lines(value).then(|| tree.value(leaf).into_owned())
    };
    value(long).is_some_and(|long| value(short) != Some(long))
}

/// The text with the entry that starts in this comment. Everything else in it has to stay the same.
fn switch_on(places: &Places, number: usize) -> Result<Revived> {
    let near = Near::new(places.tree);
    let mut stopped = None;
    for lines in lines_of(places, number) {
        let commas = commas(places, number, &lines);
        let brackets = empty_brackets(places, &near, lines.start);
        for brackets in [None].into_iter().chain(brackets.map(Some)) {
            let plans = commas.iter().cloned().chain(brackets).collect();
            match revive(places, std::slice::from_ref(&lines), plans) {
                Ok(done) => return Ok(done),
                Err(problem) => {
                    stopped.get_or_insert(problem);
                }
            }
        }
    }
    Err(stopped.unwrap_or_else(no_entry))
}

fn no_entry() -> Problem {
    Problem::new("no-switched-off", "this comment is no switched-off entry", "")
}

/// Switches on the entries in all of these comments at once. Thousands of them one after the other would take minutes.
fn switch_on_all(places: &Places, numbers: &[usize]) -> Result<Revived> {
    let near = Near::new(places.tree);
    let (mut all, mut plans) = (Vec::new(), BTreeMap::new());
    for number in numbers {
        let lines = lines_of(places, *number).into_iter().next().ok_or_else(no_entry)?;
        let brackets = empty_brackets(places, &near, lines.start);
        let brackets = brackets.filter(|brackets| is_deeper(places, &lines, brackets.edit.span));
        // two entries can need the same comma in front of them
        for plan in commas(places, *number, &lines).into_iter().chain(brackets) {
            plans.insert(plan.edit.span, plan);
        }
        all.push(lines);
    }
    revive(places, &all, plans.into_values().collect())
}

/// True if the lines can be in the map or the list that these brackets stand for.
fn is_deeper(places: &Places, lines: &Lines, brackets: Span) -> bool {
    let column = |text: &str, start: usize| {
        slice(text, start, text.len()).len() - slice(text, start, text.len()).trim_start().len()
    };
    let line = line_start_of_text(places.text, brackets.start as usize);
    let (outer, own) = (column(places.text, line), column(&lines.text, 0));
    let is_item = lines.text.trim_start().starts_with('-');
    own > outer || own == outer && is_item && slice(places.text, line + outer, line + outer + 1) != "-"
}

/// The entries of all these paths at once. `None` if they have to be looked at one after the other.
pub(super) fn by_paths(places: &Places, wanted: &[(usize, Path)]) -> Option<Revived> {
    let mut numbers = Vec::new();
    for (document, path) in wanted {
        let last = path.steps().last()?;
        // the item with this number can be the one behind the comment
        if last.as_key().is_some() && places.tree.find(*document, path).is_ok() {
            continue;
        }
        let region = region(places, *document, path);
        let first = places
            .comments
            .partition_point(|comment| comment.span.start < region.start);
        let own = places.comments.iter().enumerate().skip(first);
        let own = own.take_while(|(_, comment)| comment.span.start < region.end);
        let has_key = |number: usize| lines_of(places, number).iter().any(|lines| lines.has_key(places, last));
        let mut own = own.filter(|(number, comment)| can_have(places, comment, last) && has_key(*number));
        let found = own.next().map(|(number, _)| number);
        if own.next().is_some() || found.is_some_and(|number| is_inside(places, number)) {
            return None;
        }
        numbers.extend(found.map(|number| (number, (*document, path.clone()))));
    }
    if numbers.is_empty() {
        return None;
    }
    numbers.sort_by_key(|(number, _)| *number);
    let (numbers, paths): (Vec<usize>, Vec<(usize, Path)>) = numbers.into_iter().unzip();
    let done = switch_on_all(places, &numbers).ok()?;
    let after = read_again(&done.text, places.tree.syntax);
    let value = |(document, path): &(usize, Path)| after.find(*document, path).ok().map(|found| found.value);
    let mut same = paths.iter().zip(&done.places);
    same.all(|(one, two)| value(one).is_some() && value(one) == value(two))
        .then_some(done)
}

/// The text with the entries that start on all these lines, for a look if it is the one from before.
pub(super) fn by_lines(places: &Places, lines: &[usize]) -> Result<Revived> {
    let number = |line: &usize| {
        let first = places
            .comments
            .partition_point(|comment| places.tree.line(comment.span.start) < *line);
        let rest = places.comments.iter().enumerate().skip(first);
        let mut own = rest.take_while(|(_, comment)| places.tree.line(comment.span.start) == *line);
        own.find(|(_, comment)| comment.has_own_line).map(|(number, _)| number)
    };
    let numbers: Option<Vec<usize>> = lines.iter().map(number).collect();
    switch_on_all(places, &numbers.ok_or_else(no_entry)?)
}

/// The lines as an entry, with the commas that it needs between its neighbours.
fn commas(places: &Places, number: usize, lines: &Lines) -> Vec<Plan> {
    let tree = places.tree;
    let mut own = Plan {
        edit: crate::change::Edit {
            span: Span::new(lines.start, lines.end),
            text: lines.text.clone(),
        },
        comments: None,
    };
    let at = places
        .comments
        .get(number)
        .map_or(0, |comment| comment.span.start as usize);
    let around = Around::of(places, at).brackets;
    // the entries of a map in HCL have lines of their own
    let needs_commas = |id: &NodeId| !tree.is_hcl() || tree.node(*id).kind == Kind::List;
    let Some(around) = around.filter(needs_commas) else {
        return vec![own];
    };
    let entries = children(tree, around);
    let before = entries
        .iter()
        .rev()
        .find(|(_, value)| places.end(*value) <= lines.start);
    let has_next = entries.iter().any(|(_, value)| places.start(*value) >= lines.end);
    let whole = lines.whole();
    let inside = read_again(&whole, tree.syntax);
    if let Some((_, value)) = only_entry(&inside, true).filter(|_| has_next) {
        let inside = Places::new(&inside);
        let end = inside.end(value);
        if comma_behind(&inside, end).is_none() && end >= lines.before.len() {
            own.edit.text.insert(end - lines.before.len(), ',');
        }
    }
    let mut plans = vec![own];
    if let Some((_, value)) = before.filter(|(_, value)| comma_behind(places, places.end(*value)).is_none()) {
        let end = places.end(*value);
        plans.push(Plan::new(end, end, ",".into(), Vec::new()));
    }
    plans
}

/// The nodes of a text in the order of their starts and of their ends.
struct Near<'t> {
    places: Places<'t>,
    starts: Vec<(usize, NodeId)>,
    ends: Vec<(usize, NodeId)>,
}

impl<'t> Near<'t> {
    fn new(tree: &'t Tree<'t>) -> Near<'t> {
        let places = Places::new(tree);
        let below = || tree.roots().flat_map(|root| tree.below(root));
        let mut starts: Vec<(usize, NodeId)> = below().map(|id| (places.start(id), id)).collect();
        let mut ends: Vec<(usize, NodeId)> = below().map(|id| (places.end(id), id)).collect();
        // what is further inside comes later
        starts.sort_by_key(|(start, _)| *start);
        ends.sort_by_key(|(end, _)| *end);
        Near { places, starts, ends }
    }

    /// The entry that starts on the line at this position.
    fn entry_at(&self, start: usize) -> Option<(Option<NodeId>, NodeId)> {
        let tree = self.places.tree;
        let end = line_end(tree.text(), start).max(start + 1);
        let is_here = |at: u32| (start..end).contains(&(at as usize));
        if tree.dialect().is_some()
            && let Some(statement) = tree.statements().iter().find(|statement| is_here(statement.span.start))
        {
            let mut entries = children(tree, tree.parent(statement.node)?).into_iter();
            return entries.find(|(_, value)| *value == statement.node);
        }
        let first = self.starts.partition_point(|(at, _)| *at < start);
        let on_line = self.starts.get(first..)?.iter().take_while(|(at, _)| *at < end);
        // a map starts where its first key does, but its own entry is further up
        let mut entries = on_line.filter_map(|(_, id)| {
            let mut entries = children(tree, tree.parent(*id)?).into_iter();
            let entry = entries.find(|(key, value)| *key == Some(*id) || value == id)?;
            let spot = Spot::of(&self.places, entry.0, entry.1)?;
            (spot.start >= start).then_some(entry)
        });
        let mut entry = entries.next()?;
        // `[remote "origin"]` has two names on its line
        while tree.is_settings()
            && let [(Some(key), value)] = children(tree, entry.1).as_slice()
            && is_here(tree.node(*key).outer_start)
        {
            entry = (Some(*key), *value);
        }
        Some(entry)
    }
}

/// The ` {}` or ` []` that stands for the entries which are all comments.
fn empty_brackets(places: &Places, near: &Near, at: usize) -> Option<Plan> {
    let tree = places.tree;
    if tree.dialect().is_some() || tree.is_settings() || tree.is_json() {
        return None;
    }
    let last = near.ends.partition_point(|(end, _)| *end <= at).checked_sub(1)?;
    let node = tree.node(near.ends.get(last)?.1);
    let start = node.span.start as usize;
    let is_empty = node.style == Style::Flow && matches!(tree.raw(node.span), "{}" | "[]");
    let has_blank = slice(places.text, start.checked_sub(1)?, start) == " ";
    (is_empty && has_blank).then(|| Plan::new(start - 1, start + 2, String::new(), Vec::new()))
}

/// The text after these changes, if it has exactly the entries in these lines more than before.
fn revive(places: &Places, all: &[Lines], plans: Vec<Plan>) -> Result<Revived> {
    let mut edits: Vec<_> = plans.iter().map(|plan| plan.edit.clone()).collect();
    edits.sort_by_key(|edit| edit.span);
    let text = places.edited(&edits)?;
    let after = read_again(&text, places.tree.syntax);
    after.check().map_err(Problem::without_place)?;
    let nothing = || {
        Problem::new(
            "no-switched-off",
            "the comment would not become an entry of its own",
            "",
        )
    };
    let near = Near::new(&after);
    let mut edits = edits.iter().peekable();
    let (mut added, mut removed) = (0, 0);
    let (mut goes, mut entries) = (Goes::default(), Vec::new());
    for lines in all {
        while let Some(edit) = edits.next_if(|edit| (edit.span.start as usize) < lines.start) {
            added += edit.text.len();
            removed += edit.span.len();
        }
        let (key, value) = near.entry_at(lines.start + added - removed).ok_or_else(nothing)?;
        goes.after.extend(new_entry(places.tree, &after, key, value));
        entries.push(value);
    }
    let checked = compare(places.tree, &after, &plans, &goes)?;
    let mut found = Vec::new();
    for value in entries {
        let (document, path) = after.locate_value(value);
        // a key that is there twice has no path of its own
        if after.find(document, &path).map_err(Problem::without_place)?.value != value {
            return Err(nothing());
        }
        found.push((document, path));
    }
    Ok(Revived {
        places: found,
        text,
        checked,
    })
}

/// The nodes that are new: the entry, or the table around it that only its name has made.
fn new_entry(before: &Tree, after: &Tree, key: Option<NodeId>, value: NodeId) -> std::collections::HashSet<NodeId> {
    let mut entry = (key, value);
    let has_implied = after
        .dialect()
        .is_some_and(|dialect| matches!(dialect, Dialect::Toml | Dialect::Hcl(_)))
        || matches!(after.syntax, Syntax::Settings(_));
    while has_implied && let Some(around) = after.parent(entry.1) {
        let (document, path) = after.locate_value(around);
        if path.is_empty() || before.find(document, &path).is_ok() {
            break;
        }
        let Some(outer) = after.parent(around) else { break };
        let own = children(after, outer).into_iter().find(|(_, value)| *value == around);
        let Some(own) = own else { break };
        entry = own;
    }
    entry.0.into_iter().chain([entry.1]).collect()
}
