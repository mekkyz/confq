//! `--files-from`: the names of the files stand in a file or in a pipe, one on each line.

use crate::failure::{Failure, Result};
use crate::fence;
use crate::files::read_content;
use crate::input::STANDARD_INPUT;
use crate::output::plural;
use confq_core::text::on_one_line;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Read};
use std::path::{Component, Path, PathBuf, absolute};

const FLAG: &str = "--files-from";

thread_local! {
    /// A pipe can only be read once.
    static KNOWN: RefCell<HashMap<String, Result<Vec<String>>>> = RefCell::new(HashMap::new());
}

/// The arguments with the flag as one word in the place of FILE, and the number of this word. `None` without the flag.
pub(crate) fn as_file(arguments: &[String]) -> Option<(Vec<String>, usize)> {
    let end = arguments
        .iter()
        .position(|word| word == "--")
        .unwrap_or(arguments.len());
    let is_flag = |word: &String| word == FLAG || word.starts_with(&format!("{FLAG}="));
    let at = arguments.iter().take(end).position(is_flag)?;
    let mut others = arguments.to_vec();
    let mut word = others.remove(at);
    if word == FLAG {
        // without a value, the error is the one of every other flag
        if at + 1 >= end {
            return None;
        }
        word = format!("{FLAG}={}", others.remove(at));
    }
    // behind the name of the command
    others.insert(1.min(others.len()), word);
    Some((others, 1))
}

/// The file with the names if the word stands for such a list.
pub(crate) fn list_in(word: &str) -> Option<&str> {
    word.strip_prefix(FLAG)?.strip_prefix('=')
}

/// The names in the list, each one once and in its order.
pub(crate) fn names(list: &str) -> Result<Vec<String>> {
    if let Some(known) = KNOWN.with_borrow(|all| all.get(list).cloned()) {
        return known;
    }
    let names = read(list);
    KNOWN.with_borrow_mut(|all| all.insert(list.to_string(), names.clone()));
    names
}

fn read(list: &str) -> Result<Vec<String>> {
    let shown = if list == STANDARD_INPUT { "standard input" } else { list };
    let wrong = |reason: String| Failure::new(format!("the list of files in {} {reason}", on_one_line(shown)));
    let content = if list == STANDARD_INPUT {
        if std::io::stdin().is_terminal() {
            return Err(wrong("is missing, because nothing comes from there".into()));
        }
        let mut content = Vec::new();
        let read = std::io::stdin().lock().read_to_end(&mut content);
        read.map(|_| content)
    } else {
        fence::check(Path::new(list)).and_then(|()| read_content(Path::new(list)))
    };
    let content = content.map_err(|error| wrong(format!("cannot be read: {error}")))?;
    let text = String::from_utf8(content).map_err(|_| wrong("is no UTF-8 text".into()))?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    // find -print0 and git diff -z
    let ends: &[char] = if text.contains('\0') { &['\0'] } else { &['\n'] };
    let names = text.split(ends).map(|name| name.strip_suffix('\r').unwrap_or(name));
    let mut known = HashSet::new();
    // ./a.yml and a.yml are the same file
    let real = |name: &str| real_place(name).unwrap_or_else(|_| PathBuf::from(name));
    let names = names.filter(|name| !name.trim().is_empty() && known.insert(real(name)));
    let names: Vec<String> = names.map(str::to_string).collect();
    if names.is_empty() {
        return Err(wrong("is empty".into()));
    }
    if names.iter().any(|name| name == STANDARD_INPUT) {
        return Err(wrong("has a -, and standard input is no file".into()));
    }
    Ok(names)
}

/// The deepest folder that has all of these files in it.
pub(crate) fn folder_around(places: &[&str]) -> Result<PathBuf> {
    let mut around: Option<PathBuf> = None;
    for place in places {
        let place = real_place(place)?;
        let folder = place.parent().map(Path::to_path_buf).unwrap_or_default();
        around = Some(match around {
            None => folder,
            Some(known) => {
                let both = known.components().zip(folder.components());
                both.take_while(|(one, two)| one == two)
                    .map(|(one, _)| one)
                    .collect::<PathBuf>()
            }
        });
    }
    let has_root = |folder: &PathBuf| folder.components().any(|part| part == Component::RootDir);
    around
        .filter(has_root)
        .ok_or_else(|| Failure::new(format!("the {} have no folder in common", plural(places.len(), "file"))))
}

/// The place without links in its folders, so that `..` leads where the system says.
pub(crate) fn real_place(place: &str) -> Result<PathBuf> {
    let wrong = |error| Failure::new(format!("{} cannot be read: {error}", on_one_line(place)));
    let whole = absolute(place).map_err(wrong)?;
    let folder = whole.parent().unwrap_or(&whole);
    let folder = std::fs::canonicalize(folder).map_err(wrong)?;
    Ok(whole.file_name().map_or(folder.clone(), |name| folder.join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_becomes_the_file() {
        let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
        for (typed, expected) in [
            ("set --files-from l.txt a 1 -n", Some("set --files-from=l.txt a 1 -n")),
            ("set a 1 --files-from=-", Some("set --files-from=- a 1")),
            ("set a 1 --files-from -", Some("set --files-from=- a 1")),
            ("set f a -- --files-from=x", None),
            ("set f a 1 --files-from", None),
            ("set f a 1", None),
        ] {
            let found = as_file(&words(typed)).map(|(words, _)| words.join(" "));
            assert_eq!(found.as_deref(), expected, "{typed}");
        }
        assert_eq!((list_in("--files-from=a"), list_in("a")), (Some("a"), None));
    }
}
