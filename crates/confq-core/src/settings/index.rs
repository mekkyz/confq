//! Finds sections and entries by name and by place. A file can have thousands, and a search through all of them for each one takes long.

use super::{Entry, Reading, Section, Settings, slice_of};
use crate::lines::slice;
use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Range;

/// Where the names of a file are for the first time.
#[derive(Clone, Debug)]
pub(super) struct Index {
    sections: HashMap<String, usize>,
    /// The first entry, and whether another one has the same name, as `a.b` in `[s]` and `b` in `[s.a]`.
    entries: HashMap<String, (usize, bool)>,
}

impl Index {
    fn of(reading: &Reading) -> Index {
        let mut sections = HashMap::new();
        for (number, section) in reading.sections.iter().enumerate() {
            sections.entry(section.name.to_string()).or_insert(number);
        }
        let mut entries: HashMap<String, (usize, bool)> = HashMap::new();
        for (number, entry) in reading.entries.iter().enumerate() {
            for name in entry.names() {
                let (first, has_other) = entries.entry(name).or_insert((number, false));
                let first = reading.entries.get(*first);
                *has_other |= first.is_some_and(|first| (first.section, first.key) != (entry.section, entry.key));
            }
        }
        Index { sections, entries }
    }
}

impl<'text> Reading<'text> {
    fn index(&self) -> &Index {
        self.index.get_or_init(|| Index::of(self))
    }

    pub(super) fn sections_of(&self, settings: Settings) -> &Sections {
        self.parts.get_or_init(|| Sections::of(settings, self))
    }

    pub(super) fn section_named(&self, name: &str) -> Option<&Section<'text>> {
        self.sections.get(*self.index().sections.get(name)?)
    }

    /// The first entry with this name, and whether another one has it too.
    pub(super) fn entry_named(&self, name: &str) -> Option<(&Entry<'text>, bool)> {
        let (first, has_other) = self.index().entries.get(name)?;
        Some((self.entries.get(*first)?, *has_other))
    }

    /// The number of the entry with the value that starts here.
    pub(super) fn number_at(&self, start: u32) -> Option<usize> {
        let number = self.entries.partition_point(|entry| entry.span.end < start);
        let entry = self.entries.get(number)?;
        (entry.span.start <= start).then_some(number)
    }

    /// The numbers of the entries directly below a header.
    pub(super) fn entries_below(&self, section: usize) -> Range<usize> {
        let first = |section: Option<&Section>| {
            let start = section.map_or(self.text.len(), |section| section.start);
            self.entries
                .partition_point(|entry| (entry.span.start as usize) < start)
        };
        first(self.sections.get(section))..first(self.sections.get(section + 1))
    }
}

/// What belongs to which section, by the names that mean the same one.
#[derive(Clone, Debug)]
pub(super) struct Sections {
    entries: HashMap<Vec<String>, Vec<usize>>,
    /// Also below the first name of `[remote "origin"]`.
    headers: HashMap<Vec<String>, Vec<usize>>,
    /// The entries with keys that are the same one for some programs.
    named: HashMap<(Vec<String>, String), Vec<usize>>,
}

impl Sections {
    fn of(settings: Settings, reading: &Reading) -> Sections {
        let mut sections = Sections {
            entries: HashMap::new(),
            headers: HashMap::new(),
            named: HashMap::new(),
        };
        for (number, entry) in reading.entries.iter().enumerate() {
            let id = settings.id_of_section(entry.section);
            sections.entries.entry(id.clone()).or_default().push(number);
            let name = (id, settings.id_of_name(entry.key));
            sections.named.entry(name).or_default().push(number);
        }
        for (number, section) in reading.sections.iter().enumerate() {
            let mut id = settings.id_of_section(Some(section.name));
            while !id.is_empty() {
                sections.headers.entry(id.clone()).or_default().push(number);
                id.pop();
            }
        }
        sections
    }

    pub(super) fn entries(&self, section: &Vec<String>) -> &[usize] {
        self.entries.get(section).map_or(&[], Vec::as_slice)
    }

    /// The headers of a section and of all sections in it.
    pub(super) fn headers(&self, section: &Vec<String>) -> &[usize] {
        self.headers.get(section).map_or(&[], Vec::as_slice)
    }

    /// The entries of a section that have this key for at least one program.
    pub(super) fn named(&self, section: Vec<String>, name: String) -> &[usize] {
        self.named.get(&(section, name)).map_or(&[], Vec::as_slice)
    }
}

/// The entries with another name in their value, by the first word of that name. It can also be only the start of a longer one.
pub(super) struct Mentions<'text> {
    words: HashMap<&'text str, Vec<usize>>,
    in_section: HashMap<(Option<&'text str>, &'text str), Vec<usize>>,
}

impl<'text> Mentions<'text> {
    pub(super) fn of(reading: &Reading<'text>) -> Mentions<'text> {
        let mut mentions = Mentions {
            words: HashMap::new(),
            in_section: HashMap::new(),
        };
        for (number, entry) in reading.entries.iter().enumerate() {
            let value = entry.value.map_or("", |value| slice_of(reading.text, value));
            if !value.contains(['$', '%']) {
                continue;
            }
            for (at, _) in value.match_indices(['$', '{', '(']) {
                let word = word_of(slice(value, at + 1, value.len()));
                let everywhere = self::list(&mut mentions.words, word);
                if everywhere.last() != Some(&number) {
                    everywhere.push(number);
                }
                let near = self::list(&mut mentions.in_section, (entry.section, word));
                if near.last() != Some(&number) {
                    near.push(number);
                }
            }
        }
        mentions
    }

    /// Only the ones in this section, or in all of them.
    pub(super) fn of_name(&self, name: &'text str, section: Option<Option<&'text str>>) -> &[usize] {
        let word = word_of(name);
        let found = match section {
            Some(section) => self.in_section.get(&(section, word)),
            None => self.words.get(word),
        };
        found.map_or(&[], Vec::as_slice)
    }
}

fn list<Key: Eq + Hash>(lists: &mut HashMap<Key, Vec<usize>>, key: Key) -> &mut Vec<usize> {
    lists.entry(key).or_default()
}

/// The letters and digits at the start.
fn word_of(text: &str) -> &str {
    let is_other = |letter: char| !letter.is_alphanumeric() && letter != '_';
    slice(text, 0, text.find(is_other).unwrap_or(text.len()))
}
