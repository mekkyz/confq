//! What a name says about a file. A pipe has no name, so `--language` stands in for one.

use crate::command_line::Call;
use crate::failure::{Failure, Result};
use crate::input::{STANDARD_INPUT, shown_name};
use crate::places::Named;
use confq_core::program::PROGRAM;
use confq_core::suggest::closest;
use confq_core::{Style, Tree, parse_only_json};
use std::sync::OnceLock;

/// The words for each language, the one for messages first, and a name that stands for it.
const LANGUAGES: [(&[&str], &str); 13] = [
    (&["yaml", "yml"], "input.yml"),
    (&["json"], "input.json"),
    (&["jsonc"], "input.jsonc"),
    (&["json5"], "input.json5"),
    (&["jsonl", "ndjson"], "input.jsonl"),
    (&["toml"], "input.toml"),
    (&["hcl", "nomad"], "input.hcl"),
    (&["tf", "terraform", "tofu"], "input.tf"),
    (&["tfvars"], "input.tfvars"),
    (&["env", "dotenv"], ".env"),
    (&["ini"], "input.ini"),
    (&["gitconfig", "gitmodules"], ".gitconfig"),
    (&["markdown", "md"], "input.md"),
];

/// Endings of files that nobody would call YAML, and what they are.
const UNREAD: [(&[&str], &str); 13] = [
    (&["xml", "svg", "xsd", "csproj", "fsproj", "vbproj"], "XML"),
    (&["plist"], "a property list of Apple"),
    (&["html", "htm"], "HTML"),
    (&["kdl"], "KDL"),
    (&["csv", "tsv"], "a table such as CSV"),
    (&["properties"], "a file with Java properties"),
    (&["pkl"], "Pkl"),
    (&["cue"], "CUE"),
    (&["dhall"], "Dhall"),
    (&["nix"], "Nix"),
    (&["jsonnet", "libsonnet"], "Jsonnet"),
    (&["ron"], "RON"),
    (&["lua"], "Lua"),
];

/// A file whose words are not in the list, because it often has a password in it.
const NPMRC: (&str, &str) = ("npmrc", ".npmrc");

const FLAG: &str = "--language";

static GIVEN: OnceLock<&str> = OnceLock::new();

/// The first word for each language.
pub(crate) fn words() -> impl Iterator<Item = &'static str> {
    LANGUAGES.iter().filter_map(|(words, _)| words.first().copied())
}

fn name_for(word: &str) -> Option<&'static str> {
    let word = word.trim_start_matches('.').to_lowercase();
    let known = LANGUAGES
        .iter()
        .find(|(words, _)| words.contains(&word.as_str()))
        .map(|(_, name)| *name);
    known.or_else(|| (word == NPMRC.0).then_some(NPMRC.1))
}

/// Before the words are read, because no message about them can show a value of `.env`.
pub(crate) fn remember(arguments: &[String]) {
    let words: Vec<&String> = arguments.iter().take_while(|word| *word != "--").collect();
    // the last one counts
    let given = words.iter().enumerate().rev().find_map(|(place, word)| {
        let (flag, value) = word
            .split_once('=')
            .map_or((word.as_str(), None), |(flag, value)| (flag, Some(value)));
        let is_flag = flag.starts_with("--l") || closest(flag, [FLAG]).is_some();
        let next = || words.get(place + 1).map(|word| word.as_str());
        is_flag.then(|| value.or_else(next)).flatten()
    });
    if let Some(word) = given {
        // a call with a mistyped word stops, and its message hides the values too
        let _ = GIVEN.set(name_for(word).unwrap_or(".env"));
    }
}

/// Stops at a word that is no language, and at a call without a pipe.
pub(crate) fn check(call: &Call, word: Option<&str>, files: &[String]) -> Result<()> {
    let Some(word) = word else {
        return Ok(());
    };
    if name_for(word).is_none() {
        let known: Vec<&str> = words().collect();
        let message = format!("{FLAG} is one of {}, not \"{word}\"", known.join(", "));
        return Err(call.unknown_word(message, word, &known));
    }
    if !files.iter().any(|file| is_pipe(&Named::read(file).file)) {
        let message = format!("{FLAG} is only for standard input, the name of a file says what it is");
        return Err(Failure::wrong_use(message));
    }
    Ok(())
}

