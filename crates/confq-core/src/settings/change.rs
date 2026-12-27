//! What a new value and a new key look like in a `.env` or INI file.

use super::index::{Mentions, Sections};
use super::tree::parse_settings;
use super::{BY_HAND, COMMENT, Entry, Form, Reading, Section, Settings, around_key, edit, git, has_comment, slice_of};
use crate::change::{Action, Change, Edit};
use crate::find::Found;
use crate::lines::{first_break, slice, text_start};
use crate::path::{Path, Step};
use crate::problem::{Advice, Note, Problem, Result};
use crate::proof::mistake;
use crate::suggest::path_of;
use crate::text::Span;
use crate::tree::{Kind, NodeId, Tree};
use std::cell::OnceCell;
use std::sync::Arc;

/// A text with its tree and with its lines.
pub(super) struct Open<'text> {
    pub(super) settings: Settings,
    pub(super) text: &'text str,
    pub(super) tree: Tree<'text>,
    pub(super) reading: Arc<Reading<'text>>,
    mentions: OnceCell<Mentions<'text>>,
}

/// What a path leads to.
pub(super) enum Place {
    Section,
    /// The numbers of the entries. A list has several.
    Entries(Vec<usize>),
}

pub(super) fn change(path: &Path, action: Action) -> Change {
    Change {
        document: 0,
        path: path.clone(),
        action,
    }
}

/// The keys with a dot between them and without quotes, for a message.
pub(super) fn name_of(path: &Path) -> String {
    let mut name = String::new();
    for step in path.steps() {
        match step.as_key() {
            Some(key) if name.is_empty() => name.push_str(key),
            Some(key) => name.extend([".", key]),
            None => name.push_str(&Path::from_iter([step.clone()]).to_string()),
        }
    }
    name
}

impl<'text> Open<'text> {
    pub(super) fn new(settings: Settings, text: &'text str) -> Result<Open<'text>> {
        let tree = parse_settings(text, settings).valid()?;
        Ok(Open {
            settings,
            text,
            reading: tree.reading.clone().ok_or_else(other_data)?,
            tree,
            mentions: OnceCell::new(),
        })
    }

    pub(super) fn sections(&self) -> &Sections {
        self.reading.sections_of(self.settings)
    }

    /// The path with the names as they are in the file.
    pub(super) fn exact(&self, path: &Path) -> Result<Path> {
        let steps: Vec<&Step> = path.steps().iter().collect();
        let path = self.tree.path_in_settings(&steps).unwrap_or_else(|| path.clone());
        let is_key = |step: &&Step| step.as_key().is_some();
        let keys = path.steps().iter().take_while(is_key).count();
        let most = match self.settings.form {
            Form::Env => 1,
            Form::Git => 3,
            _ => 2,
        };
        let is_right = (1..=most).contains(&keys) && path.steps().len() <= keys + 1;
        if is_right {
            return Ok(path);
        }
        let (message, hint) = match self.settings.form {
            Form::Env => (
                "a .env file has only names, and nothing is below a name",
                "write one name such as PORT",
            ),
            Form::Git => (
                "a config file of git has only sections with keys in them",
                "write a path such as remote.origin.url",
            ),
            _ => (
                "an INI file has only sections with keys in them",
                "write a path such as server.port",
            ),
        };
        Err(Problem::new("wrong-path", message, hint))
    }

    pub(super) fn place(&self, path: &Path) -> Result<Place> {
        let found = self.tree.find(0, path)?;
        let entries = match self.tree.node(found.value).kind {
            Kind::Map => return Ok(Place::Section),
            Kind::List => self.tree.children(found.value).collect(),
            _ => vec![found.value],
        };
        Ok(Place::Entries(
            entries.into_iter().filter_map(|value| self.entry_of(value)).collect(),
        ))
    }

    /// The number of the entry with this value.
    fn entry_of(&self, value: NodeId) -> Option<usize> {
        self.reading.number_at(self.tree.node(value).span.start)
    }

    pub(super) fn entry_on_line(&self, line: usize) -> Result<usize> {
        let is_here = |entry: &Entry| {
            let first = self.reading.place(entry.span).line;
            let count = slice_of(self.text, entry.span).lines().count().max(1);
            (first..first + count).contains(&line)
        };
        let at = self.reading.entries.iter().position(is_here);
        at.ok_or_else(|| Problem::new("no-such-line", format!("there is no name on line {line}"), ""))
    }

    pub(super) fn section_on_line(&self, line: usize) -> Option<&Section<'text>> {
        let is_here = |section: &&Section| self.reading.place(section.name_span).line == line;
        self.reading.sections.iter().find(is_here)
    }

