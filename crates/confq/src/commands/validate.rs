//! `confq validate`: do files fit the schemas of the programs that read them?

use super::built_in::BuiltIn;
use super::findings::{
    check_replaced, findings_arguments, format, ignored, names, names_with_projects, output, say_summary, show,
    with_excerpts, wrong_comment,
};
use super::fixes::{Fixed, fixed};
use super::judges::{File, Judges, Remarks};
use super::kustomize::Patches;
use super::schema_files::{SchemaFile, from_disk, read_definitions, read_schema, schema_of};
use super::{Entry, Group, dry_run, option, repairs, switch};
use crate::command_line::Call;
use crate::failure::{Answer, Failure, Result};
use crate::input::{STANDARD_INPUT, Source, needs_whole, settle, shown_name};
use crate::language::{is_markdown_name, is_toml_name};
use crate::output::{is_person_reading, plural, say, say_note, say_notes, some_of};
use crate::preview::Changes;
use crate::search::{hides_values, is_markdown_pattern};
use crate::secrets::hide_in;
use crate::writing::{save, save_unseen};
use clap::{Command, ValueHint};
use confq_core::lint::{Checked, Finding, Format, without_exceptions};
use confq_core::program::PROGRAM;
use confq_core::schema::{Rule, defines_kinds};
use confq_core::suggest::closest;
use confq_core::text::on_one_line;
use confq_core::{Tree, parse};
use std::cell::RefCell;
use std::path::Path;

pub(super) const ENTRY: Entry = Entry {
    name: "validate",
    group: Some(Group::Find),
    line: "do files fit Kubernetes, Compose, GitHub, GitLab, Helm or your schema?",
    summary: "Compare files with the schemas of the programs that read them",
    text: "
Names the line of each key or value that does not fit, and says what was probably
meant. No message shows a value of your files, because it could be a password.

confq has these schemas inside and never goes online:

  Kubernetes 1.31 to 1.38   each object, by its apiVersion and kind
  Compose                   files such as compose.yml
  GitHub                    .github/workflows, action.yml, .github/dependabot.yml
  GitLab                    .gitlab-ci.yml, *.gitlab-ci.yml and .gitlab/ci
  Helm                      Chart.yaml
  Kustomize 5.8             kustomization.yaml
  Cargo                     Cargo.toml
  Python                    pyproject.toml, with the tables of ruff, uv and others

--schema also takes the name of one of them, for a file with another name and for
standard input: kubernetes, compose, github-workflow, github-action,
github-dependabot, gitlab-ci, helm-chart, kustomization, cargo or pyproject.

A key of Kubernetes is only unknown if none of these versions has it, and a kind under
a version that it never had or no longer has comes with the right one. The others get
new keys at any time, so there a key that looks like no known one is only a note.

For other files, --schema names a JSON Schema, in JSON or YAML and in the drafts 4
to 2020-12. The files can be YAML, JSON, TOML, HCL, .env or INI. A file can also name
its schema in a comment at its top:

  # yaml-language-server: $schema=schema.json
  #:schema schema.json

For your own kinds of Kubernetes, the CustomResourceDefinitions among the files count
by themselves. Nothing is called missing then, because the cluster can add it. With
--schema, which names one or a folder with some, what they require has to be there.

Next to a values.yaml, values.schema.json is the schema, as in Helm. Nothing is
called missing there, because --set can bring it. Notes name what has no schema and
what could not be compared.

It also finds a name that is nowhere in the file, where the program refuses that: a
job in needs, a stage of GitLab, a volume of a pod, or a network of Compose. If a
Compose file can belong to other files, a note says so in place of findings, and a
pipeline of GitLab with an include is left out.

In a workflow of GitHub and in a Compose file, it finds what waits for itself, and
values that the program cannot read, such as a time of cron, a port, a size or a
duration.

An object of Kubernetes without a name is found too. Only a Pod or a Job that is alone
in its file can have none, because many programs start one from a file. Nothing is
missing in patches of Kustomize, in tests of kuttl and Chainsaw, and where ytt adds
something.

A comment such as '# confq: ignore unknown-key' allows a finding, as for lint, and
in JSON '// confq: ignore unknown-key'.

If you name a folder, all .yml and .yaml files, Cargo.toml and pyproject.toml in it and
below it are compared. A pattern such as '**/*.json' finds others. The exit code is 1 if
something does not fit, so a build server can stop there. With --strict, it is also 1 if
an object, a file or a part of a schema was not compared.

--fix repairs unknown keys and wrong values if only one thing can be meant. After each
repair, the file is compared again, and a repair that brings another finding is not
made. Look at it with --fix --dry-run first.

In a template (Helm, Jinja), only the keys and values that stand there are
compared. What an action writes is not known, so nothing is called missing. A
variable such as ${PORT} and a placeholder such as YOUR_KEY or <key> can be any
value. confq does not look at 'format' in a schema, and not at the rules in the
language CEL.",
    usage: "FILE... [--schema FILE] [OPTIONS]",
    examples: "
  confq validate k8s
  confq validate .gitlab-ci.yml
  confq validate web.yml --schema schema.json
  confq validate web.yml --schema schema.json --ignore wrong-value --format github
  confq validate '**/pyproject.toml'
  confq validate k8s --strict
  confq validate k8s --fix --dry-run
  helm template . | confq validate -
  docker compose config | confq validate - --schema compose",
    define,
    run,
};

