//! A file with eight times as many entries takes about eight times as long, in every format and for every change of all entries.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test may panic"
)]

use confq_core::lint::lint_all_in;
use confq_core::{Address, Editor, Language, Path, SetOptions, Tree, delete_order};
use std::time::{Duration, Instant};

const FEW: usize = 300;
/// So many times more entries.
const MORE: usize = 8;
/// If each entry reads the whole text, it is `MORE * MORE`. A machine with other work needs some room.
const MOST: u32 = 28;
const TRIES: usize = 6;

/// A file with this many entries, from its name, what is above them, an entry and what is below them. `~` is the number.
#[derive(Clone, Copy)]
struct Form(&'static str, &'static str, &'static str, &'static str);

impl Form {
    fn text(self, count: usize) -> String {
        let Form(_, above, entry, below) = self;
        let entries = (0..count).map(|number| entry.replace('~', &number.to_string()));
        let text = entries.collect::<String>();
        // the last entry of JSON has no comma
        let text = if below.starts_with("\n}") {
            text.trim_end_matches(",\n")
        } else {
            &text
        };
        format!("{above}{text}{below}")
    }
}

fn places(tree: &Tree, path: &str) -> Vec<(usize, Path)> {
    let address: Address = path.parse().unwrap();
    let (_, rest) = address.split_at_star(address.count_stars());
    let whole = |found: confq_core::Match| match found.found {
        Some(_) => found.path,
        None => tree.locate(0, &Address::from(found.path).join(&rest)).unwrap(),
    };
    let found = tree.matches(0, &address).unwrap().into_iter();
    found.map(|found| (0, whole(found))).collect()
}

fn change(name: &str, text: &str, change: impl Fn(&Tree, &mut Editor)) {
    let tree = Language::of_name(name).parse(text);
    let mut editor = Editor::new(&tree).unwrap();
    change(&tree, &mut editor);
    assert!(editor.finish().unwrap().text != text);
}

/// The best time of a few tries is the one without the other work of the machine.
fn check(form: Form, what: &str, work: impl Fn(&str)) {
    let texts = [form.text(FEW), form.text(FEW * MORE)];
    let mut best = [Duration::MAX; 2];
    for _ in 0..TRIES {
        for (text, best) in texts.iter().zip(&mut best) {
            let start = Instant::now();
            work(text);
            *best = start.elapsed().min(*best);
        }
        if best[1] < best[0] * MOST {
            return;
        }
    }
    panic!(
        "{what} of {:?} in {} takes {best:?} for {MORE} times as many entries",
        form.2, form.0
    );
}

/// Everything that a command does with all entries at once. A path of `None` is not possible in this format.
fn check_all(form: Form, values: &str, new: Option<&str>, names: Option<&str>) {
    let name = form.0;
    let language = Language::of_name(name);
    check(form, "lint", |text| {
        assert!(lint_all_in(text.as_bytes(), language, &[]).findings.is_empty());
    });
    check(form, "get", |text| {
        let tree = language.parse(text);
        for (document, path) in places(&tree, values) {
            tree.get(document, &path).unwrap();
            tree.doubt(tree.find(document, &path).unwrap().value);
        }
    });
    let options = SetOptions::default();
    for path in [Some(values), new].into_iter().flatten() {
        check(form, path, |text| {
            change(name, text, |tree, editor| {
                editor.set_in_documents(&places(tree, path), "5", options).unwrap();
            });
        });
    }
    check(form, "delete", |text| {
        change(name, text, |tree, editor| {
            let paths: Vec<Path> = places(tree, values).into_iter().map(|(_, path)| path).collect();
            let places: Vec<_> = delete_order(&paths).into_iter().map(|path| (0, path)).collect();
            editor.delete_in_documents(&places).unwrap();
        });
    });
    if let Some(path) = names {
        check(form, "rename", |text| {
            change(name, text, |tree, editor| {
                editor.rename(&places(tree, path), "other").unwrap();
            });
        });
    }
}

