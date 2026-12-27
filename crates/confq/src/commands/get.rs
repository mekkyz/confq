//! `confq get`: print values.

use super::json_values::{Entries, answer_as_json};
use super::many::is_several;
use super::own_comments::Hidden;
use super::questions::{Answered, Answers, Question};
use super::{Entry, Group, language, option, path_word, switch, yaml_files};
use crate::command_line::{Call, shell_word};
use crate::failure::{Answer, Cause, Failure, Message, Result};
use crate::fence;
use crate::input::Source;
use crate::output::{plural, print_text, say_note, say_notes};
use crate::places::{Choice, Named, Wanted, document_name, document_names, line_of, refuse_files_as_paths};
use clap::Command;
use confq_core::suggest::address_without_typing_mistakes;
use confq_core::{JsonWriter, Kind, NodeId, Note, Path, Tree, json, parse};

pub(super) const ENTRY: Entry = Entry {
    name: "get",
    group: Some(Group::Change),
    line: "print values",
    summary: "Print values",
    text: "
A single value is printed without its quotes, a map or a list as it is in the
file, but with the values of its aliases. '' is the whole file without the
comments around it. Merge keys (<<) are followed. TOML, .env and INI work too.

Keys are separated by dots, and items of a list are counted from [0]: ports[0]
or ports.0, or containers[name=web] for the item with this name. Keys with dots
need double quotes. A path that starts with / is a JSON Pointer.

[*] is every entry of a map or a list, and [**] is any depth. Then, and for a
folder or a pattern in quotes as FILE, each value is one line, from all
documents. Maps and lists between them are left out, and a note says so. If a
star finds nothing, a note says that, and the exit code is 0. It is 2 if the
keys in front of it are missing or a key is most likely a typo. A text over
several lines is an error there, 'confq paths' and '--format json' can show it.

--where and --without choose documents. If they start with the same [*] as PATH,
they choose entries: with the path 'services[*].image', --without
'services[*].restart' leaves the services that have no restart.

FILE:LINE is the value on this line, and --path prints the path that leads
there. If several documents (---) have the path, --document chooses one. In a
template with lines such as '{{- if }}', no value with an action is printed.",
    usage: "FILE PATH [OPTIONS]\nFILE:LINE[:COLUMN] [OPTIONS]",
    examples: "
  confq get compose.yml services.web.image
  confq get --path compose.yml:7   # the path of the value on line 7
  confq get config.yml '\"database.yml\".port'
  confq get k8s '[**].image'   # all images in the folder k8s
  confq get compose.yml 'services[*].image' --format json   # for a script
  confq get post.md title   # from the YAML at the top of a Markdown file
  kubectl get service web -o yaml | confq get - spec.clusterIP",
    define,
    run,
};

fn define(command: Command) -> Command {
    let command = command
        .arg(yaml_files())
        .arg(path_word().num_args(0..))
        .arg(option("default", "VALUE", "Print this if nothing is there, or null"))
        .arg(switch("path", "Print the path and not the value").id("path-only"))
        .arg(switch("comments", "Print the comments at a value too, in front of it"))
        .arg(option("format", "text|json|data", "How to show the values"))
        .arg(language());
    Choice::flags_for_questions(command)
}

/// What `--format` asks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    /// A list with the place of each value.
    Json,
    /// Only the values, each one as JSON on a line of its own.
    Data,
}

impl Format {
    fn of(call: &Call) -> Result<Format> {
        match call.value("format").as_deref() {
            None | Some("text") => Ok(Format::Text),
            Some("json") => Ok(Format::Json),
            Some("data") => Ok(Format::Data),
            Some(other) => {
                let message = format!("--format is text, json or data, not \"{other}\"");
                Err(call.unknown_word(message, other, &["text", "json", "data"]))
            }
        }
    }
}

