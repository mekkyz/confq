//! `confq update`: change a file with an expression.

use super::changes::{After, ChangedValue, close_key, finish, similar_key, there_is};
use super::differences::{Difference, differences};
use super::documents::{Documents, arguments, in_document, json_of, results, words};
use super::generated::{is_generated, say_generated};
use super::json_changes::{Report, wants_json_of_changes};
use super::many::{as_list_of_changes, is_link, say_changes, say_templates, say_without_yaml, settle_all, write};
use super::new_keys::{self, NewKeys, UnknownKey};
use super::one_file::{FileChange, old_value, text_of};
use super::own_comments::say_warnings;
use super::schema_files::from_disk;
use super::write_data::{NewData, write_new_data};
use super::{Entry, Group, dry_run, json_format, language, switch};
use crate::command_line::Call;
use crate::expression::{Data, Expression, as_expression};
use crate::failure::{Answer, Failure, Result};
use crate::input::{Source, settle, settle_folder, shown_name};
use crate::output::{plural, print_bytes, say, say_note, say_notes};
use crate::places::{Choice, line_in_list};
use crate::search::{find_yaml, fixed_folder, no_yaml_in};
use clap::Command;
use confq_core::program::PROGRAM;
use confq_core::{Advice, Note, Path, Step, Tree};
use std::path::Path as Folder;

