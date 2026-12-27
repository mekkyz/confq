//! `.properties` files are read and written as `java.util.Properties` does it.
//!
//! A second reader checks every text, and Java itself checks this reader if `JAVA` names the program `java` of version 11 or later.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test may panic")]

#[path = "held/random.rs"]
mod random;

use confq_core::{Editor, Language, Path, ReadAs, Result, SetOptions, Step, Tree};
use random::{Numbers, start};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::process::{Command, Stdio};

type Data = BTreeMap<Vec<u16>, Vec<u16>>;

const PIECES: &[&str] = &[
    "a",
    "b",
    "app",
    ".",
    "port",
    "server.port",
    "a",
    "b",
    "=",
    "=",
    "=",
    ":",
    " ",
    " ",
    "\t",
    "\u{C}",
    "\n",
    "\n",
    "\n",
    "\n",
    "\r\n",
    "\r",
    "\\",
    "\\",
    "\\\n",
    "\\\r\n  ",
    "\\\\",
    "#",
    "!",
    "# c",
    "\\u0041",
    "\\u00e4",
    "\\ud83d\\ude00",
    "\\u20",
    "\\n",
    "\\t",
    "\\f",
    "\\r",
    "\\ ",
    "\\=",
    "\\:",
    "\\q",
    "\\U0041",
    "ä",
    "😀",
    "\u{a0}",
    "\u{b}",
    "\u{85}",
    "\u{2028}",
    "1",
    "D:\\new\\tab",
    "[0]",
    "\"",
    "'",
    ";",
    "\0",
];

const VALUES: &[&str] = &[
    "",
    " ",
    "a",
    " a ",
    "D:\\new\\tab",
    "\\u0041",
    "=a",
    ":",
    "#x",
    "!x",
    "a\nb",
    "\r\n",
    "\t",
    "\u{C}",
    "größe",
    "😀",
    "\u{7f}\0",
    "a\\",
    "\\",
    "  ",
    "a=b:c d",
    "\u{a0}",
];

const KEYS: &[&str] = &[
    "new",
    "a",
    "b",
    "app",
    "server.port",
    "a b",
    "=",
    ":",
    "#",
    "!x",
    "x#",
    "ä",
    "\\",
    " ",
    "a=",
    "😀\n",
    "servers[0].host",
];

/// Joins the lines first, and then reads each of them from its start. `None` if Java refuses the text.
fn read(text: &str) -> Option<Data> {
    let is_blank = |letter: &u16| [0x20, 0x09, 0x0C].contains(letter);
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let has_end = unified.ends_with('\n');
    let mut rows: Vec<Vec<u16>> = unified.split('\n').map(|row| row.encode_utf16().collect()).collect();
    if has_end {
        rows.pop();
    }
    let (mut data, mut joined) = (Data::new(), Vec::new());
    let count = rows.len();
    for (number, row) in rows.into_iter().enumerate() {
        let row: Vec<u16> = row.into_iter().skip_while(is_blank).collect();
        let first = row.first().copied();
        if joined.is_empty() && (first == Some(u16::from(b'#')) || first == Some(u16::from(b'!'))) {
            continue;
        }
        let marks = row
            .iter()
            .rev()
            .take_while(|letter| **letter == u16::from(b'\\'))
            .count();
        let goes_on = marks % 2 == 1;
        joined.extend(&row[..row.len() - usize::from(goes_on)]);
        if goes_on && number + 1 < count {
            continue;
        }
        if goes_on && !text.ends_with("\r\n") || !joined.is_empty() {
            let (key, value) = pair(&joined)?;
            data.insert(key, value);
        }
        joined.clear();
    }
    Some(data)
}