fn define(command: Command) -> Command {
    let schema = option(
        "schema",
        "FILE",
        "A JSON Schema, CustomResourceDefinitions, or a name such as compose",
    )
    .value_hint(ValueHint::FilePath);
    findings_arguments(command.arg(schema))
        .arg(switch("strict", "Exit code 1 also if something was not compared"))
        .arg(switch("fix", "Repair typing mistakes that can only mean one thing"))
        .arg(dry_run("With --fix: only show it, write nothing"))
}

/// What `--schema` names.
enum Chosen {
    Nothing,
    /// One of the schemas inside of confq.
    BuiltIn(BuiltIn),
    Files(Vec<SchemaFile>),
}

impl Chosen {
    fn read(call: &Call, place: Option<&str>) -> Result<Chosen> {
        let Some(place) = place else { return Ok(Chosen::Nothing) };
        if let Some(schema) = BuiltIn::named(place) {
            return Ok(Chosen::BuiltIn(schema));
        }
        if Path::new(place).is_dir() {
            return Ok(Chosen::Files(read_definitions(call, place)?));
        }
        let names = BuiltIn::ALL.map(BuiltIn::word);
        read_schema(call, place).map(Chosen::Files).map_err(|failure| {
            // a name of a file has an ending or a folder
            let is_word =
                !Path::new(place).exists() && !place.contains(['.', '/', '\\', ':']) && place != STANDARD_INPUT;
            match closest(place, names).filter(|_| is_word) {
                Some(name) => failure.tip(format!("{name} is the name of a schema inside of {PROGRAM}")),
                None if is_word => failure.tip(format!("the schemas inside of {PROGRAM} are {}", names.join(", "))),
                None => failure,
            }
        })
    }

    fn files(&self) -> &[SchemaFile] {
        match self {
            Chosen::Files(files) => files,
            _ => &[],
        }
    }
}

/// The files that define kinds of Kubernetes, to compare the objects beside them. The program that reads the files does not need them
/// for anything else, so one that cannot be read is no failure here.
fn definitions_in(sources: &[Source]) -> Vec<(String, Tree<'_>)> {
    let candidates = sources
        .iter()
        .filter(|source| source.text.contains("CustomResourceDefinition") && !is_markdown_name(&source.name));
    let trees =
        candidates.filter_map(|source| Some((on_one_line(source.shown_name()).into_owned(), source.any_tree().ok()?)));
    trees.filter(|(_, tree)| defines_kinds(tree)).collect()
}

