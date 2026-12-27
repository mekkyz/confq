//! Which schema belongs to a file, and what has none.

use super::built_in::BuiltIn;
use super::kustomize::Patches;
use super::names::add_unknown_names;
use super::schema_files::{Reader, Unread, named_in, schema_of, with_neighbours, without_scheme};
use crate::command_line::{for_tools, shell_word};
use crate::failure::Result;
use crate::input::{STANDARD_INPUT, Source, joined, shown_name};
use crate::output::{plural, say_note, some_of};
use confq_core::lint::Finding;
use confq_core::program::PROGRAM;
use confq_core::schema::{Compared, Draft, Kinds, Rule, Schema};
use confq_core::{Note, Place, Tree};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MOST_SHOWN: usize = 5;

/// What the files are compared with.
pub(crate) enum Judges<'t> {
    /// The schema behind `--schema`, with its name.
    Own(Schema<'t>, String),
    BuiltIn {
        /// `None` if Kubernetes is not among them.
        kinds: Option<Kinds<'t>>,
        others: Vec<(BuiltIn, Schema<'t>)>,
        /// The one behind `--schema`, for files with any name.
        only: Option<BuiltIn>,
    },
}

/// The file that is compared.
#[derive(Clone, Copy)]
pub(crate) struct File<'f> {
    pub(crate) place: &'f str,
    /// How a note names it.
    pub(crate) shown: &'f str,
}

/// What the answer says beside the findings.
#[derive(Default)]
pub(crate) struct Remarks {
    /// The schemas that were used, the built-in ones first.
    used: BTreeSet<(bool, Option<BuiltIn>, String)>,
    /// The objects without a schema for each kind.
    kinds: BTreeMap<String, Vec<Place>>,
    /// The number of objects that are only a part for each kind.
    parts: BTreeMap<String, usize>,
    /// Objects whose kind a template writes.
    open: usize,
    files: Vec<String>,
    /// The files that name a schema which was not used.
    without_own: BTreeSet<String>,
    /// How many places a `$ref` leads to that are not there, in schemas that files name.
    missing_parts: usize,
    /// The names in Compose files that are no findings.
    left_out: Vec<String>,
    notes: Vec<String>,
}

/// How much was not compared.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Skipped {
    pub(super) objects: usize,
    pub(super) files: usize,
    /// The places that a `$ref` leads to and that are not there.
    pub(super) parts: usize,
}

impl Skipped {
    /// Such as `2 objects and 1 file`, `None` if everything was compared.
    pub(super) fn in_words(self) -> Option<String> {
        let all = [(self.objects, "object"), (self.files, "file"), (self.parts, "part")];
        let words: Vec<String> = all
            .iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, what)| plural(*count, what))
            .collect();
        match words.as_slice() {
            [others @ .., last] if !others.is_empty() => Some(format!("{} and {last}", others.join(", "))),
            words => words.first().cloned(),
        }
    }

    /// The field for `--format json`.
    pub(super) fn field(self) -> String {
        let Skipped { objects, files, parts } = self;
        format!("\"not_compared\": {{\"objects\": {objects}, \"files\": {files}, \"schema_parts\": {parts}}}")
    }
}

