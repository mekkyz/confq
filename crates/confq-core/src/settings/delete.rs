//! Deletes keys and sections. Each one sees the text as if the ones before it were gone already.

use super::bash::OpenQuotes;
use super::change::{Open, Place, all_lines, change, name_of, other_data};
use super::together::Single;
use super::{BY_HAND, Reading, Settings, edit, slice_of};
use crate::change::{Action, Edit};
use crate::lines::{lines, slice, text_start};
use crate::path::{Path, Position, Step};
use crate::problem::{Note, Problem, Result};
use crate::text::{BYTE_ORDER_MARK, Span, offset};
use crate::tree::{Kind, NodeId};
use std::collections::{HashMap, HashSet};

/// A line of the text. The lines count from 1, so that 0 is above the first one.
#[derive(Clone, Copy)]
struct Line {
    span: Span,
    /// The line above and the one below that are left.
    above: usize,
    below: usize,
    /// The entry that it belongs to.
    entry: Option<usize>,
    /// Also if it is only a part of an entry with every missing quote in its place.
    is_in_entry: bool,
    is_gone: bool,
}

/// What is left of a text.
pub(super) struct Left<'open, 'text> {
    open: &'open Open<'text>,
    /// With one above the text and one below it.
    lines: Vec<Line>,
    entries: HashSet<usize>,
    sections: HashSet<usize>,
    /// For each list, how many items are left and the first place that is gone.
    lists: HashMap<NodeId, (usize, usize)>,
    /// What bash has open behind each line, as far as the lines are known.
    quotes: Vec<OpenQuotes>,
    /// True if bash finds the end of each quote in the same entry, whatever goes.
    is_always_closed: bool,
}

impl<'open, 'text> Left<'open, 'text> {
    pub(super) fn new(open: &'open Open<'text>) -> Left<'open, 'text> {
        let (text, reading) = (open.text, &open.reading);
        let start = text_start(text);
        let mut left = Left {
            open,
            lines: Vec::new(),
            entries: HashSet::new(),
            sections: HashSet::new(),
            lists: HashMap::new(),
            quotes: Vec::new(),
            is_always_closed: false,
        };
        let mut at = start;
        let spans = lines(slice(text, start, text.len())).map(|line| {
            at += line.len();
            Span::new(at - line.len(), at)
        });
        let end = Span::new(text.len(), text.len());
        for (number, span) in [Span::new(0, start)].into_iter().chain(spans).chain([end]).enumerate() {
            left.lines.push(Line {
                span,
                above: number.saturating_sub(1),
                below: number + 1,
                entry: None,
                is_in_entry: false,
                is_gone: false,
            });
        }
        let second = reading.second.iter().flat_map(|second| &second.entries);
        for (number, span) in second.map(|entry| (None, entry.span)) {
            left.mark(number, span);
        }
        for (number, entry) in reading.entries.iter().enumerate() {
            left.mark(Some(number), entry.span);
        }
        left.is_always_closed = open.settings.is_env() && left.has_only_closed_quotes();
        left
    }

    fn has_only_closed_quotes(&self) -> bool {
        let mut quotes = OpenQuotes::default();
        (1..self.last()).all(|number| {
            quotes.read(self.text(number));
            let goes_on = self.entry(number).is_some() && self.entry(number) == self.entry(number + 1);
            goes_on || quotes.is_at_start()
        })
    }

    fn mark(&mut self, entry: Option<usize>, span: Span) {
        let lines = self.number_at(span.start)..=self.last_of(span);
        for line in self.lines.get_mut(lines).unwrap_or_default() {
            (line.entry, line.is_in_entry) = (entry, true);
        }
    }

    /// The number of the line around a place.
    fn number_at(&self, at: u32) -> usize {
        let is_before = |line: &Line| line.span.start <= at;
        let lines = self.lines.get(..self.last()).unwrap_or_default();
        lines.partition_point(is_before).saturating_sub(1).max(1)
    }

