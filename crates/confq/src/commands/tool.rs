//! `confq --tool NAME`: one call of a tool of `confq mcp`, which starts it in the folder of the user. It is no command and can change with
//! every version.

use super::changes::{Form, Request, Rules, Work, change};
use super::in_tools::{Asked, some_lines};
use super::paths::show_values;
use super::rows::{Known, Rows};
use super::{ALL, Entry};
use crate::broken::Row;
use crate::command_line::{Call, MARKS, read_call, run_entry};
use crate::failure::{Answer, Failure, Message, Result};
use crate::fence;
use crate::file_list::list_in;
use crate::output::{
    Ink, keep_lines, keep_notes, keep_output, plural, say, say_note, take_lines, take_notes, take_output,
};
use crate::places::{Choice, Wanted};
use crate::server::hide_the_words_of_panics;
use crate::server::message::{Field, parse};
use confq_core::text::visible;
use confq_core::{ReadAs, SetOptions};
use std::collections::HashSet;
use std::io::{Read as _, Write as _};
use std::path::Path;

/// More than this would fill the memory of an agent, and some apps cut it or put it into a file.
const LARGEST_ANSWER: usize = 16_000;

/// For everything beside the answer, such as notes. Both together stay below the 20,000 letters that the page about MCP names.
const LARGEST_NOTES: usize = 3_500;

/// Reads the arguments as JSON from standard input. The answer goes to standard output, notes and errors to standard error.
pub(crate) fn answer(words: &[String]) -> Result<Answer> {
    let [name] = words else {
        return Err(Failure::new("--tool is only for confq mcp, which starts it"));
    };
    hide_the_words_of_panics();
    let closed = fence::close();
    closed.map_err(|error| Failure::new(format!("the folder cannot be read: {error}")))?;
    let mut json = String::new();
    let read = std::io::stdin().lock().read_to_string(&mut json);
    read.map_err(|error| Failure::new(format!("the arguments cannot be read: {error}")))?;
    let tree = parse(&json);
    let map = tree.as_ref().and_then(Field::of);
    let arguments = Arguments(map.ok_or_else(|| Failure::new("the arguments are not a map in JSON"))?);
    keep_output();
    keep_notes();
    keep_lines();
    let done = Tool::read(name, arguments).map(|tool| (tool.asked(), tool.run()));
    let (lines, notes) = (take_lines(), take_notes());
    let (asked, done) = done?;
    let mut known = HashSet::new();
    let notes = notes.iter().filter_map(|note| asked.message(note));
    let notes = notes.filter(|note| known.insert(note.clone()));
    let notes = notes.map(|note| format!("note: {note}"));
    let lines = lines.iter().filter_map(|line| match line.starts_with("  ") {
        // lines of a file
        true if line.contains(" | ") => Some(line.clone()),
        _ => asked.message(line),
    });
    let said = some_lines(lines.chain(notes).collect(), LARGEST_NOTES);
    let said = said.join("\n");
    if !said.trim().is_empty() {
        say(said.trim_matches('\n'));
    }
    print_answer(&done.map_err(|failure| in_words_of_tools(failure, &asked))?)
}

fn print_answer(text: &str) -> Result<Answer> {
    let mut output = std::io::stdout().lock();
    let written = output.write_all(text.as_bytes()).and_then(|()| output.flush());
    written.map_err(|error| Failure::new(format!("the answer cannot be written: {error}")))?;
    Ok(Answer::Fine)
}

