//! A file in which git has left a conflict.

use super::git::Git;
use super::{Choices, Reading, Version, join_lines, merge_with_choices};
use confq_core::{Problem, Result};
use std::path::Path;

/// The files with a conflict in the whole repository, as they are called from this folder.
pub(crate) fn unmerged_files() -> Result<Vec<String>> {
    let git = Git::new()?;
    let ask = |what: &str| -> Result<String> {
        let answer = git.ask(&["rev-parse", what])?.unwrap_or_default();
        Ok(String::from_utf8_lossy(&answer)
            .trim_end_matches(['\n', '\r'])
            .to_string())
    };
    let (up, here) = (ask("--show-cdup")?, ask("--show-prefix")?);
    let top = if up.is_empty() { "." } else { up.as_str() };
    let found = git.ask_list(&["-C", top, "ls-files", "--unmerged", "-z"])?;
    let mut files: Vec<String> = Vec::new();
    for name in found.iter().filter_map(|line| Some(line.split_once('\t')?.1)) {
        let name = name
            .strip_prefix(&here)
            .map_or_else(|| format!("{up}{name}"), String::from);
        if files.last() != Some(&name) {
            files.push(name);
        }
    }
    Ok(files)
}

/// The versions that git still knows: the base, ours and theirs. The base is empty if both sides added the file.
pub(crate) fn unmerged_versions(file: &str) -> Result<[Version; 3]> {
    let git = Git::new()?;
    let path = Path::new(file);
    let folder = path.parent().and_then(Path::to_str).filter(|folder| !folder.is_empty());
    let folder = folder.unwrap_or(".");
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or(file);
    let found = git.ask_list(&[
        "--literal-pathspecs",
        "-C",
        folder,
        "ls-files",
        "--unmerged",
        "--full-name",
        "-z",
        "--",
        name,
    ])?;
    if found.is_empty() {
        let message = format!("git has no conflict in {file}");
        let hint = "in the middle of a merge, 'git status' names the files with one";
        return Err(Problem::new("no-conflict", message, hint));
    }
    // such as `100644 1a2b 1<TAB>k8s/web.yml`
    let version = |wanted: &str, label: &str| {
        let mut known = found.iter().filter_map(|line| {
            let (about, name) = line.split_once('\t')?;
            let mut words = about.split(' ');
            let (_, object, number) = (words.next()?, words.next()?, words.next()?);
            (number == wanted).then_some((object, name))
        });
        let found = known.next_back();
        if found.is_none() && wanted == "1" {
            return Ok(Version {
                content: Vec::new(),
                file: None,
                label: label.into(),
            });
        }
        let (object, name) = found.ok_or_else(|| {
            let message = if wanted == "2" {
                format!("{file} is gone in ours")
            } else {
                format!("{file} is gone in theirs")
            };
            Problem::new(
                "no-version",
                message,
                "git rm takes it out, and git add keeps it as it is now",
            )
        })?;
        let path = format!("--path={name}");
        let content = git.ask(&["-C", folder, "cat-file", "--filters", &path, object])?;
        Ok(Version {
            content: content.unwrap_or_default(),
            file: None,
            label: label.into(),
        })
    };
    Ok([version("1", "base")?, version("2", "ours")?, version("3", "theirs")?])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    AsGitLeftIt,
    /// Somebody has changed something in it.
    Changed,
    /// And no mark of a conflict is left.
    Repaired,
}

pub(crate) fn state_of(versions: &[Version; 3], content: &[u8], reading: Reading) -> Result<State> {
    let is_same = |joined: &[u8]| without_labels(joined).eq(without_labels(content));
    // git can have done it alone, or with confq
    let is_left = join_lines(versions, None)?.is_some_and(|joined| is_same(&joined.content))
        || is_same(
            &merge_with_choices(versions, None, reading, &Choices::default())?
                .merged
                .content,
        );
    Ok(match is_left {
        true => State::AsGitLeftIt,
        false if without_labels(content).any(|line| line == b"<" || line == b">") => State::Changed,
        false => State::Repaired,
    })
}

/// The names behind the marks are the ones of the branches, and the marks can be longer.
fn without_labels(content: &[u8]) -> impl Iterator<Item = &[u8]> {
    const SHORTEST: usize = 7;
    content.split(|byte| *byte == b'\n').map(|line| {
        let first = line.first().filter(|first| b"<|=>".contains(first));
        let count = line.iter().take_while(|byte| Some(*byte) == first).count();
        if count >= SHORTEST {
            line.get(..1).unwrap_or(line)
        } else {
            line
        }
    })
}
