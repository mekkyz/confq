//! Objects of Kubernetes. Their `apiVersion` and `kind` say which schema belongs to them.

use super::Book;
use super::checker::{Checker, Found, Mistake, Outcome, has_code};
use super::names::unknown_in_object;
use super::places::Places;
use super::report::{Rule, findings, misspelled, wrong_kind, wrong_version};
use super::sources::{At, Draft, Sources};
use super::values::Values;
use crate::lint::Finding;
use crate::parser::template::{branch_around, branches, version_checks};
use crate::problem::{Note, Problem, Result};
use crate::suggest::{is_clear, slip, typing_mistake};
use crate::text::Place;
use crate::tree::{Kind, NodeId, Style, Tree};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// The schemas of many kinds.
#[derive(Debug)]
pub struct Kinds<'t> {
    pub(super) book: Book<'t>,
    /// By words such as `apps/v1 Deployment`.
    known: HashMap<String, At>,
    /// Stable versions of Kubernetes itself, such as `apps/v1`. Nobody else can add a kind there.
    closed: BTreeSet<String>,
    /// The versions of each kind of Kubernetes itself, such as `apps/v1` for `Deployment`.
    own: BTreeMap<String, Vec<String>>,
    /// For the `metadata` of a kind that somebody else has defined.
    metadata: Option<At>,
    /// The file with the definition of a kind, if it was found beside the objects.
    found: HashMap<String, String>,
    /// The files with different definitions of one kind.
    unclear: BTreeMap<String, Vec<String>>,
}

/// What came out for a document. It can have several objects, as in a `List`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Compared {
    /// From top to bottom.
    pub findings: Vec<Finding<Rule>>,
    /// The number of objects with a schema.
    pub objects: usize,
    /// The kind of each object without a schema, such as `argoproj.io/v1alpha1 Application`, and where it is written.
    pub without_schema: Vec<(String, Place)>,
    /// The kind of each object that is only a part, because something else completes it. Nothing is missing in it.
    pub parts: Vec<String>,
    /// The number of objects whose kind a template writes.
    pub open: usize,
    /// The number of documents that are no object of Kubernetes.
    pub others: usize,
    /// The files with the definitions that were found beside the objects and used here.
    pub definitions: Vec<String>,
}

/// What an object is for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Role {
    /// It has everything that it needs.
    #[default]
    Whole,
    /// Another program adds keys to it, so nothing is missing.
    Completed,
    /// It changes another object, so nothing is missing, and a key that looks like no known one can be for another program.
    Patch,
}

/// What counts for all objects of a document.
struct Around<'t> {
    role: Role,
    /// Another program writes more into the document.
    is_open: bool,
    places: Rc<Places<'t>>,
}

/// The `apiVersion` or the `kind` of an object.
enum Word {
    Missing,
    /// A template writes it, or it stands there twice.
    Open,
    Is(String),
}