/// Without commands and flags, and not longer than an answer.
fn in_words_of_tools(failure: Failure, asked: &Asked) -> Failure {
    const LONGEST: usize = 1000;
    let short = |text: String| match text.chars().count() > LONGEST {
        true => text.chars().take(LONGEST).chain(['…']).collect(),
        false => text,
    };
    let row = |row: Row| match row {
        Row::Text(text) => asked.message(&text).map(Row::Text),
        Row::Stop(text) => asked.message(&text).map(Row::Stop),
        Row::Tip(text) => asked.tip(&text).map(Row::Tip),
        line => Some(line),
    };
    let count = failure.messages.len();
    let mut length = 0;
    // the first one always comes
    let mut limit = usize::MAX;
    let message = |message: Message| Message {
        text: short(
            asked
                .message(&message.text)
                .unwrap_or_else(|| message.text.replace(MARKS, "")),
        ),
        tips: message
            .tips
            .iter()
            .filter_map(|tip| asked.tip(tip))
            .map(short)
            .collect(),
        rows: message.rows.into_iter().filter_map(row).collect(),
        ..message
    };
    let messages = failure.messages.into_iter().map(message);
    let messages = messages.take_while(|message| {
        let lines = message.lines(Ink::off());
        length += message.text.len() + lines.iter().map(|line| line.len() + 1).sum::<usize>() + 10;
        length <= std::mem::replace(&mut limit, LARGEST_ANSWER)
    });
    let mut messages: Vec<Message> = messages.collect();
    if messages.len() < count {
        messages.append(&mut Failure::new(format!("and {} more problems", count - messages.len())).messages);
    }
    Failure {
        messages,
        is_wrong_use: false,
        ..failure
    }
}

#[derive(Clone, Copy)]
struct Arguments<'m>(Field<'m>);

impl<'m> Arguments<'m> {
    /// A wrong name would be left out without a word otherwise.
    fn only(self, known: &[&str]) -> Result<()> {
        match self.0.names().iter().find(|name| !known.contains(&name.as_str())) {
            Some(other) => Err(Failure::new(format!(
                "there is no argument {other}, only {}",
                known.join(", ")
            ))),
            None => Ok(()),
        }
    }

    fn text(self, name: &str) -> Result<Option<String>> {
        let Some(field) = self.0.get(name) else { return Ok(None) };
        let text = field.text();
        text.map(Some)
            .ok_or_else(|| Failure::new(format!("{name} has to be a text")))
    }

    fn needed(self, name: &str) -> Result<String> {
        self.text(name)?
            .ok_or_else(|| Failure::new(format!("{name} is missing")))
    }

    fn is_on(self, name: &str) -> Result<bool> {
        match self.0.get(name).map(Field::raw) {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            Some(_) => Err(Failure::new(format!("{name} has to be true or false"))),
        }
    }

    fn list(self, name: &str) -> Result<Vec<Field<'m>>> {
        match self.0.get(name) {
            None => Ok(Vec::new()),
            Some(field) if field.is_list() => Ok(field.items()),
            Some(_) => Err(Failure::new(format!("{name} has to be a list"))),
        }
    }

    /// The name of a file, a folder or a pattern in the folder of the user.
    fn file(self, name: &str) -> Result<String> {
        let word = self.needed(name)?;
        if word.is_empty() || word == "-" || list_in(&word).is_some() {
            return Err(Failure::new(format!("{name} has to be the name of a file")));
        }
        let checked = fence::check(Path::new(&word));
        checked.map_err(|error| Failure::new(format!("{word} cannot be used: {error}")))?;
        Ok(word)
    }

    /// The flags that choose documents and entries.
    fn choice(self) -> Result<Vec<String>> {
        let mut flags = Vec::new();
        for name in ["where", "without"] {
            for condition in self.list(name)? {
                let text = condition.text();
                let text = text.ok_or_else(|| Failure::new(format!("each condition of {name} has to be a text")))?;
                flags.push(format!("--{name}={text}"));
            }
        }
        // its number works too
        let document = self
            .0
            .get("document")
            .map(|field| field.text().unwrap_or_else(|| field.raw().into()));
        flags.extend(document.map(|document| format!("--document={document}")));
        Ok(flags)
    }

    fn depth(self) -> Result<Option<usize>> {
        let depth = self
            .0
            .get("depth")
            .map(|field| field.number().and_then(|depth| usize::try_from(depth).ok()));
        match depth {
            Some(None | Some(0)) => Err(Failure::new("depth has to be a number from 1")),
            depth => Ok(depth.flatten()),
        }
    }
}

fn entry(name: &str) -> Result<&'static Entry> {
    let mut entries = ALL.iter();
    let entry = entries.find(|entry| entry.name == name);
    entry.ok_or_else(|| Failure::new(format!("there is no command {name}")))
}

const JSON: &str = "--format=json";

