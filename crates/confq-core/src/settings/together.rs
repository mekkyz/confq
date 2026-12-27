//! The same step for many values and names in `.env` and INI files. The text is read once for all of them, and it is proven once.

use super::bash::OpenQuotes;
use super::change::{Lines, Open, Place, all_lines, change, name_of, other_data};
use super::delete::Left;
use super::tree::parse_settings;
use super::{Entry, Form, Reading, Settings, edit, git, slice_of};
use crate::change::{Action, Change, Edit, apply};
use crate::editor::{Done, InDocument};
use crate::expected::Checked;
use crate::lines::slice;
use crate::path::{Path, Step};
use crate::problem::{Advice, Note, Problem, Result};
use crate::text::Span;
use crate::toml::{Round, Target};
use std::collections::{HashMap, HashSet};

/// What one place does.
pub(super) struct Single {
    pub(super) edits: Vec<Edit>,
    pub(super) notes: Vec<Note>,
    pub(super) change: Change,
}

/// Sets these values in their order, up to the first one that needs the new text. The whole text is proven only then.
/// A problem comes with the number of its place. `None` if fewer places have to be tried.
pub(crate) fn set(settings: Settings, text: &str, targets: &[Target], creates: bool) -> InDocument<Option<Round>> {
    let numbers: Vec<usize> = targets.iter().map(|target| target.number).collect();
    let open = opened(settings, text, &numbers)?;
    let mut setting = Setting::new(&open);
    let mut done = in_order(&numbers, targets, |target| setting.set(target, creates))?;
    setting.note_open_quotes(&mut done);
    let prove = |after: Result<&Reading>| setting.prove(after.map_err(|_| other_data())?);
    round(&open, &numbers, done, prove)
}

/// Deletes these keys and sections, in the same way as [`set`].
pub(crate) fn delete(settings: Settings, text: &str, places: &[(usize, &Path)]) -> InDocument<Option<Round>> {
    let numbers: Vec<usize> = places.iter().map(|(number, _)| *number).collect();
    let open = opened(settings, text, &numbers)?;
    let mut left = Left::new(&open);
    let mut done = in_order(&numbers, places, |(_, path)| left.delete(path))?;
    if let Some((_, single)) = done.first_mut() {
        single.edits = left.edits();
    }
    round(&open, &numbers, done, |after| left.prove(after?))
}

/// Gives these keys another name, in the same way as [`set`].
pub(crate) fn rename(
    settings: Settings,
    text: &str,
    places: &[(usize, &Path)],
    name: &str,
) -> InDocument<Option<Round>> {
    let numbers: Vec<usize> = places.iter().map(|(number, _)| *number).collect();
    let open = opened(settings, text, &numbers)?;
    let mut renaming = Renaming::new(&open, name);
    let done = in_order(&numbers, places, |(_, path)| renaming.rename(path))?;
    round(&open, &numbers, done, |after| renaming.prove(after?))
}

fn opened<'text>(settings: Settings, text: &'text str, numbers: &[usize]) -> InDocument<Open<'text>> {
    Open::new(settings, text).map_err(|problem| (numbers.first().copied().unwrap_or(0), problem))
}

/// One place after the other, up to the first one that has to wait or has a problem. The text without the others decides about it.
fn in_order<Place>(
    numbers: &[usize],
    places: &[Place],
    mut step: impl FnMut(&Place) -> Result<Option<Single>>,
) -> InDocument<Vec<(usize, Single)>> {
    let mut done = Vec::new();
    for (number, place) in numbers.iter().zip(places) {
        match step(place) {
            Ok(Some(single)) => done.push((*number, single)),
            Err(problem) if done.is_empty() => return Err((*number, problem)),
            Ok(None) | Err(_) => break,
        }
    }
    Ok(done)
}

/// Deletes the key on a line, also if it is there twice.
pub(crate) fn delete_on_line(settings: Settings, text: &str, line: usize) -> Result<Done> {
    let open = Open::new(settings, text)?;
    let mut left = Left::new(&open);
    let mut single = match open.section_on_line(line) {
        Some(section) => left.section(&open.path_of_section(section))?,
        None => {
            let at = open.entry_on_line(line)?;
            left.entries(&open.path_of_entry(at), &[at])?
        }
    };
    single.edits = left.edits();
    alone(&open, single, |after| left.prove(after?))
}

