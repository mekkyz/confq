//! Says with the arguments of a tool what a message says with commands and flags. An agent behind `confq mcp` has no terminal.

use super::find;
use crate::command_line::{HIDDEN_VALUE, MARKS, flags};
use crate::output::one_line;
use confq_core::json::string;
use confq_core::parse;
use confq_core::program::PROGRAM;
use std::collections::HashSet;

/// A command as somebody would type it.
#[derive(Clone, Default, Debug)]
struct Spoken {
    /// Empty if only flags or a path are named.
    command: String,
    words: Vec<String>,
    conditions: [Vec<String>; 2],
    document: Option<String>,
    depth: Option<String>,
    creates: bool,
}

const CONDITIONS: [&str; 2] = ["where", "without"];

impl Spoken {
    /// `None` for a flag that no tool has.
    fn read(words: &[String]) -> Option<Spoken> {
        let mut spoken = Spoken::default();
        let mut words = words.iter().peekable();
        if words.next_if(|word| *word == PROGRAM).is_some() {
            spoken.command.clone_from(words.next()?);
        } else if words.peek().is_some_and(|word| *word == "curl") {
            return None;
        }
        let mut has_flags = true;
        while let Some(word) = words.next() {
            let Some(flag) = word.strip_prefix("--").filter(|_| has_flags) else {
                spoken.words.push(word.clone());
                continue;
            };
            let (flag, value) = flag
                .split_once('=')
                .map_or((flag, None), |(flag, value)| (flag, Some(value.to_string())));
            let mut value = || value.clone().or_else(|| words.next().cloned());
            match flag {
                "" => has_flags = false,
                "where" => spoken.conditions[0].push(value()?),
                "without" => spoken.conditions[1].push(value()?),
                "document" => spoken.document = value(),
                "depth" => spoken.depth = value(),
                "create" => spoken.creates = true,
                "format" => drop(value()),
                // `find` shows them in any case
                "path" | "comments" | "dry-run" => {}
                _ => return None,
            }
        }
        Some(spoken)
    }

    fn tool(&self) -> Option<&'static str> {
        Some(match self.command.as_str() {
            "get" | "paths" => "find",
            "set" | "delete" | "rename" => "change",
            "lint" | "validate" => "check",
            "diff" => "compare",
            _ => return None,
        })
    }

    /// The flags as arguments, without the ones that are the same in `asked`.
    fn flags_beside(&self, asked: &Spoken) -> Vec<String> {
        let mut arguments = Vec::new();
        for ((name, conditions), others) in CONDITIONS.iter().zip(&self.conditions).zip(&asked.conditions) {
            if conditions != others && !conditions.is_empty() && !conditions.iter().any(is_hidden) {
                let all: Vec<String> = conditions.iter().map(|condition| string(condition)).collect();
                arguments.push(format!("\"{name}\": [{}]", all.join(", ")));
            }
        }
        if let Some(document) = self.document.as_ref().filter(|_| self.document != asked.document) {
            arguments.push(argument("document", document));
        }
        if let Some(depth) = self.depth.as_ref().filter(|_| self.depth != asked.depth) {
            arguments.push(format!("\"depth\": {depth}"));
        }
        if self.creates && !asked.creates {
            arguments.push("\"create\": true".into());
        }
        arguments
    }

    /// The call of a tool from its start.
    fn whole(&self) -> Option<String> {
        let tool = self.tool()?;
        let words: Vec<&str> = self.words.iter().map(String::as_str).collect();
        let mut arguments = match (tool, words.as_slice()) {
            _ if words.iter().any(is_hidden) => return None,
            ("find" | "check", [file]) => vec![argument("file", file)],
            ("find", [file, path]) => vec![argument("file", file), argument("path", path)],
            ("compare", [old, new]) => vec![argument("old", old), argument("new", new)],
            ("change", [file, path, value @ ..]) if value.len() <= 1 => {
                let op = argument("op", &self.command);
                let fields = [op, argument("path", path)].into_iter();
                let fields = fields.chain(value.iter().map(|value| argument("value", value)));
                let step = fields.collect::<Vec<_>>().join(", ");
                vec![argument("file", file), format!("\"changes\": [{{{step}}}]")]
            }
            _ => return None,
        };
        arguments.extend(self.flags_beside(&Spoken::default()));
        Some(format!("{tool} {{{}}}", arguments.join(", ")))
    }
}

