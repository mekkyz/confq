//! Turns entries into comments.

use super::on;
use super::proof::{Goes, Plan, prove};
use super::spot::{Spot, children, comma_behind, is_rest, lines_between};
use super::words::sign;
use crate::editor::{InDocument, read_again};
use crate::entries::Places;
use crate::expected::Checked;
use crate::lines::{line_end, slice};
use crate::path::Path;
use crate::problem::{Problem, Result};
use crate::toml::Origin;
use crate::tree::{Kind, NodeId, Style};
use std::cmp::Reverse;
use std::collections::HashSet;

/// The new text, and the entries that are comments now.
type Off = (String, Checked, Vec<(usize, Path)>);

/// An entry that becomes a comment.
struct Going<'t> {
    start: usize,
    end: usize,
    document: usize,
    path: Path,
    spot: Spot<'t>,
}

pub(super) fn switch_off(places: &Places, wanted: &[(usize, Path)]) -> InDocument<Off> {
    let mut found = Vec::new();
    for (document, path) in wanted {
        let in_document = |problem| (*document, problem);
        let spot = Spot::find(places, *document, path).map_err(in_document)?;
        let (start, end) = spot.lines(places, path).map_err(in_document)?;
        found.push(Going {
            start,
            end,
            document: *document,
            path: path.clone(),
            spot,
        });
    }
    found.sort_by_key(|going| (going.start, Reverse(going.end)));
    // what is in another one goes with it
    let mut last = None;
    found.retain(|going| {
        let is_new = last.is_none_or(|last| going.start >= last);
        last = last.max(Some(going.end));
        is_new
    });
    let first = found.first().map_or(0, |going| going.document);
    let mut plans = Vec::new();
    let mut goes = Goes::default();
    for going in &found {
        let plan = as_comment(places, (going.start, going.end), &going.path);
        plans.push(plan.map_err(|problem| (going.document, problem))?);
        goes.before.extend(going.spot.key.into_iter().chain([going.spot.value]));
    }
    let in_first = |problem| (first, problem);
    with_empty_ones(places, &found, &mut goes, &mut plans)?;
    plans.extend(last_commas(places, &found, &goes));
    let (text, checked) = prove(places, &plans, &goes).map_err(in_first)?;
    let line = |going: &Going| places.tree.line(going.start.try_into().unwrap_or(u32::MAX));
    check_way_back(places, &text, &found.iter().map(line).collect::<Vec<_>>()).map_err(in_first)?;
    let done = found.into_iter().map(|going| (going.document, going.path));
    Ok((text, checked, done.collect()))
}

/// These lines with a sign in front of each, below each other.
fn as_comment(places: &Places, (start, end): (usize, usize), path: &Path) -> Result<Plan> {
    let lines = lines_between(places.text, start, end);
    let is_action = |line: &str| ["{{", "{%"].iter().any(|mark| line.contains(mark));
    if places.tree.is_template() && lines.iter().any(|(_, line)| is_action(line)) {
        let message = format!("{path} has a template action in it, which would still run in a comment");
        return Err(Problem::new("template-action", message, "change the template itself"));
    }
    let blanks = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let filled = lines.iter().filter(|(_, line)| !line.trim().is_empty());
    let indentation = filled.map(|(_, line)| slice(line, 0, blanks(line)));
    let indentation = indentation.min_by_key(|blanks| blanks.len()).unwrap_or_default();
    let sign = sign(places);
    let (mut text, mut comments, mut at) = (String::new(), Vec::new(), start);
    for (line_start, line) in lines {
        text.push_str(slice(places.text, at, line_start));
        let comment = match line.strip_prefix(indentation) {
            _ if line.is_empty() => sign.to_string(),
            Some(rest) => format!("{sign} {rest}"),
            None => {
                let number = places.tree.line(line_start.try_into().unwrap_or(u32::MAX));
                let message = format!("the blanks at the start of line {number} would get lost");
                return Err(Problem::new("other-blanks", message, "change it in your editor"));
            }
        };
        text.push_str(indentation);
        text.push_str(&comment);
        comments.push(comment);
        at = line_start + line.len();
    }
    Ok(Plan::new(start, end, text, comments))
}

