//! [`Editor::assign`] for every language.

use crate::editor::{Editor, InDocument, ReadAs, SetOptions};
use crate::json;
use crate::parser::{Json, parse_as};
use crate::path::{Path, Step};
use crate::problem::{Problem, Result};
use crate::settings::Settings;
use crate::to_json::JsonWriter;
use crate::toml::from_json;
use crate::tree::{Kind, NodeId, Style, Tree};
use std::collections::HashSet;

/// A document, a path in it, and the text of the new value.
type NewText = ((usize, Path), String);

/// With more changes from texts to other values, all are read in the same way.
const FEW: usize = 8;

impl Editor<'_> {
    /// Gives a place new data and writes only what is different. `value` is JSON or YAML, whatever the language of the file is.
    ///
    /// The entries that stay keep every byte: their comments, their quotes, `1.10` where the new data says `1.1`, anchors and blank
    /// lines. In a list, an item is found again by its data, then by its `name`, `id` or `key` or by another key that is different in
    /// each item, and then by its place. What goes takes its own comments along, and what is new looks like the entries beside it.
    /// The order of the keys in a map does not matter.
    ///
    /// ```
    /// use confq_core::{Editor, parse};
    ///
    /// let tree = parse("repos:\n- name: a   # A\n  rev: 1.10\n# about b\n- name: b\n  rev: 2\n").valid()?;
    /// let mut editor = Editor::new(&tree)?;
    /// let data = r#"[{"name": "new"}, {"name": "a", "rev": 1.1}, {"name": "b", "rev": 3}]"#;
    /// editor.assign(0, &"repos".parse()?, data)?;
    /// assert_eq!(
    ///     editor.finish()?.text,
    ///     "repos:\n- name: new\n- name: a   # A\n  rev: 1.10\n# about b\n- name: b\n  rev: 3\n"
    /// );
    /// # Ok::<(), confq_core::Problem>(())
    /// ```
    ///
    /// The path can be empty for the whole document. A last key that is missing is added, and `[+]` adds an item. A value of another
    /// kind, such as a list in place of a map, is replaced as [`Editor::set`] does it. If a small change cannot be proven, the smallest
    /// map or list around it gets new contents as a whole, and the notes name the comments that go with it.
    pub fn assign(&mut self, document: usize, path: &Path, value: &str) -> Result<&mut Self> {
        self.assign_each(&[((document, path.clone()), value.to_string())])
            .map_err(|(_, problem)| problem)
    }

    /// Like [`Editor::assign`] in several places, in all of them or in none. It proves many places at once, so it is much faster than
    /// one call for each. A problem comes with the number of its document.
    pub fn assign_each(&mut self, values: &[((usize, Path), String)]) -> InDocument<&mut Self> {
        let before = self.clone();
        match self.assign_all(values) {
            Ok(()) => Ok(self),
            Err(problem) => {
                *self = before;
                Err(problem)
            }
        }
    }

    fn assign_all(&mut self, values: &[((usize, Path), String)]) -> InDocument<()> {
        let mut texts: Vec<(ReadAs, NewText)> = Vec::new();
        for ((document, path), value) in values {
            let place = (*document, path.clone());
            let data = read(value).map_err(|problem| (*document, problem))?;
            let (tree, root) = (&data, data.first_root());
            let is_collection = root.is_some_and(|root| tree.node(root).is_collection());
            if is_collection && self.settings().is_some() {
                let json = root.map_or_else(|| Ok(String::new()), |root| as_json(tree, root));
                texts.push((ReadAs::Data, (place, json.map_err(|problem| (*document, problem))?)));
                continue;
            }
            let (text, read_as) = self
                .written_data(tree, value)
                .map_err(|problem| (*document, problem.during(path)))?;
            texts.push((read_as, (place, text)));
        }
        self.write_texts(texts)
    }

    /// Those of one kind that follow each other are written at once.
    fn write_texts(&mut self, mut texts: Vec<(ReadAs, NewText)>) -> InDocument<()> {
        let count = texts.chunk_by(|one, other| one.0 == other.0).count();
        if count > FEW && self.original().dialect().is_none() && self.settings().is_none() {
            // each group reads the whole file again
            for (read_as, (_, text)) in texts.iter_mut().filter(|(read_as, _)| *read_as == ReadAs::Text) {
                (*read_as, *text) = (ReadAs::Data, json::string(text));
            }
        }
        for alike in texts.chunk_by(|one, other| one.0 == other.0) {
            let options = SetOptions {
                read_as: alike.first().map(|(read_as, _)| *read_as).unwrap_or_default(),
                creates_path: false,
            };
            let values = alike.iter().map(|(_, value)| value.clone()).collect();
            self.set_each_in_documents(values, options)?;
        }
        Ok(())
    }

    /// A value as [`Editor::set`] takes it in this language.
    fn written_data(&self, data: &Tree, value: &str) -> Result<(String, ReadAs)> {
        let nothing = || Problem::new("empty-value", "there is no value", "write null for an empty one");
        let root = data.first_root().ok_or_else(nothing)?;
        let node = data.node(root);
        let is_text = node.kind == Kind::Scalar && data.is_tagged(root, "str") && node.tag.is_none();
        let text = data.value(root);
        if self.is_hcl() && !(is_text && !text.contains("${") && !text.contains("%{")) {
            let json = as_json(data, root)?;
            return Ok((
                self.original().write_json(&parse_as(&json, Json::Expected))?,
                ReadAs::Data,
            ));
        }
        if is_text && node.anchor.is_none() {
            return Ok((text.into_owned(), ReadAs::Text));
        }
        if self.is_toml() {
            // TOML takes the form of JSON as a sign that confq chooses the one in the file
            from_json(data, root)?;
            return Ok((as_json(data, root)?, ReadAs::Data));
        }
        if let Some(settings) = self.settings() {
            return Ok((single_text(settings, data, root)?, ReadAs::Text));
        }
        Ok((value.to_string(), ReadAs::Data))
    }

    /// Gives a section new names, or the whole file. For a single value, it is the same as [`Editor::set`].
    pub(crate) fn assign_settings(
        &mut self,
        settings: Settings,
        (document, path): &(usize, Path),
        json: &str,
    ) -> Result<()> {
        let new = &parse_as(json, Json::Expected);
        new.check()?;
        let text = self.text().to_string();
        let old = self.original().read_again(&text);
        let mut changes = Changes {
            settings,
            old: &old,
            new,
            set: Vec::new(),
            gone: Vec::new(),
        };
        let old_root = old.find(*document, path).ok().map(|found| found.value);
        if let Some(root) = new.first_root() {
            changes.compare(path, old_root, root)?;
        }
        let Changes { set, gone, .. } = changes;
        let place = |path: Path| (*document, path);
        let set = set.into_iter().map(|(path, text)| (place(path), text)).collect();
        let options = SetOptions {
            read_as: ReadAs::Text,
            creates_path: true,
        };
        let gone: Vec<_> = crate::delete::delete_order(&gone).into_iter().map(place).collect();
        self.set_each_in_documents(set, options)
            .map_err(|(_, problem)| problem)?;
        self.delete_in_documents(&gone)
            .map(drop)
            .map_err(|(_, problem)| problem)
    }
}