fn run(call: &Call) -> Result<Answer> {
    let word = call.needed("file", "FILE")?;
    let named = Named::read(&word);
    let format = Format::of(call)?;
    let has_json = format == Format::Json;
    let paths = call.values("path");
    refuse_files_as_paths(call, &named.file, &paths)?;
    if format == Format::Data {
        for flag in ["path", "comments"] {
            if call.has(if flag == "path" { "path-only" } else { flag }) {
                return Err(Failure::wrong_use(format!(
                    "--format data prints only values, so no --{flag}"
                )));
            }
        }
    }
    if paths.len() > 1 || call.is_given("default") {
        return print_named(call, (&word, &named), &paths, format);
    }
    if has_json && call.has("path-only") {
        let message = "--path is not needed with --format json, because each value has its path there";
        return Err(Failure::wrong_use(message));
    }
    let has_comments = call.has("comments");
    if has_comments && call.has("path-only") {
        return Err(Failure::wrong_use(
            "--comments prints the comments with a value, and --path prints no value",
        ));
    }
    if let Some(question) = &Question::of(call, &named, true)? {
        if has_json {
            return answer_as_json(question, false, |entries, file| {
                entries.with_comments(has_comments);
                add_as_json(entries, file.name, file.tree, &file.found)
            });
        }
        if format == Format::Data {
            return print_data(question);
        }
        return print_several(call, question);
    }
    if format == Format::Data {
        return print_named(call, (&word, &named), &paths, format);
    }
    let choice = Choice::of(call)?;
    let wanted = Wanted::of(call, &word, &named)?;
    let (_, answer) = Source::work_on(call, &named.file, |source| {
        let tree = source.any_tree()?;
        let (document, path) = choice.one(call, source, &tree, &wanted)?;
        let wrong = |problem| choice.explain(call, source, &tree, &wanted, problem);
        let say_doubts = |found: &[Answered]| {
            let mut doubts = Doubts::default();
            doubts.add(source.shown_name(), &tree, found);
            doubts.say();
        };
        if has_json {
            let found = tree.find(document, &path).map_err(wrong)?;
            let found = [Answered { document, path, found }];
            say_doubts(&found);
            let mut entries = Entries::default();
            entries.only_one();
            entries.with_comments(has_comments);
            add_as_json(&mut entries, source.shown_name(), &tree, &found).map_err(wrong)?;
            return Ok(entries.into_text());
        }
        if !call.has("path-only") {
            let shown = tree.get(document, &path).map_err(wrong)?;
            say_notes(source.shown_name(), &shown.notes);
            let mut hidden = Hidden::default();
            let comments = if has_comments {
                lines_of(&hidden.shown(source.shown_name(), &tree, document, &path))
            } else {
                String::new()
            };
            hidden.say();
            if let Ok(found) = tree.find(document, &path) {
                say_doubts(&[Answered { document, path, found }]);
            }
            return Ok(comments + &with_line_break(shown.single.unwrap_or(shown.text)));
        }
        tree.find(document, &path).map_err(wrong)?;
        let others = tree.documents_with(&path).map_err(wrong)?;
        if others.len() > 1 {
            let name = document_name(&tree.document_title(document), document);
            say_note(format!(
                "{} documents have this path, this is --document {}",
                others.len(),
                shell_word(&name)
            ));
        }
        Ok(format!("{path}\n"))
    })?;
    print_text(&answer)?;
    Ok(Answer::Fine)
}