impl<'t> Judges<'t> {
    /// `definitions` are files with CustomResourceDefinitions.
    pub(crate) fn built_in(trees: &'t [(BuiltIn, Tree<'t>)], definitions: &'t [Tree<'t>]) -> Result<Judges<'t>> {
        Judges::with_found(trees, definitions, &[], None)
    }

    /// `beside` are the compared files with CustomResourceDefinitions, each with its name.
    pub(super) fn with_found(
        trees: &'t [(BuiltIn, Tree<'t>)],
        definitions: &'t [Tree<'t>],
        beside: &'t [(String, Tree<'t>)],
        only: Option<BuiltIn>,
    ) -> Result<Judges<'t>> {
        let (kinds, others): (Vec<_>, Vec<_>) = trees.iter().partition(|(schema, _)| *schema == BuiltIn::Kubernetes);
        let kinds: Vec<&Tree> = kinds.into_iter().map(|(_, tree)| tree).chain(definitions).collect();
        let others = others
            .into_iter()
            .map(|(schema, tree)| Ok((*schema, Schema::new(&[("", tree)], Draft::Seven)?)));
        let kinds = Some(kinds).filter(|kinds| !kinds.is_empty());
        Ok(Judges::BuiltIn {
            kinds: kinds.map(|kinds| Kinds::with_found(&kinds, beside)).transpose()?,
            others: others.collect::<Result<_>>()?,
            only,
        })
    }

    /// `None` if there is no schema for the file. `read` gives the schemas that files name.
    pub(crate) fn compare(
        &self,
        read: &Reader,
        file: File,
        tree: &Tree,
        patches: &mut Patches,
        remarks: &mut Remarks,
    ) -> Option<Vec<Finding<Rule>>> {
        let (kinds, others, only) = match self {
            Judges::Own(schema, name) => {
                remarks.add_used(name);
                return Some(all_documents(schema, tree));
            }
            Judges::BuiltIn { kinds, others, only } => (kinds, others, *only),
        };
        let kinds = || kinds.as_ref();
        if let Some(only) = only {
            return compare_by_name(others, only, file, tree, remarks)
                .or_else(|| compare_objects(kinds()?, file, tree, patches, remarks));
        }
        let named = named_in(tree).map(|(_, named)| without_scheme(&named).unwrap_or(named));
        let address = named.as_deref().filter(|named| named.contains("://"));
        let wanted = address.and_then(BuiltIn::of_address);
        let place = match (&named, address, wanted) {
            (Some(_), Some(address), None) => {
                remarks.add_address(file.shown, address);
                None
            }
            (Some(named), None, _) => Some(beside(file.place, named)),
            _ => schema_for_values(file.place),
        };
        let is_for_values = named.is_none();
        let schema = place.and_then(|place| {
            match read(&place) {
                Ok(schema) => return Some((place, schema)),
                Err(Unread::Missing | Unread::Refused(_)) if is_for_values => {}
                Err(unread) => remarks.add_unread(file, &place, &unread),
            }
            None
        });
        let compare = |schema| compare_with_file(read, file, tree, schema, is_for_values, remarks);
        if let Some(found) = schema.and_then(compare) {
            return Some(found);
        }
        let wanted = wanted.or_else(|| BuiltIn::of(file.place, tree));
        wanted
            .and_then(|wanted| compare_by_name(others, wanted, file, tree, remarks))
            .or_else(|| compare_objects(kinds()?, file, tree, patches, remarks))
    }

    /// A note at each key that may have come after this version of confq.
    pub(crate) fn new_keys(&self, tree: &Tree) -> Vec<Note> {
        match self {
            Judges::Own(schema, _) => schema.new_keys(tree),
            Judges::BuiltIn { others, .. } => others.iter().flat_map(|(_, schema)| schema.new_keys(tree)).collect(),
        }
    }

    /// The kind that was probably meant by one without a schema.
    fn similar(&self, kind: &str) -> Option<String> {
        match self {
            Judges::Own(..) => None,
            Judges::BuiltIn { kinds, .. } => kinds.as_ref()?.similar(kind),
        }
    }

    /// The files that define a kind in different ways, so that it is not compared.
    fn unclear(&self, kind: &str) -> &[String] {
        match self {
            Judges::BuiltIn { kinds: Some(kinds), .. } => kinds.unclear(kind),
            _ => &[],
        }
    }

    /// The number of places that a `$ref` leads to and that are not there.
    fn count_missing(&self) -> usize {
        match self {
            Judges::Own(schema, _) => schema.count_missing(),
            // the ones inside of confq are whole, and a definition cannot refer to anything
            Judges::BuiltIn { .. } => 0,
        }
    }

    /// What could not be checked in the schemas.
    pub(super) fn notes(&self) -> Vec<Note> {
        match self {
            Judges::Own(schema, _) => schema.notes(),
            Judges::BuiltIn { kinds, others, .. } => {
                let others = others.iter().flat_map(|(_, schema)| schema.notes());
                kinds.iter().flat_map(Kinds::notes).chain(others).collect()
            }
        }
    }
}