fn pair(line: &[u16]) -> Option<(Vec<u16>, Vec<u16>)> {
    let (mut at, mut key) = (0, Vec::new());
    let is_sign = |letter: u16| letter == u16::from(b'=') || letter == u16::from(b':');
    let is_blank = |letter: u16| [0x20, 0x09, 0x0C].contains(&letter);
    while at < line.len() && !is_sign(line[at]) && !is_blank(line[at]) {
        at += letter_at(&line[at..], &mut key)?;
    }
    let skip = |mut at: usize| {
        while at < line.len() && is_blank(line[at]) {
            at += 1;
        }
        at
    };
    at = skip(at);
    if at < line.len() && is_sign(line[at]) {
        at = skip(at + 1);
    }
    let mut value = Vec::new();
    while at < line.len() {
        at += letter_at(&line[at..], &mut value)?;
    }
    Some((key, value))
}

/// Adds the first letter and returns its length in the text.
fn letter_at(line: &[u16], found: &mut Vec<u16>) -> Option<usize> {
    if line[0] != u16::from(b'\\') {
        found.push(line[0]);
        return Some(1);
    }
    let escaped = *line.get(1)?;
    match char::from_u32(u32::from(escaped)) {
        Some('u') => {
            let digits: String = char::decode_utf16(line.get(2..6)?.iter().copied()).flatten().collect();
            let is_number = digits.len() == 4 && digits.chars().all(|digit| digit.is_ascii_hexdigit());
            found.push(u16::from_str_radix(&digits, 16).ok().filter(|_| is_number)?);
            return Some(6);
        }
        Some('t') => found.push(9),
        Some('n') => found.push(10),
        Some('f') => found.push(12),
        Some('r') => found.push(13),
        _ => found.push(escaped),
    }
    Some(2)
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn parse(text: &str) -> Tree<'_> {
    Language::of_name("a.properties").parse(text)
}

/// The data that confq reads. A half of a letter is not possible in a text, so it is left out.
fn data_of(tree: &Tree) -> Data {
    let entries = tree.entries(tree.documents()[0].root.unwrap());
    entries
        .map(|(key, value)| (units(&tree.value(key)), units(&tree.value(value))))
        .collect()
}

fn is_whole(data: &Data) -> bool {
    data.iter()
        .all(|(key, value)| String::from_utf16(key).is_ok() && String::from_utf16(value).is_ok())
}

fn change(tree: &Tree, work: impl FnOnce(&mut Editor) -> Result<()>) -> Result<String> {
    let mut editor = Editor::new(tree)?;
    work(&mut editor)?;
    Ok(editor.finish()?.text)
}

fn name(key: &str) -> Path {
    Path::from_iter([Step::Key(key.into())])
}

fn random_text(numbers: &mut Numbers) -> String {
    let count = numbers.below(24);
    (0..count).map(|_| numbers.pick(PIECES)).collect()
}

/// True if only lines that belong together are different, so one part of the text goes and another one comes.
fn has_same_lines(before: &str, after: &str, most: usize) -> bool {
    let (before, after): (Vec<_>, Vec<_>) = (
        before.split_inclusive('\n').collect(),
        after.split_inclusive('\n').collect(),
    );
    let same = |one: &str, two: &str| one.trim_end_matches(['\r', '\n']) == two.trim_end_matches(['\r', '\n']);
    let start = before
        .iter()
        .zip(&after)
        .take_while(|(one, two)| same(one, two))
        .count();
    let end = before[start..]
        .iter()
        .rev()
        .zip(after[start..].iter().rev())
        .take_while(|(one, two)| same(one, two))
        .count();
    after.len() - start - end <= most
}