impl<'t> Kinds<'t> {
    /// Each file has `kinds` and `definitions`, or it is a CustomResourceDefinition or a list of them. If two files have the same
    /// kind, the later one counts.
    pub fn new(files: &[&'t Tree<'t>]) -> Result<Kinds<'t>> {
        Kinds::with_found(files, &[])
    }

    /// The same with the CustomResourceDefinitions in the files that are compared, each with its name. They count only for a kind that
    /// `files` do not have, and a kind with two different definitions is left out.
    pub fn with_found(files: &[&'t Tree<'t>], beside: &'t [(String, Tree<'t>)]) -> Result<Kinds<'t>> {
        let mut sources = Sources::default();
        let mut known = HashMap::new();
        let mut closed = BTreeSet::new();
        let mut own: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut metadata = None;
        for tree in files {
            tree.check()?;
            let Some(start) = sources.add("", tree, Draft::Seven) else {
                continue;
            };
            if let (Some(kinds), Some(definitions)) = (sources.get(start, "kinds"), sources.get(start, "definitions")) {
                let definitions: HashMap<String, At> = sources.entries(definitions).into_iter().collect();
                metadata = metadata.or(definitions.get("meta.v1.ObjectMeta").copied());
                for (name, definition) in sources.entries(kinds) {
                    let (version, kind) = name.split_once(' ').unwrap_or_default();
                    own.entry(kind.to_string()).or_default().push(version.to_string());
                    if !version.contains("alpha") && !version.contains("beta") {
                        closed.insert(version.to_string());
                    }
                    let definition = tree.value(definition.node);
                    known.extend(definitions.get(&*definition).map(|at| (name, *at)));
                }
                continue;
            }
            for Defined { name, node, .. } in definitions_in(tree) {
                known.insert(name, sources.add_structural(tree, node));
            }
        }
        let (mut found, mut unclear) = (HashMap::new(), BTreeMap::new());
        for (name, all) in definitions_beside(beside, &known) {
            if let [(file, tree, node)] = all.as_slice() {
                known.insert(name.clone(), sources.add_structural(tree, *node));
                found.insert(name, file.to_string());
            } else {
                unclear.insert(name, all.into_iter().map(|(file, ..)| file.to_string()).collect());
            }
        }
        if known.is_empty() {
            return Err(Problem::new("no-schema", "no kind of Kubernetes is defined there", ""));
        }
        Ok(Kinds {
            book: Book::new(sources, true),
            known,
            closed,
            own,
            metadata,
            found,
            unclear,
        })
    }

    /// The schema of an object if its kind is known for certain.
    pub(super) fn schema_of(&self, tree: &Tree, object: NodeId) -> Option<At> {
        let Word::Is(kind) = word(tree, object, "kind") else {
            return None;
        };
        let version = match word(tree, object, "apiVersion") {
            Word::Is(version) => version,
            Word::Open => version_of(&kind)?.to_string(),
            Word::Missing => return None,
        };
        self.known.get(&format!("{version} {kind}")).copied()
    }

    /// The kinds that go with the `apiVersion` of an object, or the other way round.
    pub(super) fn words_for(&self, tree: &Tree, object: NodeId, key: &str) -> Vec<String> {
        let other = match key {
            "kind" => word(tree, object, "apiVersion"),
            "apiVersion" => word(tree, object, "kind"),
            _ => return Vec::new(),
        };
        let Word::Is(other) = other else {
            return Vec::new();
        };
        let known = self.known.keys().filter_map(|name| name.split_once(' '));
        let fitting = known.filter_map(|(version, kind)| match key {
            // nobody writes a DeploymentList
            "kind" => (version == other && !kind.ends_with("List")).then_some(kind),
            _ => (kind == other).then_some(version),
        });
        let fitting: BTreeSet<&str> = fitting.collect();
        fitting.into_iter().map(String::from).collect()
    }

    /// The kind that was surely meant by one that cannot exist. A kind that is only unknown, such as one of a newer version, has no
    /// similar one.
    fn meant(&self, version: &str, kind: &str) -> Option<(&str, bool)> {
        let known = || self.known.keys().filter_map(|known| known.split_once(' '));
        if !self.closed.contains(version) || known().any(|(_, other)| other == kind) {
            return None;
        }
        let of_version: BTreeSet<&str> = known()
            .filter(|(other, _)| *other == version)
            .map(|(_, kind)| kind)
            .collect();
        let of_version = Vec::from_iter(of_version);
        slip(kind, &of_version).map(|meant| (meant, is_clear(kind, &of_version)))
    }

    /// The version that has this kind of Kubernetes, for one that was removed or never had it. `None` for a version that can be newer
    /// than all known ones, and for one of somebody else.
    fn right_version(&self, version: &str, kind: &str) -> Option<&str> {
        // the first versions of many kinds were there
        const REMOVED: &str = "extensions";
        let (group, number) = parts_of(version);
        let age = age_of(number)?;
        let known = self.own.get(kind)?;
        let of_group = |version: &&String| parts_of(version).0 == group;
        let ages = |versions: &[&String]| -> Vec<Age> {
            let ages = versions.iter().filter_map(|version| age_of(parts_of(version).1));
            ages.collect()
        };
        // v3alpha1 is new after v2
        let is_newer = |ages: &[Age]| ages.iter().all(|known| age > *known || age.1 > known.1);
        let all: Vec<&String> = self.own.values().flatten().filter(of_group).collect();
        if group != REMOVED && is_newer(&ages(&all)) {
            return None;
        }
        let right: Vec<&String> = if known.iter().any(|version| of_group(&version)) {
            known.iter().filter(of_group).collect()
        } else {
            let groups: BTreeSet<&str> = known.iter().map(|version| parts_of(version).0).collect();
            known.iter().filter(|_| groups.len() == 1).collect()
        };
        // the kind itself can be newer in this group than all known ones
        if right.iter().any(of_group) && is_newer(&ages(&right)) {
            return None;
        }
        let newest = right.into_iter().max_by_key(|version| age_of(parts_of(version).1))?;
        Some(newest.as_str())
    }

    /// The kind that was probably meant by one without a schema, such as `apps/v1 Deployment` for `apps/v1 Deploymnt`.
    pub fn similar(&self, name: &str) -> Option<String> {
        let (version, kind) = name.split_once(' ')?;
        let known = self.known.keys().filter_map(|known| known.split_once(' '));
        let of_version = known.filter(|(other, _)| *other == version).map(|(_, kind)| kind);
        typing_mistake(kind, of_version).map(|kind| format!("{version} {kind}"))
    }

    /// The files with different definitions of a kind, if it is left out because of them.
    pub fn unclear(&self, name: &str) -> &[String] {
        self.unclear.get(name).map(Vec::as_slice).unwrap_or_default()
    }

    /// What could not be checked so far, because a part of a schema cannot be read.
    pub fn notes(&self) -> Vec<Note> {
        self.book.notes()
    }

    /// What does not fit in a document. No message shows a value of the file.
    pub fn check(&self, tree: &Tree, document: usize, role: Role) -> Compared {
        let mut compared = Compared::default();
        let around = Around {
            role,
            is_open: has_code(tree, document),
            places: Rc::new(Places::new(tree)),
        };
        let root = tree.documents().get(document).and_then(|document| document.root);
        let root = root.filter(|root| tree.node(*root).style != Style::Empty);
        let (mut open, mut visited) = (Vec::from_iter(root), HashSet::new());
        while let Some(object) = open.pop() {
            let object = tree.resolve(object).unwrap_or(object);
            if visited.insert(object) {
                self.add(tree, object, &around, &mut open, &mut compared);
            }
        }
        compared
    }

    /// The objects in a `List` go to the `open` ones.
    fn add<'c>(
        &'c self,
        tree: &'c Tree<'c>,
        object: NodeId,
        around: &Around<'c>,
        open: &mut Vec<NodeId>,
        compared: &mut Compared,
    ) {
        let (version, kind) = match (word(tree, object, "apiVersion"), word(tree, object, "kind")) {
            (Word::Missing, Word::Is(_)) if self.add_misspelled(tree, object, "apiVersion", compared) => return,
            (Word::Is(_), Word::Missing) if self.add_misspelled(tree, object, "kind", compared) => return,
            (Word::Missing, _) | (_, Word::Missing) => {
                compared.others += 1;
                return;
            }
            (Word::Is(version), Word::Is(kind)) => (version, kind),
            (Word::Open, Word::Is(kind)) if version_of(&kind).is_some() => {
                (version_of(&kind).unwrap_or_default().to_string(), kind)
            }
            _ => {
                compared.open += 1;
                return;
            }
        };
        let name = format!("{version} {kind}");
        if name == "v1 List" {
            let items = tree.entries(object).filter(|(key, _)| tree.value(*key) == "items");
            let items = items.filter_map(|(_, items)| tree.resolve(items).ok());
            let items = items.filter(|items| tree.node(*items).kind == Kind::List);
            let items: Vec<_> = items.flat_map(|items| tree.children(items)).collect();
            open.extend(items.into_iter().rev());
            return;
        }
        let Some(schema) = self.known.get(&name) else {
            let mut entries = tree.entries(object);
            let place = entries
                .find(|(key, _)| tree.value(*key) == "kind")
                .map(|(_, value)| value);
            if let Some(finding) = self.wrong_version(tree, object, &name, around) {
                compared.objects += 1;
                compared.findings.push(finding);
                return;
            }
            match self.meant(&version, &kind).zip(place) {
                Some(((meant, is_clear), place)) => {
                    compared.objects += 1;
                    compared
                        .findings
                        .push(wrong_kind(tree, place, &version, meant, is_clear));
                }
                None => {
                    let start = tree.node(place.unwrap_or(object)).span.start;
                    compared.without_schema.push((name, tree.place(start)));
                }
            }
            return;
        };
        let mut checker = self.book.checker(tree);
        checker.is_open |= around.is_open;
        checker.places = Rc::clone(&around.places);
        checker.object = Some((object, kind.clone()));
        let likely = role_of(tree, object, &name);
        checker.role = around.role.max(likely);
        if self.found.contains_key(&name) {
            // the program that brings the definition often adds keys in the cluster
            checker.role = checker.role.max(Role::Completed);
        }
        let mut outcome = checker.check(*schema, object);
        if self.book.sources.is_structural(*schema) {
            self.add_metadata(&mut checker, object, &mut outcome);
        }
        if self.needs_name(tree, object, &kind, *schema) {
            outcome.found.extend(checker.lacks_name(object));
        }
        compared.objects += 1;
        compared.definitions.extend(self.found.get(&name).cloned());
        let lacks_key = |found: &Found| matches!(found.mistake, Mistake::MissingKeys(_));
        if around.role < likely && outcome.found.iter().any(lacks_key) {
            compared.parts.push(name);
        }
        let mut found = findings(&checker, outcome.found);
        // a patch uses names that another file has
        if let Some((_, kind)) = checker.object.as_ref().filter(|_| checker.role == Role::Whole) {
            found.extend(unknown_in_object(tree, object, kind));
            found.sort_by_key(|finding| finding.place.offset);
        }
        compared.findings.extend(found);
    }

    /// `None` in a template that can choose between several versions, and in a patch, which needs only the right kind.
    fn wrong_version(&self, tree: &Tree, object: NodeId, name: &str, around: &Around) -> Option<Finding<Rule>> {
        let (version, kind) = name.split_once(' ')?;
        let right = self
            .right_version(version, kind)
            .filter(|_| around.role != Role::Patch)?;
        let (_, place) = tree.entries(object).find(|(key, _)| tree.value(*key) == "apiVersion")?;
        let start = tree.node(place).span.start as usize;
        let has_choice =
            || branch_around(&branches(tree.text()), start).is_some() || !version_checks(tree.text()).is_empty();
        // version_of has guessed it
        if tree.is_template() && has_choice() || !matches!(word(tree, object, "apiVersion"), Word::Is(_)) {
            return None;
        }
        let schema = self.known.get(&format!("{right} {kind}"))?;
        let mut checker = self.book.checker(tree);
        checker.is_open |= around.is_open;
        checker.object = Some((object, kind.to_string()));
        let is_all = checker.check(*schema, object).fits();
        Some(wrong_version(tree, place, name, right, is_all))
    }

    /// Such as `apiVesion`. Without the right key, nobody would compare the object. True if there is one.
    fn add_misspelled(&self, tree: &Tree, object: NodeId, wanted: &str, compared: &mut Compared) -> bool {
        let has_metadata = tree.entries(object).any(|(key, _)| tree.value(key) == "metadata");
        let mut keys = tree.entries(object).map(|(key, _)| key).filter(|_| has_metadata);
        let Some(key) = keys.find(|key| typing_mistake(&tree.value(*key), [wanted]).is_some()) else {
            return false;
        };
        compared.objects += 1;
        compared.findings.push(misspelled(tree, key, wanted));
        true
    }

    /// True for an object that the API server stores under a name. A list and a question such as `SubjectAccessReview` have none.
    /// Other programs often start a Pod or a Job from a file and give it a name themselves. Tools use kinds of their own for their
    /// settings, without a name.
    fn needs_name(&self, tree: &Tree, object: NodeId, kind: &str, schema: At) -> bool {
        let target = |at| self.book.rules(at).reference.as_ref()?.as_ref().ok().copied();
        let metadata = self.book.rules(schema).properties.get("metadata").copied();
        let is_stored = metadata
            .and_then(target)
            .is_some_and(|target| Some(target) == self.metadata);
        let is_alone = || {
            let roots = tree.roots().filter(|root| tree.node(*root).style != Style::Empty);
            roots.eq([object])
        };
        let is_for_others = matches!(kind, "Pod" | "Job") && is_alone();
        is_stored && !kind.ends_with("Review") && kind != "TokenRequest" && !is_for_others
    }

    /// A CustomResourceDefinition says nothing about it.
    fn add_metadata(&self, checker: &mut Checker, object: NodeId, outcome: &mut Outcome) {
        let mut entries = checker.tree.entries(object);
        let metadata = entries.find(|(key, _)| checker.tree.value(*key) == "metadata");
        if let (Some(schema), Some((_, metadata))) = (self.metadata, metadata) {
            outcome.found.extend(checker.check(schema, metadata).found);
        }
    }
}