    pub(super) fn path_of_section(&self, section: &Section) -> Path {
        let names = self.settings.names_of(section.name).into_iter();
        names.map(|(_, name)| Step::Key(name)).collect()
    }

    pub(super) fn path_of_entry(&self, at: usize) -> Path {
        let root = self.tree.first_root();
        let mut nodes = root.into_iter().flat_map(|root| self.tree.below(root));
        let value = nodes.find(|id| {
            let is_key = || {
                self.tree
                    .parent(*id)
                    .is_some_and(|map| self.tree.entries(map).any(|(key, _)| key == *id))
            };
            !self.tree.node(*id).is_collection() && self.entry_of(*id) == Some(at) && !is_key()
        });
        value.map_or_else(Path::default, |value| path_of(&self.tree, value))
    }

    /// The edit, and the number of the entry that it changes, or `None` for a new one.
    pub(super) fn set(&self, path: &Path, value: &str, creates: bool) -> Result<(Edit, Vec<Note>, Option<usize>)> {
        let list = match path.split_last() {
            Some((list, Step::NewItem)) => Some(list),
            _ => None,
        };
        let place = list.as_ref().unwrap_or(path);
        let found = match (self.tree.find(0, place), place.steps()) {
            (Ok(found), _) => Some(found),
            // home = 1 beside [home]
            (Err(problem), [around @ .., Step::Key(key)]) if problem.code == "double-key" => {
                let map = self.tree.find(0, &around.iter().cloned().collect())?.value;
                Some(self.tree.key_beside_section(map, key).ok_or(problem)?)
            }
            (Err(problem), steps) => {
                let is_new = problem.is_missing() && steps.last().is_some_and(|step| step.as_key().is_some());
                if !is_new {
                    return Err(problem);
                }
                None
            }
        };
        let name = name_of(path);
        let Some(Found { value: id, .. }) = found else {
            let (edit, notes) = self.add(place, value, creates)?;
            return Ok((edit, notes, None));
        };
        match self.tree.node(id).kind {
            Kind::Map => {
                let message = format!("{path} is a section, and a section has no value of its own");
                Err(Problem::new("whole-section", message, "name a key in it"))
            }
            Kind::List if list.is_some() => {
                let last = self.tree.children(id).last().and_then(|last| self.entry_of(last));
                let last = last.and_then(|last| self.reading.entries.get(last));
                let last = last.ok_or_else(|| Problem::new("no-such-item", format!("{name} is empty"), ""))?;
                let (edit, notes) = self.add_behind(last, &name, value)?;
                Ok((edit, notes, None))
            }
            Kind::List => {
                let message = format!("{name} is a list, and only one line of it can get a value");
                let hint = format!(
                    "{} is the first one, and {} a new one",
                    place.join(Step::Index(0)),
                    place.join(Step::NewItem)
                );
                Err(Problem::new("whole-list", message, hint))
            }
            // git takes one more line for every key
            Kind::Scalar if list.is_some() && self.settings.form == Form::Git => {
                let entry = self.entry_of(id).and_then(|at| self.reading.entries.get(at));
                let (edit, notes) = self.add_behind(entry.ok_or_else(other_data)?, &name, value)?;
                Ok((edit, notes, None))
            }
            // a scalar has no items
            _ if list.is_some() => Err(self
                .tree
                .find(0, path)
                .err()
                .unwrap_or_else(|| Problem::new("not-a-list", name, ""))),
            _ => {
                let entry = self.entry_of(id);
                let entry = entry.and_then(|at| Some((at, self.reading.entries.get(at)?)));
                let (at, entry) =
                    entry.ok_or_else(|| Problem::new("no-such-key", format!("there is no {name}"), ""))?;
                self.reading.check_entry(entry)?;
                if self.settings.is_env() {
                    self.check_end(at, self.entry_directly_above(at), false)?;
                }
                let (edit, notes) = self.replace(entry, &name, value)?;
                Ok((edit, notes, Some(at)))
            }
        }
    }

