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

/// A longer value or comment is cut, unless it is the only one.
const LONGEST_VALUE: usize = 1000;

/// A longer path is cut, so that there is always space for its value.
const LONGEST_PATH: usize = 4000;

/// For the words about what is left out.
const SPACE_FOR_REST: usize = 200;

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
    /// The letters of the text.
    length: usize,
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
        let mut seen = HashSet::new();
        let (mut heading, mut name_line) = (format!("file: {}\n", visible(file.name)), String::new());
        let mut last_document = None;
        for one in &file.found {
            if last_document != Some(one.document) {
                last_document = Some(one.document);
                let name = documents.get(one.document).filter(|_| documents.len() > 1);
                let name_of = |name: &String| format!("document: {}\n", cut(&visible(name), LONGEST_VALUE));
                name_line = name.map(name_of).unwrap_or_default();
            }
            let start = without_pointer(tree, one.document, &one.path);
            let value = tree.resolve(one.found.value).unwrap_or(one.found.value);
            let is_action = |id| tree.bare_action(id).is_some();
            each_place(tree, (one.document, value), &start, wants, is_action, |path, id| {
                if !seen.insert((one.document, path.clone(), id)) {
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
                let mut row = cut(&visible(&path.to_string()), LONGEST_PATH);
                let line = tree.line_number(&found.unwrap_or_else(|| found_at(id)));
                row.push_str(&format!("\t{line}\t"));
                let comments = (!comments.is_empty()).then(|| {
                    let text = comments.join("\\n").replace('\n', "\\n").replace('\t', "\\t");
                    let most = if is_asked { self.most / 4 } else { LONGEST_VALUE };
                    format!("\t{}", cut(&visible(&text), most))
                });
                let comments = comments.unwrap_or_default();
                let headings = count(&heading) + count(&name_line);
                let used = headings + count(&row) + count(&comments);
                let most = match is_asked {
                    true => self.most.saturating_sub(self.length + used + SPACE_FOR_REST),
                    false => LONGEST_VALUE,
                };
                row.push_str(&self.value(tree, secrets, id, (is_asked, most)));
                row.push_str(&comments);
                let length = headings + count(&row) + 1;
                if self.length + length > self.most {
                    self.left_out = 1;
                    return;
                }
                self.length += length;
                self.text.push_str(&std::mem::take(&mut heading));
                self.text.push_str(&std::mem::take(&mut name_line));
                self.text.push_str(&row);
                self.text.push('\n');
            });
        }
    }

    fn value(&mut self, tree: &Tree, secrets: &Secrets, id: NodeId, (is_asked, most): (bool, usize)) -> String {
        let real = tree.resolve(id).unwrap_or(id);
        if tree.node(real).is_collection() && tree.bare_action(real).is_none() {
            return shown_value(tree, id);
        }
        if !is_asked && (secrets.hides(id) || secrets.hides(real)) {
            self.has_hidden = true;
            return HIDDEN.into();
        }
        let text = text_of(tree, real).unwrap_or_default();
        written(tree, real, &text, most)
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

fn count(text: &str) -> usize {
    text.chars().count()
}

/// The first letters of a longer text, and how many are left out.
fn cut(text: &str, most: usize) -> String {
    match count(text).checked_sub(most) {
        None | Some(0) => text.into(),
        Some(rest) => {
            let start: String = text.chars().take(most).collect();
            format!("{start} and {}", plural(rest, "more letter"))
        }
    }
}

/// A text in quotes as in JSON. One that takes more letters there is cut.
fn in_quotes(text: &str, most: usize) -> String {
    let mut length = 0;
    let too_long = |(_, letter): &(usize, char)| {
        length += count(&json::string(letter.encode_utf8(&mut [0; 4]))) - 2;
        length > most
    };
    let end = text.char_indices().find(too_long).map(|(end, _)| end);
    let Some((start, rest)) = end.and_then(|end| text.split_at_checked(end)) else {
        return json::string(text);
    };
    format!("{} and {}", json::string(start), plural(count(rest), "more letter"))
}

/// A text is in quotes, and everything else as it is in the file, such as `1.10`.
fn written(tree: &Tree, id: NodeId, text: &str, most: usize) -> String {
    let kind = tree.type_name(id);
    match kind.as_str() {
        "null" => "null".into(),
        "str" => in_quotes(text, most),
        _ if kind.starts_with('!') => format!("{} {}", cut(&visible(&kind), SPACE_FOR_REST / 2), in_quotes(text, most)),
        _ if count(text) > most => in_quotes(text, most),
        _ => text.to_string(),
    }
}
