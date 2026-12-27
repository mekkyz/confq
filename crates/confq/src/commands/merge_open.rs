//! `confq merge FILE`: a file in the middle of a conflict. It names the places that need a side.

use super::merge::{answer, say_written, told};
use super::wants_json;
use crate::command_line::{Call, shell_word};
use crate::failure::{Answer, Failure, Result};
use crate::files::Options;
use crate::input::{STANDARD_INPUT, language_of, read, refuse_other_file};
use crate::merging::{
    Choices, Outcome, Reading, Solved, State, Version, merge_with_choices, shown_place, state_of, unmerged_files,
    unmerged_versions,
};
use crate::output::{one_line, plural, print_bytes, print_text, say, say_note, say_tip};
use crate::writing::{past, write_named};
use confq_core::program::PROGRAM;
use confq_core::text::decode;
use confq_core::three_way::{Change, OpenPlace, Side};
use confq_core::{Address, Kind, Language, Tree, json};
use std::path::Path;

pub(super) fn choices(call: &Call) -> Result<Choices> {
    let mut choices = Choices::default();
    for (name, side) in [
        ("take-ours", Side::Ours),
        ("take-theirs", Side::Theirs),
        ("take-both", Side::Both),
    ] {
        for path in call.values(name) {
            choices.add(&path, side)?;
        }
    }
    Ok(choices)
}

pub(super) fn run_unmerged(call: &Call, file: &str) -> Result<Answer> {
    if file == STANDARD_INPUT {
        return Err(Failure::wrong_use("OURS is missing"));
    }
    refuse_unknown(file)?;
    let has_json = wants_json(call)?;
    let choices = choices(call)?;
    let is_trial = call.has("dry-run");
    let now = read(call, file)?;
    let versions = unmerged_versions(file)?;
    let state = state_of(&versions, &now, Reading::of(file))?;
    if state == State::Repaired && choices.is_empty() && !has_json {
        say_repaired(file);
        return Ok(Answer::Fine);
    }
    let output = call.value("output").filter(|output| output != STANDARD_INPUT);
    let solved = solve(file, (&versions, &now), state, &choices, output.as_deref(), is_trial)?;
    let listing = Listing::new(file, &versions, language_of(file), &solved);
    listing.say_notes();
    let is_done = solved.merged.outcome.is_fine();
    if has_json {
        print_text(&listing.as_json(is_done && !is_trial, is_trial))?;
    } else if is_done && is_trial {
        print_bytes(&solved.merged.content)?;
    } else {
        print_text(&listing.as_text(is_trial))?;
    }
    Ok(answer(&solved.merged))
}

/// Merge also knows TOML, `.env` and INI.
fn refuse_unknown(file: &str) -> Result<()> {
    if matches!(language_of(file), Language::Hcl(_)) {
        return refuse_other_file(file);
    }
    Ok(())
}

fn say_ready(file: &str) {
    say_tip(format!("look at it, then: git add {}", shell_word(file)));
}

fn say_repaired(file: &str) {
    say(format!(
        "{}: no mark of a conflict is left in it",
        one_line(file, usize::MAX)
    ));
    say_ready(file);
}

/// Merges the versions of a file, says what came out, and writes it if nothing is open.
fn solve(
    file: &str,
    (versions, now): (&[Version; 3], &[u8]),
    state: State,
    choices: &Choices,
    output: Option<&str>,
    is_trial: bool,
) -> Result<Solved> {
    let solved = merge_with_choices(versions, None, Reading::of(file), choices)?;
    let is_done = solved.merged.outcome.is_fine();
    if let Some(output) = output.filter(|output| Path::new(output).exists()) {
        return Err(
            Failure::new(format!("{output} exists, so it stays as it is")).tip("-o takes the name of a new file")
        );
    }
    if is_done && output.is_none() && !is_trial && state != State::AsGitLeftIt {
        let message = format!("{file} is not as git left it, so {PROGRAM} does not write over your changes");
        let tip = format!(
            "git checkout -m {} brings the conflict back, and -o takes a new file",
            shell_word(file)
        );
        return Err(Failure::new(message).tip(tip));
    }
    say(format!(
        "{}: {}",
        one_line(file, usize::MAX),
        told_open(&solved, choices)
    ));
    say_written(file, &solved.merged.outcome);
    if is_done && !is_trial {
        let before = output.is_none().then_some(now);
        let options = Options {
            force: before.is_some(),
            ..Options::default()
        };
        let target = output.unwrap_or(file);
        let action = write_named(target, &solved.merged.content, before, &options)?;
        say(format!("{} {}", past(action), one_line(target, usize::MAX)));
        if output.is_none() {
            say_ready(file);
        }
    }
    Ok(solved)
}