fn argument(name: &str, value: &str) -> String {
    format!("\"{name}\": {}", string(value))
}

fn is_hidden(word: impl AsRef<str>) -> bool {
    word.as_ref().contains(HIDDEN_VALUE)
}

/// The call that a message is about.
pub(super) struct Asked {
    spoken: Spoken,
    /// The argument behind each word, such as `file`.
    names: Vec<&'static str>,
    flags: HashSet<String>,
}

impl Asked {
    /// `names` are the arguments behind the words that are no flags.
    pub(super) fn new(words: &[String], names: Vec<&'static str>, creates: bool) -> Asked {
        let whole: Vec<String> = [PROGRAM.to_string()].into_iter().chain(words.iter().cloned()).collect();
        let spoken = Spoken::read(&whole).unwrap_or_default();
        Asked {
            spoken: Spoken { creates, ..spoken },
            names,
            flags: flags().into_iter().collect(),
        }
    }

    /// The arguments that are other ones in this command, or the whole call of another tool.
    fn as_arguments(&self, command: &str) -> Option<String> {
        let new = Spoken::read(&split(command))?;
        let asked = &self.spoken;
        let is_same_tool = new.tool() == asked.tool() && (new.tool() != Some("change") || new.command == asked.command);
        if !new.command.is_empty() && !is_same_tool {
            return new.whole();
        }
        let mut arguments = Vec::new();
        if new.command.is_empty() {
            arguments.extend(new.words.iter().map(|path| argument("path", path)));
        } else if new.words.len() < asked.words.len() {
            return None;
        }
        for (number, word) in new.words.iter().enumerate().filter(|_| !new.command.is_empty()) {
            if asked.words.get(number) != Some(word) && !is_hidden(word) {
                let name = self.names.get(number).copied();
                arguments.push(argument(name.or((number == 1).then_some("path"))?, word));
            }
        }
        arguments.extend(new.flags_beside(asked));
        if arguments.is_empty() {
            return None;
        }
        let mut said = arguments.join(", ");
        if asked.document.is_some() && new.document.is_none() && !new.command.is_empty() {
            said.push_str(", without \"document\"");
        }
        Some(said)
    }

    /// `None` for a tip that no tool can follow.
    pub(super) fn tip(&self, text: &str) -> Option<String> {
        if text.contains("github.com/mikefarah/yq") {
            return None;
        }
        let [start, end] = MARKS;
        let is_alone = text.starts_with(start) && text.ends_with(end);
        let said = self.with_arguments(text, |_, _| None)?;
        Some(if is_alone { format!("use {said}") } else { said })
    }

    /// A message without the part that names a command which no tool has. `None` if nothing is left.
    pub(super) fn message(&self, text: &str) -> Option<String> {
        self.with_arguments(text, without_part)
    }

    fn with_arguments(&self, text: &str, cut: impl Fn(&str, (usize, usize)) -> Option<String>) -> Option<String> {
        let [start, end] = MARKS;
        // a letter that no text has stands for each command, so that nothing in it is taken for a flag
        let mut said = Vec::new();
        let mut text = text.to_string();
        while let Some(at) = text.find(start) {
            let (before, rest) = (text.get(..at)?, text.get(at + start.len_utf8()..)?);
            let (command, behind) = rest.split_once(end).unwrap_or((rest, ""));
            text = match self.as_arguments(command) {
                Some(arguments) => {
                    let letter = char::from_u32(0xE100 + u32::try_from(said.len()).ok()?)?;
                    said.push((letter, arguments));
                    format!("{before}{letter}{behind}")
                }
                None => cut(&format!("{before}{behind}"), (at, at))?,
            };
        }
        while let Some(place) = command_in(&text) {
            text = cut(&text, place)?;
        }
        let mut from = 0;
        while let Some((at, flag)) = self.flag_in(&text, from) {
            let place = (at, at + 2 + flag.len());
            let name = match flag.as_str() {
                "create" => "\"create\": true",
                "dry-run" => "dry_run",
                "where" | "without" | "document" | "depth" => flag.as_str(),
                _ => {
                    text = cut(&text, place)?;
                    continue;
                }
            };
            text.replace_range(place.0..place.1, name);
            from = at + name.len();
        }
        for (letter, arguments) in said {
            text = text.replace(letter, &arguments);
        }
        Some(text)
    }