pub(super) const ENTRY: Entry = Entry {
    name: "update",
    group: Some(Group::Change),
    line: "change values with an expression, as in jq",
    summary: "Change values with an expression that has the syntax of jq",
    text: "
EXPR gets the data of the document and gives all of it back with the changes:
.a.b = 1 sets a value, |= makes a new one from the old one, += adds, and
del(.a) deletes. confq writes only what is different then, so every other line
and its comments stay. All changes are made or none. All formats work.

The part in front of = needs brackets if a | is in it, as in
(.users[] | select(.name == \"bob\") | .age) = 18. Without them, only bob would be
left. An expression that gives no result, several results or only a part of the
document stops, and nothing is written.

A key that is missing is added, with the maps around it. One that looks like a
typo needs --create, and so does every new key in several files. A file with
several documents needs --document, --where or --all-documents if more than one
of them changes. FILE can be a folder or a pattern in quotes.

Tags, anchors and aliases stay, or confq stops with a message. In .env and INI
files, every value is a text, so calculating needs tonumber. $ENV knows only
variables that --env names. With - as FILE, the changed text is printed.",
    usage: "FILE EXPR [OPTIONS]",
    examples: "
  confq update compose.yml '.services.web.deploy.replicas += 1'
  confq update compose.yml '.services[].image |= sub(\"^docker.io/\"; \"\")' --dry-run
  confq update compose.yml '(.services[] | select(.ports) | .restart) = \"always\"'
  confq update k8s '.spec.replicas *= 2' --where kind=Deployment
  confq update .env '.PORT |= (tonumber + 1)'
  TAG=2.1 confq update compose.yml '.services.web.image |= . + $ENV.TAG' --env TAG",
    define,
    run,
};

fn define(command: Command) -> Command {
    let command = arguments(command)
        .arg(dry_run("Show the changed lines, write nothing"))
        .arg(switch("create", "Add new keys in several files, or ones like a typo"));
    Choice::flags_for_changes(command.arg(json_format("How to show what changed")).arg(language()))
}

/// One file with its new text.
struct Updated {
    change: FileChange,
    /// Each with its document.
    differences: Vec<(usize, Difference)>,
}

/// What was found in all files together.
#[derive(Default)]
struct Count {
    /// Documents for which the expression gives nothing, as `select` does.
    without_result: usize,
    with_result: usize,
}

struct Updating<'call> {
    call: &'call Call,
    code: String,
    expression: Expression,
    documents: Documents<'call>,
    count: Count,
}

fn run(call: &Call) -> Result<Answer> {
    let (word, code) = words(call)?;
    let is_trial = call.has("dry-run");
    let has_json = wants_json_of_changes(call, &word)?;
    let documents = Documents::new(call, &word, Choice::of_changes(call)?)?;
    let expression = Expression::read(call, &code, false)?;
    let mut updating = Updating {
        call,
        code,
        expression,
        documents,
        count: Count::default(),
    };
    if updating.expression.is_part {
        let message = "the expression gives only a part of the document, so the rest would be lost";
        let right = updating.expression.right.take().filter(|_| !call.hides_values());
        let right = right.map(|right| call.did_you_mean(&updating.code, &right));
        let general = "the whole path needs brackets: (.a[] | select(.b) | .c) = 1";
        return Err(Failure::new(message).tip(right.unwrap_or_else(|| general.into())));
    }
    if updating.documents.is_folder {
        return updating.change_files(&word, is_trial, has_json);
    }
    updating.change_file(&word, is_trial, has_json)
}

impl Updating<'_> {
    fn change_file(&mut self, word: &str, is_trial: bool, has_json: bool) -> Result<Answer> {
        if !is_trial {
            settle(word)?;
        }
        let source = Source::read_one(self.call, word)?;
        let tree = source.any_tree()?;
        let updated = self.update(&source, &tree)?;
        self.check_results(word)?;
        self.say_without_result(source.shown_name());
        let Some(Updated {
            mut change,
            differences,
        }) = updated
        else {
            let editor = confq_core::Editor::new(&tree)?;
            let mut after = After::new(&source, &tree, editor.finish()?)?;
            after.report = has_json.then(Report::default);
            return finish(self.call, &source, after, is_trial);
        };
        if has_json {
            let mut report = Report::default();
            report.add_differences(&change, &differences, is_trial);
            change.after.report = Some(report);
        } else if !is_trial {
            say_changes(std::slice::from_ref(&change));
        } else if change.hides_values {
            change.after.names = super::many::names(std::slice::from_ref(&change));
        }
        finish(self.call, &source, change.after, is_trial)
    }

    fn change_files(&mut self, word: &str, is_trial: bool, has_json: bool) -> Result<Answer> {
        let folder = if Folder::new(word).is_dir() {
            word.to_string()
        } else {
            fixed_folder(word)
        };
        if !is_trial {
            settle_folder(&folder)?;
        }
        let (mut files, mut left_out) = find_yaml(self.call, word)?;
        if !is_trial && settle_all(&files)? {
            (files, left_out) = find_yaml(self.call, word)?;
        }
        if files.is_empty() {
            return Err(no_yaml_in(self.call, word));
        }
        let (mut updated, mut failures, mut report) = (Vec::new(), Vec::new(), Report::default());
        let (mut templates, mut without_yaml) = (Vec::new(), Vec::new());
        left_out.iter().for_each(|link| report.skip(link, "link"));
        for file in &files {
            if is_link(file) {
                report.skip(&file.place, "link");
                let message = "is a symbolic link and is left out, name it alone to change it";
                say_note(format!("{} {message}", file.place));
                continue;
            }
            let source = match Source::read_one_of_many(self.call, &file.place) {
                Ok(Some(source)) => source,
                Ok(None) => {
                    without_yaml.push(file.place.clone());
                    continue;
                }
                Err(failure) => {
                    failures.push(failure);
                    continue;
                }
            };
            let done = match source.tree_unless_template() {
                Ok(Some(tree)) => self.update(&source, &tree),
                Ok(None) => {
                    templates.push(file.place.clone());
                    continue;
                }
                Err(failure) => Err(failure),
            };
            match done {
                Ok(change) => updated.extend(change),
                Err(failure) => failures.push(failure),
            }
        }
        say_templates(&templates);
        say_without_yaml(&without_yaml);
        templates.iter().for_each(|file| report.skip(file, "template"));
        without_yaml.iter().for_each(|file| report.skip(file, "no-yaml"));
        if !failures.is_empty() {
            say(format!(
                "nothing was written, because of {}",
                plural(failures.len(), "file")
            ));
            Failure::all(failures)?;
        }
        self.documents.check()?;
        self.check_results(word)?;
        self.say_without_result(word);
        self.say_and_write(&folder, updated, report, is_trial, has_json)
    }

    fn say_and_write(
        &self,
        folder: &str,
        updated: Vec<Updated>,
        mut report: Report,
        is_trial: bool,
        has_json: bool,
    ) -> Result<Answer> {
        let differences: Vec<_> = updated.iter().map(|one| one.differences.clone()).collect();
        let changes: Vec<FileChange> = updated.into_iter().map(|one| one.change).collect();
        changes
            .iter()
            .for_each(|change| say_notes(&change.place, &change.after.notes));
        let generated = changes.iter().filter(|change| is_generated(&change.before));
        say_generated(&generated.map(|change| change.place.clone()).collect::<Vec<_>>());
        say_warnings(changes.iter().map(|change| {
            let warnings = change.after.warnings.as_slice();
            (change.place.as_str(), warnings, change.hides_values)
        }));
        let is_written = !is_trial && !changes.is_empty();
        if is_written {
            write(folder, &changes, false)?;
        }
        let (mut new_keys, read) = (NewKeys::default(), from_disk(self.call));
        let look = |change: &FileChange| {
            let texts = (change.before.as_str(), change.after.text.as_str());
            new_keys.look(Some(&read), &change.place, texts, &change.after.changes)
        };
        let unknown: Vec<UnknownKey> = changes.iter().flat_map(look).collect();
        if has_json {
            for (change, differences) in changes.iter().zip(&differences) {
                report.add_differences(change, differences, is_trial);
            }
            report.add_unknown(&unknown);
            report.print(is_written)?;
        } else if is_trial {
            print_bytes(as_list_of_changes(&changes).as_bytes())?;
        } else if is_written {
            say_changes(&changes);
        }
        let values: usize = changes.iter().map(|change| change.values.len()).sum();
        let what = format!("{} in {}", plural(values, "value"), plural(changes.len(), "file"));
        say(match (changes.is_empty(), is_trial) {
            (true, _) => "nothing is different, so all files stay as they are".to_string(),
            (_, true) => format!("{what} would change. Nothing was written."),
            _ => format!("{what} changed"),
        });
        new_keys::say(&unknown);
        Ok(Answer::Fine)
    }

    /// `None` if nothing in the file changes.
    fn update(&mut self, source: &Source, tree: &Tree) -> Result<Option<Updated>> {
        let in_file = |failure: Failure| failure.in_file(source.shown_name());
        let mut new_data = Vec::new();
        for document in self.documents.of(source, tree)? {
            let of_document = |failure| in_file(in_document(failure, tree, document));
            let json = json_of(tree, document).map_err(|problem| of_document(problem.into()))?;
            let results = results(&mut self.expression, source, tree, (document, &json))?;
            let result = match results.as_slice() {
                [] => {
                    self.count.without_result += 1;
                    continue;
                }
                [result] => result,
                _ => return Err(of_document(several_results(self.call, results.len()))),
            };
            self.count.with_result += 1;
            let (Some(old), Some(new)) = (Data::read(&json), Data::read(result)) else {
                let message = format!("this is a mistake in {PROGRAM}: the data cannot be read again");
                return Err(of_document(Failure::new(message)));
            };
            let new = if tree.is_settings() { as_texts(new) } else { new };
            self.check_rest(&old, &new).map_err(of_document)?;
            let steps = differences(&old, &new);
            self.check_new_keys(tree, document, &steps).map_err(of_document)?;
            if !steps.is_empty() {
                new_data.push((NewData { document, old, new }, steps));
            }
        }
        if new_data.is_empty() {
            return Ok(None);
        }
        let choice = &self.documents.choice;
        if new_data.len() > 1 && !choice.has_conditions() && !choice.has_all() {
            let message = format!("the expression changes {} documents of this file", new_data.len());
            let failure =
                Failure::new(message).tip(format!("{} changes all of them", self.call.with("--all-documents")));
            return Err(in_file(failure.tip(
                "--document chooses one, and --where the ones with a value, such as kind=Deployment",
            )));
        }
        let (new_data, steps): (Vec<NewData>, Vec<Vec<Difference>>) = new_data.into_iter().unzip();
        let changed = write_new_data(tree, &new_data).map_err(in_file)?;
        let mut after = After::new(source, tree, changed)?;
        let differences: Vec<(usize, Difference)> = new_data
            .iter()
            .zip(steps)
            .flat_map(|(data, steps)| steps.into_iter().map(|step| (data.document, step)))
            .collect();
        let written = tree.read_again(&after.text);
        let values = differences
            .iter()
            .map(|(document, step)| changed_value(tree, &written, *document, step));
        let values = values.collect();
        // the list shows the new keys already
        after
            .notes
            .retain(|note| !note.names_new_key() && note.advice != Some(Advice::KeepAsText));
        // the others are about flags of set
        let others = after
            .notes
            .iter_mut()
            .filter(|note| note.advice != Some(Advice::ChangeOthers));
        others.for_each(|note| note.advice = None);
        after.notes.extend(self.close_keys(tree, &differences));
        Ok(Some(Updated {
            change: FileChange {
                place: source.shown_name().to_string(),
                before: source.text.clone(),
                yaml_end: source.yaml_end,
                after,
                values,
                hides_values: tree.hides_values(),
            },
            differences,
        }))
    }

    /// Stops at a result that is only a part of the document.
    fn check_rest(&self, old: &Data, new: &Data) -> Result<()> {
        if old.inside().next().is_none() {
            return Ok(());
        }
        let kind = |data: &Data| match data {
            Data::Map(_) => "a map",
            Data::List(_) => "a list",
            _ => "a single value",
        };
        let tip = "update needs the whole document back, as from .a = 1 or del(.a), and query shows a part of it";
        if kind(old) != kind(new) {
            let message = format!(
                "the document is {} and would become {}, so nothing was written",
                kind(old),
                kind(new)
            );
            return Err(Failure::new(message).tip(tip));
        }
        if self.expression.keeps_rest {
            return Ok(());
        }
        let (all, lost) = (count(old), lost(old, new));
        if lost * 2 <= all {
            return Ok(());
        }
        let message = format!(
            "{lost} of {} would be lost, so nothing was written",
            plural(all, "value")
        );
        let failure = Failure::new(message).tip(tip);
        if self.call.hides_values() || lost == all {
            return Err(failure);
        }
        let right = format!(". |= ({})", self.code);
        Err(failure.tip(format!("if that is right: {}", self.call.corrected(&self.code, &right))))
    }

    /// The same help as from `set` for a key that looks like a typing mistake.
    fn check_new_keys(&self, tree: &Tree, document: usize, steps: &[Difference]) -> Result<()> {
        if self.call.has("create") {
            return Ok(());
        }
        let keys = steps.iter().filter(|step| step.is_new());
        let keys = keys.filter(|step| step.place.steps().last().is_some_and(|step| step.as_key().is_some()));
        for step in keys {
            if let Some((similar, key)) = similar_key(tree, document, &step.place) {
                let shown = Path::from_iter([Step::Key(key.clone())]);
                let message = format!("there is no key {shown}, and it looks like a typo of {similar}");
                let failure = Failure::new(message).tip(self.corrected(&key, &similar).unwrap_or_default());
                return Err(failure.tip("--create adds it as a new key"));
            }
            if self.documents.is_folder {
                let place = as_expression(&step.place).unwrap_or_default();
                let message = format!("{place} would be a new key, and for several files that needs --create");
                let failure = Failure::new(message);
                return Err(if self.documents.choice.has_conditions() {
                    failure
                } else {
                    failure.tip("--where chooses the files and documents, such as --where kind=Deployment")
                });
            }
        }
        Ok(())
    }

    /// The command with the right key, if the expression has the wrong one only once.
    fn corrected(&self, wrong: &str, right: &str) -> Option<String> {
        if self.call.hides_values() {
            return None;
        }
        let is_letter = |letter: char| letter.is_alphanumeric() || letter == '_';
        let is_alone = |(at, _): &(usize, &str)| {
            let (before, after) = (self.code.get(..*at), self.code.get(at + wrong.len()..));
            !before.is_some_and(|before| before.ends_with(is_letter))
                && !after.is_some_and(|after| after.starts_with(is_letter))
        };
        let places: Vec<_> = self.code.match_indices(wrong).filter(is_alone).collect();
        let [(at, _)] = places.as_slice() else { return None };
        let mut code = self.code.clone();
        code.replace_range(*at..at + wrong.len(), right);
        Some(self.call.did_you_mean(&self.code, &code))
    }

    /// Such as `port` next to `ports`, which can be right.
    fn close_keys(&self, tree: &Tree, differences: &[(usize, Difference)]) -> Vec<Note> {
        if self.call.has("create") {
            return Vec::new();
        }
        let new = differences.iter().filter(|(_, step)| step.is_new());
        let close = |(document, step): &(usize, Difference)| {
            let key = close_key(tree, *document, &step.place)?;
            Some(there_is(&step.place.split_last()?.0.join(Step::Key(key)).to_string()))
        };
        new.filter_map(close).collect()
    }

    /// Stops if there is nothing that could be written.
    fn check_results(&self, word: &str) -> Result<()> {
        if self.count.with_result > 0 {
            return Ok(());
        }
        let conditions = self.documents.choice.conditions();
        let failure = if self.documents.meant == 0 && !conditions.is_empty() {
            Failure::new(format!("no document {}, so nothing was written", conditions.in_words()))
                .tip(self.documents.similar())
        } else {
            Failure::new("the expression gives no result, so there is nothing to write")
                .tip("empty does that, or select for a document that does not fit")
        };
        Err(failure.in_file(shown_name(word)))
    }

    fn say_without_result(&self, place: &str) {
        let count = self.count.without_result;
        if count > 0 {
            let (what, stay) = (
                plural(count, "document"),
                if count == 1 {
                    "stays as it is"
                } else {
                    "stay as they are"
                },
            );
            say_note(format!(
                "{place}: {what} {stay}, because the expression gives no result there"
            ));
        }
    }
}