/// The group and the version in an `apiVersion`, which has no group for the oldest kinds.
fn parts_of(version: &str) -> (&str, &str) {
    version.rsplit_once('/').unwrap_or(("", version))
}

/// How stable a version is, and its numbers.
type Age = (u8, u32, u32);

/// A larger one is newer: `v1alpha1`, `v1beta1`, `v1`, `v2`. As in Kubernetes, a stable one is newer than each beta.
fn age_of(version: &str) -> Option<Age> {
    let number = version.strip_prefix('v')?;
    for (word, rank) in [("alpha", 0), ("beta", 1)] {
        if let Some((major, minor)) = number.split_once(word) {
            return Some((rank, major.parse().ok()?, minor.parse().ok()?));
        }
    }
    Some((2, number.parse().ok()?, 0))
}

/// True if the file defines kinds with CustomResourceDefinitions.
pub fn defines_kinds(tree: &Tree) -> bool {
    !definitions_in(tree).is_empty()
}

/// Charts often ask the cluster for the version. These kinds had the same keys in all of them.
fn version_of(kind: &str) -> Option<&'static str> {
    match kind {
        "Deployment" | "StatefulSet" | "DaemonSet" => Some("apps/v1"),
        "Job" | "CronJob" => Some("batch/v1"),
        _ => None,
    }
}