/// With a schema for a whole file. `None` for Kubernetes, where each object has its own.
fn compare_by_name(
    others: &[(BuiltIn, Schema)],
    wanted: BuiltIn,
    file: File,
    tree: &Tree,
    remarks: &mut Remarks,
) -> Option<Vec<Finding<Rule>>> {
    let (_, schema) = others.iter().find(|(schema, _)| *schema == wanted)?;
    remarks.add_built_in(wanted);
    let mut found = if wanted.is_first_only() {
        schema.check(tree, 0)
    } else {
        all_documents(schema, tree)
    };
    // a pipe has all that the program reads
    let place = (file.place, file.place == STANDARD_INPUT);
    let left_out = add_unknown_names(wanted, place, tree, &mut found);
    remarks
        .left_out
        .extend(left_out.map(|left_out| left_out.note(file.shown)));
    Some(found)
}

fn compare_objects(
    kinds: &Kinds,
    file: File,
    tree: &Tree,
    patches: &mut Patches,
    remarks: &mut Remarks,
) -> Option<Vec<Finding<Rule>>> {
    let documents = 0..tree.documents().len();
    let role = patches.role(file.place);
    let all: Vec<Compared> = documents.map(|document| kinds.check(tree, document, role)).collect();
    remarks.add_objects(file.shown, &all);
    if all.iter().all(|compared| compared.objects == 0) {
        return None;
    }
    remarks.add_built_in(BuiltIn::Kubernetes);
    let definitions = all.iter().flat_map(|compared| &compared.definitions);
    definitions.for_each(|name| remarks.add_used(name));
    Some(all.into_iter().flat_map(|compared| compared.findings).collect())
}

fn all_documents(schema: &Schema, tree: &Tree) -> Vec<Finding<Rule>> {
    let documents = 0..tree.documents().len();
    documents.flat_map(|document| schema.check(tree, document)).collect()
}

/// A place that is written in a file starts at the folder of that file.
fn beside(file: &str, place: &str) -> String {
    if Path::new(place).is_absolute() {
        return place.to_string();
    }
    let folder = Path::new(file)
        .parent()
        .map(|folder| folder.to_string_lossy().into_owned());
    joined(&folder.unwrap_or_default(), place)
}

/// Helm reads `values.schema.json` next to `values.yaml`. Other files with values are only parts.
pub(super) fn schema_for_values(file: &str) -> Option<String> {
    let is_values = Path::new(file)
        .file_name()
        .is_some_and(|name| name == "values.yaml" || name == "values.yml");
    is_values.then(|| beside(file, "values.schema.json"))
}

/// With a schema that the file itself has chosen. It can come from a stranger, so no message shows what is in it.
fn compare_with_file(
    read: &Reader,
    file: File,
    tree: &Tree,
    (place, first): (String, Source),
    is_for_values: bool,
    remarks: &mut Remarks,
) -> Option<Vec<Finding<Rule>>> {
    let place = place.as_str();
    let found = with_neighbours(read, place, first).and_then(|files| {
        let trees: Vec<Tree> = files.iter().map(|file| file.tree()).collect::<Result<_>>()?;
        let schema = schema_of(place, &files, &trees)?;
        let schema = if is_for_values { schema.for_values() } else { schema };
        let found = all_documents(&schema, tree);
        let notes = schema
            .notes()
            .into_iter()
            .map(|note| format!("{}: {}", shown_name(place), note.message));
        remarks.notes.extend(notes);
        remarks.missing_parts += schema.count_missing();
        Ok(found)
    });
    match found {
        Ok(found) => {
            remarks.add_used(place);
            Some(found)
        }
        Err(failure) => {
            remarks.add_unread(file, place, &Unread::Broken(failure));
            None
        }
    }
}

impl Remarks {
    fn add_built_in(&mut self, schema: BuiltIn) {
        self.used.insert((false, Some(schema), schema.name().to_string()));
    }

    pub(super) fn add_used(&mut self, name: &str) {
        self.used.insert((true, None, name.to_string()));
    }

    /// The schema behind `--schema`, or the one that the file has chosen.
    pub(super) fn own_schema(&self) -> Option<&str> {
        let own = self.used.iter().find(|(is_own, ..)| *is_own);
        own.map(|(_, _, name)| name.as_str())
    }

    fn add_unread(&mut self, file: File, place: &str, unread: &Unread) {
        let (name, reason) = (file.shown, unread.reason());
        self.without_own.insert(name.to_string());
        self.notes
            .push(format!("{name} names the schema {place}, which {reason}"));
    }