/// Compares files and remembers what the answer needs.
struct Comparison<'c, 't> {
    call: &'c Call,
    judges: &'c Judges<'t>,
    ignored: Vec<Rule>,
    patches: Patches,
    remarks: Remarks,
}

impl Comparison<'_, '_> {
    /// `None` if there is no schema for the file.
    fn findings(&mut self, source: &Source, tree: &Tree) -> Result<Option<Vec<Finding<Rule>>>> {
        let name = &on_one_line(source.shown_name());
        let file = File {
            place: &source.name,
            shown: name,
        };
        let read = from_disk(self.call);
        let found = self
            .judges
            .compare(&read, file, tree, &mut self.patches, &mut self.remarks);
        let Some(findings) = found else { return Ok(None) };
        let (mut findings, wrong_comments) = without_exceptions(tree, findings);
        if let Some(problem) = wrong_comments.into_iter().next() {
            return Err(wrong_comment(name, problem));
        }
        findings.retain(|finding| !self.ignored.contains(&finding.rule));
        Ok(Some(findings))
    }

    /// The file without the typing mistakes that can only mean one thing. `None` if there is none.
    fn fixed(&mut self, source: &Source, tree: &Tree, findings: &[Finding<Rule>]) -> Option<Fixed> {
        // what is only tried out says nothing
        let remarks = std::mem::take(&mut self.remarks);
        let this = RefCell::new(&mut *self);
        let compare = |source: &Source, tree: &Tree| this.borrow_mut().findings(source, tree).ok().flatten();
        let fixed = fixed(source, tree, findings, compare);
        self.remarks = remarks;
        fixed
    }
}

