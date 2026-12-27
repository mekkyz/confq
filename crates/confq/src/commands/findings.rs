//! What `lint` and `validate` have in common: their words, and how they show findings.

use super::{language, option};
use crate::command_line::Call;
use crate::failure::{Answer, Failure, Result};
use crate::files::Options;
use crate::input::{STANDARD_INPUT, is_same_file};
use crate::output::{Colour, Ink, plural, print_bytes, say};
use crate::search::{FoundFile, find_most_yaml, find_with_projects};
use crate::writing::write_named;
use clap::{Arg, ArgAction, Command, ValueHint};
use confq_core::lint::{AnyRule, Checked, Finding, Format};
use confq_core::text::visible;
use confq_core::{Problem, is_yaml_name};
use std::str::FromStr;

pub(super) fn findings_arguments(command: Command) -> Command {
    command
        .arg(
            Arg::new("files")
                .value_name("FILE")
                .num_args(0..)
                .value_hint(ValueHint::AnyPath)
                .help("Files, folders or patterns, - is standard input"),
        )
        .arg(option("format", "FORMAT", "text, json, github, gitlab, sarif or junit"))
        .arg(option("output", "FILE", "Write the findings into this file").value_hint(ValueHint::FilePath))
        .arg(language())
        .arg(ignore())
        .arg(
            option(
                "exclude",
                "NAME,...",
                "Leave out files and folders with these names,\nalso patterns and paths such as charts/*/templates",
            )
            .action(ArgAction::Append)
            .value_delimiter(','),
        )
}

pub(super) fn ignore() -> Arg {
    option("ignore", "RULE,...", "Leave out the findings of these rules")
        .action(ArgAction::Append)
        .value_delimiter(',')
}

pub(super) fn format(call: &Call) -> Result<Format> {
    let Some(name) = call.value("format") else {
        return Ok(Format::default());
    };
    let mut formats = Format::ALL.into_iter();
    formats.find(|format| format.name() == name).ok_or_else(|| {
        let message = format!("--format is text, json, github, gitlab, sarif or junit, not \"{name}\"");
        call.unknown_word(message, &name, &Format::ALL.map(Format::name))
    })
}

/// The file for the report. It takes the place of an old one, so it can be none of the files that were asked about.
pub(super) fn output(call: &Call, names: &[String]) -> Result<Option<String>> {
    let Some(output) = call.value("output").filter(|output| output != STANDARD_INPUT) else {
        return Ok(None);
    };
    // for many programs, this flag names the format
    if Format::ALL.iter().any(|format| format.name() == output) {
        let failure = Failure::wrong_use(format!("--output names a file, and {output} is a format"));
        return Err(failure.tip(call.did_you_mean_flag(("--output", &output), &["--format", &output])));
    }
    if is_yaml_name(&output) || names.iter().any(|name| is_same_file(name, &output)) {
        let failure = Failure::wrong_use(format!("--output {output} would write the report over a file to check"));
        return Err(failure.tip("name a new file, such as --output report.xml"));
    }
    if call.has("dry-run") {
        return Err(Failure::wrong_use(
            "--output writes a file and --dry-run writes nothing, so they do not go together",
        ));
    }
    Ok(Some(output))
}

/// Stops if the report would take the place of something else than an older report.
pub(super) fn check_replaced(output: &str) -> Result<()> {
    // something such as /dev/stderr is no file that can get lost
    let is_file = std::fs::metadata(output).is_ok_and(|found| found.is_file());
    if is_file && !std::fs::read_to_string(output).is_ok_and(|text| is_report(&text)) {
        let failure = Failure::new(format!(
            "{output} is there and is no report of confq, so it stays as it is"
        ));
        return Err(failure.tip("name a new file, or delete this one first"));
    }
    Ok(())
}

/// True for a text that `lint` or `validate` has written, in any format, also for one without findings.
fn is_report(text: &str) -> bool {
    let has_all = |line: &str, parts: &[&str]| parts.iter().all(|part| line.contains(part));
    let mut lines = text.lines().filter(|line| !line.trim().is_empty()).peekable();
    let Some(first) = lines.peek().copied() else {
        return true;
    };
    match first {
        "[]" => text.trim() == "[]",
        "[" => {
            let start: String = lines.skip(1).take(8).collect();
            has_all(&start, &["\"file\": ", "\"line\": ", "\"rule\": \"", "\"fix\": "])
                || has_all(&start, &["\"check_name\": \"", "\"fingerprint\": \""])
        }
        "{" => text.contains("\"informationUri\": \"https://github.com/mekkyz/confq\""),
        _ if first.starts_with("<?xml ") => text.contains("\n<testsuites name=\"confq\" "),
        _ => {
            let is_text = |line: &str| line.ends_with(')') && has_place(line);
            let is_github = |line: &str| {
                let is_command = line.starts_with("::error file=") || line.starts_with("::warning file=");
                is_command && has_all(line, &[",line=", ",col=", ",title="])
            };
            lines.all(|line| is_text(line) || is_github(line))
        }
    }
}