    fn replace(&self, entry: &Entry, name: &str, value: &str) -> Result<(Edit, Vec<Note>)> {
        let stop = |doubt: &str| {
            let message = format!("{name} cannot be changed safely: {doubt}");
            Problem::new("unsure-value", message, BY_HAND).at(self.reading.place(entry.span))
        };
        if let Some(doubt) = entry.doubt {
            return Err(self.open_quote(entry, name).unwrap_or_else(|| stop(doubt)));
        }
        let is_git = self.settings.form == Form::Git;
        if let Some(span) = entry.value.filter(|span| span.is_empty() && value.is_empty()) {
            return Ok((edit(span, String::new()), Vec::new()));
        }
        let Some(span) = entry.value else {
            if !is_git {
                return Err(stop("the line has no ="));
            }
            let (written, notes) = self.settings.written(name, value)?;
            let end = entry.key_span.end as usize;
            return Ok((edit(Span::new(end, end), format!(" = {written}")), notes));
        };
        if is_git && git::is_quoted(slice_of(self.text, span)) {
            let written = git::written(value, true).ok_or_else(|| no_form(name))?;
            return Ok((edit(span, written), Vec::new()));
        }
        let comment = (self.settings.form == Form::Ini && has_comment(self.text, entry)).then(|| Note::new(COMMENT));
        let comment = comment.or_else(|| self.note_replaced(entry, slice_of(self.text, span)));
        let comment = comment.map(|note| note.at(self.reading.place(entry.span)));
        let around = usize::from(entry.quote.is_some());
        let start = span.start as usize - around;
        let key_end = entry.key_span.end as usize;
        // bash shows the value of "A= value" and "export A = value" in its error, because it takes it for a command or a name
        let is_exported = slice(self.text, entry.span.start as usize, key_end)
            .trim_start()
            .strip_prefix("export")
            .is_some_and(|rest| rest.starts_with([' ', '\t']));
        let (start, sign) = match slice(self.text, key_end, start) {
            _ if !self.settings.is_env() => (start, ""),
            between if between.starts_with('=') => (key_end + 1, ""),
            _ if is_exported => (key_end, "="),
            _ => (start, ""),
        };
        let whole = Span::new(start, span.end as usize + around);
        if let Some(quote) = entry.quote
            && self.settings.fits(value, Some(quote))
        {
            return Ok((
                edit(whole, format!("{sign}{quote}{value}{quote}")),
                comment.into_iter().collect(),
            ));
        }
        let (mut written, mut notes) = self.settings.written(name, value)?;
        if written.is_empty() && self.settings.is_env() && has_comment(self.text, entry) {
            // Docker Compose would take the comment for the value
            written = "''".into();
        }
        if written.is_empty() && self.settings.form == Form::Ini && has_comment(self.text, entry) {
            return Err(stop(
                "some programs would take the comment for its value if it is empty",
            ));
        }
        if entry.quote.is_some() {
            notes.clear();
        }
        notes.extend(comment);
        // A= and then a comment
        let behind = slice(self.text, whole.end as usize, self.text.len());
        let has_semicolon = matches!(self.settings.form, Form::Git | Form::Npm);
        let gap = if span.is_empty() && (behind.starts_with('#') || has_semicolon && behind.starts_with(';')) {
            " "
        } else {
            ""
        };
        // name =
        let before = slice(self.text, 0, whole.start as usize);
        let is_wide = !self.settings.is_env() && (before.ends_with(" =") || before.ends_with(" :"));
        let start = if is_wide && !written.is_empty() { " " } else { sign };
        Ok((edit(whole, format!("{start}{written}{gap}")), notes))
    }