/// `confq merge` alone: every file with a conflict that it can read. What stops one of them does not stop the others.
pub(super) fn run_all(call: &Call) -> Result<Answer> {
    let has_json = wants_json(call)?;
    let is_trial = call.has("dry-run");
    if let Some(flag) = ["take-ours", "take-theirs", "take-both", "output"]
        .into_iter()
        .find(|flag| call.is_given(flag))
    {
        let flag = match flag {
            "output" => "-o".to_string(),
            other => other.replace("take-", "--"),
        };
        return Err(Failure::wrong_use(format!("{flag} needs the name of the file")));
    }
    let files = unmerged_files()?;
    if files.is_empty() {
        say("git has no conflict in this repository");
    }
    let mut objects = Vec::new();
    let mut left = 0;
    for file in &files {
        match solve_one(call, file, is_trial, !has_json) {
            Ok((is_done, object)) => {
                left += usize::from(!is_done);
                objects.push(object);
            }
            Err(failure) => {
                left += 1;
                let messages = failure.messages.iter().map(|message| message.text.as_str());
                let reason = messages.collect::<Vec<_>>().join(", ");
                objects.push(format!(
                    "{{\"file\": {}, \"written\": false, \"open\": [], \"reason\": {}, \"changes\": []}}",
                    json::string(file),
                    json::string(&reason)
                ));
                failure.show(&call.command());
            }
        }
    }
    if files.len() > 1 {
        let done = plural(files.len() - left, "file");
        let will = if is_trial { "would be solved" } else { "solved" };
        say(match left {
            0 => format!("{done} {will}"),
            left => format!("{done} {will}, {} left", plural(left, "file")),
        });
    }
    if has_json {
        print_text(&format!("{{\n  \"files\": {}\n}}\n", list(&objects)))?;
    }
    Ok(if left == 0 { Answer::Fine } else { Answer::Different })
}

/// True if nothing is left to do in the file, and what a script gets about it.
fn solve_one(call: &Call, file: &str, is_trial: bool, with_text: bool) -> Result<(bool, String)> {
    refuse_unknown(file)?;
    let versions = unmerged_versions(file)?;
    let now = read(call, file)?;
    let state = state_of(&versions, &now, Reading::of(file))?;
    if state == State::Repaired {
        say_repaired(file);
        let object = "\"written\": false, \"open\": [], \"reason\": null, \"changes\": []";
        return Ok((true, format!("{{\"file\": {}, {object}}}", json::string(file))));
    }
    let solved = solve(file, (&versions, &now), state, &Choices::default(), None, is_trial)?;
    let listing = Listing::new(file, &versions, language_of(file), &solved);
    if with_text {
        print_text(&listing.as_text(is_trial))?;
    }
    let is_done = solved.merged.outcome.is_fine();
    Ok((is_done, listing.as_object(is_done && !is_trial, is_trial)))
}

fn told_open(solved: &Solved, choices: &Choices) -> String {
    let places = match solved.open.len() {
        0 => return told(&solved.merged.outcome),
        count => plural(count, "place"),
    };
    match &solved.rest {
        Some(reason) => {
            format!("both sides changed {places} in different ways, and more has to be repaired by hand: {reason}")
        }
        None if choices.is_empty() => {
            format!(
                "both sides changed {places} in different ways, choose with --ours PATH and --theirs PATH in one call"
            )
        }
        None => format!("{places} without a side left, so nothing was written"),
    }
}

/// The open places with their entry in each version.
pub(super) struct Listing<'a> {
    file: &'a str,
    trees: Vec<(&'static str, Tree<'a>)>,
    solved: &'a Solved,
}

/// The lines of an entry, counted from 1.
struct Part<'a> {
    /// The line of its key.
    line: usize,
    kind: String,
    /// The first line with the comments directly above the key.
    first: usize,
    lines: Vec<&'a str>,
}

