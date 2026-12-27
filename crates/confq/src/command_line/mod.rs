//! Finds the command that is meant, reads its flags and explains mistakes.

mod call;
pub(crate) mod completion;
pub(crate) mod help;
mod mistakes;
mod numbers;
mod shells;

pub(crate) use call::{Call, HIDDEN_VALUE, command_in, corrected, example, shell_word, suggested};

use crate::commands::{self, ALL, Entry, library, look, tool};
use crate::failure::{Answer, Failure, Result};
use crate::language;
use crate::output::{has_printed, print_bytes, say_note};
use crate::view::Options;
use crate::writing::until_nobody_disturbs;
use clap::{Arg, ArgAction, Command};
use confq_core::program::PROGRAM;
use std::process::ExitCode;

/// Runs the command line. Exit codes: 0 fine, 1 a difference, a finding or a conflict, 2 wrong use or an error.
pub fn run() -> ExitCode {
    let given: Vec<_> = std::env::args_os().skip(1).collect();
    let arguments: Vec<String> = given.iter().map(|word| word.to_string_lossy().into_owned()).collect();
    let has_json_errors = commands::prints_errors_as_json(&arguments);
    // git gives the names of a file and of its branches, and they are only shown
    let is_from_git =
        arguments.first().is_some_and(|word| word == "merge") && arguments.iter().any(|word| word == "--git");
    if !is_from_git && given.iter().any(|word| word.to_str().is_none()) {
        return show(&Failure::new("an argument is not UTF-8 text"), PROGRAM, has_json_errors);
    }
    if completion::answer_shell(&arguments) {
        return ExitCode::SUCCESS;
    }
    let command = match arguments.first().and_then(|word| commands::find(word)) {
        Some(entry) => format!("{PROGRAM} {}", entry.name),
        None => PROGRAM.to_string(),
    };
    match start(arguments) {
        Ok(Answer::Fine) => ExitCode::SUCCESS,
        Ok(Answer::Different) => ExitCode::from(1),
        Err(failure) => show(&failure, &command, has_json_errors),
    }
}

fn show(failure: &Failure, command: &str, is_json: bool) -> ExitCode {
    failure.show(command);
    if is_json && !has_printed() {
        // if standard output is closed, the text on standard error is left
        let _ = print_bytes(failure.as_json().as_bytes());
    }
    ExitCode::from(if failure.is_difference { 1 } else { 2 })
}

fn start(arguments: Vec<String>) -> Result<Answer> {
    language::remember(&arguments);
    let Some(first) = arguments.first().cloned() else {
        return look::without_file(&Options::with_history());
    };
    if let Some(entry) = commands::find(&first) {
        return run_entry(entry, arguments);
    }
    match first.as_str() {
        "help" => help::show(arguments.get(1..).unwrap_or_default()),
        "-h" | "--help" => help::show(&[]),
        "-V" | "--version" => start(vec!["version".into()]),
        "--tool" => tool::answer(arguments.get(1..).unwrap_or_default()),
        "--library" => library::answer(arguments.get(1..).unwrap_or_default()),
        _ => look::file(arguments),
    }
}

pub(crate) fn run_entry(entry: &Entry, arguments: Vec<String>) -> Result<Answer> {
    match read_call(entry, arguments)? {
        Some(call) => {
            say_repeated(entry, &call);
            if WRITING.contains(&entry.name) {
                until_nobody_disturbs(|| (entry.run)(&call))
            } else {
                (entry.run)(&call)
            }
        }
        None => help::show(&[entry.name.to_string()]),
    }
}

/// The commands that work out a change of files again if somebody else was quicker. `edit` keeps what a person has typed.
const WRITING: [&str; 10] = [
    "combine", "delete", "lint", "merge", "move", "patch", "rename", "set", "sort", "split",
];

/// Names a flag that takes one value and got two different ones, because the first one does nothing.
fn say_repeated(entry: &Entry, call: &Call) {
    let command = (entry.define)(Command::new(entry.name));
    if entry.name == "delete" && call.has("whole") {
        // two documents are an error there
        return;
    }
    // the output already shows which format counts
    let names = command
        .get_arguments()
        .filter(|flag| takes_one_value(flag) && flag.get_long() != Some("format"));
    for name in names {
        let values = call.values(name.get_id().as_str());
        if values.iter().any(|value| Some(value) != values.last()) {
            let name = name.get_long().unwrap_or_default();
            say_note(format!(
                "--{name} is there more than once, and only the last one counts"
            ));
        }
    }
}

/// True for a flag such as `--output FILE`.
fn takes_one_value(flag: &Arg) -> bool {
    let is_single = flag.get_num_args().is_none_or(|count| count.max_values() == 1);
    flag.get_long().is_some() && is_single && matches!(flag.get_action(), ArgAction::Set)
}

/// The call with its flags and words, `None` if it asks for the help.
pub(crate) fn read_call(entry: &Entry, arguments: Vec<String>) -> Result<Option<Call>> {
    let protected = numbers::protect(entry.name, &arguments);
    let words = std::iter::once("confq").chain(protected.iter().map(String::as_str));
    let matches = match command().try_get_matches_from(words) {
        Ok(matches) => matches,
        Err(error) if error.kind() == clap::error::ErrorKind::DisplayHelp => return Ok(None),
        Err(error) => return Err(mistakes::explain(&error, entry, &arguments)),
    };
    let Some((_, matches)) = matches.subcommand() else {
        return Err(Failure::wrong_use("the command is missing"));
    };
    let call = Call::new(entry.name, arguments, matches.clone());
    language::check(&call, call.language().as_deref(), &call.files())?;
    Ok(Some(call))
}

/// A call without any words, for functions that need one for their tips.
pub(crate) fn empty_call(entry: &Entry) -> Call {
    let matches = definition(entry).try_get_matches_from([entry.name]);
    Call::new(entry.name, Vec::new(), matches.unwrap_or_default())
}

pub(crate) fn command() -> Command {
    let root = Command::new("confq")
        .disable_help_subcommand(true)
        .subcommand_required(true)
        .args_override_self(true)
        .about("Change YAML, JSON and TOML files without touching anything else in them");
    ALL.iter().fold(root, |root, entry| root.subcommand(definition(entry)))
}

/// Adds what all commands have in common.
fn definition(entry: &Entry) -> Command {
    let command = (entry.define)(Command::new(entry.name))
        .about(format!("{}\n\n{}", entry.summary, entry.text.trim()))
        .override_usage(entry.usage_lines().join("\n       "))
        .args_override_self(true)
        .disable_version_flag(true)
        .disable_help_flag(true)
        .after_help(format!("Examples:\n{}", entry.examples.trim_matches('\n')))
        .arg(
            Arg::new("help")
                .long("help")
                .short('h')
                .action(ArgAction::HelpShort)
                .help("Show this help"),
        );
    command
        .mut_args(|argument| {
            // the command itself can say more about a missing word
            let argument = argument.required(false);
            if takes_one_value(&argument) {
                // the last one counts, but all of them are known
                argument.action(ArgAction::Append)
            } else {
                argument
            }
        })
        .hide(entry.group.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_flags_are_defined_in_a_way_that_fits_together() {
        command().debug_assert();
    }
}