/// Makes the changes and proves them.
fn round(
    open: &Open,
    numbers: &[usize],
    done: Vec<(usize, Single)>,
    prove: impl FnOnce(Result<&Reading>) -> Result<()>,
) -> InDocument<Option<Round>> {
    let count = done.len();
    let first = numbers.first().copied().unwrap_or(0);
    if count == 0 {
        return Err((first, other_data()));
    }
    let mut edits = Vec::new();
    let mut changes = Vec::new();
    for (number, single) in done {
        edits.extend(single.edits);
        changes.push((number, single.change, single.notes));
    }
    edits.sort_by_key(|edit| edit.span);
    let proven = apply(open.text, &edits).and_then(|text| {
        let after = parse_settings(&text, open.settings);
        prove(match (&after.reading, after.problems.first()) {
            (Some(reading), _) => Ok(reading),
            (None, problem) => Err(problem.cloned().unwrap_or_else(other_data)),
        })?;
        let checked = Checked {
            nodes: after.first_root().map_or(0, |root| after.below(root).count()),
            comments: after.all_comments().len(),
        };
        drop(after);
        Ok((text, checked))
    });
    match proven {
        Ok((text, checked)) => Ok(Some(Round {
            text,
            checked,
            edits,
            done: changes,
            rest: numbers.get(count..).unwrap_or_default().to_vec(),
        })),
        Err(_) if count > 1 => Ok(None),
        Err(problem) => Err((first, problem)),
    }
}

/// The key on a line gets another name, also if it is there twice.
pub(crate) fn rename_on_line(settings: Settings, text: &str, line: usize, name: &str) -> Result<Done> {
    let open = Open::new(settings, text)?;
    let mut renaming = Renaming::new(&open, name);
    let single = match open.section_on_line(line) {
        Some(section) => renaming.section(&open.path_of_section(section))?,
        None => {
            let at = open.entry_on_line(line)?;
            renaming.entries(&open.path_of_entry(at), &[at])?
        }
    };
    alone(&open, single, |after| renaming.prove(after?))
}

/// One place as a step of its own.
fn alone(open: &Open, single: Single, prove: impl FnOnce(Result<&Reading>) -> Result<()>) -> Result<Done> {
    let round = round(open, &[0], vec![(0, single)], prove).map_err(|(_, problem)| problem)?;
    let round = round.ok_or_else(other_data)?;
    let (changes, notes): (_, Vec<_>) = round.done.into_iter().map(|(_, change, notes)| (change, notes)).unzip();
    Ok(Done {
        text: round.text,
        checked: round.checked,
        changes,
        notes: notes.concat(),
    })
}

/// A key with the value that it has after a step.
struct New<'step> {
    key: String,
    section: Vec<String>,
    value: &'step str,
}

impl New<'_> {
    fn is_at(&self, settings: Settings, reading: &Reading, entry: &Entry) -> bool {
        let value = entry.value.map(|value| settings.plain(slice_of(reading.text, value)));
        settings.id_of_key(entry.key) == self.key
            && settings.id_of_section(entry.section) == self.section
            && value.is_some_and(|value| value == self.value)
    }
}

/// Many new values of one text.
struct Setting<'open, 'text, 'step> {
    open: &'open Open<'text>,
    /// By the number of the entry.
    replaced: HashMap<usize, New<'step>>,
    /// Each with the number of the entry behind it.
    added: Vec<(usize, New<'step>)>,
    /// Where new lines are.
    places: HashSet<u32>,
    /// The sections with a change.
    sections: HashSet<Vec<String>>,
    /// A new key in a file of git can be written like the first one with a value. True if that one has another form now.
    has_other_form: bool,
    last: u32,
}

