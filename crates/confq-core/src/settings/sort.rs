//! Puts the keys of a `.env` file or of one section in order. Each key goes with its lines and the comments above it.

use super::bash::open_quotes;
use super::change::{Open, change, comments_above, done, other_data};
use super::{BY_HAND, Entry, Form, Reading, Settings, slice_of};
use crate::change::{Action, Edit, apply};
use crate::editor::Done;
use crate::lines::{first_break, slice, without_break};
use crate::path::{Path, Step};
use crate::problem::{Note, Problem, Result};
use crate::sort::SortOptions;
use crate::text::Span;

/// The entries that stand below each other without a blank line, a comment for all of them, or something else between.
struct Group<'open, 'text> {
    /// Where the lines of each entry start, with its own comments, and the entry.
    entries: Vec<(usize, &'open Entry<'text>)>,
}

pub(crate) fn sort(settings: Settings, text: &str, path: &Path, options: &SortOptions) -> Result<Done> {
    let open = Open::new(settings, text)?;
    if options.by.is_some() || options.values {
        let message = format!(
            "--by and --values are for lists, and {} has none to sort",
            settings.language()
        );
        return Err(Problem::new("wrong-sort", message, "leave them out to sort the keys"));
    }
    let reading = &open.reading;
    let path = if path.is_empty() {
        Path::default()
    } else {
        open.exact(path)?
    };
    let wanted = settings.id_of(path.steps().iter().filter_map(Step::as_key));
    let is_section = reading
        .sections
        .iter()
        .any(|section| settings.id_of_section(Some(section.name)) == wanted);
    if !path.is_empty() && !is_section {
        let found = open.find(&path)?;
        let message = format!("{path} is {found}, and only the keys of a section can be sorted");
        return Err(Problem::new("nothing-to-sort", message, "name a section"));
    }
    let own: Vec<&Entry> = reading
        .entries
        .iter()
        .filter(|entry| settings.id_of_section(entry.section) == wanted)
        .collect();
    if path.is_empty() && !reading.sections.is_empty() && own.is_empty() {
        let message = "all keys of this file are in sections";
        return Err(Problem::new("nothing-to-sort", message, "name one of them as PATH"));
    }
    check(&open, &own)?;
    let groups = groups(&open, &own);
    let mut edits = Vec::new();
    let mut notes = Vec::new();
    for group in &groups {
        let mut sorted: Vec<&(usize, &Entry)> = group.entries.iter().collect();
        // equal keys stay in their order, because the last one counts
        sorted.sort_by_key(|(_, entry)| settings.id_of_key(entry.key));
        let is_right = sorted.iter().zip(&group.entries).all(|(one, two)| one.0 == two.0);
        if is_right {
            continue;
        }
        let Some((first, last)) = group.entries.first().zip(group.entries.last()) else {
            continue;
        };
        let first_own = comments_above(settings, text, first.1.span.start as usize);
        if first_own.is_some() {
            let message = format!(
                "the comment above {} stays, because it can be about all keys below it",
                first.1.key
            );
            notes.push(Note::new(message).at(reading.place(first.1.span)));
        }
        let span = Span::new(first.0, last.1.span.end as usize);
        let own = slice_of(text, first.1.span);
        let own = slice(own, without_last_break(own).len(), own.len());
        let newline = if own.is_empty() { first_break(text) } else { own };
        let has_break = slice_of(text, span).ends_with(['\n', '\r']);
        let mut lines: String = sorted
            .iter()
            .map(|(start, entry)| {
                let lines = slice(text, *start, entry.span.end as usize);
                let content = without_last_break(lines);
                let own_break = slice(lines, content.len(), lines.len());
                format!("{content}{}", if own_break.is_empty() { newline } else { own_break })
            })
            .collect();
        if !has_break {
            lines.truncate(without_last_break(&lines).len());
        }
        edits.push(Edit { span, text: lines });
    }
    if groups.len() > 1 {
        let keys: Vec<String> = groups
            .iter()
            .filter_map(|group| {
                let mut keys: Vec<String> = group
                    .entries
                    .iter()
                    .map(|(_, entry)| settings.id_of_key(entry.key))
                    .collect();
                keys.sort_unstable();
                Some(vec![keys.first()?.clone(), keys.last()?.clone()])
            })
            .flatten()
            .collect();
        if !keys.is_sorted() {
            notes.push(Note::new(
                "a blank line is a border, so each group of keys is sorted on its own",
            ));
        }
    }
    let after = apply(text, &edits)?;
    prove(settings, reading, &after)?;
    let changes = if edits.is_empty() {
        Vec::new()
    } else {
        change(&path, Action::Sort)
    };
    done(settings, after, changes, notes)
}

fn without_last_break(lines: &str) -> &str {
    let line = lines.strip_suffix('\n').unwrap_or(lines);
    line.strip_suffix('\r').unwrap_or(line)
}