    /// The problem with a value in quotes that programs do not agree on, if it goes over several lines.
    fn open_quote(&self, entry: &Entry, name: &str) -> Option<Problem> {
        let value = entry
            .value
            .filter(|_| self.settings.is_env() && entry.quote.is_some())?;
        let (first, last) = (self.reading.place(entry.span).line, self.last_line(value));
        let doubt = entry.doubt.filter(|_| last > first)?;
        let message =
            format!("{name} cannot be changed safely: its quote is open from line {first} to line {last}, and {doubt}");
        Some(Problem::new("unsure-value", message, BY_HAND))
    }

    fn last_line(&self, value: Span) -> usize {
        let end = value.end as usize;
        self.reading.place(Span::new(end, end)).line
    }

    /// What goes with the old value, and could be something else for somebody.
    pub(super) fn note_replaced(&self, entry: &Entry, old: &str) -> Option<Note> {
        if let Some(value) = entry.value.filter(|_| entry.has_other_name(self.text)) {
            let last = self.last_line(value);
            return Some(Note::new(format!(
                "the old value went on to line {last}, also over a line that looks like another name"
            )));
        }
        let signs: &[char] = match self.settings.form {
            Form::Env => &['#'],
            Form::Ini | Form::Npm => &['#', ';'],
            Form::Python | Form::Git => return None,
        };
        let sign = old
            .chars()
            .find(|letter| signs.contains(letter))
            .filter(|_| entry.quote.is_none())?;
        Some(Note::new(format!(
            "some programs start a comment at the {sign} in the old value, and it is gone too"
        )))
    }

    /// One more line behind the last one of a list.
    fn add_behind(&self, last: &Entry, name: &str, value: &str) -> Result<(Edit, Vec<Note>)> {
        self.check_line_before(last, name)?;
        let (written, notes) = self.settings.written(name, value)?;
        let at = last.span.end as usize;
        let line = format!("{}{written}", self.beginning_like(last, last.key));
        Ok((edit(Span::new(at, at), self.as_line(at, &line)), notes))
    }

    fn check_line_before(&self, last: &Entry, name: &str) -> Result<()> {
        let ends_open = slice_of(self.text, last.span).trim_end().ends_with('\\');
        let is_open = match self.settings.form {
            Form::Env | Form::Ini => ends_open,
            Form::Python | Form::Npm => false,
            Form::Git => last.doubt.is_some(),
        };
        if is_open {
            let message = format!("{name} has no safe place, the line before ends with \\");
            return Err(Problem::new("unsure-value", message, BY_HAND));
        }
        Ok(())
    }

    /// The part of a line in front of its value, with the blanks of another entry.
    fn beginning_like(&self, like: &Entry, key: &str) -> String {
        let [before, between] = around_key(self.text, like);
        let between = match like.value {
            _ if self.settings.is_env() => "=",
            Some(_) => between,
            None => " = ",
        };
        format!("{before}{key}{between}")
    }

    fn as_line(&self, at: usize, line: &str) -> String {
        let newline = first_break(self.text);
        let is_open = at > text_start(self.text) && !slice(self.text, 0, at).ends_with(['\n', '\r']);
        format!("{}{line}{newline}", if is_open { newline } else { "" })
    }