impl<'open, 'text, 'step> Setting<'open, 'text, 'step> {
    fn new(open: &'open Open<'text>) -> Setting<'open, 'text, 'step> {
        Setting {
            open,
            replaced: HashMap::new(),
            added: Vec::new(),
            places: HashSet::new(),
            sections: HashSet::new(),
            has_other_form: false,
            last: 0,
        }
    }

    /// `None` if this place needs the text with the changes before it.
    fn set(&mut self, target: &Target<'step>, creates: bool) -> Result<Option<Single>> {
        let (open, settings) = (self.open, self.open.settings);
        let path = open.exact(target.path)?;
        let (edit, notes, changed) = open.set(&path, target.value, creates)?;
        let keys: Vec<&str> = path.steps().iter().filter_map(Step::as_key).collect();
        let (key, around) = keys.split_last().ok_or_else(other_data)?;
        let new = New {
            key: settings.id_of_key(key),
            section: settings.id_of(around.iter().copied()),
            value: target.value,
        };
        let start = edit.span.start;
        let is_ready = match changed {
            // bash reads the lines from top to bottom
            _ if settings.is_env() && start < self.last => false,
            Some(number) => !self.replaced.contains_key(&number),
            None => !self.sections.contains(&new.section) && !self.places.contains(&start) && !self.has_other_form,
        };
        if !is_ready {
            return Ok(None);
        }
        self.last = start;
        self.sections.insert(new.section.clone());
        let entries = &open.reading.entries;
        let is_first = |number: usize| !entries.iter().take(number).any(|entry| entry.value.is_some());
        let action = match changed {
            Some(number) => {
                let old = entries.get(number).and_then(|entry| entry.value);
                let is_empty = old.is_none_or(|old| old.is_empty()) || target.value.is_empty();
                self.has_other_form |= is_empty && settings.form == Form::Git && is_first(number);
                self.replaced.insert(number, new);
                Action::Replace(target.value.to_string())
            }
            None => {
                self.places.insert(start);
                let below = entries.partition_point(|entry| entry.span.start < start);
                self.added.push((below, new));
                Action::Add(target.value.to_string())
            }
        };
        let is_same = slice_of(open.text, edit.span) == edit.text;
        Ok(Some(Single {
            notes: if is_same { Vec::new() } else { notes },
            edits: vec![edit],
            change: change(&path, action),
        }))
    }

    /// About names that are a part of another value for bash, such as the one below `A=it's`.
    fn note_open_quotes(&self, done: &mut [(usize, Single)]) {
        let (text, entries) = (self.open.text, &self.open.reading.entries);
        if !self.open.settings.is_env() {
            return;
        }
        let mut quotes = OpenQuotes::default();
        let (mut at, mut number) = (0, 0);
        for (_, single) in done {
            let Some(edit) = single.edits.first() else { continue };
            while let Some(entry) = entries.get(number).filter(|entry| entry.span.end <= edit.span.start) {
                quotes.read(slice(text, at, entry.span.end as usize));
                quotes.end_entry(number);
                at = entry.span.end as usize;
                number += 1;
            }
            quotes.read(slice(text, at, edit.span.start as usize));
            if slice_of(text, edit.span) != edit.text {
                let name = name_of(&single.change.path);
                single.notes.extend(quotes.note(&self.open.reading, &name));
            }
            quotes.read(&edit.text);
            at = edit.span.end as usize;
        }
    }

    /// Only the wanted values may be different, and it has to be clear where they are.
    fn prove(mut self, after: &Reading) -> Result<()> {
        let (settings, before) = (self.open.settings, &self.open.reading);
        self.added.sort_by_key(|(below, _)| *below);
        let mut added = self.added.iter().peekable();
        let mut entries = after.entries.iter();
        let mut is_right = true;
        for (number, old) in before.entries.iter().map(Some).chain([None]).enumerate() {
            while let Some((_, new)) = added.next_if(|(below, _)| *below == number) {
                is_right &= entries.next().is_some_and(|entry| new.is_at(settings, after, entry));
            }
            is_right &= match (old, entries.next()) {
                (None, None) => true,
                (Some(old), Some(entry)) => match self.replaced.get(&number) {
                    Some(new) => {
                        new.is_at(settings, after, entry)
                            && (self.replaced.len() == 1 || after.check_entry(entry).is_ok())
                    }
                    None => {
                        let line = |reading: &Reading, entry: &Entry| {
                            slice_of(reading.text, entry.span).trim_end().to_string()
                        };
                        old.section == entry.section && line(before, old) == line(after, entry)
                    }
                },
                _ => false,
            };
        }
        let includes = |reading: &Reading| -> Vec<String> {
            let lines = reading.includes.iter();
            lines.map(|line| slice_of(reading.text, *line).to_string()).collect()
        };
        if is_right && includes(before) == includes(after) {
            Ok(())
        } else {
            Err(other_data())
        }
    }
}

/// Many keys of one text that get the same name.
struct Renaming<'open, 'text, 'name> {
    open: &'open Open<'text>,
    name: &'name str,
    entries: HashSet<usize>,
    /// The sections in which the name is taken now.
    sections: HashSet<Vec<String>>,
    /// The lines after a section has another name.
    lines: Option<Lines>,
}