/// Prints one value for each path in the order of the paths, all of them or none.
fn print_named(call: &Call, (word, named): (&str, &Named), paths: &[String], format: Format) -> Result<Answer> {
    let has_several = paths.len() > 1;
    let default = call.value("default");
    let what = if has_several {
        "several paths are"
    } else {
        "--default is"
    };
    if is_several(&named.file) {
        let message = format!("{what} for one file, and {word} means several");
        return Err(Failure::wrong_use(message));
    }
    for flag in ["path-only", "comments"] {
        if call.has(flag) && default.is_some() {
            return Err(Failure::wrong_use(
                "--default is a value, so not for --path and --comments",
            ));
        }
    }
    if default.is_some() && format == Format::Json {
        let failure = Failure::wrong_use("--default has no place in a file, so it does not fit to --format json");
        return Err(failure.tip("--format data prints it as JSON"));
    }
    if has_several && call.has("comments") && format == Format::Text {
        let failure = Failure::wrong_use("with several paths, each value is one line, so --comments does not fit");
        return Err(failure.tip("--format json has the comments of each value"));
    }
    let mut wanted = Vec::new();
    for path in paths {
        let one = Wanted::path(call, path)?;
        if one.address().is_some_and(|address| address.count_stars() > 0) {
            let failure = Failure::wrong_use(format!("{what} for one value each, and {path} means several"));
            return Err(failure.tip("take a call of its own for this path"));
        }
        wanted.push(one);
    }
    if !has_several || named.line.is_some() {
        wanted = vec![Wanted::of(call, word, named)?];
    }
    let choice = Choice::of_questions(call)?;
    let (_, answer) = Source::work_on(call, &named.file, |source| {
        let tree = source.any_tree()?;
        let name = source.shown_name();
        let mut found = Vec::new();
        for wanted in &wanted {
            found.push(find_one(call, source, &tree, &choice, wanted, default.is_some())?);
        }
        let mut doubts = Doubts::default();
        let answered = found.iter().flatten();
        answered.for_each(|one| doubts.add(name, &tree, std::slice::from_ref(one)));
        doubts.say();
        let in_file = |problem| Failure::from(problem).in_file(name);
        if format == Format::Json {
            let mut entries = Entries::default();
            entries.only_one();
            entries.with_comments(call.has("comments"));
            let found: Vec<Answered> = found.into_iter().flatten().collect();
            add_as_json(&mut entries, name, &tree, &found).map_err(in_file)?;
            return Ok(entries.into_text());
        }
        let mut text = String::new();
        let mut writer = JsonWriter::new(&tree);
        for one in &found {
            let Some(one) = one else {
                let default = default.as_deref().unwrap_or_default();
                text += &with_line_break(match format {
                    Format::Data => as_json(default),
                    _ => default.to_string(),
                });
                continue;
            };
            text += &if call.has("path-only") {
                format!("{}\n", one.path)
            } else if format == Format::Data {
                data_of(&mut writer, &tree, one).map_err(in_file)?
            } else {
                let shown = tree.get(one.document, &one.path).map_err(in_file)?;
                say_notes(name, &shown.notes);
                let line = with_line_break(shown.single.unwrap_or(shown.text));
                if has_several {
                    check_line(&tree, one, &line).map_err(|failure| failure.in_file(name))?;
                }
                line
            };
        }
        say_lost_tags(&writer);
        Ok(text)
    })?;
    print_text(&answer)?;
    Ok(Answer::Fine)
}

/// The only value at a path, `None` for one that is missing or `null` if there is a default for it.
fn find_one(
    call: &Call,
    source: &Source,
    tree: &Tree,
    choice: &Choice,
    wanted: &Wanted,
    has_default: bool,
) -> Result<Option<Answered>> {
    let wrong = |problem| choice.explain(call, source, tree, wanted, problem);
    let place = match wanted {
        Wanted::Path { typed, address } if choice.has_conditions() => {
            let places = choice.places(tree, None, address).map_err(wrong)?;
            let mut found = places.found.into_iter().map(|(document, place)| (document, place.path));
            match (found.next(), found.count()) {
                (Some(place), 0) => place,
                (Some(_), others) => {
                    let failure = Failure::new(format!("{} documents have {typed}", others + 1));
                    let failure = failure.in_file(source.shown_name());
                    return Err(failure.tip("choose one of them with one more --where"));
                }
                (None, _) if has_default => return Ok(None),
                (None, _) => {
                    let message = choice.conditions().no_document_has(typed);
                    let failure = Failure::new(message).because(Cause::MISSING);
                    return Err(failure.in_file(source.shown_name()));
                }
            }
        }
        _ => {
            let place = choice.one(call, source, tree, wanted);
            let is_gone = |failure: &Failure| {
                let is_document = |one: &Message| one.cause.code == "no-such-document" && choice.has_document();
                let mut messages = failure.messages.iter();
                has_default && messages.all(|one| one.cause.is_missing && !is_document(one))
            };
            match place {
                Err(failure) if is_gone(&failure) => {
                    say_typing_mistake(source, tree, wanted);
                    return Ok(None);
                }
                place => place?,
            }
        }
    };
    let (document, path) = place;
    let found = match tree.find(document, &path) {
        Err(problem) if has_default && problem.is_missing() => {
            say_typing_mistake(source, tree, wanted);
            return Ok(None);
        }
        found => found.map_err(wrong)?,
    };
    let value = tree.resolve(found.value).map_err(wrong)?;
    if has_default && tree.is_tagged(value, "null") {
        return Ok(None);
    }
    Ok(Some(Answered { document, path, found }))
}