/// A CustomResourceDefinition that defines nothing is a patch, such as the ones of kubebuilder. Something completes a Deployment
/// without a selector and without the labels that it would look for. Somebody who only forgets the selector has the labels.
fn role_of(tree: &Tree, object: NodeId, name: &str) -> Role {
    let get = |map: NodeId, wanted: &str| {
        let mut entries = tree.entries(map);
        let (_, value) = entries.find(|(key, _)| tree.value(*key) == wanted)?;
        tree.resolve(value).ok()
    };
    if name.ends_with(" CustomResourceDefinition") {
        let has = |key: &&str| get(object, "spec").is_some_and(|spec| get(spec, key).is_some());
        let defines = ["group", "names", "versions"].iter().any(has);
        return if defines { Role::Whole } else { Role::Patch };
    }
    let has_selector = name
        .strip_prefix("apps/")
        .is_some_and(|name| !name.ends_with(" ControllerRevision"));
    let Some(spec) = get(object, "spec").filter(|_| has_selector) else {
        return Role::Whole;
    };
    let labels = || get(get(get(spec, "template")?, "metadata")?, "labels");
    match get(spec, "selector").or_else(labels) {
        Some(_) => Role::Whole,
        None => Role::Completed,
    }
}

fn word(tree: &Tree, map: NodeId, wanted: &str) -> Word {
    let mut values = tree.entries(map).filter(|(key, _)| tree.value(*key) == wanted);
    let (Some((_, value)), None) = (values.next(), values.next()) else {
        let is_missing = !tree.entries(map).any(|(key, _)| tree.value(key) == wanted);
        return if is_missing { Word::Missing } else { Word::Open };
    };
    let value = tree.resolve(value).unwrap_or(value);
    let node = tree.node(value);
    if node.kind != Kind::Scalar || node.has_action || tree.value(value).contains("{{") {
        return Word::Open;
    }
    Word::Is(tree.value(value).into_owned())
}