impl<'a> Listing<'a> {
    pub(super) fn new(
        file: &'a str,
        versions: &'a [Version; 3],
        language: Language,
        solved: &'a Solved,
    ) -> Listing<'a> {
        let trees = ["base", "ours", "theirs"].into_iter().zip(versions);
        let trees = trees.filter_map(|(name, version)| Some((name, language.parse(decode(&version.content).ok()?))));
        Listing {
            file,
            trees: trees.collect(),
            solved,
        }
    }

    /// What somebody should know about a choice.
    pub(super) fn say_notes(&self) {
        if !matches!(self.solved.merged.outcome, Outcome::Chosen { .. } | Outcome::Entries(_)) {
            return;
        }
        for place in &self.solved.not_needed {
            say_note(format!(
                "nothing was to choose at {}, because the changes of both sides are in the file",
                one_line(place, usize::MAX)
            ));
        }
        for (open, side) in self.solved.chosen.iter().filter(|(_, side)| *side != Side::Both) {
            let lost = self.lost_items(open, *side);
            let (own, other) = match side {
                Side::Ours => ("ours", "theirs"),
                _ => ("theirs", "ours"),
            };
            if !lost.is_empty() {
                const MOST: usize = 8;
                let mut shown = lost
                    .iter()
                    .take(MOST)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                if lost.len() > MOST {
                    shown += &format!(" and {} more", lost.len() - MOST);
                }
                say_note(format!(
                    "with {own} for the list {}, {} of {other} {} not in the file: line {shown}",
                    one_line(&open.place.to_string(), usize::MAX),
                    plural(lost.len(), "item"),
                    if lost.len() == 1 { "is" } else { "are" },
                ));
            }
        }
    }

    /// The lines of the new items that the other side has in this list.
    fn lost_items(&self, open: &OpenPlace, side: Side) -> Vec<usize> {
        let items = |version: usize| -> Option<Vec<(usize, &str)>> {
            let (_, tree) = self.trees.get(version)?;
            let path = tree.locate(0, open.places.get(version)?).ok()?;
            let list = tree.find(0, &path).ok()?.value;
            let is_list = tree.node(list).kind == Kind::List;
            is_list.then(|| {
                let items = tree.children(list).map(|item| tree.node(item).span);
                items
                    .map(|span| (tree.line(span.start), tree.raw(span).trim_end()))
                    .collect()
            })
        };
        let (own, other) = if side == Side::Ours { (1, 2) } else { (2, 1) };
        let (Some(own), Some(other)) = (items(own), items(other)) else {
            return Vec::new();
        };
        let old = items(0).unwrap_or_default();
        let is_there = |items: &[(usize, &str)], text: &str| items.iter().any(|(_, item)| *item == text);
        let lost = other
            .iter()
            .filter(|(_, text)| !is_there(&own, text) && !is_there(&old, text));
        lost.map(|(line, _)| *line).collect()
    }

    /// The entry in each version, `None` if it is not there.
    fn parts(&self, open: &OpenPlace) -> impl Iterator<Item = (&'static str, Option<Part<'a>>)> {
        let parts = self.trees.iter().zip(&open.places);
        parts.map(|((name, tree), place)| (*name, part(tree, place, open.is_comment)))
    }

    /// One line for each place. A trial also shows the lines of both sides.
    pub(super) fn as_text(&self, with_values: bool) -> String {
        const MOST: usize = 8;
        let mut text = String::new();
        for open in &self.solved.open {
            let sides = || self.parts(open).filter(|(name, _)| *name != "base");
            let told = sides().map(|(name, part)| match part {
                Some(part) => format!("line {} of {name}", part.line),
                None => format!("gone in {name}"),
            });
            let both = if open.can_take_both {
                ", --both takes the new items of both"
            } else {
                ""
            };
            text += &format!("{}: {}{both}\n", shown_place(open), told.collect::<Vec<_>>().join(", "));
            for (name, part) in sides().filter(|_| with_values) {
                let Some(part) = part else { continue };
                for (number, line) in (part.first..).zip(&part.lines).take(MOST) {
                    text += &format!("  {name:<6} {number:>4} | {line}\n");
                }
                if part.lines.len() > MOST {
                    text += &format!("  {name:<6} and {} more\n", plural(part.lines.len() - MOST, "line"));
                }
            }
        }
        text
    }

    /// In one line, for one of several files.
    fn as_object(&self, is_written: bool, with_values: bool) -> String {
        let [open, reason, changes] = self.fields(with_values);
        format!(
            "{{\"file\": {}, \"written\": {is_written}, \"open\": [{}], \"reason\": {}, \"changes\": [{}]}}",
            json::string(self.file),
            open.join(", "),
            reason.join(""),
            changes.join(", ")
        )
    }

    pub(super) fn as_json(&self, is_written: bool, with_values: bool) -> String {
        let [open, reason, changes] = self.fields(with_values);
        format!(
            "{{\n  \"written\": {is_written},\n  \"open\": {},\n  \"reason\": {},\n  \"changes\": {}\n}}\n",
            list(&open),
            reason.join(""),
            list(&changes)
        )
    }

    /// The lines are only for a trial, because a password could be in them, and the log of a build server can be public.
    fn fields(&self, with_values: bool) -> [Vec<String>; 3] {
        let open = self.solved.open.iter().map(|open| {
            let what = if open.is_comment { "comment" } else { "value" };
            let mut fields = vec![
                format!("\"file\": {}", json::string(self.file)),
                format!("\"path\": {}", json::string(&open.place.to_string())),
                format!("\"what\": \"{what}\""),
            ];
            for (name, part) in self.parts(open) {
                let part = part.map(|part| {
                    let text = json::string(&part.lines.join("\n"));
                    let text = if with_values {
                        format!(", \"text\": {text}")
                    } else {
                        String::new()
                    };
                    format!(
                        "{{\"line\": {}, \"type\": {}{text}}}",
                        part.line,
                        json::string(&part.kind)
                    )
                });
                fields.push(format!("\"{name}\": {}", part.unwrap_or_else(|| "null".into())));
            }
            fields.push(format!("\"can_take_both\": {}", open.can_take_both));
            format!("{{{}}}", fields.join(", "))
        });
        let reason = match &self.solved.merged.outcome {
            Outcome::Conflict(_) if !self.solved.open.is_empty() => self.solved.rest.as_ref(),
            Outcome::Conflict(reason) | Outcome::Mistake(reason) => Some(reason),
            _ => None,
        };
        let changes: Vec<&Change> = match &self.solved.merged.outcome {
            Outcome::Entries(changes) => changes.iter().collect(),
            Outcome::Chosen { chosen, others } => chosen.iter().chain(others).collect(),
            _ => Vec::new(),
        };
        let changes = changes.into_iter().map(|change| {
            let by = match change.by {
                Side::Ours => "ours",
                Side::Theirs => "theirs",
                Side::Both => "both",
            };
            format!("{{\"place\": {}, \"by\": \"{by}\"}}", json::string(&change.place))
        });
        let reason = reason.map_or_else(|| "null".into(), |reason| json::string(reason));
        [open.collect(), vec![reason], changes.collect()]
    }
}

fn part<'a>(tree: &Tree<'a>, place: &Address, is_comment: bool) -> Option<Part<'a>> {
    let path = tree.locate(0, place).ok()?;
    let found = tree.find(0, &path).ok()?;
    let line = tree.line_number(&found);
    let end = tree.node(found.value).span.end;
    let last = if is_comment { line } else { tree.line(end).max(line) };
    let lines: Vec<&str> = tree.text().lines().collect();
    let is_comment = |line: &&&str| {
        let marks = match () {
            () if tree.is_json() => &["//", "/*", "*"][..],
            () if tree.is_settings() => &["#", ";"],
            () => &["#"],
        };
        marks.iter().any(|mark| line.trim_start().starts_with(mark))
    };
    let above = lines.get(..line - 1)?.iter().rev().take_while(is_comment).count();
    Some(Part {
        line,
        kind: tree.type_name(tree.resolve(found.value).ok()?),
        first: line - above,
        lines: lines.get(line - 1 - above..last)?.to_vec(),
    })
}

fn list(objects: &[String]) -> String {
    match objects {
        [] => "[]".into(),
        objects => format!("[\n    {}\n  ]", objects.join(",\n    ")),
    }
}
