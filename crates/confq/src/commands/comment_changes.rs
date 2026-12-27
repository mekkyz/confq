//! Changes of comments, and entries that are switched off and on, for `comment` and `set --comment`.

use super::changes::{ChangedValue, Changing, Work, still_there};
use super::one_file::{new_path, old_value};
use crate::command_line::shell_word;
use crate::failure::{Failure, Result};
use crate::output::{one_line, say_note};
use crate::places::{Wanted, line_in_list};
use confq_core::program::PROGRAM;
use confq_core::{Advice, CommentChange, CommentPlace, Editor, Note, OwnComment, Path, Problem, Step, Tree};
use std::collections::HashMap;

/// What happened at a place, for the lists and for JSON.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum ChangedComment {
    /// The old and the new text, with `...` for what could be a password.
    Text(Option<String>, Option<String>),
    Off,
    On,
}

const HIDDEN: &str = "...";

impl ChangedComment {
    /// Without the text, because an old comment can have a password in it.
    pub(super) fn in_words(&self) -> &'static str {
        match self {
            ChangedComment::Text(None, Some(_)) => "new comment",
            ChangedComment::Text(Some(_), None) => "comment removed",
            ChangedComment::Text(..) => "comment changed",
            ChangedComment::Off => "switched off",
            ChangedComment::On => "switched on",
        }
    }

    pub(super) fn with_text(&self, longest: usize) -> String {
        let shown = |text: &String| one_line(text, longest);
        match self {
            // `set --comment` names only the value
            ChangedComment::Text(Some(old), Some(new)) if old.is_empty() && new.is_empty() => self.in_words().into(),
            ChangedComment::Text(Some(old), Some(new)) => format!("{} -> {}", shown(old), shown(new)),
            ChangedComment::Text(None, Some(text)) | ChangedComment::Text(Some(text), None) => {
                format!("{}: {}", self.in_words(), shown(text))
            }
            _ => self.in_words().to_string(),
        }
    }
}

/// Each comment by its start.
fn raw_comments<'t>(tree: &'t Tree) -> HashMap<usize, &'t str> {
    let all = tree.comments();
    all.map(|one| (one.span.start as usize, tree.raw(one.span))).collect()
}