/// The name of a file, its text and the schema of a kind in it.
type Beside<'t> = (&'t str, &'t Tree<'t>, NodeId);

/// The different definitions of each kind that is not known yet.
fn definitions_beside<'t>(
    files: &'t [(String, Tree<'t>)],
    known: &HashMap<String, At>,
) -> BTreeMap<String, Vec<Beside<'t>>> {
    let (mut values, mut seen) = (Values::default(), HashSet::new());
    let mut all: BTreeMap<String, Vec<Beside>> = BTreeMap::new();
    // a template can write more into a definition
    let files = files
        .iter()
        .filter(|(_, tree)| !tree.is_template() && tree.problems().is_empty());
    for (index, (file, tree)) in files.enumerate() {
        let strict = definitions_in(tree).into_iter().filter(|kind| kind.is_strict);
        for Defined { name, node, .. } in strict.filter(|kind| !known.contains_key(&kind.name)) {
            // a copy of a definition has the same number
            if seen.insert((name.clone(), values.number(tree, index, node))) {
                all.entry(name).or_default().push((file, tree, node));
            }
        }
    }
    all
}

/// A kind in a CustomResourceDefinition.
struct Defined {
    /// Such as `example.com/v1 Shop`.
    name: String,
    /// The schema.
    node: NodeId,
    /// The API server refuses or drops other keys. In the first version of the definitions, it kept them.
    is_strict: bool,
}

