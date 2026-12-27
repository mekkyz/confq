//! `confq set`: change or add values.

use super::changes::{Form, Request, Rules, WantedSlot, Work, change};
use super::comment::{check_text, plain};
use super::image_tag::NewTag;
use super::json_changes::wants_json_of_changes;
use super::{Entry, Group, check, dry_run, files_from, json_format, language, option, switch, yaml_file};
use crate::command_line::{Call, HIDDEN_VALUE, completion, example};
use crate::failure::{Answer, Failure, Result};
use crate::file_list::list_in;
use crate::input::{STANDARD_INPUT, read};
use crate::output::say_note;
use crate::places::{Choice, Named, Wanted, refuse_files_as_paths};
use crate::search::settings_for;
use clap::{Arg, Command};
use confq_core::program::PROGRAM;
use confq_core::suggest::from_other_tools;
use confq_core::{Address, CommentChange, CommentPlace, ReadAs, SetOptions, parse};
use std::io::IsTerminal;

pub(super) const ENTRY: Entry = Entry {
    name: "set",
    group: Some(Group::Change),
    line: "change or add values",
    summary: "Change or add values, every other line stays the same",
    text: "
All changes are made or none. TOML and HCL work too. In .env and INI, all is text.
A text stays a text and keeps its quotes: \"3.9\" becomes \"3.10\" and not the
number 3.1. In place of anything else, and for a new key, VALUE is read as YAML:
8080 is a number, '[a, b]' is a list. --text and --yaml choose for all values.

If only the last key of PATH is missing, it is added at the end of its map. A
new key that looks like a typo needs --create. [+] adds an item at the end of a
list, [-1] is the last one, [name=web] the item with this name, which --create
adds, and [*] every entry of all documents. --first, --before and --after are for
something new, and --if-missing adds an item only if no equal one is there.

FILE can be a folder or a pattern in quotes. Then all values at PATH are changed
in all files, or none, and a list shows them. A new key needs --create then,
with --where or a [*]. Templates such as '{{- if }}' are left out and named.

--where and --without choose documents, or entries if they start with the same
[*] as PATH. =80 finds 80 and \"80\", not 8080. != < > <= >= and ~=TEXT* work too.
With - as FILE, the changed text is printed. FILE:LINE is the value there.",
    usage: "FILE PATH VALUE [PATH VALUE]... [OPTIONS]\nFILE:LINE VALUE [OPTIONS]",
    examples: "
  confq set compose.yml services.web.image nginx:1.29
  confq set k8s.yml spec.replicas 3 --where 'spec.replicas<3'
  confq set compose.yml 'services.web.ports[+]' 8443:443 --if-missing --dry-run
  confq set compose.yml services.cache.image redis --create --before services.db
  confq set k8s spec.replicas 3 --where kind=Deployment   # all files in k8s
  confq set k8s '[**].image' 'ghcr.io/shop/*:2.1' --tag   # all images of shop
  confq set - metadata.name test < service.yml | kubectl apply -f -",
    define,
    run,
};

fn define(command: Command) -> Command {
    let command = command
        .arg(yaml_file().help("The file, a folder or a pattern in quotes"))
        .arg(
            Arg::new("words")
                .value_names(["PATH", "VALUE"])
                .num_args(0..)
                .add(completion::path_completer())
                .help("Pairs of a path and a value"),
        )
        .arg(dry_run("Show the changed lines, write nothing"))
        .arg(check())
        .arg(files_from())
        .arg(switch("text", "Write every VALUE as a text, exactly as given"))
        .arg(switch("yaml", "Read every VALUE as YAML, TOML or HCL"))
        .arg(switch("tag", "A new tag for images, VALUE is such as 'shop/*:2.1'"))
        .arg(switch("stdin", "Take the VALUE from standard input, as a text"))
        .arg(switch("create", "Add all that is missing, also a key like a typo"))
        .arg(switch("if-missing", "Only add what is not there yet"))
        .arg(switch("override", "Give a map its own value for a key from <<"))
        .arg(switch("first", "Put a new entry in front of all others"))
        .arg(beside("before", "Put it in front of this entry beside it"))
        .arg(beside("after", "Put it behind this entry"))
        .arg(option("comment", "TEXT", "And this comment beside it, without the #"));
    Choice::flags_for_changes(command.arg(json_format("How to show what changed")).arg(language()))
}