    /// The first flag of confq behind this place.
    fn flag_in(&self, text: &str, from: usize) -> Option<(usize, String)> {
        text.get(from..)?.match_indices("--").find_map(|(at, _)| {
            let at = from + at;
            let is_start = text
                .get(..at)?
                .chars()
                .next_back()
                .is_none_or(|letter| " '(".contains(letter));
            let rest = text.get(at + 2..)?;
            let is_letter = |letter: char| letter.is_ascii_lowercase() || letter == '-';
            let flag = rest.split(|letter| !is_letter(letter)).next()?;
            (is_start && self.flags.contains(flag)).then(|| (at, flag.to_string()))
        })
    }
}

/// Where the text names a command such as `confq lint`, with the quote in front of it.
fn command_in(text: &str) -> Option<(usize, usize)> {
    let start = format!("{PROGRAM} ");
    text.match_indices(&start).find_map(|(at, _)| {
        let rest = text.get(at + start.len()..)?;
        let name = rest.split(|letter: char| !letter.is_ascii_lowercase()).next()?;
        let is_command = name != "mcp" && find(name).is_some();
        is_command.then_some((at, at + start.len() + name.len()))
    })
}

/// The text without the part between two commas, colons or full stops that has this place in it. `None` if nothing is left.
fn without_part(text: &str, (start, end): (usize, usize)) -> Option<String> {
    const BEFORE: [&str; 5] = [", ", ": ", ". ", "; ", "\n"];
    const BEHIND: [&str; 4] = [", ", ". ", "; ", "\n"];
    let before = text.get(..start)?;
    let behind = text.get(end..)?;
    let before = BEFORE.iter().filter_map(|mark| before.rfind(mark)).max()?;
    let behind = BEHIND.iter().filter_map(|mark| behind.find(mark)).min();
    let behind = behind.map_or("", |at| text.get(end + at..).unwrap_or_default());
    let stop = if behind.is_empty() && text.ends_with('.') {
        "."
    } else {
        ""
    };
    let left = format!("{}{behind}{stop}", text.get(..before)?);
    // only the name of a file says nothing
    left.trim().contains(' ').then_some(left)
}

/// The words of a command in which the ones with special letters are JSON.
fn split(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = command.trim_start();
    while !rest.is_empty() {
        let end = if rest.starts_with('"') {
            end_of_json(rest)
        } else {
            rest.find(' ').unwrap_or(rest.len())
        };
        let (word, behind) = rest.split_at_checked(end).unwrap_or((rest, ""));
        words.push(if word.starts_with('"') {
            let tree = parse(word);
            let root = tree.documents().first().and_then(|document| document.root);
            root.map_or_else(|| word.to_string(), |root| tree.value(root).into_owned())
        } else {
            word.to_string()
        });
        rest = behind.trim_start();
    }
    words
}

fn end_of_json(text: &str) -> usize {
    let mut is_escaped = false;
    let end = text.char_indices().skip(1).find(|(_, letter)| {
        let is_end = *letter == '"' && !is_escaped;
        is_escaped = *letter == '\\' && !is_escaped;
        is_end
    });
    end.map_or(text.len(), |(at, _)| at + 1)
}