impl<'open, 'text, 'name> Renaming<'open, 'text, 'name> {
    fn new(open: &'open Open<'text>, name: &'name str) -> Renaming<'open, 'text, 'name> {
        Renaming {
            open,
            name,
            entries: HashSet::new(),
            sections: HashSet::new(),
            lines: None,
        }
    }

    /// `None` if this place needs the text with the changes before it.
    fn rename(&mut self, path: &Path) -> Result<Option<Single>> {
        let path = &self.open.exact(path)?;
        match self.open.place(path)? {
            _ if self.lines.is_some() => Ok(None),
            Place::Section if !self.entries.is_empty() => Ok(None),
            Place::Section => self.section(path).map(Some),
            Place::Entries(entries) => {
                let first = entries.first().and_then(|first| self.open.reading.entries.get(*first));
                let section = self.open.settings.id_of_section(first.and_then(|first| first.section));
                if self.sections.contains(&section) {
                    return Ok(None);
                }
                self.sections.insert(section);
                self.entries(path, &entries).map(Some)
            }
        }
    }

    fn section(&mut self, path: &Path) -> Result<Single> {
        let (open, name) = (self.open, self.name);
        let (settings, reading) = (open.settings, &open.reading);
        let is_git = settings.form == Form::Git;
        let old = name_of(path);
        let stop = |reason: String| {
            let message = format!("the section {old} cannot be renamed: {reason}");
            Problem::new("wrong-key", message, "")
        };
        let is_wrong = |letter: char| letter.is_control() || !is_git && matches!(letter, '[' | ']' | '#' | ';');
        let is_part = path.steps().len() > 1;
        if name.is_empty()
            || name.trim() != name
            || name.contains(is_wrong)
            || is_git && !is_part && !git::is_word(name)
        {
            return Err(stop("this is no name for a section".into()));
        }
        let last = path.steps().len().saturating_sub(1);
        let old_id = settings.id_of(path.steps().iter().filter_map(Step::as_key));
        let new_path = path.steps().iter().take(last).filter_map(Step::as_key).chain([name]);
        let new_id = settings.id_of(new_path);
        let section = |number: &usize| reading.sections.get(*number);
        let same = open.sections().headers(&new_id).first();
        if let Some(other) = same.filter(|_| new_id != old_id).and_then(section) {
            let line = reading.place(other.name_span).line;
            return Err(stop(format!("{name} is there already, on line {line}")));
        }
        let mut edits = Vec::new();
        for section in open.sections().headers(&old_id).iter().filter_map(section) {
            let names = settings.names_of(section.name);
            let (place, _) = names.get(last).ok_or_else(other_data)?;
            let written = match slice(section.name, place.start, place.end).starts_with('"') {
                true if is_part => git::with_quotes(name),
                _ if is_part => return Err(stop("its header has an old form, with a dot".into())),
                _ => name.to_string(),
            };
            let start = section.name_span.start as usize;
            edits.push(edit(Span::new(start + place.start, start + place.end), written));
        }
        let mut lines = all_lines(settings, reading, |_, _| true);
        for (section, _) in lines.iter_mut().filter(|(section, _)| section.starts_with(&old_id)) {
            section.splice(..new_id.len(), new_id.iter().cloned());
        }
        self.lines = Some(lines);
        let old = path.steps().last().and_then(Step::as_key).filter(|_| is_git && is_part);
        // any other value with the old name could be a password
        let using = reading.entries.iter().filter(|entry| {
            let value = entry.value.map(|value| settings.plain(slice_of(open.text, value)));
            let key = settings.id_of_key(entry.key);
            value.zip(old).is_some_and(|(value, old)| match key.as_str() {
                "remote" | "pushremote" | "pushdefault" => value == old,
                "fetch" | "push" => value.contains(&format!("/{old}/")),
                _ => false,
            })
        });
        let note = |entry: &Entry| {
            let message = format!("{} is {name} now, but this value still has the old name", name_of(path));
            let note = Note::new(message).at(reading.place(entry.span));
            note.advise(Advice::ChangeOthers)
        };
        Ok(Single {
            edits,
            notes: using.map(note).collect(),
            change: change(path, Action::Rename(name.to_string())),
        })
    }

    fn entries(&mut self, path: &Path, entries: &[usize]) -> Result<Single> {
        let (open, name) = (self.open, self.name);
        let (settings, reading) = (open.settings, &open.reading);
        let first = entries.first().and_then(|first| reading.entries.get(*first));
        let first = first.ok_or_else(other_data)?;
        let old = first.key;
        let stop = |reason: String| {
            let message = format!("{old} cannot be renamed: {reason}");
            Problem::new("wrong-key", message, "").at(reading.place(first.span))
        };
        for at in entries {
            let entry = reading.entries.get(*at).ok_or_else(other_data)?;
            // the value stays as it is, so its end does not matter
            if reading.second.as_ref().is_none_or(|second| second.has_name_of(entry)) {
                reading.check_twin(entry)?;
            } else {
                reading.check_entry(entry)?;
            }
            open.check_end(*at, open.entry_directly_above(*at), false)?;
        }
        if !settings.is_usual_name(name) {
            let others = match settings.form {
                Form::Env => " and _",
                Form::Git => " and -",
                _ => ", _, - and .",
            };
            let reason = format!("a name that every program can read has only letters, digits{others}");
            return Err(stop(reason));
        }
        let id = settings.id_of_section(first.section);
        let mut same = open.sections().named(id, settings.id_of_name(name)).iter();
        let other = same.find(|number| !entries.contains(number));
        if let Some(other) = other.and_then(|other| reading.entries.get(*other)) {
            let line = reading.place(other.span).line;
            return Err(stop(format!("{} is there already, on line {line}", other.key)));
        }
        let checked = reading.check_new_name(name);
        checked.map_err(|problem| problem.during(format!("{old} cannot be renamed")))?;
        let renamed = entries.iter().filter_map(|at| reading.entries.get(*at));
        let edits = renamed.map(|entry| edit(entry.key_span, name.to_string())).collect();
        self.entries.extend(entries);
        let using = entries.first().map(|at| open.users(*at)).unwrap_or_default();
        let message = format!("{old} is {name} now, but this value still uses the old name");
        let notes = using
            .into_iter()
            .filter_map(|user| open.note_at_user(user, message.clone()));
        let quote = settings.is_env().then(|| self.note_open_quote(first)).flatten();
        Ok(Single {
            edits,
            notes: notes.chain(quote).collect(),
            change: change(path, Action::Rename(name.to_string())),
        })
    }

    /// If bash reads the new name as a part of another value.
    fn note_open_quote(&self, entry: &Entry) -> Option<Note> {
        let (reading, mut quotes, mut at) = (&self.open.reading, OpenQuotes::default(), 0);
        for (number, above) in reading.entries.iter().enumerate() {
            if above.span.end > entry.span.start {
                break;
            }
            quotes.read(slice(self.open.text, at, above.span.end as usize));
            quotes.end_entry(number);
            at = above.span.end as usize;
        }
        quotes.read(slice(self.open.text, at, entry.span.start as usize));
        quotes.note(reading, self.name)
    }

    fn prove(self, after: &Reading) -> Result<()> {
        let (settings, before) = (self.open.settings, &self.open.reading);
        if let Some(lines) = self.lines {
            let is_right = all_lines(settings, after, |_, _| true) == lines;
            return if is_right { Ok(()) } else { Err(other_data()) };
        }
        let value =
            |reading: &Reading, entry: &Entry| entry.value.map(|value| slice_of(reading.text, value).to_string());
        let is_right = |(number, (old, new)): (usize, (&Entry, &Entry))| {
            let name = if self.entries.contains(&number) {
                self.name
            } else {
                old.key
            };
            (old.section, name, value(before, old)) == (new.section, new.key, value(after, new))
        };
        let mut both = before.entries.iter().zip(&after.entries).enumerate();
        if before.entries.len() == after.entries.len() && both.all(is_right) {
            Ok(())
        } else {
            Err(other_data())
        }
    }
}

/// One place of a text, for the tests.
#[cfg(test)]
pub(super) mod one {
    use super::*;

    fn text(round: InDocument<Option<Round>>) -> Result<String> {
        round.map(|round| round.unwrap().text).map_err(|(_, problem)| problem)
    }

    pub(in crate::settings) fn set(settings: Settings, before: &str, path: &Path, value: &str) -> Result<String> {
        text(super::set(
            settings,
            before,
            &[Target { number: 0, path, value }],
            false,
        ))
    }

    pub(in crate::settings) fn delete(settings: Settings, before: &str, path: &Path) -> Result<String> {
        text(super::delete(settings, before, &[(0, path)]))
    }

    pub(in crate::settings) fn rename(settings: Settings, before: &str, path: &Path, name: &str) -> Result<String> {
        text(super::rename(settings, before, &[(0, path)], name))
    }
}