fn run(call: &Call) -> Result<Answer> {
    let words = call.values("files");
    if words.is_empty() {
        return Err(Failure::wrong_use("FILE is missing").tip("a . compares all files in this folder"));
    }
    let schema = call.value("schema");
    let has_input = words.iter().any(|word| word == STANDARD_INPUT);
    if schema.as_deref() == Some(STANDARD_INPUT) && has_input {
        return Err(Failure::wrong_use("FILE and --schema cannot both be standard input"));
    }
    let (is_fix, is_trial) = (call.has("fix"), call.has("dry-run"));
    if is_fix && has_input {
        return Err(Failure::wrong_use(
            "--fix changes files, so it cannot repair standard input",
        ));
    }
    let format = format(call)?;
    let ignored = ignored::<Rule>(call)?;
    let chosen = Chosen::read(call, schema.as_deref())?;
    let files = chosen.files();
    let trees: Vec<Tree> = files.iter().map(SchemaFile::tree).collect::<Result<_>>()?;
    let own = schema
        .as_deref()
        .filter(|_| !files.is_empty() && !trees.iter().any(defines_kinds));
    let mut failures = Vec::new();
    if let Some(word) = words.iter().find(|word| is_markdown_pattern(word)) {
        return Err(needs_whole(&call.command(), word));
    }
    // a schema of your own is for the files that it always was for
    let has_projects = match &chosen {
        Chosen::BuiltIn(schema) => schema.is_for_toml(),
        _ => own.is_none(),
    };
    let names = if has_projects {
        names_with_projects(call, &words, &mut failures)
    } else {
        names(call, &words, &mut failures)
    };
    if names.is_empty() {
        Failure::all(failures)?;
        return Err(
            Failure::new("there are no .yml or .yaml files to look at, and no Cargo.toml or pyproject.toml")
                .tip("other files are only found with a pattern, such as '**/*.json'"),
        );
    }
    let output = output(call, &names)?;
    output.as_deref().map_or(Ok(()), check_replaced)?;
    let mut sources = Vec::new();
    for name in &names {
        let settled = if is_fix && !is_trial {
            settle(name).map(|_| ())
        } else {
            Ok(())
        };
        match settled.and_then(|()| Source::read(call, name)) {
            Ok(source) => sources.push(source),
            Err(failure) => failures.push(failure),
        }
    }
    // reading them takes longer than the files of most people
    let is_used = |schema: &BuiltIn| {
        !schema.is_for_toml()
            || matches!(chosen, Chosen::BuiltIn(chosen) if chosen == *schema)
            || sources
                .iter()
                .any(|source| is_toml_name(&source.name) || source.text.contains("schemastore"))
    };
    let built_in = BuiltIn::ALL.into_iter().filter(is_used);
    let built_in: Vec<(BuiltIn, Tree)> = built_in.map(|schema| (schema, parse(schema.text()))).collect();
    let beside = definitions_in(if own.is_some() { &[] } else { &sources });
    let judges = match (own, &chosen) {
        (Some(place), _) => Judges::Own(schema_of(place, files, &trees)?, shown_name(place).to_string()),
        (None, Chosen::BuiltIn(only)) => Judges::with_found(&built_in, &trees, &beside, Some(*only))?,
        _ => Judges::with_found(&built_in, &trees, &beside, None)?,
    };
    let mut comparison = Comparison {
        call,
        judges: &judges,
        ignored,
        patches: Patches::default(),
        remarks: Remarks::default(),
    };
    let (mut checked, mut excerpts) = (Vec::new(), Vec::new());
    let (mut templates, mut left_out) = (Vec::new(), Vec::new());
    let mut repaired = Repaired::default();
    for source in &sources {
        if is_markdown_name(&source.name) {
            failures.push(source.needs_whole(&call.command()));
            continue;
        }
        let name = on_one_line(source.shown_name()).into_owned();
        let tree = match source.any_tree() {
            Ok(tree) => tree,
            Err(_) if source.is_for_later() || !words.contains(&source.name) && is_toml_template(source) => {
                left_out.push(name);
                continue;
            }
            Err(failure) => {
                failures.push(failure);
                continue;
            }
        };
        let mut findings = match comparison.findings(source, &tree) {
            Ok(Some(findings)) => findings,
            Ok(None) => continue,
            Err(failure) => {
                failures.push(failure);
                continue;
            }
        };
        hide_in(&source.name, &tree, &mut findings);
        if tree.is_template() {
            templates.push(name.clone());
        }
        let mut shown = Shown {
            source,
            format,
            is_for_file: output.is_some(),
        };
        // a link can lead to a file of another project
        let is_link = std::fs::symlink_metadata(&source.name).is_ok_and(|found| found.file_type().is_symlink());
        let fixed = if is_fix && (!is_link || words.contains(&source.name)) {
            comparison.fixed(source, &tree, &findings)
        } else {
            None
        };
        if let Some(fixed) = fixed {
            let count = findings.len() - fixed.findings.len();
            if let Err(failure) = repaired.add(source, &fixed, count, is_trial, format) {
                failures.push(failure);
            } else if !is_trial {
                shown.source = &fixed.source;
                let tree = fixed.source.any_tree()?;
                excerpts.extend(shown.excerpt(&name, &fixed.findings));
                checked.push(shown.checked(&tree, fixed.findings.clone()));
                continue;
            }
        }
        excerpts.extend(shown.excerpt(&name, &findings));
        checked.push(shown.checked(&tree, findings));
    }
    let remarks = &mut comparison.remarks;
    say_templates(&templates, "only the keys and values that stand there are compared");
    say_templates(&left_out, "not compared, because it cannot be read before it has run");
    remarks.say(&judges);
    say_notes(
        schema.as_deref().map_or("the built-in schema", |place| match chosen {
            Chosen::BuiltIn(_) => "the built-in schema",
            _ => shown_name(place),
        }),
        &judges.notes(),
    );
    repaired.say(is_trial);
    let skipped = remarks.skipped(&judges, left_out.len());
    for file in checked.iter_mut().filter(|_| format == Format::Json) {
        file.details.iter_mut().for_each(|fields| fields.push(skipped.field()));
    }
    let is_without_schema = checked.is_empty() && remarks.has_only_other_files();
    let mut result = Failure::all(failures);
    if result.is_ok() && is_without_schema {
        let failure = Failure::new("no file has a schema, so nothing was compared");
        result = Err(failure.tip("--schema FILE names one"));
    }
    if format == Format::Json && checked.is_empty() {
        // the errors take the place of an empty list
        std::mem::replace(&mut result, Ok(()))?;
    }
    show(format, &checked, &excerpts, output.as_deref())?;
    result?;
    let answer = if checked.is_empty() {
        say("nothing was compared, because no object has a schema");
        Answer::Fine
    } else {
        // the kinds of a folder are added to the built-in ones
        if let (Some(place), Judges::BuiltIn { only: None, .. }) = (&schema, &judges) {
            remarks.add_used(shown_name(place));
        }
        say_summary(&checked, checked.len(), &format!(", compared with {}", remarks.used()))
    };
    match skipped.in_words().filter(|_| call.has("strict")) {
        Some(what) => {
            say(format!("--strict: {what} not compared"));
            Ok(Answer::Different)
        }
        None => Ok(answer),
    }
}

