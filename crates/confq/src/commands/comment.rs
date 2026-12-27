//! `confq comment`: show, write and remove comments, and switch entries off and on.

use super::changes::{Request, Rules, Work, change};
use super::json_changes::wants_json_of_changes;
use super::own_comments::{Hidden, field};
use super::questions::{Answered, Answers, Question};
use super::{Entry, Group, check, dry_run, files_from, json_format, language, switch, wants_json, yaml_file};
use crate::command_line::{Call, completion, example};
use crate::failure::{Answer, Failure, Result};
use crate::input::Source;
use crate::output::{print_text, say_note};
use crate::places::{Choice, Named, Wanted, document_names, line_of, refuse_files_as_paths};
use clap::{Arg, Command};
use confq_core::{CommentChange, CommentPlace, SetOptions, json};

pub(super) const ENTRY: Entry = Entry {
    name: "comment",
    group: Some(Group::Change),
    line: "show and change comments",
    summary: "Show and change comments, the data stays exactly the same",
    text: "
Without TEXT, the comments above and beside the value are printed. What could be
an old value or a password is left out, and a note says so.

TEXT is written beside the value, or with --above on lines of its own. It comes
without the sign, because the file decides if that is #, // or ;. A comment that
is there gets the new text and keeps its column. One above stays if it looks like
a switched-off entry, a frame or a text about the whole file. --add puts TEXT
below it. Beside a value in .env and INI, in the middle of a line and in a .json
file without comments, no comment fits, and confq stops.

--off turns the entry with everything in it into comment lines. --on turns them
back into the same bytes. If several comments have the entry, FILE:LINE is one.

[*], --where, --without, a folder as FILE and - work as in 'confq set'.",
    usage: "FILE PATH [TEXT] [OPTIONS]\nFILE:LINE [TEXT] [OPTIONS]",
    examples: "
  confq comment compose.yml services.web.image
  confq comment compose.yml services.web.image 'not newer than 1.29'
  confq comment compose.yml services.db 'The data of the shop' --above
  confq comment compose.yml services.db --off --dry-run
  confq comment k8s spec.replicas 'never less than 3' --where kind=Deployment",
    define,
    run,
};

fn define(command: Command) -> Command {
    let command = command
        .arg(yaml_file().help("The file, a folder or a pattern in quotes,\n- is standard input"))
        .arg(
            Arg::new("words")
                .value_names(["PATH", "TEXT"])
                .num_args(0..)
                .add(completion::path_completer())
                .help("Where the value is, and the new comment"),
        )
        .arg(switch("beside", "On the line of the value, as without a flag"))
        .arg(switch("above", "On lines of its own above the entry"))
        .arg(switch("add", "Above, below the lines that are there"))
        .arg(switch("delete", "Remove the comment"))
        .arg(switch("off", "Turn the entry into comment lines"))
        .arg(switch("on", "Turn comment lines back into the entry"))
        .arg(dry_run("Show the changed lines, write nothing"))
        .arg(check())
        .arg(files_from());
    Choice::flags_for_changes(command.arg(json_format("How to show the answer")).arg(language()))
}

fn run(call: &Call) -> Result<Answer> {
    let word = call.needed("file", "FILE")?;
    let words = call.values("words");
    refuse_files_as_paths(call, &word, words.get(..1).unwrap_or_default())?;
    let actions = ["delete", "off", "on", "add"];
    let places = ["above", "beside"];
    for (number, one) in actions.iter().enumerate() {
        for two in actions.iter().skip(number + 1) {
            call.only_one(one, two)?;
        }
    }
    call.only_one("above", "beside")?;
    call.only_one("add", "beside")?;
    for place in places {
        call.only_one("off", place)?;
        call.only_one("on", place)?;
    }
    let named = Named::read(&word);
    let line = Wanted::line(&word, &named);
    let (path, texts) = match (&line, words.as_slice()) {
        (Some(_), texts) => (None, texts),
        (None, [path, texts @ ..]) => (Some(path), texts),
        (None, []) => return Err(Failure::wrong_use("PATH is missing")),
    };
    let text = match texts {
        [] => None,
        [text] => Some(text),
        [_, more, ..] => {
            let message = format!("\"{more}\" is one argument too many");
            return Err(Failure::wrong_use(message).tip("a TEXT with blanks needs quotes"));
        }
    };
    let action = actions.into_iter().find(|flag| call.has(flag));
    if let (Some(flag @ ("delete" | "off" | "on")), Some(text)) = (action, text) {
        return Err(Failure::wrong_use(format!(
            "--{flag} takes no text, and there is \"{text}\""
        )));
    }
    if text.is_none() && !matches!(action, Some("delete" | "off" | "on")) {
        let flags = ["add", "above", "beside", "dry-run", "check", "all-documents"];
        if let Some(flag) = flags.into_iter().find(|flag| call.has(flag)) {
            let failure = Failure::wrong_use(format!("TEXT is missing for --{flag}"));
            return Err(failure.tip("--delete removes a comment, and without any flag it is printed"));
        }
        return show(call, &word, &named, path);
    }
    let wanted = match (line, path) {
        (Some(line), _) => line,
        (None, path) => Wanted::path(call, path.map_or("", String::as_str))?,
    };
    let step = match action {
        Some("off") => Work::Off { wanted },
        Some("on") => switched_on(call, wanted)?,
        _ => {
            let is_above = call.has("above") || action == Some("add");
            let place = if is_above {
                CommentPlace::Above
            } else {
                CommentPlace::Beside
            };
            let change = match text {
                None => CommentChange::Delete,
                Some(text) if action == Some("add") => CommentChange::Add(plain(text)),
                Some(text) => CommentChange::Set(plain(text)),
            };
            check_text(call, place, &change)?;
            Work::Comment { wanted, place, change }
        }
    };
    let request = Request {
        steps: vec![step],
        choice: Choice::of_changes(call)?,
        options: SetOptions::default(),
        is_trial: call.has("dry-run") || call.has("check"),
        has_json: wants_json_of_changes(call, &named.file)?,
        is_secret: false,
        rules: Rules::of(call),
    };
    change(call, &named.file, &request)
}