fn words(name: &str, flags: &[String], rest: &[&str]) -> Vec<String> {
    let rest = [JSON, "--"].iter().chain(rest).map(ToString::to_string);
    let start = std::iter::once(name.to_string()).chain(flags.iter().cloned());
    start.chain(rest).collect()
}

/// What the command prints with `--format json`. If it could do only a part, the rest is a note.
fn run(name: &str, flags: &[String], rest: &[&str]) -> Result<String> {
    let done = run_entry(entry(name)?, words(name, flags, rest));
    let text = take_output();
    match done {
        Err(failure) if text.trim().is_empty() => Err(failure),
        Err(failure) => {
            failure.messages.iter().for_each(|message| say_note(&message.text));
            Ok(text)
        }
        Ok(_) => Ok(text),
    }
}

/// One call of a tool.
enum Tool {
    Find {
        words: Vec<String>,
        depth: Option<usize>,
    },
    Change {
        file: String,
        flags: Vec<String>,
        steps: Vec<Step>,
        creates: bool,
        is_trial: bool,
    },
    Check(String),
    Compare(String, String),
}

impl Tool {
    fn read(name: &str, arguments: Arguments) -> Result<Tool> {
        match name {
            "find" => find(arguments),
            "change" => change_all(arguments),
            "check" => {
                arguments.only(&["file"])?;
                let file = arguments.0.get("file").map(|_| arguments.file("file")).transpose()?;
                Ok(Tool::Check(file.unwrap_or_else(|| ".".into())))
            }
            "compare" => {
                arguments.only(&["old", "new"])?;
                Ok(Tool::Compare(arguments.file("old")?, arguments.file("new")?))
            }
            _ => Err(Failure::new(format!("there is no tool {name}"))),
        }
    }

    fn asked(&self) -> Asked {
        match self {
            Tool::Find { words, .. } => Asked::new(words, vec!["file", "path"], false),
            Tool::Change {
                file,
                flags,
                steps,
                creates,
                ..
            } => {
                let (_, words, names) = words_for(file, flags, steps);
                Asked::new(&words, names, *creates)
            }
            Tool::Check(file) => Asked::new(&words("lint", &[], &[file]), vec!["file"], false),
            Tool::Compare(old, new) => Asked::new(&words("diff", &[], &[old, new]), vec!["old", "new"], false),
        }
    }

    fn run(self) -> Result<String> {
        match self {
            Tool::Find { words, depth } => show(&call_of("paths", &words)?, depth),
            Tool::Change {
                file,
                flags,
                steps,
                creates,
                is_trial,
            } => {
                let (name, words, _) = words_for(&file, &flags, &steps);
                let call = call_of(name, &words)?;
                let steps = steps.into_iter().map(|step| step.work(&call));
                let request = Request {
                    steps: steps.collect::<Result<_>>()?,
                    choice: Choice::of_changes(&call)?,
                    options: SetOptions {
                        read_as: ReadAs::LikeBefore,
                        creates_path: creates,
                    },
                    is_trial,
                    has_json: true,
                    is_secret: false,
                    rules: Rules::default(),
                };
                changed(&call, &file, &request)
            }
            Tool::Check(file) => check(&file),
            Tool::Compare(old, new) => compare(&old, &new),
        }
    }
}

fn find(arguments: Arguments) -> Result<Tool> {
    arguments.only(&["file", "path", "where", "without", "document", "depth"])?;
    let (file, flags) = (arguments.file("file")?, arguments.choice()?);
    let path = arguments.text("path")?.filter(|path| !path.is_empty());
    let rest: Vec<&str> = [file.as_str()].into_iter().chain(path.as_deref()).collect();
    Ok(Tool::Find {
        words: words("paths", &flags, &rest),
        depth: arguments.depth()?,
    })
}

fn call_of(name: &str, words: &[String]) -> Result<Call> {
    let call = read_call(entry(name)?, words.to_vec())?;
    call.ok_or_else(|| Failure::new("the arguments cannot be read"))
}

