//! Comments that are written, and entries that are switched off and on, in random texts of all formats.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::string_slice,
    reason = "a test may panic"
)]

#[path = "held/random.rs"]
mod random;

use confq_core::second_opinion::{SecondOpinion, ask};
use confq_core::{CommentChange, CommentPlace, Editor, Kind, Language, NodeId, Path, Step, Tree};
use random::{Maker, Numbers, start};
use std::collections::HashMap;

/// Texts of a comment, also some that could end it or look like data.
const TEXTS: &[&str] = &[
    "v5",
    "never less than 3",
    "a: 1",
    "b = 2",
    "- x",
    "it's 5\" wide",
    "# twice",
    "#5",
    "}",
    "]",
    "{",
    "|",
    "&x *x",
    "é 中 😀",
    "ends with \\",
    "/* x",
    "x // y",
    "two\nlines",
    "\"\"\"",
    "EOT",
    "<<: *x",
    "A=1",
    "[s]",
    "---",
    "...",
];

const YAML_VALUES: &[&str] = &[
    "1",
    "x#y",
    "'a # b'",
    "\"a\\\" # b\"",
    "",
    "~",
    "[1, 2]",
    "[1, # in\n    2]",
    "[\n    1,\n    # in\n    {a: 2},\n    ]",
    "{a: 1, b: [2]}",
    "|\n    # text\n    more\n",
    "|+\n    text\n\n",
    ">-\n    text\n\n      deep",
    "one\n    two",
    "'one\n\n    two'",
    "&x 5",
    "!t x",
    "\n    a: 1\n    # deep\n    b: 2",
    "\n    - 1\n    - a: 1\n      b: 2\n    -\n      c: 3",
    "&y\n    a: 1",
];

const JSON_VALUES: &[&str] = &[
    "1",
    "\"a // b\"",
    "\"a /* b\"",
    "[]",
    "{}",
    "[1, 2]",
    "[\n    1,\n    // in\n    2\n  ]",
    "[\n    1, // one\n    {\n      \"a\": 1\n    },\n  ]",
    "{\n    \"a\": 1,\n    \"b\": \"x\"\n  }",
    "{ \"a\": 1 }",
    "null",
];

const TOML_VALUES: &[&str] = &[
    "1",
    "\"a # b\"",
    "'a # b'",
    "[1, 2]",
    "[\n  1, # one\n  # in\n  2\n]",
    "{ a = 1, b = [2] }",
    "\"\"\"\n# text\n\n  more\"\"\"",
    "'''x\ny'''",
    "1979-05-27",
];

const HCL_VALUES: &[&str] = &[
    "1",
    "\"a # b ${var.x}\"",
    "var.x",
    "[1, 2]",
    "[\n    1, # one\n    // in\n    2,\n  ]",
    "{\n    a = 1\n    b = 2 // two\n  }",
    "<<EOT\n# text\n\n  more\nEOT",
    "<<-EOT\n    text\n    EOT",
    "x ? 1 : 2",
];

const LINE_VALUES: &[&str] = &["1", "", "a b", "'a # b'", "\"x\"", "https://a.b/c?d=e", "a;b"];

/// What stands above and beside an entry.
fn around(numbers: &mut Numbers, sign: &str) -> (String, String) {
    let above = match numbers.below(6) {
        0 => format!("{sign} about it\n"),
        1 => "\n".to_string(),
        2 => format!("{sign}{sign} old: 1\n{sign}\n"),
        3 => format!("\n{sign}   c: 5\n\n"),
        _ => String::new(),
    };
    let beside = match numbers.below(5) {
        0 => format!(" {sign} beside"),
        1 => format!("    {sign}old"),
        2 => "  ".to_string(),
        _ => String::new(),
    };
    (above, beside)
}

fn indented(text: &str, blanks: &str) -> String {
    let line = |line: &str| {
        if line.is_empty() {
            "\n".to_string()
        } else {
            format!("{blanks}{line}\n")
        }
    };
    text.lines().map(line).collect()
}