    fn add_address(&mut self, name: &str, address: &str) {
        let word = shell_word(address);
        self.without_own.insert(name.to_string());
        self.notes.push(format!(
            "{name} names a schema on the internet, and {PROGRAM} never goes online: {} downloads it",
            for_tools(format!("curl -fLO {word}"))
        ));
    }

    fn add_objects(&mut self, name: &str, all: &[Compared]) {
        for (kind, place) in all.iter().flat_map(|compared| &compared.without_schema) {
            self.kinds.entry(kind.clone()).or_default().push(*place);
        }
        for kind in all.iter().flat_map(|compared| &compared.parts) {
            *self.parts.entry(kind.clone()).or_default() += 1;
        }
        self.open += all.iter().map(|compared| compared.open).sum::<usize>();
        let is_other =
            |compared: &Compared| compared.objects == 0 && compared.open == 0 && compared.without_schema.is_empty();
        if all.iter().all(is_other) {
            self.files.push(name.to_string());
        }
    }

    pub(super) fn has_only_other_files(&self) -> bool {
        self.kinds.is_empty() && self.open == 0 && !self.files.is_empty()
    }

    /// `left_out` are files that could not be read as they are.
    pub(super) fn skipped(&self, judges: &Judges, left_out: usize) -> Skipped {
        let objects: usize = self.kinds.values().map(Vec::len).sum();
        let files: BTreeSet<&String> = self.files.iter().chain(&self.without_own).collect();
        Skipped {
            objects: objects + self.open,
            files: files.len() + left_out,
            parts: self.missing_parts + judges.count_missing(),
        }
    }

    /// Such as `Kubernetes 1.31 to 1.38 and the Compose Specification`.
    pub(super) fn used(&self) -> String {
        let names: Vec<String> = self.used.iter().map(|(_, _, name)| name.clone()).collect();
        match names.as_slice() {
            [one, two] => format!("{one} and {two}"),
            _ => some_of(&names, MOST_SHOWN),
        }
    }

    /// About the schemas that files name.
    pub(crate) fn about_schemas(&self) -> BTreeSet<&String> {
        self.notes.iter().collect()
    }

    /// A note for each kind that was probably misspelled, and the places of its objects.
    pub(crate) fn about_kinds(&self, judges: &Judges) -> Vec<(String, &Vec<Place>)> {
        let kinds = self.kinds.iter();
        kinds
            .filter_map(|(kind, places)| {
                let similar = judges.similar(kind)?;
                Some((format!("there is no {kind}, did you mean {similar}?"), places))
            })
            .collect()
    }

    pub(super) fn say(&self, judges: &Judges) {
        self.about_schemas().into_iter().for_each(say_note);
        self.about_kinds(judges)
            .into_iter()
            .for_each(|(note, _)| say_note(note));
        for kind in self.kinds.keys() {
            let files = judges.unclear(kind);
            if !files.is_empty() {
                say_note(format!(
                    "{kind} is defined in different ways: {}",
                    some_of(files, MOST_SHOWN)
                ));
            }
        }
        self.left_out.iter().take(MOST_SHOWN).for_each(say_note);
        if self.left_out.len() > MOST_SHOWN {
            say_note(format!(
                "the same in {}",
                plural(self.left_out.len() - MOST_SHOWN, "more file")
            ));
        }
        let kinds = self.kinds.iter().map(|(kind, places)| (kind.clone(), places.len()));
        for (kinds, what) in [
            (&kinds.collect(), "without a schema, not compared"),
            (
                &self.parts,
                "that something else seems to complete, so nothing is called missing",
            ),
        ] {
            if kinds.is_empty() {
                continue;
            }
            let count = plural(kinds.values().sum(), "object");
            let names = kinds.iter().map(|(name, count)| match count {
                1 => name.clone(),
                _ => format!("{name} ({count})"),
            });
            let names: Vec<_> = names.collect();
            say_note(format!("{count} {what}: {}", some_of(&names, MOST_SHOWN)));
        }
        if self.open > 0 {
            let count = plural(self.open, "object");
            say_note(format!("{count} whose kind a template writes, not compared"));
        }
        if !self.files.is_empty() {
            let count = plural(self.files.len(), "file");
            say_note(format!(
                "{count} without a schema, not compared: {}",
                some_of(&self.files, MOST_SHOWN)
            ));
        }
    }
}