/// Also for `<(command)` in a shell.
fn is_pipe(name: &str) -> bool {
    const FOLDERS: [&str; 2] = ["/dev/fd/", "/proc/self/fd/"];
    name == STANDARD_INPUT || name == "/dev/stdin" || FOLDERS.iter().any(|folder| name.starts_with(folder))
}

/// The name that says how a file is read.
pub(crate) fn telling_name(name: &str) -> &str {
    let given = || GIVEN.get().copied();
    let is_shown = name == shown_name(STANDARD_INPUT);
    given().filter(|_| is_shown || is_pipe(name)).unwrap_or(name)
}

/// True for a pipe whose language is given.
pub(crate) fn is_given_for(name: &str) -> bool {
    GIVEN.get().is_some() && is_pipe(name)
}

/// For another command about the same pipe, such as `--language toml`.
pub(crate) fn flag_for(name: &str) -> Option<String> {
    let given = GIVEN.get().filter(|_| is_pipe(name))?;
    let word = LANGUAGES.iter().find(|(_, name)| name == given);
    let word = word.and_then(|(words, _)| words.first()).unwrap_or(&NPMRC.0);
    Some(format!("{FLAG} {word}"))
}

/// What a file is that confq does not read, such as KDL. `None` for any other name, and for a map or a list of YAML or JSON.
pub(crate) fn unread_format(name: &str, text: &str) -> Option<&'static str> {
    let (_, ending) = telling_name(name).rsplit_once('.')?;
    let ending = ending.to_lowercase();
    let known = UNREAD.iter().find(|(endings, _)| endings.contains(&ending.as_str()));
    let (_, format) = known?;
    let tree = parse_named(name, text);
    // { a = 1; } of another language is a map in brackets too
    let is_json = || tree.is_json() || parse_only_json(text).problems().is_empty();
    let is_read = |root| {
        let node = tree.node(root);
        node.is_collection() && (node.style != Style::Flow || is_json())
    };
    let mut roots = tree.documents().iter().filter_map(|document| document.root);
    let is_markup = text.trim_start().starts_with('<') && !text.trim_start().starts_with("<<");
    let is_yaml = tree.problems().is_empty() && !is_markup && roots.any(is_read);
    (!is_yaml && !tree.is_template()).then_some(format)
}

/// Why a file in such a format is refused.
pub(crate) fn unread(name: &str, format: &str) -> Failure {
    let message = format!("this is {format}, and {PROGRAM} does not read that");
    let tip = format!("{PROGRAM} reads YAML, JSON, TOML, HCL, .env and INI files");
    Failure::new(message).in_file(shown_name(name)).tip(tip)
}

pub(crate) fn is_markdown_name(name: &str) -> bool {
    confq_core::is_markdown_name(telling_name(name))
}

pub(crate) fn is_toml_name(name: &str) -> bool {
    confq_core::is_toml_name(telling_name(name))
}

pub(crate) fn parse_named<'text>(name: &str, text: &'text str) -> Tree<'text> {
    confq_core::parse_named(telling_name(name), text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use confq_core::Language;

    #[test]
    fn each_word_has_a_language() {
        for word in ["yaml", "YML", ".json", "terraform", "dotenv", ".env", "npmrc", "md"] {
            assert!(name_for(word).is_some(), "{word}");
        }
        for word in ["", "docker", "-"] {
            assert!(name_for(word).is_none(), "{word}");
        }
        let names: Vec<&str> = LANGUAGES.iter().map(|(_, name)| *name).collect();
        let other = |name: &&&str| !Language::of_name(name).is_yaml() || Language::of_name(name).json().is_named();
        assert_eq!(
            names.iter().filter(other).count(),
            names.len() - 2,
            "all but YAML and Markdown"
        );
        assert!(Language::of_name(NPMRC.1).has_passwords());
    }
}