    /// A key that is not there yet, at the end of its section.
    fn add(&self, path: &Path, value: &str, creates: bool) -> Result<(Edit, Vec<Note>)> {
        let (settings, reading, text) = (self.settings, &self.reading, self.text);
        let name = name_of(path);
        reading.check_new_name(&name)?;
        let (written, mut notes) = settings.written(&name, value)?;
        notes.push(Note::new(format!("{name} is a new key")));
        let (section, key) = self.home(path, creates)?;
        if !settings.is_usual_name(key) {
            let (reader, sign) = match settings.form {
                Form::Git => ("git", "-"),
                _ => ("every program", "_"),
            };
            let message = format!("{name} is no name that {reader} can read");
            let hint = format!("a name has letters, digits and {sign}");
            return Err(Problem::new("wrong-key", message, hint));
        }
        let section = section.as_deref();
        let id = settings.id_of_section(section);
        let entry = |number: &usize| reading.entries.get(*number);
        let beside: Vec<&Entry> = self.sections().entries(&id).iter().filter_map(entry).collect();
        if let Some(last) = beside.last() {
            self.check_line_before(last, &name)?;
        }
        let is_inside = |line: &str| {
            let rest = line.trim_start().strip_prefix(key).map(str::trim_start);
            rest.is_some_and(|rest| rest.starts_with(['=', ':']))
        };
        let mut beside_lines = beside
            .iter()
            .flat_map(|entry| slice_of(text, entry.span).lines().skip(1));
        if settings.form == Form::Ini && beside_lines.any(is_inside) {
            let message = format!("some programs find {name} in a value with more than one line");
            return Err(Problem::new("unsure-value", message, BY_HAND));
        }
        let same = self.sections().named(id, settings.id_of_name(key));
        if let Some(other) = same.first().and_then(entry) {
            let message = format!(
                "there is {} already, and many programs do not see upper and lower case",
                other.key
            );
            return Err(Problem::new("double-key", message, BY_HAND).at(reading.place(other.span)));
        }
        let header = section.and_then(|section| self.header(&settings.id_of_section(Some(section))));
        let at = match (settings.form, beside.last(), header) {
            (Form::Env, ..) => text.len(),
            (_, Some(last), _) => last.span.end as usize,
            (_, None, Some(header)) => header.end,
            (Form::Npm, ..) if section.is_none() => reading.sections.first().map_or(text.len(), |first| first.start),
            (_, None, None) => text.len(),
        };
        if let Some(last) = reading.entries.last().filter(|_| at == text.len()) {
            self.check_line_before(last, &name)?;
        }
        let beginning = match beside.iter().rev().find(|entry| entry.value.is_some()) {
            Some(like) if settings.is_env() => self.beginning_like(like, key),
            Some(like) => {
                let [before, _] = around_key(text, beside.last().unwrap_or(like));
                let [_, between] = around_key(text, like);
                format!("{before}{key}{between}")
            }
            None if matches!(settings.form, Form::Env | Form::Npm) => format!("{key}="),
            None if settings.form == Form::Git => {
                let like = reading.entries.iter().find(|entry| entry.value.is_some());
                like.map_or_else(|| format!("\t{key} = "), |like| self.beginning_like(like, key))
            }
            None => format!("{key} = "),
        };
        let line = format!("{beginning}{written}");
        let newline = first_break(text);
        let line = match section {
            Some(section) if header.is_none() => {
                let has_gap = !text.trim().is_empty() && settings.form != Form::Git;
                let gap = if has_gap { newline } else { "" };
                format!("{gap}[{section}]{newline}{line}")
            }
            _ => line,
        };
        Ok((edit(Span::new(at, at), self.as_line(at, &line)), notes))
    }

