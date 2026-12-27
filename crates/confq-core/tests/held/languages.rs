//! Promises for TOML, HCL, `.env` and INI.

use super::random::Numbers;
use super::*;
use confq_core::{Changed, Editor, Language, Problem, SetOptions, TokenKind, delete_order};
use std::collections::BTreeMap;

/// The names of files in each language that is not YAML or JSON.
pub const TOML: &[&str] = &["Cargo.toml"];
pub const HCL: &[&str] = &["main.tf", "x.tfvars", "x.hcl"];
pub const ENV: &[&str] = &[".env"];
pub const INI: &[&str] = &["x.ini", "setup.cfg", ".npmrc", ".gitconfig"];

const OPTIONS: SetOptions = SetOptions {
    read_as: confq_core::ReadAs::LikeBefore,
    creates_path: false,
};

/// No crash and valid positions. The second parser finds the same values if it can read the text.
pub fn places(names: &[&str], input: &[u8]) {
    let Ok(text) = confq_core::text::decode(input) else {
        return;
    };
    for name in names {
        let tree = Language::of_name(name).parse(text);
        assert!(tree.is_covered(), "the tokens do not cover the text");
        for problem in tree.problems() {
            let place = problem.place.expect("a problem needs its place");
            assert!(text.is_char_boundary(place.offset), "{problem} cuts a character");
            assert!(!problem.message.is_empty() && !problem.message.ends_with('.'));
        }
        for root in tree.documents().iter().filter_map(|document| document.root) {
            for id in tree.below(root) {
                assert!(
                    text.get(tree.node(id).span.range()).is_some(),
                    "a node cuts a character"
                );
            }
        }
        let report = confq_core::lint::lint_all_in(text.as_bytes(), Language::of_name(name), &[]);
        if !is_right(&tree) {
            assert!(
                !tree.problems().is_empty() && !report.findings.is_empty(),
                "{name} {text:?}"
            );
            continue;
        }
        let unread = tree.tokens().iter().find(|token| token.kind == TokenKind::Unread);
        assert!(
            tree.is_settings() || unread.is_none(),
            "text was skipped without a problem"
        );
        // the other parser of HCL has its own rules for the end of a <<E
        if let Err(problem) = second_opinion::ask(&tree).map(drop)
            && !tree.is_hcl()
        {
            panic!("{problem} in {name} {text:?}");
        }
        for target in targets(&tree) {
            let _ = (tree.get(target.document, &target.path), tree.doubt(target.node));
        }
    }
}

fn is_right(tree: &Tree) -> bool {
    tree.problems().is_empty()
}

/// Everything that a path can name, with what it is and what it says.
fn data(tree: &Tree) -> BTreeMap<Path, String> {
    let entry = |target: Target| {
        let node = tree.node(target.node);
        let says = if node.is_collection() {
            format!("{:?}", node.kind)
        } else {
            format!("{:?} {:?}", tree.raw(node.span), tree.value(target.node))
        };
        (target.path, says)
    };
    targets(tree).into_iter().map(entry).collect()
}

/// A new value changes nothing else, and many values that change at once are the same as one after the other.
pub fn set(names: &[&str], input: &[u8]) {
    let Some(([which, how], [value, text])) = parts::<2, 2>(input) else {
        return;
    };
    let tree = Language::of_name(names[how / 3 % names.len()]).parse(text);
    let is_yaml = !tree.is_toml() && !tree.is_hcl() && !tree.is_settings();
    if !is_right(&tree) || is_yaml || second_opinion::ask(&tree).is_err() {
        return;
    }
    let all = targets(&tree);
    let target = &all[which % all.len()];
    match how % 3 {
        0 => one(&tree, &target.path, value),
        1 if tree.node(target.node).kind == Kind::Map => {
            one(&tree, &target.path.join(PathStep::Key("new".into())), value);
        }
        _ => many(&tree, &all, target, value),
    }
}

/// The changed text, or the code of the problem. A step that has to undo itself is a mistake in confq.
fn done(changed: Result<Changed, Problem>, what: &str) -> Result<String, &'static str> {
    let changed = changed.map_err(|problem| {
        let is_own = matches!(problem.code, "other-comment" | "second-opinion" | "wrong-edit");
        assert!(!is_own, "{problem} {what}");
        problem.code
    })?;
    Ok(changed.text)
}

fn one(tree: &Tree, path: &Path, value: &str) {
    let what = format!("after {path} = {value:?} in {:?}", tree.text());
    let mut editor = Editor::new(tree).unwrap();
    let changed = editor.set(0, path, value, OPTIONS).map(drop);
    let Ok(after) = done(changed.and_then(|()| editor.finish()), &what) else {
        return;
    };
    let new = tree.read_again(&after);
    assert!(is_right(&new), "{after:?} is broken {what}");
    let [old_data, new_data] = [data(tree), data(&new)].map(|data| {
        let others = data
            .into_iter()
            .filter(|(other, _)| !other.steps().starts_with(path.steps()));
        others.collect::<BTreeMap<_, _>>()
    });
    assert_eq!(old_data, new_data, "{after:?} {what}");
    let old = tree.find(0, path).ok().map(|found| tree.node(found.value));
    // the entries of a whole table go with their comments
    if !old.is_some_and(|old| old.is_collection()) {
        let is_kept = |span| !old.is_some_and(|old| old.span.contains(span));
        let kept = tree.comments().filter(|comment| is_kept(comment.span));
        let kept: Vec<String> = kept
            .map(|comment| tree.raw(comment.span).trim_end().to_string())
            .collect();
        none_is_lost(&kept, &comments(&new), &what);
    }
    if tree.is_settings() {
        let found = new.find(0, path).unwrap().value;
        assert_eq!(new.value(found), value, "{after:?} {what}");
    }
}

