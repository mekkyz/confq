//! `confq query`: ask with an expression.

use super::documents::{Documents, arguments, in_document, json_of, results, tagged_data, words};
use super::many::{say_templates, say_without_yaml};
use super::{Entry, Group, json_format, language, wants_json};
use crate::command_line::Call;
use crate::expression::{Data, Expression, as_expression};
use crate::failure::{Answer, Failure, Result};
use crate::input::{Source, shown_name};
use crate::output::{plural, print_text, say_note};
use crate::places::Choice;
use crate::search::{find_yaml_to_show, no_yaml_in};
use clap::Command;
use confq_core::suggest::{closest_address, from_other_tools};
use confq_core::{Path, Tree};

pub(super) const ENTRY: Entry = Entry {
    name: "query",
    group: Some(Group::Change),
    line: "ask with an expression, as in jq",
    summary: "Ask with an expression that has the syntax of jq, and change nothing",
    text: "
EXPR is written as for jq: .services.web.image is a value, .services[] is every
entry, | passes on what is found, and select, map, sort_by, test, length and
many others work with it. All formats can be asked, not only JSON.

Each result is one line. A text is printed without its quotes, a map or a list
as JSON. If there is only one result, a text can have several lines. With
--format json, each result is a JSON value, texts have their quotes, and there
is nothing around it.

A file with several documents (---) is asked document by document, and so is
each file of a folder or of a pattern in quotes. --document, --where and
--without choose documents. In .env and INI files, every value is a text, so
calculating needs tonumber.

If nothing is found, nothing is printed, a note says so, and the exit code is 0.
It is 2 for a mistake in EXPR, for a file that cannot be read, and for an
expression without an end, which stops after 10 seconds. Tags such as !Ref are
not in the data. $ENV knows only variables that --env names.",
    usage: "FILE EXPR [OPTIONS]",
    examples: "
  confq query compose.yml '.services | keys[]'
  confq query compose.yml '.services[] | select(.ports) | .image'
  confq query k8s '\"\\(input_filename): \\(.spec.replicas)\"' --where kind=Deployment
  confq query Cargo.toml '.dependencies | length'
  confq query compose.yml '.services[].image' --format json
  kubectl get deployments -o yaml | confq query - '.items[].metadata.name'",
    define,
    run,
};

fn define(command: Command) -> Command {
    let command = arguments(command)
        .arg(json_format("How to show the results"))
        .arg(language());
    Choice::flags_for_questions(command)
}

struct Found {
    file: String,
    /// JSON on one line.
    result: String,
}