fn random_text(numbers: &mut Numbers) -> (&'static str, String) {
    if numbers.is_one_in(4) {
        return ("a.yml", Maker::new(numbers).file());
    }
    let name = numbers.pick(&[
        "a.yml",
        "a.yml",
        "a.jsonc",
        "a.toml",
        "a.tf",
        ".env",
        "a.ini",
        "setup.cfg",
        ".gitconfig",
    ]);
    let count = 1 + numbers.below(4);
    let mut text = String::new();
    for (index, key) in ["a", "b", "c", "d"].iter().take(count).enumerate() {
        let sign = match name {
            "a.jsonc" => "//",
            "a.ini" | "setup.cfg" | ".gitconfig" => numbers.pick(&["#", ";"]),
            "a.tf" => numbers.pick(&["#", "//"]),
            _ => "#",
        };
        let (above, beside) = around(numbers, sign);
        let is_plain = matches!(name, ".env" | "a.ini" | "setup.cfg" | ".gitconfig");
        match name {
            "a.yml" => {
                let value = numbers.pick(YAML_VALUES);
                let is_text = value.starts_with(['|', '>']);
                let is_below = value.starts_with('\n') || value.starts_with("&y");
                let beside = if is_text || is_below { "" } else { &beside };
                let entry = match numbers.below(3) {
                    0 => format!("{above}{key}: {value}{beside}\n"),
                    1 => format!(
                        "{above}{key}:{beside}\n{}",
                        indented(&format!("{above}k: {value}{beside}\nl: 1"), "  ")
                    ),
                    _ => format!(
                        "{above}{key}:\n{}",
                        indented(&format!("- {value}{beside}\n{above}- x: 1\n  y: 2"), "  ")
                    ),
                };
                text.push_str(&entry);
            }
            "a.jsonc" => {
                let comma = if index + 1 < count || numbers.below(4) == 0 {
                    ","
                } else {
                    ""
                };
                let value = numbers.pick(JSON_VALUES);
                text.push_str(&indented(&format!("{above}\"{key}\": {value}{comma}{beside}"), "  "));
            }
            "a.toml" => {
                let value = numbers.pick(TOML_VALUES);
                match numbers.below(3) {
                    0 if index > 0 => {
                        text.push_str(&format!("{above}[{key}]{beside}\nk = {value}\n[{key}.sub]\nl = 1\n"))
                    }
                    1 if index > 0 => text.push_str(&format!("{above}[[t]]{beside}\n{key} = {value}\n")),
                    _ => text.push_str(&format!("{above}{key} = {value}{beside}\n")),
                }
            }
            "a.tf" => {
                let value = numbers.pick(HCL_VALUES);
                let beside = if value.starts_with("<<") { "" } else { &beside };
                match numbers.below(2) {
                    0 => text.push_str(&format!(
                        "{above}resource \"r\" \"{key}\" {{\n  k = {value}{beside}\n\n  s {{\n    l = 1\n  }}\n}}\n"
                    )),
                    _ => text.push_str(&format!("{above}{key} = {value}{beside}\n")),
                }
            }
            _ if is_plain => {
                let value = numbers.pick(LINE_VALUES);
                if name == ".gitconfig" && index == 0 || name != ".env" && numbers.below(3) == 0 {
                    text.push_str(&format!("{above}[{key}]\n"));
                }
                text.push_str(
                    &format!("{above}{key} = {value}{beside}\n")
                        .replace(" = ", if name == ".env" { "=" } else { " = " }),
                );
            }
            _ => {}
        }
    }
    if name == "a.jsonc" {
        text = format!("{{\n{text}}}\n");
    }
    if numbers.below(5) == 0 {
        text = text.replace('\n', "\r\n");
    }
    if numbers.below(8) == 0 {
        text.truncate(text.trim_end().len());
    }
    (name, text)
}