    /// The last line of an entry.
    fn last_of(&self, span: Span) -> usize {
        self.number_at(span.end.saturating_sub(1).max(span.start))
    }

    /// The number below the last line.
    fn last(&self) -> usize {
        self.lines.len().saturating_sub(1)
    }

    fn above(&self, number: usize) -> usize {
        self.lines.get(number).map_or(0, |line| line.above)
    }

    fn below(&self, number: usize) -> usize {
        self.lines.get(number).map_or(self.last(), |line| line.below)
    }

    /// Empty above the first line and below the last one.
    fn text(&self, number: usize) -> &'text str {
        let line = self.lines.get(number).filter(|_| number > 0);
        line.map_or("", |line| slice_of(self.open.text, line.span))
    }

    fn entry(&self, number: usize) -> Option<usize> {
        self.lines.get(number)?.entry
    }

    /// False for a line such as `[core] bare = true`, where a header comes first.
    fn starts_entry(&self, number: usize) -> bool {
        let entry = self
            .entry(number)
            .and_then(|entry| self.open.reading.entries.get(entry));
        let line = self.lines.get(number).map(|line| line.span.start);
        entry.is_some_and(|entry| Some(entry.span.start) == line)
    }

    fn is_comment(&self, number: usize) -> bool {
        is_comment(self.open.settings, self.text(number).trim_start())
    }

    /// `None` if this place needs the text without the ones before it.
    pub(super) fn delete(&mut self, path: &Path) -> Result<Option<Single>> {
        let path = &self.open.exact(path)?;
        let entries = match self.open.place(path)? {
            Place::Section => {
                let id = self.open.settings.id_of(path.steps().iter().filter_map(Step::as_key));
                let headers = self.open.sections().headers(&id);
                if !headers.iter().any(|number| self.sections.contains(number)) {
                    return self.section(path).map(Some);
                }
                return Ok(None);
            }
            Place::Entries(entries) => entries,
        };
        if entries.iter().any(|at| self.entries.contains(at)) || !self.is_same_item(path)? {
            return Ok(None);
        }
        self.entries(path, &entries).map(Some)
    }

    /// True if the path still leads to the same item. A list of git is a single value as soon as only one line of it is left.
    fn is_same_item(&mut self, path: &Path) -> Result<bool> {
        let (tree, found) = (&self.open.tree, self.open.tree.find(0, path)?.value);
        let list = tree
            .parent(found)
            .filter(|around| tree.node(*around).kind == Kind::List);
        let Some((list, index)) = list.zip(path.steps().last().and_then(Step::as_position)) else {
            return Ok(true);
        };
        let Position::At(index) = index else {
            return Ok(false);
        };
        let count = || (tree.children(list).count(), usize::MAX);
        let (left, first_gone) = self.lists.entry(list).or_insert_with(count);
        if index > *first_gone || *left < 2 && *first_gone < usize::MAX {
            return Ok(false);
        }
        *left = left.saturating_sub(1);
        *first_gone = index;
        Ok(true)
    }

    pub(super) fn entries(&mut self, path: &Path, entries: &[usize]) -> Result<Single> {
        let (open, reading) = (self.open, &self.open.reading);
        for at in entries.iter().rev() {
            let entry = reading.entries.get(*at).ok_or_else(other_data)?;
            if entry.is_beside_header(open.text) {
                let message = format!("{} is on the line of its section", open.path_of_entry(*at));
                return Err(Problem::new("unsure-value", message, BY_HAND).at(reading.place(entry.span)));
            }
            reading.check_entry(entry)?;
            let above = self.entry(self.above(self.number_at(entry.span.start)));
            open.check_end(*at, above, true)?;
        }
        let mut notes = Vec::new();
        // from the last one to the first one, so a comment above all of them is above the last one that goes
        for at in entries.iter().rev() {
            for note in self.take(*at) {
                if !notes.contains(&note) {
                    notes.push(note);
                }
            }
        }
        Ok(Single {
            edits: Vec::new(),
            notes,
            change: change(path, Action::Delete),
        })
    }

    /// Takes the lines of an entry out, with its comments.
    fn take(&mut self, at: usize) -> Vec<Note> {
        let (open, reading) = (self.open, &self.open.reading);
        let Some(entry) = reading.entries.get(at) else {
            return Vec::new();
        };
        let (first, last) = (self.number_at(entry.span.start), self.last_of(entry.span));
        let mut notes = Vec::new();
        let top = self.comments_above(first);
        let is_followed = self.starts_entry(self.below(last));
        if top < first && is_followed {
            let message = "the comment above stays, because it can be about the lines below it too";
            notes.push(Note::new(message));
        }
        if entry.has_other_name(open.text) {
            let old = entry.value.map_or("", |value| slice_of(open.text, value));
            let note = open.note_replaced(entry, old);
            notes.extend(note.map(|note| note.at(reading.place(entry.span))));
        }
        let quote = if open.settings.is_env() && !self.is_always_closed {
            self.quotes_above(first).note(reading, entry.key)
        } else {
            None
        };
        self.entries.insert(at);
        if !self.has_twin(at) {
            let users = open.users(at).into_iter().filter(|user| !self.entries.contains(user));
            let message = format!("{} is gone, but this value uses it", entry.key);
            notes.extend(users.filter_map(|user| open.note_at_user(user, message.clone())));
        }
        notes.extend(quote);
        let (first, last) = self.without_double_gap(if is_followed { first } else { top }, last);
        self.remove(first, last);
        notes
    }

    /// True if another entry with the same key in the same section is left.
    fn has_twin(&self, at: usize) -> bool {
        let (settings, reading) = (self.open.settings, &self.open.reading);
        let Some(own) = reading.entries.get(at) else {
            return false;
        };
        let id = settings.id_of_section(own.section);
        let is_same = |number: &usize| {
            let other = reading.entries.get(*number).map(|other| settings.id_of_key(other.key));
            !self.entries.contains(number) && other.is_some_and(|other| other == settings.id_of_key(own.key))
        };
        let same = self.open.sections().named(id, settings.id_of_name(own.key));
        same.iter().any(is_same)
    }

    /// The header with all keys below it, in every part of the file.
    pub(super) fn section(&mut self, path: &Path) -> Result<Single> {
        let (open, reading) = (self.open, &self.open.reading);
        let id = open.settings.id_of(path.steps().iter().filter_map(Step::as_key));
        let mut parts = Vec::new();
        let mut gone = Vec::new();
        for number in open.sections().headers(&id) {
            let section = reading.sections.get(*number).ok_or_else(other_data)?;
            let is_left = |at: &usize| !self.entries.contains(at);
            let entries: Vec<usize> = reading.entries_below(*number).filter(is_left).collect();
            let last = entries.last().and_then(|last| reading.entries.get(*last));
            let end = last.map_or(section.end, |last| last.span.end as usize);
            let is_inside = |include: &&Span| (section.start..end).contains(&(include.start as usize));
            if let Some(include) = reading.includes.iter().find(is_inside) {
                let message = format!(
                    "the section {} has an !include between its keys, and it can be about more than them",
                    name_of(path)
                );
                return Err(Problem::new("unsure-value", message, BY_HAND).at(reading.place(*include)));
            }
            let first = self.number_at(offset(section.start));
            let last = last.map_or(first, |last| self.last_of(last.span));
            parts.push(self.without_double_gap(self.comments_above(first), self.comments_below(last)));
            gone.extend(entries);
        }
        self.sections.extend(open.sections().headers(&id));
        self.entries.extend(gone);
        for (first, last) in parts {
            self.remove(first, last);
        }
        Ok(Single {
            edits: Vec::new(),
            notes: Vec::new(),
            change: change(path, Action::Delete),
        })
    }

    /// The first of the comments directly above a line, or the line itself. The ones at the start of the file belong to the file.
    fn comments_above(&self, number: usize) -> usize {
        let is_own = |above: &usize| {
            let is_in_entry = self.lines.get(*above).is_some_and(|line| line.is_in_entry);
            *above > 0 && !is_in_entry && self.is_comment(*above)
        };
        let mut first = number;
        // the last line of a value can start with a # too
        while let Some(above) = Some(self.above(first)).filter(is_own) {
            first = above;
        }
        if self.above(first) == 0 { number } else { first }
    }

    /// The last of the comments directly below a section, but not the ones of the next header.
    fn comments_below(&self, number: usize) -> usize {
        let mut last = number;
        loop {
            let below = self.below(last);
            if below == self.last() || self.text(below).trim().is_empty() {
                return last;
            }
            if !self.is_comment(below) {
                return number;
            }
            last = below;
        }
    }

    /// Two groups keep one blank line between them, and the file does not end with blank lines.
    fn without_double_gap(&self, first: usize, last: usize) -> (usize, usize) {
        let (above, below) = (self.above(first), self.below(last));
        let is_gap = |newline: &str| {
            let before = self.above(above);
            self.text(above) == newline && self.text(before).ends_with(newline)
        };
        if above > 0 && !is_gap("\n") && !is_gap("\r\n") {
            return (first, last);
        }
        if below < self.last() {
            let is_blank = self.text(below).trim().is_empty();
            return (first, if is_blank { below } else { last });
        }
        let mut start = first;
        let is_empty =
            |number: usize| self.above(number) > 0 && self.text(number).trim_matches(['\n', '\r']).is_empty();
        while is_empty(self.above(start)) {
            start = self.above(start);
        }
        (start, last)
    }

    fn remove(&mut self, first: usize, last: usize) {
        for number in first..=last {
            let Some(line) = self.lines.get_mut(number).filter(|line| !line.is_gone) else {
                continue;
            };
            line.is_gone = true;
            let (above, below) = (line.above, line.below);
            if let Some(line) = self.lines.get_mut(above) {
                line.below = below;
            }
            if let Some(line) = self.lines.get_mut(below) {
                line.above = above;
            }
        }
    }

    /// What bash has open in front of a line.
    fn quotes_above(&mut self, number: usize) -> OpenQuotes {
        let above = self.above(number);
        if self.quotes.len() > number {
            self.quotes.truncate(above + 1);
        }
        if self.quotes.is_empty() {
            let mut first = OpenQuotes::default();
            if self.open.text.starts_with(BYTE_ORDER_MARK) {
                first.read(BYTE_ORDER_MARK);
            }
            self.quotes.push(first);
        }
        while self.quotes.len() <= above {
            let next = self.quotes.len();
            let line = self.lines.get(next).copied();
            // the ones that are gone are skipped, because nothing asks for them
            let mut quotes = self.quotes.get(self.above(next)).copied().unwrap_or_default();
            quotes.read(self.text(next));
            let entry = line.and_then(|line| line.entry);
            if let Some(entry) = entry.filter(|entry| self.entry(next + 1) != Some(*entry)) {
                quotes.end_entry(entry);
            }
            self.quotes.push(quotes);
        }
        self.quotes.get(above).copied().unwrap_or_default()
    }

    /// The lines that are gone.
    pub(super) fn edits(&self) -> Vec<Edit> {
        let mut spans: Vec<Span> = Vec::new();
        for line in self.lines.iter().filter(|line| line.is_gone) {
            match spans.last_mut().filter(|last| last.end == line.span.start) {
                Some(last) => last.end = line.span.end,
                None => spans.push(line.span),
            }
        }
        spans.into_iter().map(|span| edit(span, String::new())).collect()
    }

    /// All other entries have to be as they were.
    pub(super) fn prove(self, after: &Reading) -> Result<()> {
        let settings = self.open.settings;
        let expected = all_lines(settings, &self.open.reading, |number, _| {
            !self.entries.contains(&number)
        });
        if all_lines(settings, after, |_, _| true) == expected {
            Ok(())
        } else {
            Err(other_data())
        }
    }
}

fn is_comment(settings: Settings, line: &str) -> bool {
    line.starts_with('#') || line.starts_with(';') && !settings.is_env()
}