/// The comment for the value, as in `uses: actions/checkout@... # v5`.
fn wanted_comment(call: &Call, count: usize) -> Result<Option<CommentChange>> {
    let Some(text) = call.value("comment") else {
        return Ok(None);
    };
    call.only_one("comment", "tag")?;
    if count > 1 {
        return Err(Failure::wrong_use("--comment is for one PATH with its VALUE"));
    }
    let change = CommentChange::Set(plain(&text));
    check_text(call, CommentPlace::Beside, &change)?;
    Ok(Some(change))
}

fn beside(name: &'static str, help: &'static str) -> Arg {
    option(name, "PATH", help).add(completion::path_completer())
}

/// Where the flags want the new entry.
fn wanted_slot(call: &Call, count: usize) -> Result<Option<WantedSlot>> {
    for (one, two) in [("first", "before"), ("first", "after"), ("before", "after")] {
        call.only_one(one, two)?;
    }
    let read = |flag: &str| -> Result<Option<Address>> {
        let wanted = call.value(flag).map(|typed| Wanted::path(call, &typed)).transpose()?;
        Ok(wanted.and_then(|wanted| wanted.address().cloned()))
    };
    let (flag, slot) = match (read("before")?, read("after")?) {
        (Some(other), _) => ("before", WantedSlot::Before(other)),
        (None, Some(other)) => ("after", WantedSlot::After(other)),
        (None, None) if call.has("first") => ("first", WantedSlot::First),
        (None, None) => return Ok(None),
    };
    call.only_one(flag, "tag")?;
    if count > 1 {
        return Err(Failure::wrong_use(format!("--{flag} is for one PATH with its VALUE")));
    }
    Ok(Some(slot))
}

fn run(call: &Call) -> Result<Answer> {
    let word = call.needed("file", "FILE")?;
    let mut words = call.values("words");
    refuse_files_as_paths(call, &word, &words)?;
    let named = Named::read(&word);
    let is_secret = call.has("stdin");
    if is_secret {
        words.push(value_from_input(call, &named, words.len())?);
    }
    let mut rest = words.as_slice();
    let mut steps = Vec::new();
    if let Some(wanted) = Wanted::line(&word, &named) {
        let [value, more @ ..] = rest else {
            return Err(Failure::wrong_use("VALUE is missing"));
        };
        steps.push(Work::Set {
            wanted,
            value: value.clone(),
            form: Form::Asked,
        });
        rest = more;
    }
    match rest {
        [] if steps.is_empty() => return Err(Failure::wrong_use("PATH is missing")),
        [path] if steps.is_empty() => return Err(without_value(call, path)),
        _ => {}
    }
    for pair in rest.chunks(2) {
        let [path, value] = pair else {
            if call.hides_values() {
                // it can be the second half of a password
                let failure = Failure::wrong_use("there is no VALUE for the last word");
                return Err(failure.tip("a value with a blank in it needs quotes"));
            }
            let path = pair.concat();
            return Err(Failure::wrong_use(format!("there is no VALUE for the path {path}"))
                .tip(format!("set takes pairs: {PROGRAM} set FILE PATH VALUE PATH VALUE")));
        };
        let wanted = Wanted::path(call, path)?;
        steps.push(Work::Set {
            wanted,
            value: value.clone(),
            form: Form::Asked,
        });
    }
    call.only_one("text", "yaml")?;
    let count = steps.len();
    let steps = with_new_tag(call, steps)?;
    let read_as = match (call.has("text"), call.has("yaml")) {
        (_, true) => ReadAs::Yaml,
        (true, _) => ReadAs::Text,
        _ if is_secret => ReadAs::Text,
        _ => ReadAs::LikeBefore,
    };
    let request = Request {
        steps,
        choice: Choice::of_changes(call)?,
        options: SetOptions {
            read_as,
            creates_path: call.has("create"),
        },
        is_trial: call.has("dry-run") || call.has("check"),
        has_json: wants_json_of_changes(call, &named.file)?,
        is_secret,
        rules: Rules {
            slot: wanted_slot(call, count)?,
            comment: wanted_comment(call, count)?,
            if_missing: call.has("if-missing"),
            overrides: call.has("override"),
            ..Rules::of(call)
        },
    };
    change(call, &named.file, &request)
}