#[test]
fn yaml_grows_in_line_with_its_entries() {
    check_all(Form("a.yml", "s:\n", "  k~: 1 # c\n", ""), "s[*]", None, None);
    let form = Form("a.yml", "s:\n", "  s~:\n    k: 1\n    l: 2\n", "");
    check_all(form, "s[*].k", Some("s[*].new"), Some("s[*].k"));
}

#[test]
fn json_grows_in_line_with_its_entries() {
    check_all(Form("a.json", "{\n", "  \"k~\": 1,\n", "\n}\n"), "[*]", None, None);
    let form = Form("a.json", "{\n", "  \"s~\": {\"k\": 1, \"l\": 2},\n", "\n}\n");
    check_all(form, "[*].k", Some("[*].new"), Some("[*].k"));
}

#[test]
fn toml_grows_in_line_with_its_entries() {
    check_all(Form("a.toml", "[s]\n", "k~ = 1 # c\n", ""), "s[*]", None, None);
    let tables = Form("a.toml", "", "[s.s~]\nk = 1\n", "");
    check_all(tables, "s[*].k", Some("s[*].new"), Some("s[*].k"));
    let items = Form("a.toml", "", "[[s]]\nk = 1\n", "");
    check_all(items, "s[*].k", Some("s[*].new"), Some("s[*].k"));
}

#[test]
fn hcl_grows_in_line_with_its_entries() {
    check_all(Form("a.tfvars", "", "k~ = 1 # c\n", ""), "[*]", None, None);
    let blocks = Form("a.tf", "", "resource \"a\" \"s~\" {\n  k = 1\n}\n", "");
    check_all(blocks, "resource.a[*].k", Some("resource.a[*].new"), None);
}

#[test]
fn env_grows_in_line_with_its_entries() {
    for entry in ["K~=a # c\n", "K~=${K1}/x\n", "K~=\"a\nB~=2\"\n", "K~=it's\n"] {
        check_all(Form(".env", "", entry, ""), "[*]", None, None);
    }
}

#[test]
fn ini_grows_in_line_with_its_entries() {
    for name in ["a.ini", "setup.cfg", ".gitconfig"] {
        check_all(Form(name, "[s]\n", "k~ = 1\n", ""), "s[*]", None, None);
        let sections = Form(name, "", "[s~]\nk = 1\n", "");
        check_all(sections, "[*].k", Some("[*].new"), Some("[*].k"));
    }
    check_all(Form(".npmrc", "", "k~=1\n", ""), "[*]", None, None);
    let remotes = Form(".gitconfig", "", "[remote \"r~\"]\n\turl = u\n", "");
    check_all(remotes, "remote[*].url", Some("remote[*].fetch"), Some("remote[*].url"));
}

/// A whole section, table or block with each path.
#[test]
fn whole_sections_grow_in_line_with_their_number() {
    for (form, path) in [
        (Form("a.yml", "s:\n", "  s~:\n    k: 1\n", ""), "s[*]"),
        (Form("a.toml", "", "[s.s~]\nk = 1\n", ""), "s[*]"),
        (Form("a.toml", "", "[[s]]\nk = 1\n", ""), "s[*]"),
        (
            Form("a.tf", "", "resource \"a\" \"s~\" {\n  k = 1\n}\n", ""),
            "resource.a[*]",
        ),
        (Form("a.ini", "", "[s~]\nk = 1\n", ""), "[*]"),
        (Form(".gitconfig", "", "[remote \"r~\"]\n\turl = u\n", ""), "remote[*]"),
    ] {
        check(form, "get", |text| {
            let tree = Language::of_name(form.0).parse(text);
            for (document, path) in places(&tree, path) {
                tree.get(document, &path).unwrap();
            }
        });
        check(form, "delete", |text| {
            change(form.0, text, |tree, editor| {
                let paths: Vec<Path> = places(tree, path).into_iter().map(|(_, path)| path).collect();
                let places: Vec<_> = delete_order(&paths).into_iter().map(|path| (0, path)).collect();
                editor.delete_in_documents(&places).unwrap();
            });
        });
    }
}