/// All values beside this one.
fn many(tree: &Tree, all: &[Target], target: &Target, value: &str) {
    let around = |target: &Target| target.path.split_last().map(|(around, _)| around);
    let is_beside = |other: &&Target| around(other) == around(target) && !tree.node(other.node).is_collection();
    let paths: Vec<Path> = all.iter().filter(is_beside).map(|target| target.path.clone()).collect();
    let what = format!("after {paths:?} = {value:?} in {:?}", tree.text());
    let places = |paths: &[Path]| paths.iter().map(|path| (0, path.clone())).collect::<Vec<_>>();
    let changed = |change: &dyn Fn(&mut Editor) -> Result<(), Problem>| {
        let mut editor = Editor::new(tree).unwrap();
        done(change(&mut editor).and_then(|()| editor.finish()), &what)
    };
    let same = |one: Result<String, &str>, many: Result<String, &str>| {
        // what looks wrong after the first of them can be right after the last one
        if one != Err("other-data") {
            assert_eq!(one, many, "{what}");
        }
    };
    let one = changed(&|editor| {
        paths
            .iter()
            .try_for_each(|path| editor.set(0, path, value, OPTIONS).map(drop))
    });
    let together = |editor: &mut Editor| editor.set_in_documents(&places(&paths), value, OPTIONS).map(drop);
    same(one, changed(&|editor| together(editor).map_err(|(_, problem)| problem)));
    // in TOML and HCL, a comment can belong to two entries that go together
    if tree.is_settings() {
        let paths = delete_order(&paths);
        let one = changed(&|editor| paths.iter().try_for_each(|path| editor.delete(0, path).map(drop)));
        let together = |editor: &mut Editor| editor.delete_in_documents(&places(&paths)).map(drop);
        same(one, changed(&|editor| together(editor).map_err(|(_, problem)| problem)));
    }
}

/// Such a file as people write it, with a comment, an empty line or a header between the entries.
pub fn file(name: &str, numbers: &mut Numbers) -> String {
    const WORDS: &[&str] = &[
        "1",
        "x",
        "a b",
        "",
        "a # b",
        "a ; b",
        "'x y'",
        "\"x\"",
        "$k1",
        "%(k1)s",
        "it's",
        "a\\",
        "\"a\nb=1\"",
    ];
    const VALUES: &[&str] = &[
        "1",
        "1.10",
        "\"x\"",
        "\"# x\"",
        "true",
        "[1, 2]",
        "[\n  1, # one\n  2\n]",
        "[]",
        "{ a = 1, b = \"x\" }",
        "\"${k1}\"",
    ];
    const TOML_ONLY: &[&str] = &[
        "'x'",
        "\"\"\"\na\n\"\"\"",
        "1979-05-27",
        "{ a.b = 1, a.c = 2 }",
        "[{ a = 1 }, { a = 2 }]",
    ];
    const HCL_ONLY: &[&str] = &[
        "var.x",
        "<<E\n  x\nE",
        "f(1, \"x\")",
        "{\n  a = 1\n  \"b\" : 2 // b\n}",
        "a ? 1 : \"b\"",
    ];
    let (is_toml, is_hcl) = (TOML.contains(&name), HCL.contains(&name));
    let is_block = is_hcl && name != "x.tfvars";
    let mut text = numbers.pick(&["", "", "# top\n\n", "\u{feff}"]).to_string();
    for number in 0..1 + numbers.below(9) {
        text += numbers.pick(&["", "", "", "\n", "# one\n", "\n# two\n", "# three\n\n"]);
        if name != ".env" && !is_hcl && (numbers.is_one_in(4) || number == 0 && name == ".gitconfig") {
            text += &match name {
                "Cargo.toml" if numbers.is_one_in(3) => "[[l]]\n".to_string(),
                "Cargo.toml" => format!("[t{number}{}]\n", numbers.pick(&["", ".a", ".'b c'"])),
                ".gitconfig" => format!("[s{}{}]\n", numbers.below(3), numbers.pick(&["", " \"x\""])),
                _ => format!("[s{}]\n", numbers.below(5)),
            };
        }
        let is_open = is_block && numbers.is_one_in(2);
        if is_open {
            text += &format!("b \"x{}\" {{\n", numbers.below(3));
        }
        let value = match numbers.below(4) {
            _ if !is_toml && !is_hcl => numbers.pick(WORDS),
            0 if is_toml => numbers.pick(TOML_ONLY),
            0 => numbers.pick(HCL_ONLY),
            _ => numbers.pick(VALUES),
        };
        let start = if is_open {
            "  "
        } else if name == ".env" {
            numbers.pick(&["", "", "export "])
        } else {
            ""
        };
        let key = if is_toml { numbers.pick(&["k", "k", "a.b"]) } else { "k" };
        let sign = if is_toml || is_hcl {
            " = "
        } else {
            numbers.pick(&["=", " = "])
        };
        let comment = if value.starts_with("<<") {
            ""
        } else {
            numbers.pick(&["", "", " # c"])
        };
        text += &format!("{start}{key}{number}{sign}{value}{comment}\n");
        if is_open {
            text += "}\n";
        }
    }
    match numbers.below(8) {
        0 => text.trim_end().to_string(),
        1 => text.replace('\n', "\r\n"),
        _ => text,
    }
}

/// New values for `set` in these languages.
pub const NEW_VALUES: &[&str] = &[
    "2",
    "new",
    "",
    "a b",
    "x # y",
    "x ; y",
    "1.10",
    "\"q\"",
    "[1, 2]",
    "{ a = 1 }",
    "{\"a\": [1]}",
    "[broken",
    "it's",
    "$x",
    "${x}",
    "a\nb=1",
    "日本",
    "var.y",
    " x ",
    "a\\",
];