    /// The last header of a section, without the ones of the sections in it.
    fn header(&self, id: &Vec<String>) -> Option<&Section<'text>> {
        let mut headers = self.sections().headers(id).iter().rev();
        headers.find_map(|number| {
            let section = self.reading.sections.get(*number)?;
            (self.settings.id_of_section(Some(section.name)) == *id).then_some(section)
        })
    }

    /// The section as it is written in a header, and the name of a new key.
    fn home<'path>(&self, path: &'path Path, creates: bool) -> Result<(Option<String>, &'path str)> {
        let keys: Vec<&str> = path.steps().iter().filter_map(Step::as_key).collect();
        let name = name_of(path);
        let Some((key, around @ [first, ..])) = keys.split_last() else {
            let has_own = !self.sections().entries(&Vec::new()).is_empty();
            let is_usual = self.reading.sections.is_empty() || has_own;
            let key = keys
                .first()
                .filter(|_| is_usual && self.settings.form != Form::Git || self.settings.form == Form::Npm);
            return key.map(|key| (None, *key)).ok_or_else(|| {
                let message = match self.settings.form {
                    Form::Git => format!("{name} has no section, and git needs one"),
                    _ => format!("{name} has no section, and all keys of this file have one"),
                };
                Problem::new("no-section", message, "write the path as section.key")
            });
        };
        let id = self.settings.id_of(around.iter().copied());
        if let Some(known) = self.header(&id) {
            return Ok((Some(known.name.to_string()), key));
        }
        if !creates {
            // the program knows how --create is written
            let around: Path = around.iter().map(|key| Step::Key((*key).to_string())).collect();
            let message = format!("there is no section {around}");
            return Err(Problem::new("missing-steps", message, ""));
        }
        let section = match around.get(1) {
            _ if self.settings.form == Form::Git && !git::is_word(first) => {
                let message = format!("{first} is no name for a section");
                return Err(Problem::new("wrong-key", message, "it has letters, digits and -"));
            }
            Some(part) if part.contains(char::is_control) => {
                let message = "a name in a header cannot have a line break in it";
                return Err(Problem::new("wrong-key", message, ""));
            }
            Some(part) => format!("{first} {}", git::with_quotes(part)),
            None => (*first).to_string(),
        };
        Ok((Some(section), key))
    }

    /// The number of the entry on the line above, if there is one.
    pub(super) fn entry_directly_above(&self, at: usize) -> Option<usize> {
        let above = at.checked_sub(1)?;
        let (before, own) = self.reading.entries.get(above).zip(self.reading.entries.get(at))?;
        (before.span.end == own.span.start).then_some(above)
    }

    /// Stops if some programs find the end of an entry at another place. `above` is the entry on the line above.
    pub(super) fn check_end(&self, at: usize, above: Option<usize>, has_lines: bool) -> Result<()> {
        let entries = &self.reading.entries;
        let is_env = self.settings.is_env();
        let ends_open = |entry: &Entry| match entry.value {
            // the reader has a doubt too if only some programs go on
            Some(value) if is_env => {
                let line = slice_of(self.text, entry.span).trim_end();
                entry.doubt.is_some() && (line.ends_with('\\') || slice_of(self.text, value).starts_with('`'))
            }
            _ => slice_of(self.text, entry.span).trim_end().ends_with('\\'),
        };
        let has_open_end = matches!(self.settings.form, Form::Ini | Form::Env);
        let Some(entry) = entries.get(at).filter(|_| has_open_end) else {
            return Ok(());
        };
        let is_open = above.and_then(|above| entries.get(above)).is_some_and(ends_open);
        if let Some(problem) = self.open_quote(entry, entry.key).filter(|_| has_lines) {
            return Err(problem);
        }
        let has_more = !is_env && slice_of(self.text, entry.span).lines().count() > 1;
        let is_long = has_lines && (ends_open(entry) || has_more);
        if !is_open && !is_long {
            return Ok(());
        }
        let message = format!(
            "{} cannot be changed safely: programs do not agree where it ends",
            self.path_of_entry(at)
        );
        Err(Problem::new("unsure-value", message, BY_HAND).at(self.reading.place(entry.span)))
    }

    /// The numbers of other entries with `$NAME`, `${NAME}` or `%(NAME)s` in their value.
    pub(super) fn users(&self, own: usize) -> Vec<usize> {
        let Some(owner) = self.reading.entries.get(own) else {
            return Vec::new();
        };
        if self.settings.form == Form::Git {
            return Vec::new();
        }
        let name = owner.key;
        let for_python = format!("%({name})s");
        let is_used = |value: &str| {
            !self.settings.is_env() && value.contains(&for_python)
                || value.match_indices(name).any(|(at, _)| {
                    let is_start = slice(value, 0, at).ends_with(['$', '{']) && slice(value, 0, at).contains('$');
                    let next = slice(value, at + name.len(), value.len()).chars().next();
                    is_start && !next.is_some_and(|next| next.is_alphanumeric() || next == '_')
                })
        };
        let mentions = self.mentions.get_or_init(|| Mentions::of(&self.reading));
        // DEFAULT is for all sections
        let near = Some(owner.section).filter(|section| *section != Some("DEFAULT"));
        let mut using = mentions.of_name(name, near).to_vec();
        using.retain(|number| {
            let entry = self
                .reading
                .entries
                .get(*number)
                .filter(|entry| entry.quote != Some('\''));
            *number != own
                && entry.is_some_and(|entry| is_used(entry.value.map_or("", |value| slice_of(self.text, value))))
        });
        using
    }

    pub(super) fn note_at_user(&self, number: usize, message: String) -> Option<Note> {
        let entry = self.reading.entries.get(number)?;
        let note = Note::new(message).at(self.reading.place(entry.span));
        Some(note.advise(Advice::ChangeOthers))
    }
}