fn run(call: &Call) -> Result<Answer> {
    let (word, code) = words(call)?;
    let has_json = wants_json(call)?;
    let mut documents = Documents::new(call, &word, Choice::of_questions(call)?)?;
    let mut failures = Vec::new();
    let files = if documents.is_folder {
        let found = find_yaml_to_show(call, &word, &mut failures);
        found.into_iter().map(|file| file.place).collect()
    } else {
        vec![word.clone()]
    };
    if files.is_empty() && failures.is_empty() {
        return Err(no_yaml_in(call, &word));
    }
    let mut expression = Expression::read(call, &code, true)?;
    let (mut found, mut lost_tag) = (Vec::new(), None);
    let (mut templates, mut without_yaml) = (Vec::new(), Vec::new());
    for name in &files {
        let source = match read(call, name, documents.is_folder) {
            Ok(Some(source)) => source,
            Ok(None) => {
                without_yaml.push(name.clone());
                continue;
            }
            Err(failure) => {
                failures.push(failure);
                continue;
            }
        };
        let tree = match documents.is_folder {
            true => source.tree_unless_template(),
            false => source.any_tree().map(Some),
        };
        let tree = match tree {
            Ok(Some(tree)) => tree,
            Ok(None) => {
                templates.push(name.clone());
                continue;
            }
            Err(failure) => {
                failures.push(failure);
                continue;
            }
        };
        for document in documents.of(&source, &tree)? {
            let json = json_of(&tree, document)
                .map_err(|problem| in_document(Failure::from(problem), &tree, document).in_file(source.shown_name()))?;
            let results = results(&mut expression, &source, &tree, (document, &json))?;
            let tagged = tagged_data(&tree, document);
            let is_shown = |(data, _): &&(Data, String)| results.iter().any(|result| result.contains(&data.to_json()));
            lost_tag = lost_tag.or_else(|| tagged.iter().find(is_shown).map(|(_, tag)| tag.clone()));
            if tree.documents().len() < 2 && results.iter().all(|result| result == "null") {
                say_missing(call, &code, &source, &tree, document);
            }
            found.extend(results.into_iter().map(|result| Found {
                file: source.shown_name().to_string(),
                result,
            }));
        }
    }
    say_templates(&templates);
    say_without_yaml(&without_yaml);
    documents.check()?;
    let text = if has_json {
        found.iter().map(|one| format!("{}\n", one.result)).collect()
    } else {
        as_text(&found)?
    };
    if let Some(tag) = lost_tag {
        say_note(format!(
            "the tag {tag} is not in the result, because an expression sees only the value behind it"
        ));
    }
    if found.is_empty() && failures.is_empty() {
        let place = shown_name(&word);
        let count = plural(documents.looked_at, "document");
        let what = if documents.meant == 0 {
            let conditions = documents.choice.conditions().in_words();
            let similar = Some(documents.similar()).filter(|tip| !tip.is_empty());
            let similar = similar.map(|tip| format!(", {tip}")).unwrap_or_default();
            format!("no document {conditions}, {count} looked at{similar}")
        } else {
            format!("the expression finds nothing, {count} looked at")
        };
        say_note(format!("{place}: {what}"));
    }
    print_text(&text)?;
    // a file that cannot be read does not stop the others
    Failure::all(failures)?;
    Ok(Answer::Fine)
}

/// `None` for one of many Markdown files without YAML at the top.
fn read(call: &Call, name: &str, is_folder: bool) -> Result<Option<Source>> {
    if is_folder {
        Source::read_one_of_many(call, name)
    } else {
        Source::read_one(call, name).map(Some)
    }
}

/// Nobody could tell the results apart if one of several had more than one line.
fn as_text(found: &[Found]) -> Result<String> {
    let mut text = String::new();
    for one in found {
        let result = match Data::read(&one.result) {
            Some(Data::Text(words)) => words,
            _ => one.result.clone(),
        };
        let line = result.strip_suffix('\n').unwrap_or(&result);
        if line.contains(['\n', '\r']) && found.len() > 1 {
            let message = "a result has several lines, and query prints one line for each result";
            let failure = Failure::new(message).in_file(&one.file);
            return Err(failure.tip("--format json writes each one as a text in quotes"));
        }
        text += line;
        text.push('\n');
    }
    Ok(text)
}

/// null for a path that leads to nothing is right in jq, and often it is a typing mistake.
fn say_missing(call: &Call, code: &str, source: &Source, tree: &Tree, document: usize) {
    let is_path = code.starts_with('.') && !code.contains([' ', '|', '(', '?', ',']);
    let address = from_other_tools(code).filter(|address| is_path && address.count_stars() == 0);
    let path = address.and_then(|address| address.to_string().parse::<Path>().ok());
    let Some(path) = path.filter(|path| tree.find(document, path).is_err_and(|problem| problem.is_missing())) else {
        return;
    };
    let similar = closest_address(tree, &path.clone().into()).filter(|_| !call.hides_values());
    let similar = similar.and_then(|address| as_expression(&address.to_string().parse().ok()?));
    let similar = similar.map(|right| format!(", {}", call.did_you_mean(code, &right)));
    say_note(format!(
        "{}: there is no {path}{}",
        source.shown_name(),
        similar.unwrap_or_default()
    ));
}