/// The values, or an outline of them if they are too many.
fn show(call: &Call, depth: Option<usize>) -> Result<String> {
    const DEEPEST_OUTLINE: usize = 3;
    let outlines = (1..depth.unwrap_or(usize::MAX).min(DEEPEST_OUTLINE + 1))
        .rev()
        .map(Some);
    let mut all: Vec<Rows> = [depth]
        .into_iter()
        .chain(outlines)
        .map(|depth| Rows::new(depth, LARGEST_ANSWER))
        .collect();
    let done = show_values(call, |file, is_one| {
        let known = Known::of(file.tree);
        all.iter_mut().for_each(|rows| rows.add(file, &known, is_one));
    });
    let fitting = all.iter().position(|rows| rows.left_out == 0);
    let Some(rows) = fitting.map_or(all.last(), |number| all.get(number)) else {
        return done.map(|()| String::new());
    };
    match done {
        Err(failure) if rows.text.is_empty() => return Err(failure),
        Err(failure) => failure.messages.iter().for_each(|message| say_note(&message.text)),
        Ok(()) => {}
    }
    rows.say();
    if let Some(steps) = rows.depth.filter(|_| rows.depth != depth) {
        let steps = plural(steps, "step");
        say_note(format!(
            "this is too much for one answer, so this is an outline that is {steps} deep. A path shows what is below it"
        ));
    }
    if rows.left_out > 0 {
        let rows = plural(rows.left_out, "more row");
        say_note(format!(
            "{rows} left out, because an answer has an end. Name one file and a longer path"
        ));
    }
    Ok(if rows.text.is_empty() && rows.left_out == 0 {
        "no values\n".into()
    } else {
        rows.text.clone()
    })
}

/// A finding of `lint` or `validate`.
struct Found {
    file: String,
    document: Option<String>,
    line: i64,
    text: String,
}

fn findings(json: &str) -> Vec<Found> {
    let whole = format!("{{\"all\": {json}}}");
    let tree = parse(&whole);
    let all = tree.as_ref().and_then(Field::of).and_then(|map| map.get("all"));
    let found = |field: Field| {
        let text = |name: &str| field.get(name).and_then(Field::text);
        let line = field.get("line").and_then(Field::number).unwrap_or(1);
        let message = [text("message"), text("fix")].map(Option::unwrap_or_default).join(" ");
        let words = format!("{}: {}", text("rule").unwrap_or_default(), message.trim());
        Found {
            file: text("file").unwrap_or_default(),
            document: text("document"),
            line,
            text: format!(
                "{}\t{line}\t{}",
                text("path").unwrap_or_else(|| "-".into()),
                visible(&words)
            ),
        }
    };
    all.map(Field::items)
        .unwrap_or_default()
        .into_iter()
        .map(found)
        .collect()
}

fn check(file: &str) -> Result<String> {
    let mut found = findings(&run("lint", &[], &[file])?);
    // most files have no schema, and that is no mistake
    let compared = run("validate", &[], &[file]).unwrap_or_else(|failure| {
        failure.messages.iter().for_each(|message| say_note(&message.text));
        "[]".into()
    });
    found.extend(findings(&compared));
    found.sort_by(|one, two| (&one.file, one.line).cmp(&(&two.file, two.line)));
    let (mut text, mut last) = (String::new(), None);
    for (number, one) in found.iter().enumerate() {
        let place = (&one.file, &one.document);
        let mut lines = String::new();
        if last.is_none_or(|(file, _)| file != place.0) {
            lines = format!("file: {}\n", visible(&one.file));
        }
        if last != Some(place) {
            lines.extend(
                one.document
                    .as_ref()
                    .map(|name| format!("document: {}\n", visible(name))),
            );
        }
        last = Some(place);
        lines.push_str(&one.text);
        lines.push('\n');
        if text.len() + lines.len() > LARGEST_ANSWER {
            let left_out = plural(found.len() - number, "more finding");
            say_note(format!(
                "{left_out} left out, name one file, or a folder with fewer files"
            ));
            break;
        }
        text.push_str(&lines);
    }
    Ok(text)
}