#[test]
fn every_text_is_read_and_changed_as_in_java() {
    let mut numbers = Numbers(start());
    let mut texts = Vec::new();
    let (mut counts, mut refused) = ([0; 5], 0);
    let options = SetOptions {
        read_as: ReadAs::Text,
        ..SetOptions::default()
    };
    for _ in 0..20_000 {
        let text = random_text(&mut numbers);
        let expected = read(&text);
        texts.push(text.clone());
        let tree = parse(&text);
        if !tree.is_settings() {
            continue;
        }
        let pieces: String = tree.tokens().iter().map(|token| tree.raw(token.span)).collect();
        assert_eq!(pieces, text, "every byte is in one token");
        let Some(expected) = expected else {
            assert!(!tree.problems().is_empty(), "{text:?} is broken");
            counts[0] += 1;
            continue;
        };
        if !tree.problems().is_empty() {
            assert!(!is_whole(&expected), "{text:?}: {:?}", tree.problems());
            continue;
        }
        if text.starts_with('\u{feff}') || !is_whole(&expected) {
            continue;
        }
        assert_eq!(data_of(&tree), expected, "{text:?}");
        counts[1] += 1;
        let known: Vec<String> = expected.keys().map(|key| String::from_utf16(key).unwrap()).collect();
        let key = match known.is_empty() || numbers.below(3) == 0 {
            true => numbers.pick(KEYS).to_string(),
            false => known[numbers.below(known.len())].clone(),
        };
        let value = numbers.pick(VALUES);
        let set = change(&tree, |editor| editor.set(0, &name(&key), value, options).map(drop));
        match set {
            Ok(after) => {
                let mut wanted = expected.clone();
                wanted.insert(units(&key), units(value));
                assert_eq!(read(&after), Some(wanted), "{text:?} {key:?} = {value:?}: {after:?}");
                assert!(
                    has_same_lines(&text, &after, 2),
                    "{text:?} {key:?} = {value:?}: {after:?}"
                );
                texts.push(after);
                counts[2] += 1;
            }
            Err(problem) => assert_eq!(problem.code, "unsure-value", "{text:?} {key:?} = {value:?}: {problem}"),
        }
        if !expected.contains_key(&units(&key)) {
            continue;
        }
        match change(&tree, |editor| editor.delete(0, &name(&key)).map(drop)) {
            Ok(after) => {
                let mut wanted = expected.clone();
                wanted.remove(&units(&key));
                assert_eq!(read(&after), Some(wanted), "{text:?} without {key:?}: {after:?}");
                texts.push(after);
                counts[3] += 1;
            }
            Err(problem) => {
                assert_eq!(problem.code, "unsure-value", "{text:?} without {key:?}: {problem}");
                refused += 1;
            }
        }
        let new = numbers.pick(KEYS);
        let places = [(0, name(&key))];
        match change(&tree, |editor| {
            editor.rename(&places, new).map(drop).map_err(|(_, problem)| problem)
        }) {
            Ok(after) => {
                let mut wanted = expected.clone();
                let value = wanted.remove(&units(&key)).unwrap();
                wanted.insert(units(new), value);
                assert_eq!(read(&after), Some(wanted), "{text:?} {key:?} to {new:?}: {after:?}");
                texts.push(after);
                counts[4] += 1;
            }
            Err(problem) => assert_eq!(problem.code, "wrong-key", "{text:?} {key:?} to {new:?}: {problem}"),
        }
    }
    assert!(counts.iter().all(|count| *count > 500), "{counts:?}");
    // only a \\ on a line of its own does it
    assert!(refused < 20, "{refused} times, delete did nothing");
    compare_with_java(&texts);
}

/// Java reads all texts too, also the changed ones.
fn compare_with_java(texts: &[String]) {
    let Ok(java) = std::env::var("JAVA") else { return };
    let mut run = Command::new(java)
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/properties_reader/Reader.java"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let digits = |units: &[u16]| {
        units.iter().fold(String::new(), |mut digits, unit| {
            write!(digits, "{unit:04x}").unwrap();
            digits
        })
    };
    let asked: String = texts.iter().map(|text| digits(&units(text)) + "\n").collect();
    let mut input = run.stdin.take().unwrap();
    let writer = std::thread::spawn(move || input.write_all(asked.as_bytes()).unwrap());
    let output = run.wait_with_output().unwrap();
    writer.join().unwrap();
    let answers = String::from_utf8(output.stdout).unwrap();
    assert_eq!(answers.lines().count(), texts.len());
    for (text, answer) in texts.iter().zip(answers.lines()) {
        let own = read(text).map_or_else(
            || "broken".to_string(),
            |data| {
                let pairs = data
                    .iter()
                    .map(|(key, value)| format!("{}={}", digits(key), digits(value)));
                pairs.collect::<Vec<_>>().join(",")
            },
        );
        assert_eq!(own, answer, "{text:?}");
    }
    println!("Java agrees about {} texts", texts.len());
}