/// As many of these lines as fit, and how many are left out.
pub(super) fn some_lines(lines: Vec<String>, most: usize) -> Vec<String> {
    const LONGEST: usize = 1000;
    let count = lines.len();
    let mut length = 0;
    let shown = lines.into_iter().map(|line| match line.len() > LONGEST {
        true => one_line(&line, LONGEST),
        false => line,
    });
    let mut shown: Vec<String> = shown
        .take_while(|line| {
            length += line.len() + 1;
            length <= most
        })
        .collect();
    if shown.len() < count {
        shown.push(format!("and {} more lines", count - shown.len()));
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(words: &[&str], names: Vec<&'static str>) -> Asked {
        let words: Vec<String> = words.iter().map(ToString::to_string).collect();
        Asked::new(&words, names, false)
    }

    fn marked(text: &str) -> String {
        let [start, end] = MARKS;
        text.replace('<', &start.to_string()).replace('>', &end.to_string())
    }

    #[test]
    fn a_tip_names_the_arguments_that_are_different() {
        let find = asked(
            &["paths", "--format=json", "--where=a=1", "--", "a.yml", "wbe"],
            vec!["file", "path"],
        );
        for (tip, expected) in [
            (
                "did you mean <confq get a.yml --where=a=1 \"web[0].a b\">",
                Some("did you mean \"path\": \"web[0].a b\""),
            ),
            (
                "<confq paths --format=json --where=a=1 --document \"a \\\"b\" -- a.yml wbe>",
                Some("use \"document\": \"a \\\"b\""),
            ),
            (
                "<confq paths --where=a=1 --where b=2 -- b.yml wbe>",
                Some("use \"file\": \"b.yml\", \"where\": [\"a=1\", \"b=2\"]"),
            ),
            (
                "such as <--where kind=Deployment>",
                Some("such as \"where\": [\"kind=Deployment\"]"),
            ),
            ("<confq edit a.yml web> opens this part", None),
            ("<confq set a.yml web 1 --yaml> replaces it", None),
            ("<confq paths --where=a=1 -- a.yml wbe>", None),
            (
                "<confq set a.yml web 1> adds it",
                Some(
                    "change {\"file\": \"a.yml\", \"changes\": [{\"op\": \"set\", \"path\": \"web\", \"value\": \"1\"}]} adds it",
                ),
            ),
            ("confq merge a.yml names them", None),
            ("--text keeps it", None),
            ("leave out --document", Some("leave out document")),
            ("--create adds it", Some("\"create\": true adds it")),
            ("a value --other is fine", Some("a value --other is fine")),
        ] {
            assert_eq!(find.tip(&marked(tip)).as_deref(), expected, "{tip}");
        }
        let change = asked(&["set", "--", "a.yml", "a", "<value>"], vec!["file", "path", "value"]);
        assert_eq!(
            change.tip(&marked("<confq set -- a.yml b \"\u{E000}\">")).as_deref(),
            Some("use \"path\": \"b\", \"value\": \"\u{E000}\"")
        );
    }

    #[test]
    fn a_message_loses_only_the_part_with_a_command() {
        let asked = asked(&["paths", "--", "a.yml"], vec!["file"]);
        for (text, expected) in [
            (
                "a.yml: 8 is a number, use --text to keep it a text",
                Some("a.yml: 8 is a number"),
            ),
            (
                "only names, 'confq get FILE NAME' shows one, and more",
                Some("only names, and more"),
            ),
            (
                "Nothing was written, confq lint a.yml --repair writes it.",
                Some("Nothing was written."),
            ),
            ("x is online: <curl -fLO y> gets it", Some("x is online")),
            ("a.yml: <confq edit a.yml> opens it", None),
            ("confq cannot read this", Some("confq cannot read this")),
            ("confq mcp shows none", Some("confq mcp shows none")),
            ("--create needs --where", Some("\"create\": true needs where")),
        ] {
            assert_eq!(asked.message(&marked(text)).as_deref(), expected, "{text}");
        }
    }
}