/// The text from a pipe or a file, without its last line break. A message never repeats it.
fn value_from_input(call: &Call, named: &Named, count: usize) -> Result<String> {
    call.only_one("stdin", "tag")?;
    let is_piped = |file: &str| file == STANDARD_INPUT || list_in(file) == Some(STANDARD_INPUT);
    if is_piped(&named.file) {
        let message = "standard input can be the file or the value, not both";
        return Err(Failure::wrong_use(message));
    }
    match (named.line, count) {
        (None, 0) => return Err(Failure::wrong_use("PATH is missing")),
        (None, 1) | (Some(_), 0) => {}
        (None, _) => {
            let failure = Failure::wrong_use("--stdin is for one PATH, without a VALUE behind it");
            return Err(failure.tip("all other values need a call of their own"));
        }
        (Some(_), _) => {
            return Err(Failure::wrong_use(
                "--stdin is for FILE:LINE alone, without a VALUE behind it",
            ));
        }
    }
    let from_file = || example(format!("such as {} < password.txt", call.corrected("", "")));
    if std::io::stdin().is_terminal() {
        let failure = Failure::new("nothing comes from standard input, so there is no value");
        return Err(failure.tip(from_file()));
    }
    let content = read(call, STANDARD_INPUT)?;
    let text =
        String::from_utf8(content).map_err(|_| Failure::new("the value from standard input is no UTF-8 text"))?;
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    if text.is_empty() {
        // the command in front of the pipe has failed, or the file is empty
        let failure = Failure::new("standard input is empty, so there is no value");
        return Err(failure.tip("'' as VALUE and without --stdin writes an empty text"));
    }
    let has_only_texts = settings_for(&named.file).is_some();
    if !has_only_texts && !call.has("yaml") && !call.has("text") && is_collection(text) {
        say_note("the text from standard input could also be a map or a list, --yaml reads it as one");
    }
    Ok(text.to_string())
}

fn is_collection(text: &str) -> bool {
    let tree = parse(text);
    let root = tree.documents().first().and_then(|document| document.root);
    tree.problems().is_empty()
        && tree.documents().len() == 1
        && root.is_some_and(|root| tree.node(root).is_collection())
}

fn with_new_tag(call: &Call, steps: Vec<Work>) -> Result<Vec<Work>> {
    if !call.has("tag") {
        let is_typed = |_: &&Work| !call.has("stdin");
        let patterns = steps.iter().filter(is_typed).filter(|work| is_pattern_for_images(work));
        patterns.for_each(|_| {
            say_note("a * in the name of an image is written as it is, only --tag reads it as any letters");
        });
        return Ok(steps);
    }
    for other in ["text", "yaml", "create", "if-missing", "override"] {
        if call.has(other) {
            return Err(Failure::wrong_use(format!("use --tag or --{other}, not both")));
        }
    }
    let [Work::Set { wanted, value, .. }] = steps.as_slice() else {
        return Err(Failure::wrong_use("--tag takes one PATH and one VALUE"));
    };
    let (wanted, tag) = (wanted.clone(), NewTag::read(value)?);
    Ok(vec![Work::Tag { wanted, tag }])
}

/// Such as `ghcr.io/shop/*:2.1` for `[**].image`, where the flag was probably forgotten.
fn is_pattern_for_images(work: &Work) -> bool {
    let Work::Set { wanted, value, .. } = work else {
        return false;
    };
    let path = wanted.address().map(ToString::to_string).unwrap_or_default();
    let is_image = path == "image" || path.ends_with(".image");
    is_image && NewTag::read(value).is_ok_and(|tag| tag.name().contains('*'))
}

/// Helps somebody who writes `PATH=VALUE` as for other programs.
fn without_value(call: &Call, path: &str) -> Failure {
    let failure = Failure::wrong_use("VALUE is missing");
    match path
        .split_once('=')
        .filter(|(path, _)| !path.is_empty() && !path.contains('['))
    {
        Some((left, value)) => {
            // yq writes .a = "b"
            let value = value.trim();
            let text = value.strip_prefix('"').and_then(|text| text.strip_suffix('"'));
            let left = left.trim();
            let right = from_other_tools(left).map_or(left.to_string(), |right| right.to_string());
            let value = text.unwrap_or(value);
            let value = if call.hides_values() { HIDDEN_VALUE } else { value };
            let command = call.corrected_with(path, &right, value);
            failure.tip(format!("did you mean {command}"))
        }
        None => failure,
    }
}
