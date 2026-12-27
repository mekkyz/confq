//! What the tool `find` of `confq mcp` answers: the name of a file once, and below it a row for each value.

use super::json_values::{text_of, without_pointer};
use super::paths::{Wants, each_place, found_at, shown_value};
use super::questions::Answers;
use crate::output::{plural, say_note};
use crate::places::document_names;
use crate::secrets::Secrets;
use confq_core::text::visible;
use confq_core::{NodeId, OwnComment, Tree, json};
use std::collections::{BTreeSet, HashSet};

/// In the place of a value that can be a password.
const HIDDEN: &str = "<hidden>";

/// A longer text is cut, unless it is the only value.
const LONGEST_VALUE: usize = 1000;

/// What all outlines of a file need to know.
pub(super) struct Known {
    secrets: Secrets,
    documents: Vec<String>,
}

impl Known {
    pub(super) fn of(tree: &Tree) -> Known {
        Known {
            secrets: Secrets::of(tree),
            documents: document_names(tree),
        }
    }
}

/// All rows that fit into an answer.
#[derive(Default)]
pub(super) struct Rows {
    /// `None` for each single value.
    pub(super) depth: Option<usize>,
    /// How many letters fit.
    most: usize,
    pub(super) text: String,
    pub(super) left_out: usize,
    has_hidden: bool,
    /// The file and the line of each comment that can have a password in it.
    without_text: BTreeSet<(String, usize)>,
}

impl Rows {
    pub(super) fn new(depth: Option<usize>, most: usize) -> Rows {
        Rows {
            depth,
            most,
            ..Rows::default()
        }
    }

    pub(super) fn add(&mut self, file: &Answers, Known { secrets, documents }: &Known, is_one: bool) {
        let tree = file.tree;
        let wants = Wants {
            depth: self.depth,
            has_comments: !tree.is_settings() && !tree.hides_values(),
        };
        let mut known = HashSet::new();
        let (mut heading, mut last_document) = (format!("file: {}\n", visible(file.name)), None);
        for one in &file.found {
            if last_document != Some(one.document) {
                last_document = Some(one.document);
                let name = documents.get(one.document).filter(|_| documents.len() > 1);
                heading.extend(name.map(|name| format!("document: {}\n", visible(name))));
            }
            let start = without_pointer(tree, one.document, &one.path);
            let value = tree.resolve(one.found.value).unwrap_or(one.found.value);
            let is_action = |id| tree.bare_action(id).is_some();
            each_place(tree, (one.document, value), &start, wants, is_action, |path, id| {
                if !known.insert((one.document, path.clone(), id)) {
                    return;
                }
                if self.left_out > 0 {
                    self.left_out += 1;
                    return;
                }
                let is_asked = is_one && id == value;
                let has_comments = wants.has_comments && !secrets.hides(id);
                let comments = if has_comments {
                    tree.own_comments(one.document, path)
                } else {
                    Vec::new()
                };
                let place = |comment: &OwnComment| (file.name.to_string(), comment.place.line);
                let without_text = comments.iter().filter(|comment| comment.text.is_none());
                self.without_text.extend(without_text.map(place));
                let comments: Vec<String> = comments.into_iter().filter_map(|comment| comment.text).collect();
                // a map or a list starts below its key
                let is_collection = tree.node(id).is_collection();
                let found = is_collection.then(|| tree.find(one.document, path).ok()).flatten();
                let row = [
                    visible(&path.to_string()).into_owned(),
                    tree.line_number(&found.unwrap_or_else(|| found_at(id))).to_string(),
                    self.value(tree, secrets, id, is_asked),
                ];
                let mut row = row.join("\t");
                if !comments.is_empty() {
                    let text = comments.join("\\n").replace('\n', "\\n").replace('\t', "\\t");
                    row.push('\t');
                    row.push_str(&visible(&text));
                }
                if self.text.len() + heading.len() + row.len() >= self.most {
                    self.left_out = 1;
                    return;
                }
                self.text.push_str(&std::mem::take(&mut heading));
                self.text.push_str(&row);
                self.text.push('\n');
            });
        }
    }

    fn value(&mut self, tree: &Tree, secrets: &Secrets, id: NodeId, is_asked: bool) -> String {
        let real = tree.resolve(id).unwrap_or(id);
        if tree.node(real).is_collection() && tree.bare_action(real).is_none() {
            return shown_value(tree, id);
        }
        if !is_asked && (secrets.hides(id) || secrets.hides(real)) {
            self.has_hidden = true;
            return HIDDEN.into();
        }
        let text = text_of(tree, real).unwrap_or_default();
        let most = if is_asked { self.most / 2 } else { LONGEST_VALUE };
        let count = text.chars().count();
        if count > most {
            let start: String = text.chars().take(most).collect();
            return format!("{} and {}", json::string(&start), plural(count - most, "more letter"));
        }
        written(tree, real, &text)
    }

    /// The notes about what is shown, not for an answer that is not used.
    pub(super) fn say(&self) {
        let count = self.without_text.len();
        if let Some((file, line)) = self.without_text.first() {
            let (start, all) = match count {
                1 => (format!("{file}: line {line}: this comment is"), "it"),
                _ => (
                    format!("{count} comments, the first one in {file} on line {line}, are"),
                    "they",
                ),
            };
            say_note(format!(
                "{start} not shown, because {all} could be an old value or a password"
            ));
        }
        if self.has_hidden {
            say_note(format!(
                "{HIDDEN} stands for a value that can be a password, find with this one file and exactly its path shows it"
            ));
        }
    }
}

/// A text is in quotes as in JSON, and everything else as it is in the file, such as `1.10`.
fn written(tree: &Tree, id: NodeId, text: &str) -> String {
    let kind = tree.type_name(id);
    match kind.as_str() {
        "null" => "null".into(),
        "str" => json::string(text),
        _ if kind.starts_with('!') => format!("{kind} {}", json::string(text)),
        _ => text.to_string(),
    }
}