/// True for a line with `:3:14: ` in it.
fn has_place(line: &str) -> bool {
    let is_number = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    line.match_indices(": ").any(|(end, _)| {
        let mut parts = line.get(..end).unwrap_or_default().rsplitn(3, ':');
        is_number(parts.next()) && is_number(parts.next()) && parts.next().is_some()
    })
}

/// Shows the findings, or writes them into the file of `--output`.
pub(super) fn show<Rule: AnyRule>(
    format: Format,
    checked: &[Checked<Rule>],
    excerpts: &[String],
    output: Option<&str>,
) -> Result<()> {
    let options = Options {
        force: true,
        ..Options::default()
    };
    match output {
        Some(output) => write_named(output, format.write(checked), None, &options).map(drop),
        None if excerpts.is_empty() => print_bytes(format.write(checked).as_bytes()),
        None => print_bytes(excerpts.concat().as_bytes()),
    }
}

/// The rules behind `--ignore`.
pub(super) fn ignored<Rule: FromStr<Err = Problem>>(call: &Call) -> Result<Vec<Rule>> {
    let wrong = |problem: Problem| Failure::wrong_use(format!("--ignore: {}", problem.message)).tip(problem.hint);
    let names = call.values("ignore");
    names.iter().map(|name| name.trim().parse().map_err(wrong)).collect()
}

/// Every file once, sorted by name. What cannot be read is a failure, but the other files are still checked.
pub(super) fn names(call: &Call, words: &[String], failures: &mut Vec<Failure>) -> Vec<String> {
    names_in(call, words, |word, excluded| {
        find_most_yaml(call, word, excluded, true, failures)
    })
}

/// The same for `validate`, where a folder also has its `Cargo.toml` and `pyproject.toml`.
pub(super) fn names_with_projects(call: &Call, words: &[String], failures: &mut Vec<Failure>) -> Vec<String> {
    names_in(call, words, |word, excluded| {
        find_with_projects(call, word, excluded, failures)
    })
}

fn names_in(call: &Call, words: &[String], mut find: impl FnMut(&str, &[String]) -> Vec<FoundFile>) -> Vec<String> {
    let mut names = Vec::new();
    let excluded: Vec<String> = call.values("exclude").iter().map(|name| name.trim().into()).collect();
    for word in words {
        if word == STANDARD_INPUT {
            names.push(word.clone());
            continue;
        }
        names.extend(find(word, &excluded).into_iter().map(|file| file.place));
    }
    names.sort();
    names.dedup();
    names
}

/// For a comment such as `# confq: ignore` with a wrong name behind it.
pub(super) fn wrong_comment(name: &str, problem: Problem) -> Failure {
    let line = problem.place.map(|place| format!("line {}: ", place.line));
    let message = format!("{name}: {}{}", line.unwrap_or_default(), problem.message);
    Failure::new(message).tip(problem.hint)
}

/// `how` can say what the files were compared with.
pub(super) fn say_summary<Rule: AnyRule>(checked: &[Checked<Rule>], count: usize, how: &str) -> Answer {
    let findings: usize = checked.iter().map(|file| file.findings.len()).sum();
    if findings == 0 {
        say(format!("no findings in {}{how}", plural(count, "file")));
        return Answer::Fine;
    }
    let with_findings = checked.iter().filter(|file| !file.findings.is_empty()).count();
    let place = if with_findings < count {
        format!("{with_findings} of {}", plural(count, "file"))
    } else {
        plural(with_findings, "file")
    };
    say(format!("{} in {place}{how}", plural(findings, "finding")));
    Answer::Different
}

/// The findings with their lines, for a person at a terminal.
pub(super) fn with_excerpts<Rule: AnyRule>(name: &str, findings: &[Finding<Rule>], text: &str) -> String {
    const LONGEST: usize = 100;
    let ink = Ink::for_data();
    let lines: Vec<&str> = text.lines().collect();
    let mut shown = String::new();
    for finding in findings {
        let (line, column) = (finding.place.line, finding.place.column);
        let place = format!("{}:{line}:{column}:", visible(name));
        let message = format!("{} {}", finding.message, finding.fix);
        shown.push_str(&format!(
            "{} {} ({})\n",
            ink.paint(Colour::Heading, &place),
            visible(&message).replace('\n', "\\n"),
            finding.rule
        ));
        let content = lines.get(line - 1).copied().unwrap_or_default();
        if text.is_empty() || content.chars().count() > LONGEST || visible(content) != content || content.contains('\t')
        {
            continue;
        }
        let length = if finding.end.line == line {
            finding.end.column.saturating_sub(column).max(1)
        } else {
            1
        };
        let number = format!("{line:>5} | ");
        let space = " ".repeat(column - 1);
        shown.push_str(&format!("{}{content}\n", ink.paint(Colour::Grey, &number)));
        shown.push_str(&format!(
            "{}{space}{}\n",
            ink.paint(Colour::Grey, "      | "),
            ink.paint(Colour::Yellow, &"^".repeat(length))
        ));
    }
    shown
}