/// The default would hide it.
fn say_typing_mistake(source: &Source, tree: &Tree, wanted: &Wanted) {
    let Some(address) = wanted.address() else { return };
    if let Some(right) = address_without_typing_mistakes(tree, address) {
        say_note(format!(
            "{}: nothing here has {address}, but there is {right}",
            source.shown_name()
        ));
    }
}

/// With several paths, a script counts the lines.
fn check_line(tree: &Tree, one: &Answered, line: &str) -> Result<()> {
    let value = tree.resolve(one.found.value).map_err(Failure::from)?;
    let what = match tree.node(value).kind {
        Kind::Map | Kind::List => format!("is {}", tree.describe(value)),
        _ if line.trim_end_matches('\n').contains(['\n', '\r']) || line.ends_with("\n\n") => "has several lines".into(),
        _ => return Ok(()),
    };
    let message = format!("{} {what}, and with several paths each value is one line", one.path);
    Err(Failure::new(message).tip("--format data prints every value as JSON on one line"))
}

fn data_of(writer: &mut JsonWriter, tree: &Tree, one: &Answered) -> confq_core::Result<String> {
    if tree.is_template() {
        // refuses a value with an action
        tree.get(one.document, &one.path)?;
    }
    let value = tree.resolve(one.found.value)?;
    Ok(writer.write(value, &one.path)? + "\n")
}

fn say_lost_tags(writer: &JsonWriter) {
    if writer.lost_tags() > 0 {
        let what = plural(writer.lost_tags(), "tag");
        say_note(format!("{what} such as !Ref left out, because JSON has none"));
    }
}

/// A value of the command line as JSON, read like a new value.
fn as_json(typed: &str) -> String {
    let tree = parse(typed);
    let root = tree.documents().first().and_then(|document| document.root);
    let is_whole = tree.problems().is_empty() && tree.documents().len() == 1;
    let written = root
        .filter(|_| is_whole)
        .map(|root| JsonWriter::new(&tree).write(root, &Path::default()));
    written
        .and_then(std::result::Result::ok)
        .unwrap_or_else(|| json::string(typed))
}

/// Every value as JSON on a line of its own, also maps and lists.
fn print_data(question: &Question) -> Result<Answer> {
    let mut text = String::new();
    let mut hidden = false;
    let rest = question.ask(|file| {
        let mut writer = JsonWriter::new(file.tree);
        for one in &file.found {
            if file.tree.hides_values() && fence::is_closed() {
                hidden = true;
                text += "null\n";
                continue;
            }
            let data = data_of(&mut writer, file.tree, one);
            text += &data.map_err(|problem| Failure::from(problem).in_file(file.name))?;
        }
        say_lost_tags(&writer);
        Ok(())
    })?;
    if hidden {
        say_note("values that can be passwords are left out, only one file with the path of one value shows it");
    }
    print_text(&text)?;
    rest.finish()
}

/// Values of `.env` and INI files that programs read in different ways. One note is enough for all of them.
#[derive(Default)]
struct Doubts(Vec<(String, Note)>);

impl Doubts {
    fn add(&mut self, file: &str, tree: &Tree, found: &[Answered]) {
        let notes = found.iter().filter_map(|one| tree.doubt(one.found.value));
        self.0.extend(notes.map(|note| (file.to_string(), note)));
    }

    fn say(&self) {
        match self.0.as_slice() {
            [] => {}
            [(file, note)] => say_notes(file, [note]),
            several => say_note(format!(
                "programs read {} of these values in different ways, get for a single one says why",
                several.len()
            )),
        }
    }
}

/// A single value without its quotes, a map or a list as it is in the file.
pub(super) fn text_of(tree: &Tree, document: usize, path: &Path) -> confq_core::Result<String> {
    let shown = tree.get(document, path)?;
    Ok(shown.single.unwrap_or(shown.text))
}

/// Refuses the same values of a template as without JSON.
fn add_as_json(entries: &mut Entries, name: &str, tree: &Tree, found: &[Answered]) -> confq_core::Result<()> {
    for value in found.iter().filter(|_| tree.is_template()) {
        tree.get(value.document, &value.path)?;
    }
    entries.add(name, tree, found)
}

fn lines_of(comments: &[String]) -> String {
    comments.iter().map(|comment| format!("{comment}\n")).collect()
}