/// The output of another program often ends with a line break.
pub(super) fn plain(text: &str) -> String {
    text.replace("\r\n", "\n").trim_end_matches('\n').to_string()
}

pub(super) fn check_text(call: &Call, place: CommentPlace, change: &CommentChange) -> Result<()> {
    let Err(problem) = change.check(place) else {
        return Ok(());
    };
    let failure = Failure::wrong_use(problem.message).tip(problem.hint);
    let has_lines = matches!(change, CommentChange::Set(text) if text.contains('\n'));
    let is_beside = place == CommentPlace::Beside && has_lines && call.name() == "comment";
    Err(match is_beside {
        true => failure.tip("--above writes several lines above the entry"),
        false => failure,
    })
}

/// The entry is not there yet, so the map or the list around it is looked for.
fn switched_on(call: &Call, wanted: Wanted) -> Result<Work> {
    let Wanted::Path { typed, address } = wanted else {
        let conditions = ["where", "without", "document"]
            .into_iter()
            .filter(|flag| call.is_given(flag));
        let all = call.has("all-documents").then_some("all-documents");
        if let Some(flag) = conditions.chain(all).next() {
            return Err(Failure::wrong_use(format!(
                "FILE:LINE is one comment already, so no --{flag}"
            )));
        }
        return Ok(Work::On { wanted, step: None });
    };
    let last = address
        .split_last()
        .filter(|(around, _)| !around.is_only_for_existing());
    let Some((around, step)) = last else {
        let failure = Failure::wrong_use(format!(
            "--on needs the key or the number of the entry, and not {typed}"
        ));
        return Err(failure.tip(example("FILE:12 --on takes the entry in the comment on line 12".into())));
    };
    let wanted = Wanted::Path {
        typed: around.to_string(),
        address: around,
    };
    Ok(Work::On {
        wanted,
        step: Some(step),
    })
}

/// Prints the comments at one value or at several ones.
fn show(call: &Call, word: &str, named: &Named, path: Option<&String>) -> Result<Answer> {
    let has_json = wants_json(call)?;
    if let Some(question) = &Question::about(call, named, path.cloned(), true)? {
        let (mut text, mut rows, mut hidden) = (String::new(), Vec::new(), Hidden::default());
        let rest = question.ask(|file| {
            rows.extend(file.found.iter().map(|one| as_json(file, one)));
            for one in &file.found {
                let place = if question.is_folder {
                    format!("{}:{}\t{}", file.name, line_of(file.tree, &one.found), one.path)
                } else {
                    one.path.to_string()
                };
                let shown = hidden.shown(file.name, file.tree, one.document, &one.path);
                let lines = shown.iter().flat_map(|comment| comment.lines());
                text.extend(lines.map(|line| format!("{place}\t{}\n", line.trim_start())));
            }
            Ok(())
        })?;
        if has_json {
            print_text(&list(&rows))?;
        } else {
            hidden.say();
            print_text(&text)?;
        }
        return rest.finish();
    }
    let choice = Choice::of(call)?;
    let wanted = match (Wanted::line(word, named), path) {
        (Some(line), _) => line,
        (None, path) => Wanted::path(call, path.map_or("", String::as_str))?,
    };
    let (_, answer) = Source::work_on(call, &named.file, |source| {
        let tree = source.any_tree()?;
        let (document, path) = choice.one(call, source, &tree, &wanted)?;
        let found = tree.find(document, &path);
        let found = found.map_err(|problem| choice.explain(call, source, &tree, &wanted, problem))?;
        let name = source.shown_name();
        if has_json {
            let answers = Answers {
                name,
                tree: &tree,
                found: Vec::new(),
            };
            return Ok(list(&[as_json(&answers, &Answered { document, path, found })]));
        }
        let mut hidden = Hidden::default();
        let shown = hidden.shown(name, &tree, document, &path);
        hidden.say();
        if tree.own_comments(document, &path).is_empty() {
            say_note(format!("{name}: {path} has no comment"));
        }
        Ok(shown.iter().map(|comment| format!("{comment}\n")).collect())
    })?;
    print_text(&answer)?;
    Ok(Answer::Fine)
}

/// The same fields as in `get --format json`, without the value.
fn as_json(file: &Answers, one: &Answered) -> String {
    let names = document_names(file.tree);
    let name = names.get(one.document).filter(|_| names.len() > 1);
    let comments = field(file.tree, one.document, &one.path, true);
    let fields = [
        format!("\"file\": {}", json::string(file.name)),
        format!(
            "\"document\": {}",
            name.map_or("null".into(), |name| json::string(name))
        ),
        format!("\"path\": {}", json::string(&one.path.to_string())),
        format!("\"line\": {}", file.tree.line_number(&one.found)),
        comments.unwrap_or_else(|| "\"comments\": []".into()),
    ];
    format!("  {{{}}}", fields.join(", "))
}

fn list(rows: &[String]) -> String {
    match rows {
        [] => "[]\n".into(),
        rows => format!("[\n{}\n]\n", rows.join(",\n")),
    }
}