/// The section, the key and the line of the entries.
pub(super) type Lines = Vec<(Vec<String>, String)>;

pub(super) fn all_lines(settings: Settings, reading: &Reading, is_wanted: impl Fn(usize, &Entry) -> bool) -> Lines {
    let entries = reading.entries.iter().enumerate();
    let entries = entries.filter(|(number, entry)| is_wanted(*number, entry));
    let line = |(_, entry): (usize, &Entry)| {
        let line = slice_of(reading.text, entry.span).trim_end().to_string();
        (settings.id_of_section(entry.section), line)
    };
    let includes = reading.includes.iter();
    let includes = includes.map(|include| (Vec::new(), slice_of(reading.text, *include).to_string()));
    entries.map(line).chain(includes).collect()
}

fn no_form(name: &str) -> Problem {
    let message = format!("the new value of {name} has a character that no value can have");
    Problem::new("no-form", message, "")
}

pub(super) fn other_data() -> Problem {
    let message = "something outside of the change would be different";
    Problem::new("other-data", message, mistake())
}

impl Settings {
    /// True if all usual programs read the same value.
    fn fits(self, value: &str, quote: Option<char>) -> bool {
        // a key file has several lines, and the packages for .env read them in quotes
        let has_lines = self.is_env() && quote.is_some();
        let is_quiet = !value
            .chars()
            .any(|letter| letter.is_control() && !(has_lines && letter == '\n'));
        is_quiet
            && match (self.form, quote) {
                (Form::Env, None) => value
                    .chars()
                    .all(|letter| letter.is_alphanumeric() || "_-./:@%+,=".contains(letter)),
                (Form::Env, Some('\'')) => !value.contains(['\'', '\\']),
                (Form::Env, Some('"')) => !value.contains(['"', '\\', '$', '`']),
                (Form::Env, Some(_)) => false,
                (Form::Git, _) => false,
                (Form::Python, _) => {
                    // ` #` is a comment for tox and pytest, and a part of the value for all others
                    let has_blank = |at: usize| self.has_passwords || slice(value, 0, at).ends_with([' ', '\t']);
                    let mut signs = value.match_indices([';', '#']);
                    value.trim() == value && (self.has_passwords || !signs.any(|(at, _)| at == 0 || has_blank(at)))
                }
                (Form::Ini | Form::Npm, None) => {
                    value.trim() == value
                        && !value.contains([';', '#', '"'])
                        && !value.starts_with(['\'', '`'])
                        && !value.ends_with('\\')
                }
                (Form::Ini | Form::Npm, Some(quote)) => !value.contains([quote, '\\']),
            }
    }

    fn written(self, name: &str, value: &str) -> Result<(String, Vec<Note>)> {
        if self.form == Form::Git {
            let written = git::written(value, false).ok_or_else(|| no_form(name))?;
            return Ok((written, Vec::new()));
        }
        if self.fits(value, None) {
            return Ok((value.to_string(), Vec::new()));
        }
        if !self.is_env() && value.contains(['\n', '\r']) {
            let message = format!("the new value of {name} has more than one line, and programs read that differently");
            return Err(Problem::new("no-form", message, "write it by hand"));
        }
        if !self.is_env() {
            let message = format!("programs do not agree how the new value of {name} is written");
            let hint = if self.form == Form::Python {
                "some of them start a comment at a # or ; behind a blank"
            } else {
                "write it in quotes by hand if your program knows them, then set keeps the quotes"
            };
            return Err(Problem::new("no-form", message, hint));
        }
        let quote = ['\'', '"'].into_iter().find(|quote| self.fits(value, Some(*quote)));
        let Some(quote) = quote else {
            let message = format!("programs do not agree how the new value of {name} is written");
            return Err(Problem::new(
                "no-form",
                message,
                "write it by hand as your program needs it",
            ));
        };
        let note = "the new value needs quotes, and docker run --env-file takes them as a part of it";
        Ok((format!("{quote}{value}{quote}"), vec![Note::new(note)]))
    }
}