fn compare(old: &str, new: &str) -> Result<String> {
    let text = run("diff", &[], &[old, new])?;
    if text.len() <= LARGEST_ANSWER {
        return Ok(text);
    }
    let all: Vec<&str> = text.lines().filter(|line| line.starts_with("    {")).collect();
    let mut length = 0;
    let fitting = all.iter().map(|line| line.trim_end_matches(',')).take_while(|line| {
        length += line.len() + 2;
        length < LARGEST_ANSWER - 100
    });
    let shown: Vec<&str> = fitting.collect();
    // the list ends early itself if there are very many
    let is_all = !text.contains("\n  \"complete\": false,\n");
    let at_least = if is_all { "" } else { "at least " };
    let left_out = plural(all.len() - shown.len(), "more difference");
    say_note(format!(
        "{at_least}{left_out} left out, find shows the parts of each file"
    ));
    Ok(format!(
        "{{\n  \"complete\": false,\n  \"differences\": [\n{}\n  ]\n}}\n",
        shown.join(",\n")
    ))
}

/// All steps together are one change: if one of them does not work, no file changes.
fn change_all(arguments: Arguments) -> Result<Tool> {
    arguments.only(&["file", "changes", "where", "without", "document", "create", "dry_run"])?;
    let (file, flags) = (arguments.file("file")?, arguments.choice()?);
    let steps = arguments.list("changes")?.into_iter().map(Step::read);
    let steps: Vec<Step> = steps.collect::<Result<_>>()?;
    if steps.is_empty() {
        return Err(Failure::new("changes is empty, so there is nothing to do"));
    }
    Ok(Tool::Change {
        file,
        flags,
        steps,
        creates: arguments.is_on("create")?,
        is_trial: arguments.is_on("dry_run")?,
    })
}

fn changed(call: &Call, file: &str, request: &Request) -> Result<String> {
    change(call, file, request)?;
    let text = take_output();
    if text.len() > LARGEST_ANSWER {
        let (count, what) = (
            text.matches("\"change\": ").count(),
            if request.is_trial { "would change" } else { "changed" },
        );
        say_note(format!("{} {what}, too many to list them", plural(count, "value")));
        return Ok(format!("{{\"written\": {}}}\n", !request.is_trial));
    }
    Ok(text)
}

struct Step {
    path: String,
    what: What,
}

enum What {
    Set(String, Form),
    Delete,
    Rename(String),
}

impl Step {
    fn read(field: Field) -> Result<Step> {
        if !field.is_map() {
            return Err(Failure::new("each change has to be a map with op and path"));
        }
        let arguments = Arguments(field);
        arguments.only(&["op", "path", "value"])?;
        let path = arguments.needed("path")?;
        let value = field.entry("value");
        let what = match (arguments.needed("op")?.as_str(), value) {
            ("set", Some(value)) => match value.text() {
                Some(text) => What::Set(text, Form::Text),
                None => What::Set(value.raw().to_string(), Form::Json),
            },
            ("delete", None) => What::Delete,
            ("rename", Some(value)) => match value.text() {
                Some(name) => What::Rename(name),
                None => return Err(Failure::new(format!("{path}: value has to be the new name as a text"))),
            },
            ("delete", Some(_)) => return Err(Failure::new(format!("{path}: delete takes no value"))),
            ("set" | "rename", None) => return Err(Failure::new(format!("{path}: value is missing"))),
            _ => return Err(Failure::new(format!("{path}: op has to be set, delete or rename"))),
        };
        Ok(Step { path, what })
    }

    fn work(self, call: &Call) -> Result<Work> {
        let wanted = Wanted::path(call, &self.path)?;
        Ok(match self.what {
            What::Set(value, form) => Work::Set { wanted, value, form },
            What::Delete => Work::Delete { wanted },
            What::Rename(name) => Work::Rename { wanted, name },
        })
    }
}

/// The command that does nearly the same, for the tips in a message, and the argument behind each of its words.
fn words_for(file: &str, flags: &[String], changes: &[Step]) -> (&'static str, Vec<String>, Vec<&'static str>) {
    let (mut name, mut rest, mut names) = ("delete", vec![file], vec!["file"]);
    for step in changes {
        rest.push(&step.path);
        names.push("path");
        match &step.what {
            What::Set(value, _) => {
                name = "set";
                rest.push(value);
                names.push("value");
            }
            What::Rename(new) if changes.len() == 1 => {
                name = "rename";
                rest.push(new);
                names.push("value");
            }
            What::Rename(_) | What::Delete => {}
        }
    }
    (name, words(name, flags, &rest), names)
}