/// True for a `pyproject.toml` or `Cargo.toml` that a program such as cookiecutter fills in later.
fn is_toml_template(source: &Source) -> bool {
    is_toml_name(&source.name) && ["{{", "{%"].iter().any(|mark| source.text.contains(mark))
}

/// How the findings of a file are shown.
struct Shown<'s> {
    source: &'s Source,
    format: Format,
    /// With `--output`, the findings go into a file and not to a person.
    is_for_file: bool,
}

impl Shown<'_> {
    /// The findings with their lines, for a person. The lines of a file such as `.env` can be passwords.
    fn excerpt(&self, name: &str, findings: &[Finding<Rule>]) -> Option<String> {
        let is_shown = self.format == Format::Text && !self.is_for_file && is_person_reading();
        let text = if hides_values(&self.source.name) {
            ""
        } else {
            &self.source.text
        };
        is_shown.then(|| with_excerpts(name, findings, text))
    }

    fn checked(&self, tree: &Tree, mut findings: Vec<Finding<Rule>>) -> Checked<Rule> {
        let details = if self.format == Format::Json {
            repairs::details(&self.source.name, tree, &findings)
        } else {
            Vec::new()
        };
        self.format.mark_lines(tree.text(), &mut findings);
        Checked {
            name: self.source.shown_name().replace('\\', "/"),
            findings,
            likely: None,
            values: Vec::new(),
            details,
        }
    }
}

/// What `--fix` has done.
#[derive(Default)]
struct Repaired {
    findings: usize,
    files: usize,
}

impl Repaired {
    fn add(&mut self, source: &Source, fixed: &Fixed, count: usize, is_trial: bool, format: Format) -> Result<()> {
        let (name, before, after) = (&source.name, &source.text, &fixed.source.text);
        if !is_trial && hides_values(name) {
            save_unseen(name, before, after)?;
        } else if !is_trial {
            save(name, before, after)?;
        } else if format == Format::Text && !hides_values(name) {
            Changes::new(before, after).print_lines(name)?;
        }
        self.findings += count;
        self.files += 1;
        Ok(())
    }

    fn say(&self, is_trial: bool) {
        if self.files == 0 {
            return;
        }
        let (findings, files) = (plural(self.findings, "finding"), plural(self.files, "file"));
        say(if is_trial {
            format!("--fix would repair {findings} in {files}, nothing was written")
        } else {
            format!("repaired {findings} in {files}")
        });
    }
}

fn say_templates(names: &[String], what: &str) {
    const MOST_SHOWN: usize = 3;
    match names {
        [] => {}
        [name] => say_note(format!("{name}: template, {what}")),
        _ => {
            let count = plural(names.len(), "template");
            say_note(format!("{count}, {what}: {}", some_of(names, MOST_SHOWN)));
        }
    }
}