/// The kinds in the CustomResourceDefinitions of a file.
fn definitions_in(tree: &Tree) -> Vec<Defined> {
    let mut found = Vec::new();
    let mut open: Vec<NodeId> = tree.roots().collect();
    open.reverse();
    let mut visited = HashSet::new();
    while let Some(object) = open.pop() {
        let object = tree.resolve(object).unwrap_or(object);
        if !visited.insert(object) {
            continue;
        }
        let get = |map: NodeId, wanted: &str| {
            let mut entries = tree.entries(map);
            let (_, value) = entries.find(|(key, _)| tree.value(*key) == wanted)?;
            tree.resolve(value).ok()
        };
        let text = |map, wanted| get(map, wanted).map(|value| tree.value(value).into_owned());
        let list = |map, wanted| -> Vec<NodeId> {
            get(map, wanted)
                .map(|list| tree.children(list).collect())
                .unwrap_or_default()
        };
        match text(object, "kind").as_deref() {
            Some("List" | "CustomResourceDefinitionList") => open.extend(list(object, "items").into_iter().rev()),
            Some("CustomResourceDefinition") => {
                let Some(spec) = get(object, "spec") else { continue };
                let kind = get(spec, "names").and_then(|names| text(names, "kind"));
                let (Some(group), Some(kind)) = (text(spec, "group"), kind) else {
                    continue;
                };
                let is_strict = text(object, "apiVersion").is_some_and(|version| version == "apiextensions.k8s.io/v1");
                let schema = |place, around| get(get(place, around)?, "openAPIV3Schema");
                let shared = schema(spec, "validation");
                for version in list(spec, "versions") {
                    let schema = schema(version, "schema").or(shared);
                    let name = text(version, "name").map(|version| format!("{group}/{version} {kind}"));
                    found.extend(name.zip(schema).map(|(name, node)| Defined { name, node, is_strict }));
                }
                let only = text(spec, "version").map(|version| format!("{group}/{version} {kind}"));
                found.extend(only.zip(shared).map(|(name, node)| Defined { name, node, is_strict }));
            }
            _ => {}
        }
    }
    found
}