/// The data with all types, written here and not by the library.
fn data(tree: &Tree, id: NodeId, gone: Option<NodeId>) -> String {
    let id = tree.resolve(id).unwrap();
    let one = |child| data(tree, child, gone);
    match tree.node(id).kind {
        Kind::Map => {
            let entries = tree.entries(id).filter(|(_, value)| Some(*value) != gone);
            let entries: Vec<String> = entries
                .map(|(key, value)| format!("{}: {}", one(key), one(value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
        Kind::List => {
            let items: Vec<String> = tree.children(id).filter(|item| Some(*item) != gone).map(one).collect();
            format!("[{}]", items.join(", "))
        }
        _ => format!("{} {:?}", tree.type_name(id), tree.value(id)),
    }
}

fn whole(tree: &Tree) -> String {
    let roots = tree.documents().iter().filter_map(|document| document.root);
    let all: Vec<String> = roots.map(|root| data(tree, root, None)).collect();
    all.join("\n---\n")
}

fn all_paths(tree: &Tree) -> Vec<Path> {
    let Some(root) = tree.documents().first().and_then(|document| document.root) else {
        return Vec::new();
    };
    let (mut found, mut open) = (Vec::new(), vec![(root, Path::default())]);
    while let Some((node, path)) = open.pop() {
        let mut names: HashMap<String, usize> = HashMap::new();
        for (key, _) in tree.entries(node) {
            *names.entry(tree.value(key).into_owned()).or_default() += 1;
        }
        let keys = tree
            .entries(node)
            .map(|(key, value)| (tree.value(key).into_owned(), value));
        let mut children: Vec<_> = keys
            .filter(|(key, _)| names[key] == 1)
            .map(|(key, value)| (Step::Key(key), value))
            .collect();
        if tree.node(node).kind == Kind::List {
            children = tree
                .children(node)
                .enumerate()
                .map(|(index, item)| (Step::Index(index), item))
                .collect();
        }
        for (step, child) in children {
            found.push(path.join(step.clone()));
            open.push((child, path.join(step)));
        }
    }
    found
}

/// The text of JSON without comments and blanks, read by a few lines that know nothing of the library.
fn bare_json(text: &str) -> String {
    let (mut bare, mut rest) = (String::new(), text);
    while let Some(first) = rest.chars().next() {
        let length = if first == '"' {
            let mut end = 1;
            while !rest[end..].starts_with('"') {
                end += if rest[end..].starts_with('\\') {
                    2
                } else {
                    rest[end..].chars().next().unwrap().len_utf8()
                };
            }
            end + 1
        } else if rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
            continue;
        } else if rest.starts_with("/*") {
            rest = &rest[rest.find("*/").unwrap() + 2..];
            continue;
        } else {
            first.len_utf8()
        };
        if !first.is_whitespace() {
            bare.push_str(&rest[..length]);
        }
        rest = &rest[length..];
    }
    bare
}

/// The lines that no program takes for a comment.
fn data_lines(text: &str) -> Vec<&str> {
    let is_comment = |line: &&str| line.trim_start().starts_with(['#', ';']) || line.trim().is_empty();
    text.lines().filter(|line| !is_comment(line)).collect()
}

/// Everything in front of the first comment of a line, and the line itself without one.
fn without_comments(tree: &Tree) -> String {
    let mut text = tree.text().replace("\u{feff}", "   ");
    for comment in tree.comments().collect::<Vec<_>>().into_iter().rev() {
        text.replace_range(comment.span.range(), "");
    }
    let lines: Vec<&str> = text
        .trim_start()
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty())
        .collect();
    lines.join("\n")
}

fn check_same(name: &str, before: &Tree, text: &str, what: &str) {
    let after = before.read_again(text);
    let shown = || format!("{what} in {name}:\n{}\nbecame\n{text}", before.text());
    assert!(after.problems().is_empty(), "{}", shown());
    assert_eq!(whole(before), whole(&after), "{}", shown());
    assert_eq!(without_comments(before), without_comments(&after), "{}", shown());
    if !cfg!(feature = "second-opinion") {
        return;
    }
    if matches!(ask(before), Ok(SecondOpinion::Agrees)) {
        assert!(matches!(ask(&after), Ok(SecondOpinion::Agrees)), "{}", shown());
    }
}

#[test]
fn a_new_comment_changes_nothing_else() {
    let mut numbers = Numbers(start() + 41);
    let (mut written, mut refused) = (HashMap::new(), 0);
    for _ in 0..6_000 {
        let (name, text) = random_text(&mut numbers);
        let tree = Language::of_name(name).parse(&text);
        let paths = all_paths(&tree);
        if !tree.problems().is_empty() || paths.is_empty() {
            continue;
        }
        let path = paths[numbers.below(paths.len())].clone();
        let place = [CommentPlace::Above, CommentPlace::Beside][numbers.below(2)];
        let new = numbers.pick(TEXTS).to_string();
        let change = match numbers.below(5) {
            0 => CommentChange::Delete,
            1 if place == CommentPlace::Above => CommentChange::Add(new),
            _ => CommentChange::Set(new),
        };
        let what = format!("{change:?} {place:?} {path}");
        let mut editor = Editor::new(&tree).unwrap();
        if let Err((_, problem)) = editor.comment(&[(0, path.clone())], place, &change) {
            assert!(!problem.hint.contains("a mistake in"), "{problem}: {what} in\n{text}");
            refused += 1;
            continue;
        }
        let after = editor
            .finish()
            .unwrap_or_else(|problem| panic!("{problem}: {what} in\n{text}"))
            .text;
        check_same(name, &tree, &after, &what);
        match name {
            "a.jsonc" => assert_eq!(bare_json(&text), bare_json(&after)),
            ".env" | "a.ini" | "setup.cfg" | ".gitconfig" if place == CommentPlace::Above => {
                assert_eq!(data_lines(&text), data_lines(&after), "{what} in\n{text}");
            }
            _ => {}
        }
        // the same call again changes nothing
        let again = tree.read_again(&after);
        let mut editor = Editor::new(&again).unwrap();
        editor
            .comment(&[(0, path)], place, &change)
            .unwrap_or_else(|problem| panic!("{problem:?}: {what} in\n{after}"));
        assert_eq!(editor.text(), after, "{what} in\n{text}");
        *written.entry((name, place)).or_insert(0) += usize::from(after != text);
    }
    assert!(refused > 100);
    for name in ["a.yml", "a.jsonc", "a.toml", "a.tf", ".env", "a.ini", ".gitconfig"] {
        for place in [CommentPlace::Above, CommentPlace::Beside] {
            let count = written.get(&(name, place)).copied().unwrap_or(0);
            assert!(count > 20, "only {count} comments {place:?} in {name}");
        }
    }
}

#[test]
fn an_entry_that_was_switched_off_comes_back_with_the_same_bytes() {
    let mut numbers = Numbers(start() + 42);
    let (mut switched, mut by_path) = (HashMap::new(), 0);
    for _ in 0..6_000 {
        let (name, text) = random_text(&mut numbers);
        let tree = Language::of_name(name).parse(&text);
        let paths = all_paths(&tree);
        if !tree.problems().is_empty() || paths.is_empty() {
            continue;
        }
        let path = paths[numbers.below(paths.len())].clone();
        let mut editor = Editor::new(&tree).unwrap();
        if let Err((_, problem)) = editor.switch_off(&[(0, path.clone())]) {
            assert!(!problem.hint.contains("a mistake in"), "{problem}: {path} in\n{text}");
            continue;
        }
        let off = editor
            .finish()
            .unwrap_or_else(|problem| panic!("{problem}: {path} in\n{text}"))
            .text;
        let shown = || format!("{path} in {name}:\n{text}\nbecame\n{off}");
        let without = tree.read_again(&off);
        let gone = tree.find(0, &path).unwrap().value;
        let root = tree.documents()[0].root.unwrap();
        let others = whole(&tree)
            .split_once("\n---\n")
            .map_or(String::new(), |(_, others)| format!("\n---\n{others}"));
        // a table or a section goes with its last entry
        let expected = data(&tree, root, Some(gone)) + &others;
        let is_last = tree
            .parent(gone)
            .is_some_and(|around| tree.children(around).count() <= 2);
        assert!(whole(&without) == expected || is_last, "{}", shown());
        assert_eq!(text.lines().count(), off.lines().count(), "{}", shown());
        let mut editor = Editor::new(&without).unwrap();
        let is_comment = |line: &str| {
            let line = line.trim_start_matches('\u{feff}').trim_start();
            ["#", ";", "//"].iter().any(|sign| line.starts_with(sign))
        };
        let line = 1 + text
            .lines()
            .zip(off.lines())
            .position(|(old, new)| old != new && is_comment(new))
            .unwrap();
        editor
            .switch_on_line(line)
            .unwrap_or_else(|problem| panic!("{problem}: {}", shown()));
        let back = editor
            .finish()
            .unwrap_or_else(|problem| panic!("{problem}: {}", shown()));
        assert_eq!(back.text, text, "{}", shown());
        let mut editor = Editor::new(&without).unwrap();
        if editor.switch_on(0, &path).is_ok_and(|is_changed| is_changed) {
            by_path += 1;
            assert_eq!(
                editor
                    .finish()
                    .unwrap_or_else(|problem| panic!("{problem}: {}", shown()))
                    .text,
                text,
                "{}",
                shown()
            );
        }
        *switched.entry(name).or_insert(0) += 1;
    }
    let all: usize = switched.values().sum();
    assert!(
        by_path * 10 > all * 9,
        "only {by_path} of {all} came back by their path"
    );
    for name in ["a.yml", "a.jsonc", "a.toml", "a.tf", ".env", "a.ini", ".gitconfig"] {
        assert!(
            switched.get(name).is_some_and(|count| *count > 50),
            "{name}: {switched:?}"
        );
    }
}