/// Stops if the order of the lines means something.
fn check(open: &Open, own: &[&Entry]) -> Result<()> {
    let (settings, reading, text) = (open.settings, &open.reading, open.text);
    let stop = |entry: &Entry, reason: &str| {
        let message = format!("{} cannot be sorted: {reason}", settings.language());
        Err(Problem::new("unsure-order", message, BY_HAND).at(reading.place(entry.span)))
    };
    if let Some(second) = &reading.second
        && let Some(entry) = reading.entries.iter().find(|entry| !second.has(entry))
    {
        return stop(entry, "it is not clear where a quote is closed");
    }
    for (number, entry) in own.iter().enumerate() {
        let mut others = own.iter().take(number);
        let twin = others.find(|other| other.key != entry.key && settings.is_same_name(other.key, entry.key));
        if let Some(twin) = twin.filter(|_| settings.form != Form::Git) {
            let reason = format!(
                "{} and {} are one key for some programs, and the last one counts",
                twin.key, entry.key
            );
            return stop(entry, &reason);
        }
        if let Some(at) = reading.entries.iter().position(|other| other.span == entry.span) {
            open.check_end(at, true)?;
        }
        if settings.is_env() {
            let value = entry.value.map_or("", |value| slice_of(text, value));
            if entry.quote != Some('\'') && (value.contains("$(") || value.contains('`')) {
                return stop(entry, "a command in this value can use the names above it");
            }
            let used = own
                .iter()
                .find(|other| entry.quote != Some('\'') && uses(value, other.key));
            if let Some(used) = used {
                let reason = format!(
                    "the value of {} uses {}, which has to stand above it",
                    entry.key, used.key
                );
                return stop(entry, &reason);
            }
        }
        if settings.is_properties() && super::properties::is_open(slice_of(text, entry.span)) {
            return stop(entry, "its last line ends with \\");
        }
    }
    if settings.is_env() {
        // the end counts too: bash reads nothing below a quote that stays open
        let states = open_quotes(text, reading.entries.iter().map(|entry| entry.span.end as usize));
        if let Some((entry, _)) = reading.entries.iter().zip(states).find(|(_, is_open)| *is_open) {
            return stop(
                entry,
                "a quote is open here for bash, so it reads the lines above and below as one value",
            );
        }
    }
    Ok(())
}

/// True for `$NAME` and `${NAME`, also behind another letter.
fn uses(value: &str, name: &str) -> bool {
    value.match_indices(name).any(|(at, _)| {
        let before = slice(value, 0, at);
        let next = slice(value, at + name.len(), value.len()).chars().next();
        let is_longer = next.is_some_and(|next| next.is_alphanumeric() || next == '_');
        // ${!NAME} and ${#NAME} of bash too
        let start = before.trim_end_matches(['!', '#']);
        !is_longer && (start.ends_with('$') || start.ends_with("${"))
    })
}

fn groups<'open, 'text>(open: &'open Open<'text>, own: &[&'open Entry<'text>]) -> Vec<Group<'open, 'text>> {
    let (settings, text) = (open.settings, open.text);
    let mut groups: Vec<Group> = Vec::new();
    let mut end = None;
    for entry in own {
        let start = entry.span.start as usize;
        let above = comments_above(settings, text, start).filter(|above| end.is_none_or(|end| *above >= end));
        let first = above.unwrap_or(start);
        let is_next = end.is_some_and(|end| end == first);
        end = Some(entry.span.end as usize);
        match groups.last_mut().filter(|_| is_next) {
            Some(group) => group.entries.push((first, entry)),
            // the comment above the first one stays
            None => groups.push(Group {
                entries: vec![(start, entry)],
            }),
        }
    }
    groups
}

/// The same entries in each section, equal keys in the same order, and the same comments.
fn prove(settings: Settings, before: &Reading, text: &str) -> Result<()> {
    let after = settings.read(text)?;
    let entries = |reading: &Reading| {
        let entry = |entry: &Entry| {
            let line = without_last_break(slice_of(reading.text, entry.span)).to_string();
            (
                settings.id_of_section(entry.section),
                settings.id_of_key(entry.key),
                line,
                entry.doubt,
            )
        };
        let mut all: Vec<_> = reading.entries.iter().map(entry).collect();
        // stable, so two values of one key keep their order
        all.sort_by(|one, two| (&one.0, &one.1).cmp(&(&two.0, &two.1)));
        all
    };
    let lines = |text: &str| {
        let mut all: Vec<String> = crate::lines::lines(text)
            .map(|line| without_break(line).to_string())
            .collect();
        all.sort_unstable();
        all
    };
    let is_same = entries(before) == entries(&after) && lines(before.text) == lines(text);
    if is_same { Ok(()) } else { Err(other_data()) }
}