fn with_line_break(mut text: String) -> String {
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn print_several(call: &Call, question: &Question) -> Result<Answer> {
    let (mut text, mut left_out, mut doubts) = (String::new(), LeftOut::default(), Doubts::default());
    let mut hidden = Hidden::default();
    let mut comments = |file: &Answers, found: &Answered| match call.has("comments") {
        true => lines_of(&hidden.shown(file.name, file.tree, found.document, &found.path)),
        false => String::new(),
    };
    let mut rest = question.ask(|file| {
        if !call.has("path-only") {
            doubts.add(file.name, file.tree, &file.found);
        }
        if call.has("path-only") {
            text += &paths(file, question.is_folder);
            return Ok(());
        }
        // conditions for the whole document can leave one value
        if let [found] = file.found.as_slice()
            && !question.is_folder
            && question.address.count_stars() == 0
        {
            let shown = file.tree.get(found.document, &found.path);
            let shown = shown.map_err(|problem| Failure::from(problem).in_file(file.name))?;
            say_notes(file.name, &shown.notes);
            text += &comments(file, found);
            text += &with_line_break(shown.single.unwrap_or(shown.text));
            return Ok(());
        }
        for found in &file.found {
            let value = file.tree.resolve(found.found.value);
            let value = value.map_err(|problem| Failure::from(problem).in_file(file.name))?;
            let what = file.tree.describe(value);
            match file.tree.node(value).kind {
                Kind::Map => left_out.maps += 1,
                Kind::List => left_out.lists += 1,
                Kind::Scalar | Kind::Alias => {
                    let line = one_line(file, found, value, question)?;
                    text += &comments(file, found);
                    text += &line;
                    continue;
                }
            }
            let failure = || needs_lines(file, found, question, &format!("is {what}"));
            left_out.first.get_or_insert_with(failure);
        }
        Ok(())
    })?;
    doubts.say();
    hidden.say();
    print_text(&text)?;
    match left_out.first.take() {
        Some(failure) if text.is_empty() => rest.add(failure),
        Some(_) => say_note(left_out.shown(&question.with_command("paths"))),
        None => {}
    }
    rest.finish()
}

/// Maps and lists between single values.
#[derive(Default)]
pub(super) struct LeftOut {
    pub(super) maps: usize,
    pub(super) lists: usize,
    /// The error if there is nothing else.
    first: Option<Failure>,
}

impl LeftOut {
    pub(super) fn shown(&self, command: &str) -> String {
        let parts = [(self.maps, "map"), (self.lists, "list")].into_iter();
        let parts: Vec<_> = parts
            .filter(|(count, _)| *count > 0)
            .map(|(count, word)| plural(count, word))
            .collect();
        let (verb, them) = if self.maps + self.lists == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        format!(
            "{} {verb} left out, {command} lists what is in {them}",
            parts.join(" and ")
        )
    }
}

/// Each path with its document, or behind the file and the line.
fn paths(file: &Answers, is_folder: bool) -> String {
    let names = match file.tree.documents() {
        [_, _, ..] if !is_folder => document_names(file.tree),
        _ => Vec::new(),
    };
    let line = |found: &Answered| {
        if is_folder {
            let line = line_of(file.tree, &found.found);
            return format!("{}:{line}\t{}\n", file.name, found.path);
        }
        match names.get(found.document) {
            Some(name) => format!("{}\t{name}\n", found.path),
            None => format!("{}\n", found.path),
        }
    };
    file.found.iter().map(line).collect()
}

/// An error for a text over several lines, because nobody could tell the values apart.
fn one_line(file: &Answers, found: &Answered, value: NodeId, question: &Question) -> Result<String> {
    // a template can have an action there
    let text = if file.tree.is_template() {
        let text = text_of(file.tree, found.document, &found.path);
        text.map_err(|problem| Failure::from(problem).in_file(file.name))?
    } else {
        file.tree.value(value).into_owned()
    };
    let line = text.strip_suffix('\n').unwrap_or(&text);
    if line.contains(['\n', '\r']) {
        return Err(needs_lines(file, found, question, "has several lines"));
    }
    Ok(format!("{line}\n"))
}

fn needs_lines(file: &Answers, found: &Answered, question: &Question, what: &str) -> Failure {
    let message = format!("{} {what}, and get prints one line for each value", found.path);
    Failure::new(message)
        .in_file(file.name)
        .tip(format!("{} shows where they are", question.with_command("get --path")))
        .tip(format!("{} lists what is in them", question.with_command("paths")))
}