fn several_results(call: &Call, count: usize) -> Failure {
    let message =
        format!("the expression gives {count} results, and only one can be the new document, so nothing was written");
    let failure = Failure::new(message);
    let failure = failure
        .tip("a , or .[] at the start does that, and a path with .[] in front of = needs brackets: (.a[] | .b) = 1");
    failure.tip(format!(
        "'{PROGRAM} query' shows the results of {}",
        if call.hides_values() { "it" } else { "the expression" }
    ))
}

/// In `.env` and INI, a number is the text with its digits.
fn as_texts(data: Data) -> Data {
    match data {
        Data::Number(_) | Data::Boolean(_) => Data::Text(data.to_json()),
        Data::List(items) => Data::List(items.into_iter().map(as_texts).collect()),
        Data::Map(entries) => Data::Map(entries.into_iter().map(|(key, value)| (key, as_texts(value))).collect()),
        other => other,
    }
}

/// How many single values there are. An empty map is one too.
fn count(data: &Data) -> usize {
    data.inside().map(count).sum::<usize>().max(1)
}

/// How many of the old values have no place any more.
fn lost(old: &Data, new: &Data) -> usize {
    match (old, new) {
        (Data::Map(entries), Data::Map(_)) => {
            let lost =
                |(name, value): &(String, Data)| new.get(name).map_or_else(|| count(value), |new| lost(value, new));
            entries.iter().map(lost).sum()
        }
        (Data::List(old), Data::List(new)) => {
            let both: usize = old.iter().zip(new).map(|(old, new)| lost(old, new)).sum();
            both + old.iter().skip(new.len()).map(count).sum::<usize>()
        }
        _ => 0,
    }
}

/// The line for the list of all changes.
fn changed_value(before: &Tree, after: &Tree, document: usize, step: &Difference) -> ChangedValue {
    let (line, old) = old_value(before, document, &step.place).unzip();
    let found = step.after.as_ref().and_then(|path| after.find(document, path).ok());
    let line_after = found.map(|found| line_in_list(after, &found));
    let place = step.after.clone().filter(|_| step.is_new());
    ChangedValue {
        document,
        line: line.or_else(|| line_after.clone()).unwrap_or_else(|| "1".into()),
        line_after,
        path: step.place.clone(),
        place: place.unwrap_or_else(|| step.place.clone()),
        old,
        new: step.after.as_ref().map(|path| text_of(after, document, path)),
        name: None,
        to: None,
        comment: None,
    }
}