fn as_json(data: &Tree, root: NodeId) -> Result<String> {
    JsonWriter::new(data).write(root, &Path::default())
}

/// New data in JSON or YAML.
fn read(value: &str) -> std::result::Result<Tree<'_>, Problem> {
    let tree = match parse_as(value, Json::IfClear) {
        tree if tree.is_json_lines() => crate::write::parse_plain(value),
        tree => tree,
    };
    crate::editor::check_value(&tree, "the new value: ")?;
    Ok(tree)
}

/// Every value of these files is a text.
fn single_text(settings: Settings, data: &Tree, id: NodeId) -> Result<String> {
    let id = data.resolve(id)?;
    let node = data.node(id);
    if node.is_collection() || data.is_tagged(id, "null") && node.style != Style::Empty {
        let message = format!("{} holds only single texts", settings.language());
        return Err(Problem::new("wrong-value", message, "write \"\" for an empty one"));
    }
    Ok(data.value(id).into_owned())
}

/// What is different between two maps of names.
struct Changes<'c> {
    settings: Settings,
    old: &'c Tree<'c>,
    new: &'c Tree<'c>,
    set: Vec<(Path, String)>,
    gone: Vec<Path>,
}

impl Changes<'_> {
    fn compare(&mut self, path: &Path, old: Option<NodeId>, new: NodeId) -> Result<()> {
        let (tree, data) = (self.old, self.new);
        let new = data.resolve(new)?;
        let old_kind = old.map(|old| tree.node(old).kind);
        match data.node(new).kind {
            Kind::Map if old_kind.is_none_or(|kind| kind == Kind::Map) => {
                let mut names = HashSet::new();
                for (key, value) in data.entries(new) {
                    let name = data.value(key).into_owned();
                    let old = old.and_then(|old| tree.entry(old, &name).ok().flatten());
                    self.compare(&path.join(Step::Key(name.clone())), old.map(|(_, value)| value), value)?;
                    names.insert(name);
                }
                let old = old.into_iter().flat_map(|old| tree.entries(old));
                let gone = old.map(|(key, _)| tree.value(key).into_owned());
                let gone = gone.filter(|name| !names.contains(name));
                self.gone.extend(gone.map(|name| path.join(Step::Key(name))));
            }
            Kind::List if old_kind == Some(Kind::List) => {
                let old: Vec<NodeId> = old.into_iter().flat_map(|old| tree.children(old)).collect();
                let new: Vec<NodeId> = data.children(new).collect();
                for (index, item) in new.iter().enumerate() {
                    let step = old.get(index).map_or(Step::NewItem, |_| Step::Index(index));
                    self.compare(&path.join(step), old.get(index).copied(), *item)?;
                }
                let gone = (new.len()..old.len()).map(|index| path.join(Step::Index(index)));
                self.gone.extend(gone);
            }
            Kind::Scalar | Kind::Alias if old_kind.is_none_or(|kind| kind == Kind::Scalar) => {
                let is_empty = old.is_some_and(|old| tree.node(old).style == Style::Empty);
                if data.is_tagged(new, "null") && is_empty {
                    return Ok(());
                }
                let text = single_text(self.settings, data, new)?;
                if old.is_none_or(|old| tree.value(old) != text.as_str() || is_empty) {
                    self.set.push((path.clone(), text));
                }
            }
            Kind::Scalar | Kind::Alias => {
                let message = format!("{path} is a section, and the new value is a single text");
                return Err(Problem::new("wrong-value", message, "delete it first"));
            }
            _ => {
                let message = format!("{path}: {} holds only single texts", self.settings.language());
                return Err(Problem::new("wrong-value", message, ""));
            }
        }
        Ok(())
    }
}