/// The comments above or beside a value, as a message can show them. What was typed in this call is no secret.
fn shown_comment(
    tree: &Tree,
    (document, path): (usize, &Path),
    place: CommentPlace,
    change: &CommentChange,
    raw: &HashMap<usize, &str>,
) -> Option<String> {
    let found = tree.find(document, path).ok()?;
    let line = tree.line_number(&found);
    let is_meant = |at: usize| (at < line) == (place == CommentPlace::Above);
    let typed = match change {
        CommentChange::Set(text) | CommentChange::Add(text) => text.as_str(),
        CommentChange::Delete => "",
    };
    let own = tree.own_comments(document, path).into_iter();
    let own = own.filter(|comment| is_meant(comment.place.line));
    let shown = |comment: OwnComment| {
        let raw = raw.get(&comment.place.offset).copied().unwrap_or_default().trim_end();
        let is_typed = |line: &str| !line.trim().is_empty() && raw.ends_with(line.trim());
        match comment.text {
            Some(text) => text,
            None if typed.lines().any(is_typed) => raw.to_string(),
            None => HIDDEN.to_string(),
        }
    };
    let texts: Vec<String> = own.map(shown).collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

impl Changing<'_> {
    /// Changes the comments at these places and lists the ones that are another now.
    pub(super) fn comment(
        &self,
        wanted: &Wanted,
        places: &[(usize, Path)],
        (place, change): (CommentPlace, &CommentChange),
        editor: &mut Editor,
    ) -> Result<Vec<ChangedValue>> {
        let trial = editor.clone();
        let done = editor.comment(places, place, change);
        let done = done.map_err(|problem| self.no_comment(wanted, places, (place, change), problem, trial))?;
        let after = self.tree.read_again(editor.text());
        let [old_raw, new_raw] = [self.tree, &after].map(raw_comments);
        let value = |(document, path): (usize, Path)| {
            let text = |tree, change, raw| shown_comment(tree, (document, &path), place, change, raw);
            let new = match change {
                CommentChange::Delete => None,
                _ => Some(text(&after, change, &new_raw).unwrap_or_else(|| HIDDEN.into())),
            };
            // a comment such as `# ---` has no words
            let old = text(self.tree, &CommentChange::Delete, &old_raw)
                .or_else(|| (*change == CommentChange::Delete).then(|| HIDDEN.into()));
            ChangedValue {
                line: old_value(self.tree, document, &path).unzip().0.unwrap_or_default(),
                comment: Some(ChangedComment::Text(old, new)),
                ..ChangedValue::at(document, path)
            }
        };
        Ok(done.into_iter().map(value).collect())
    }

    /// The comment of `set --comment`, after the value is written.
    pub(super) fn comment_beside(&self, places: &[(usize, Path)], editor: &mut Editor) -> Result<()> {
        let (Some(change), Some(work)) = (&self.request.rules.comment, self.request.steps.first()) else {
            return Ok(());
        };
        let after = editor.text().to_string();
        let after = self.tree.read_again(&after);
        let exact = |(document, path): &(usize, Path)| (*document, new_path(&after, *document, path));
        let places: Vec<(usize, Path)> = places.iter().map(exact).collect();
        let trial = editor.clone();
        let place = CommentPlace::Beside;
        let done = editor.comment(&places, place, change).map(drop);
        done.map_err(|problem| self.no_comment(work.wanted(), &places, (place, change), problem, trial))
    }

    /// With `--comment`, no old comment stays behind the new value.
    pub(super) fn leave_out_notes(&self, notes: &mut Vec<Note>) {
        if self.request.rules.comment.is_some() {
            notes.retain(|note| note.advice != Some(Advice::ChangeComment));
        }
    }

    /// Why a comment cannot be written, with the call that works.
    fn no_comment(
        &self,
        wanted: &Wanted,
        places: &[(usize, Path)],
        (place, change): (CommentPlace, &CommentChange),
        (document, problem): (usize, Problem),
        mut trial: Editor,
    ) -> Failure {
        let code = problem.code;
        let failure = self.explained(wanted, places, (document, problem));
        let is_command = self.call.name() == "comment";
        if code == "keeps-comment" && *change == CommentChange::Delete {
            return failure.tip("a call for this entry alone removes it");
        }
        if code == "keeps-comment" {
            let add = self.call.with("--add");
            return failure
                .tip(format!("{add} keeps it and puts the new one below"))
                .tip("--above --delete removes it first");
        }
        let is_new = place == CommentPlace::Beside && *change != CommentChange::Delete;
        let fits_above = is_new && code == "no-place" && trial.comment(places, CommentPlace::Above, change).is_ok();
        if !fits_above {
            return failure;
        }
        failure.tip(if is_command {
            format!("{} puts it on a line above", self.call.with("--above"))
        } else {
            format!("set the value without --comment, then {PROGRAM} comment --above puts the text on a line above")
        })
    }

    pub(super) fn switch_off(&self, places: &[(usize, Path)], editor: &mut Editor) -> Result<Vec<ChangedValue>> {
        let Some(work) = self.request.steps.iter().find(|work| matches!(work, Work::Off { .. })) else {
            return Ok(Vec::new());
        };
        let done = editor.switch_off(places);
        let done = done.map_err(|problem| self.explained(work.wanted(), places, problem))?;
        let after = self.tree.read_again(editor.text());
        if let Some(note) = still_there(&after, done.iter()) {
            say_note(format!("{}: {}", self.source.shown_name(), note.message));
        }
        let value = |(document, path): (usize, Path)| {
            let (line, old) = old_value(self.tree, document, &path).unzip();
            ChangedValue {
                line: line.unwrap_or_default(),
                old: Some(old.unwrap_or_default()),
                comment: Some(ChangedComment::Off),
                ..ChangedValue::at(document, path)
            }
        };
        Ok(done.into_iter().map(value).collect())
    }

    /// The maps and lists in which an entry is switched on. A file of only comments has none, and a table can be missing too.
    pub(super) fn places_around(&self, wanted: &Wanted, step: Option<&Step>) -> Result<Vec<(usize, Path)>> {
        let (Wanted::Path { address, .. }, Some(_)) = (wanted, step) else {
            return Ok(vec![(0, Path::default())]);
        };
        let tree = self.tree;
        let has_headers = tree.is_toml() || tree.is_hcl() || tree.is_settings();
        if tree.documents().is_empty() || has_headers {
            let path = tree
                .locate(0, address)
                .ok()
                .or_else(|| address.to_string().parse().ok());
            return Ok(path.map(|path| (0, path)).into_iter().collect());
        }
        let choice = &self.request.choice;
        let found = choice.several(self.call, self.source, (tree, tree), wanted, false);
        if found.is_ok() || choice.has_document() || choice.has_conditions() || choice.has_all() {
            return found;
        }
        // several documents can have the map, and only one of them the comment
        let all = tree.locate_all(address).unwrap_or_default();
        let has_comment = |(document, around): &(usize, Path)| {
            let path = step.map_or_else(|| around.clone(), |step| around.join(step.clone()));
            let trial = Editor::new(tree).map(|mut editor| editor.switch_on(*document, &path));
            matches!(trial, Ok(Ok(true)))
        };
        let mut all = all.into_iter().filter(has_comment);
        match (all.next(), all.next()) {
            (Some(only), None) => Ok(vec![only]),
            _ => found,
        }
    }

    /// Turns comments back into the entry that is in them, in each of these maps and lists.
    pub(super) fn switch_on(
        &self,
        wanted: &Wanted,
        step: Option<&Step>,
        around: &[(usize, Path)],
        editor: &mut Editor,
    ) -> Result<Vec<ChangedValue>> {
        let mut done = Vec::new();
        let (mut same, mut missing) = (0, None);
        let has_several = self.is_one_of_several || self.request.has_star() || around.len() > 1;
        match (wanted, step) {
            (Wanted::Line { line, .. }, _) => {
                let place = editor.switch_on_line(*line);
                done.push(place.map_err(|problem| self.not_on(wanted, (0, problem)))?);
            }
            (_, None) => {}
            (_, Some(step)) => {
                let all = around
                    .iter()
                    .map(|(document, around)| (*document, around.join(step.clone())));
                let all: Vec<(usize, Path)> = all.collect();
                let at_once = (all.len() > 1).then(|| editor.switch_on_all(&all)).flatten();
                // what is there already is only counted one by one
                let rest = if at_once.is_some() { &[][..] } else { around };
                done.extend(at_once.into_iter().flatten());
                for (document, around) in rest {
                    let path = around.join(step.clone());
                    match editor.switch_on(*document, &path) {
                        Ok(true) => done.push((*document, path)),
                        Ok(false) => same += 1,
                        Err(problem) if has_several && problem.code == "no-switched-off" => {
                            missing.get_or_insert((*document, problem));
                        }
                        Err(problem) => return Err(self.not_on(wanted, (*document, problem))),
                    }
                }
            }
        }
        if done.is_empty() && !self.is_one_of_several {
            if let Some(problem) = missing.filter(|_| same == 0) {
                return Err(self.not_on(wanted, problem));
            }
            if same > 0 {
                say_note(format!("{}: it is on already", self.source.shown_name()));
            }
        }
        let after = self.tree.read_again(editor.text());
        let value = |(document, path): (usize, Path)| {
            let found = after.find(document, &path);
            ChangedValue {
                line: found.map(|found| line_in_list(&after, &found)).unwrap_or_default(),
                new: Some(after.get(document, &path).map(|shown| shown.text).unwrap_or_default()),
                comment: Some(ChangedComment::On),
                ..ChangedValue::at(document, path)
            }
        };
        Ok(done.into_iter().map(value).collect())
    }

    fn not_on(&self, wanted: &Wanted, (document, problem): (usize, Problem)) -> Failure {
        let (code, line) = (problem.code, problem.place.map(|place| place.line));
        let failure = Failure::from(problem).in_file(self.source.shown_name());
        let file = shell_word(&self.source.name);
        match (code, line) {
            ("several-switched-off" | "inside-switched-off", Some(line)) => failure.tip(format!(
                "{PROGRAM} comment {file}:{line} --on takes the one on line {line}"
            )),
            ("is-on", _) => {
                let path = self.call.values("words").first().cloned().unwrap_or_default();
                failure.tip(format!(
                    "{PROGRAM} comment {file} {} --off is the first step",
                    shell_word(&path)
                ))
            }
            _ if self.tree.documents().len() > 1 && matches!(wanted, Wanted::Path { .. }) => {
                failure.tip(format!("looked for in document {}", document + 1))
            }
            _ => failure,
        }
    }
}

impl ChangedValue {
    /// A place at which nothing is known yet.
    pub(super) fn at(document: usize, path: Path) -> ChangedValue {
        ChangedValue {
            document,
            line: String::new(),
            line_after: None,
            place: path.clone(),
            path,
            old: None,
            new: None,
            name: None,
            to: None,
            comment: None,
        }
    }
}