/// A map or a list of YAML that loses its last entry becomes `{}` or `[]`, and a table without a header is gone.
fn with_empty_ones(places: &Places, found: &[Going], goes: &mut Goes, plans: &mut Vec<Plan>) -> InDocument<()> {
    let tree = places.tree;
    let mut known = HashSet::new();
    for going in found {
        let mut child = going.spot.value;
        while let Some(around) = tree.parent(child).filter(|around| known.insert(*around)) {
            let is_empty = tree.children(around).all(|child| goes.before.contains(&child));
            if !is_empty {
                break;
            }
            // `remote` has no header next to `[remote "origin"]`, and a list of INI is only its items
            let is_of_items = tree.node(child).is_collection() || tree.node(around).kind == Kind::List;
            let is_only_a_name = matches!(tree.origin(around), Some(Origin::Implied | Origin::Dotted))
                || tree.is_settings() && is_of_items;
            if is_only_a_name && let Some(entry) = own_entry(places, around) {
                goes.before.extend(entry);
                child = around;
                continue;
            }
            if tree.dialect().is_none() && !tree.is_settings() && tree.node(around).style == Style::Block {
                let plan = empty(places, around, &going.path).map_err(|problem| (going.document, problem))?;
                plans.push(plan);
            }
            break;
        }
    }
    Ok(())
}

/// The key and the value of a table in its map.
fn own_entry(places: &Places, value: NodeId) -> Option<Vec<NodeId>> {
    let around = places.tree.parent(value)?;
    let (key, value) = children(places.tree, around)
        .into_iter()
        .find(|(_, own)| *own == value)?;
    Some(key.into_iter().chain([value]).collect())
}

fn empty(places: &Places, around: NodeId, path: &Path) -> Result<Plan> {
    let refused = |message: String| Problem::new("last-entry", message, "");
    let entry = places.entry_of(around).filter(|entry| entry.value == around);
    let entry = entry.ok_or_else(|| {
        let message = format!("{path} is the only entry of the document, and without it there is no data left");
        refused(message)
    })?;
    let node = places.node(around);
    let marks = [node.anchor, node.tag]
        .into_iter()
        .flatten()
        .map(|span| span.end as usize);
    let end = marks.fold(entry.mark.unwrap_or(entry.start), usize::max);
    if !is_rest(places, end, line_end(places.text, end)) {
        return Err(refused(format!(
            "{path} is the only entry of a map on the line of a dash"
        )));
    }
    let text = if node.kind == Kind::Map { " {}" } else { " []" };
    Ok(Plan::new(end, end, text.to_string(), Vec::new()))
}

/// JSON has no comma behind the last entry, so the one in front of the entries that go has to go too.
fn last_commas(places: &Places, found: &[Going], goes: &Goes) -> Vec<Plan> {
    let tree = places.tree;
    let mut known = HashSet::new();
    let mut plans = Vec::new();
    for around in found.iter().filter_map(|going| tree.parent(going.spot.value)) {
        if !tree.is_json() || !known.insert(around) {
            continue;
        }
        let entries = children(tree, around);
        let last = entries.last().map(|(_, value)| *value);
        let is_open =
            last.is_some_and(|last| goes.before.contains(&last) && comma_behind(places, places.end(last)).is_none());
        let left = entries.iter().rev().find(|(_, value)| !goes.before.contains(value));
        if let Some(comma) = left
            .filter(|_| is_open)
            .and_then(|(_, value)| comma_behind(places, places.end(*value)))
        {
            plans.push(Plan::new(comma, comma + 1, String::new(), Vec::new()));
        }
    }
    plans
}

/// Switches everything on again, and has to get the same bytes.
fn check_way_back(places: &Places, text: &str, lines: &[usize]) -> Result<()> {
    let tree = read_again(text, places.tree.syntax);
    let here = Places::new(&tree);
    let first = lines.first().copied().unwrap_or(1);
    let back = match lines {
        [line] => on::by_line(&here, *line),
        lines => on::by_lines(&here, lines),
    };
    match back {
        Ok(back) if back.text == places.text => Ok(()),
        _ => Err(no_way_back(first)),
    }
}

fn no_way_back(line: usize) -> Problem {
    let message = "the entry could not be switched on again exactly as it is now";
    let hint = match line {
        1 => String::new(),
        _ => format!("look at the comments around line {line}, one of them would count to it"),
    };
    Problem::new("no-way-back", message, hint)
}
