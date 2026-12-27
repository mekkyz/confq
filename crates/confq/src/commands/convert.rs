//! `confq convert`: write a file in another language.

use super::{Entry, Group, language, yaml_file};
use crate::command_line::Call;
use crate::failure::{Answer, Failure, Result};
use crate::files::Options;
use crate::input::{STANDARD_INPUT, Source, has_part};
use crate::output::{print_text, say, say_note};
use crate::writing::{private_mode, write_named};
use clap::{Arg, ArgAction, Command};
use confq_core::Target;
use confq_core::program::PROGRAM;
use std::path::Path;

pub(super) const ENTRY: Entry = Entry {
    name: "convert",
    group: Some(Group::TakeApart),
    line: "write a file as YAML, JSON or TOML",
    summary: "Write a file in another language, with the same data",
    text: "
FILE can be YAML, JSON, TOML, .env, INI or .properties, and it stays as it is.
The new text goes to standard output, or with -o to a file that is not there yet.
It is read again, and its data has to be the one of FILE.

Numbers keep their digits, also 1.10 and very long ones. In YAML, a text such as
no or 22:22 gets quotes, because programs with YAML 1.1 read something else.
Every value of .env, INI and .properties is a text.

Comments stay where the new language has a place for them. A note names all that
is lost: comments, anchors, tags, dates in JSON, and a null in TOML, whose key is
left out. With --strict, confq stops then and writes nothing.

A file with several documents, a template and HCL cannot be converted.",
    usage: "FILE --to yaml|json|toml [OPTIONS]",
    examples: "
  confq convert config.json --to yaml
  confq convert Cargo.toml --to json -o Cargo.json
  confq convert settings.yml --to toml --strict > settings.toml
  confq convert app.ini --to yaml",
    define,
    run,
};

fn define(command: Command) -> Command {
    command
        .arg(yaml_file().help("The file, - is standard input"))
        .arg(
            Arg::new("to")
                .long("to")
                .value_name("LANGUAGE")
                .help("The new language: yaml, json or toml"),
        )
        .arg(
            Arg::new("output")
                .short('o')
                .long("output")
                .value_name("NEW-FILE")
                .help("The file to write, which may not be there yet"),
        )
        .arg(
            Arg::new("strict")
                .long("strict")
                .action(ArgAction::SetTrue)
                .help("Stop if something would be lost"),
        )
        .arg(language())
}

fn run(call: &Call) -> Result<Answer> {
    let name = call.needed("file", "FILE")?;
    let Some(word) = call.value("to") else {
        let message = "--to is missing, it is yaml, json or toml";
        return Err(Failure::wrong_use(message));
    };
    let Some(target) = Target::of_word(&word) else {
        let message = format!("--to is yaml, json or toml, not \"{word}\"");
        return Err(call.unknown_word(message, &word, &["yaml", "json", "toml"]));
    };
    let output = call.value("output").filter(|output| output != STANDARD_INPUT);
    if let Some(output) = &output {
        // also for a link that leads nowhere
        if Path::new(output).symlink_metadata().is_ok() {
            let failure = Failure::new(format!(
                "{output} is there already, and {PROGRAM} convert overwrites nothing"
            ));
            return Err(failure.tip("choose another name, or delete it first"));
        }
    }
    let source = Source::read(call, &name)?;
    if has_part(&name, &source.text) {
        return Err(source.needs_whole(&call.command()));
    }
    let tree = source.any_tree()?;
    let converted = tree
        .convert(target)
        .map_err(|problem| Failure::from(problem).in_file(source.shown_name()))?;
    if call.has("strict") && !converted.lost.is_empty() {
        let message = format!("{} cannot hold all of it, so nothing is written", target.name());
        let failure = Failure::new(message).in_file(source.shown_name());
        return Err(converted
            .lost
            .iter()
            .fold(failure, |failure, lost| failure.tip(format!("lost: {lost}"))));
    }
    for lost in &converted.lost {
        say_note(format!("{}: lost: {lost}", source.shown_name()));
    }
    let Some(output) = output else {
        print_text(&converted.text)?;
        return Ok(Answer::Fine);
    };
    let options = Options {
        new_mode: private_mode([name.as_str()]),
        ..Options::default()
    };
    write_named(&output, &converted.text, None, &options)?;
    say(format!("created {output}"));
    Ok(Answer::Fine)
}
