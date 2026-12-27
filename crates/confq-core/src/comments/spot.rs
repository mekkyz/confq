//! Where an entry stands: its first and its last line, and the comments above it.

use crate::entries::{Places, is_gap};
use crate::lines::{
    blanks_before, is_line_start, is_mark, line_end, line_start_of_text, next_line, skip_blanks, slice, text_start,
};
use crate::path::Path;
use crate::problem::{Problem, Result};
use crate::template;
use crate::toml::Statement;
use crate::tree::{Comment, Kind, NodeId, Style, TokenKind, Tree};

/// One entry of a map or a list.
#[derive(Clone, Copy, Debug)]
pub(super) struct Spot<'t> {
    pub(super) key: Option<NodeId>,
    pub(super) value: NodeId,
    /// The start of its key, its dash or its header.
    pub(super) start: usize,
    /// The end of its colon or its dash in YAML and JSON.
    pub(super) mark: Option<usize>,
    /// Only in TOML and HCL, and not in brackets.
    pub(super) statement: Option<&'t Statement>,
}

impl<'t> Spot<'t> {
    pub(super) fn find(places: &Places<'t>, document: usize, path: &Path) -> Result<Spot<'t>> {
        if path.is_empty() {
            let message = "this is the whole document, and a comment belongs to a key or an item";
            return Err(Problem::new("wrong-path", message, "name a key or an item in it"));
        }
        let found = template::own_value(places, document, path)?;
        Spot::of(places, found.key, found.value).ok_or_else(|| {
            let message = format!("{path} has no line of its own, it is only a part of longer names");
            Problem::new("no-line", message, "name a key in it")
        })
    }

    /// `None` for a table without a line of its own.
    pub(super) fn of(places: &Places<'t>, key: Option<NodeId>, value: NodeId) -> Option<Spot<'t>> {
        let tree = places.tree;
        let at = |start, mark, statement| {
            Some(Spot {
                key,
                value,
                start,
                mark,
                statement,
            })
        };
        if tree.is_settings() {
            let start = places.start(key.unwrap_or(value));
            return at(skip_blanks(places.text, places.line_start(start)), None, None);
        }
        if tree.dialect().is_none() {
            let entry = places.entry_of(value)?;
            return at(entry.start, entry.mark, None);
        }
        let statement = tree.statements().iter().find(|statement| statement.node == value);
        if let Some(statement) = statement {
            return at(statement.span.start as usize, None, Some(statement));
        }
        let is_in_brackets = tree
            .parent(value)
            .is_some_and(|around| tree.node(around).style == Style::Flow);
        let start = places.start(key.unwrap_or(value));
        is_in_brackets.then(|| at(start, None, None)).flatten()
    }

    /// The start of its first line if nothing else stands in front of it there. An item and its first key share a line.
    pub(super) fn line_start(&self, places: &Places, can_have_dash: bool) -> Option<usize> {
        let text = places.text;
        let blank = blanks_before(text, self.start);
        if is_line_start(text, blank) || blank == text_start(text) {
            return Some(blank);
        }
        let line = line_start_of_text(text, self.start);
        let before = slice(text, line, self.start);
        let is_dashes = places.tree.dialect().is_none() && !is_mark(before);
        let has_only_dashes = before.chars().all(|sign| matches!(sign, ' ' | '\t' | '-' | '?'));
        (can_have_dash && is_dashes && has_only_dashes).then_some(line)
    }

    /// The comments on the lines directly above it.
    pub(super) fn comments_above(&self, places: &Places<'t>) -> &'t [Comment] {
        let line = places.line_start(self.start);
        let first = places
            .comments
            .partition_point(|comment| (comment.span.start as usize) < line);
        let number = places.tree.line(u32::try_from(line).unwrap_or(u32::MAX));
        let count = places.tree.count_above(first, number);
        places.comments.get(first - count..first).unwrap_or_default()
    }

    /// The end of the entry with everything in it, before the comment on its last line.
    pub(super) fn end(&self, places: &Places) -> usize {
        let tree = places.tree;
        let end = match self.statement {
            Some(statement) => statement.span.end as usize,
            None => self.mark.unwrap_or_default(),
        };
        if tree.dialect().is_none() && !tree.is_settings() {
            return end.max(self.end_in_yaml(places));
        }
        let end = end.max(self.start);
        // the headers of tables inside of a table have no node of their own
        let below: std::collections::HashSet<NodeId> = tree.below(self.value).collect();
        let headers = tree
            .statements()
            .iter()
            .filter(|statement| below.contains(&statement.node));
        let headers = headers.map(|statement| statement.span.end as usize);
        let nodes = below.iter().map(|id| end_with_quote(places, *id));
        let end = headers.chain(nodes).fold(end, usize::max);
        match (self.key, tree.is_settings() && tree.node(self.value).is_collection()) {
            // a section without any name in it
            (Some(key), true) => end.max(end_of_header(places, key)),
            (Some(key), false) => end.max(places.end(key)),
            (None, _) => end,
        }
    }

    fn end_in_yaml(&self, places: &Places) -> usize {
        let value = places.node(self.value);
        let end = match self.key {
            Some(key) if places.is_absent(self.value) => places.end(key),
            _ => places.end(self.value),
        };
        let is_text = places.is_block_text(places.last_leaf(self.value));
        let end = match is_text {
            true if places.keeps_empty_lines(self.value) => places.end_without_break(self.value),
            true => slice(places.text, 0, end).trim_end().len(),
            false => end,
        };
        if value.style == Style::Flow || places.is_in_brackets(self.value) {
            return end;
        }
        // comments that are deeper than the entry belong to it
        let column = places.column(self.start);
        let below = places.comments_between(end, places.text.len()).iter();
        let next = |comment: &&Comment| {
            let start = comment.span.start as usize;
            let gap = slice(places.text, end, start);
            let is_near = |line: &str| line.trim().is_empty() || line.trim_start().starts_with('#');
            !comment.has_own_line || places.column(start) > column && gap.lines().skip(1).all(is_near)
        };
        let last = below.take_while(next).filter(|comment| comment.has_own_line).last();
        last.map_or(end, |last| last.span.end as usize)
    }

    /// From the start of its first line to the end of its last one. The entry has to be alone on them.
    pub(super) fn lines(&self, places: &Places, path: &Path) -> Result<(usize, usize)> {
        let end = self.end(places);
        let last = line_end(places.text, end);
        let start = self.line_start(places, false);
        let start = start.filter(|_| is_rest(places, end, last)).ok_or_else(|| {
            let message = format!("{path} shares a line with something else, so it cannot become a comment alone");
            Problem::new("shared-line", message, "").at(places.tree.place(self.start.try_into().unwrap_or(u32::MAX)))
        })?;
        Ok((start, last))
    }
}

/// True if only blanks, commas and comments stand here.
pub(super) fn is_rest(places: &Places, start: usize, end: usize) -> bool {
    let mut at = start;
    let is_blank = |start, end| {
        slice(places.text, start, end)
            .chars()
            .all(|sign| matches!(sign, ' ' | '\t' | ','))
    };
    for comment in places.comments_between(start, end) {
        if !is_blank(at, comment.span.start as usize) || comment.span.end as usize > end {
            return false;
        }
        at = comment.span.end as usize;
    }
    is_blank(at, end)
}

/// The quote behind a value of a `.env` file is no part of its node.
pub(super) fn end_with_quote(places: &Places, id: NodeId) -> usize {
    let end = places.end(id);
    let start = places.start(id);
    let before = slice(places.text, 0, start).chars().next_back();
    let quote = before.filter(|sign| places.tree.is_settings() && matches!(sign, '"' | '\''));
    let behind = slice(places.text, end, places.text.len()).chars().next();
    end + usize::from(quote.is_some() && quote == behind)
}

/// Behind the `]` of a section.
pub(super) fn end_of_header(places: &Places, key: NodeId) -> usize {
    let end = places.end(key);
    let rest = slice(places.text, end, line_end(places.text, end));
    rest.find(']').map_or(end, |at| end + at + 1)
}

/// The smallest map or list in brackets around a position.
pub(super) fn brackets_around(tree: &Tree, at: usize) -> Option<NodeId> {
    let mut found = None;
    for root in tree.roots() {
        let mut walk = tree.walk(root);
        while let Some(visit) = walk.next() {
            let crate::tree::Visit::Enter(id) = visit else { continue };
            let node = tree.node(id);
            let is_around = (node.span.start as usize) < at && at < node.span.end as usize;
            if node.style == Style::Flow && node.is_collection() && is_around {
                found = Some(id);
            }
            // the tables of TOML can be in several places
            let is_whole = node.style == Style::Flow || tree.dialect().is_none();
            if is_whole && !is_around && Some(id) != tree.first_root() {
                walk.leave_out(id);
            }
        }
    }
    found
}

/// The entries of a map or the items of a list, each with its key.
pub(super) fn children(tree: &Tree, around: NodeId) -> Vec<(Option<NodeId>, NodeId)> {
    match tree.node(around).kind {
        Kind::Map => tree.entries(around).map(|(key, value)| (Some(key), value)).collect(),
        _ => tree.children(around).map(|item| (None, item)).collect(),
    }
}

/// The comma behind an entry in brackets.
pub(super) fn comma_behind(places: &Places, at: usize) -> Option<usize> {
    let tokens = places.tree.tokens();
    let first = tokens.partition_point(|token| (token.span.start as usize) < at);
    let mut rest = tokens.get(first..).unwrap_or_default().iter();
    let next = rest.find(|token| !is_gap(token.kind))?;
    (next.kind == TokenKind::Comma).then_some(next.span.start as usize)
}

/// Each line with its start, without its line break.
pub(super) fn lines_between(text: &str, start: usize, end: usize) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut at = start;
    loop {
        let stop = line_end(text, at).min(end);
        found.push((at, slice(text, at, stop)));
        let next = next_line(text, at);
        if stop >= end || next <= at {
            return found;
        }
        at = next;
    }
}
