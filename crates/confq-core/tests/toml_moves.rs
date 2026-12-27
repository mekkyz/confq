//! `move` and JSON Patch in TOML. The comments of an entry go with it.
//!
//! The same was tried with random files and patches, and compared with `tomllib` of Python and an own reading of RFC 6902.
#![allow(clippy::unwrap_used, reason = "a test may panic")]

use confq_core::{Action, Changed, Editor, Path, Result, parse_named};

const TEXT: &str = "\
# the file
name = \"shop\"

[package]
# the version
version = \"1.0\" # as in git
size.x = 1 # wide
size.y = 2

# tls
[server.tls]
# key
cert = \"x\" # c

[server.tls.more]
y = 1

[[bin]]
# first
name = \"one\"

[[bin]]
name = \"two\" # second

[lists]
all = [
  \"a\", # one
  \"b\",
]
";

fn change(text: &str, work: impl FnOnce(&mut Editor) -> Result<()>) -> Result<Changed> {
    let tree = parse_named("a.toml", text).valid()?;
    let mut editor = Editor::new(&tree)?;
    work(&mut editor)?;
    editor.finish()
}

fn moved(text: &str, from: &str, to: &str) -> Result<Changed> {
    let (from, to): (Path, Path) = (from.parse()?, to.parse()?);
    change(text, |editor| editor.move_entry(0, &from, &to).map(drop))
}

fn patched(text: &str, patch: &str) -> Result<Changed> {
    change(text, |editor| editor.patch(0, patch).map(drop))
}

#[test]
fn an_entry_moves_with_its_comments() {
    for (from, to, edits) in [
        (
            "package.version",
            "server.tls.version",
            vec![
                ("# the version\nversion = \"1.0\" # as in git\n", ""),
                (
                    "\"x\" # c\n",
                    "\"x\" # c\n# the version\nversion = \"1.0\" # as in git\n",
                ),
            ],
        ),
        // only the names in the headers change
        (
            "server.tls",
            "package.tls",
            vec![
                ("[server.tls]", "[package.tls]"),
                ("[server.tls.more]", "[package.tls.more]"),
            ],
        ),
        (
            "server",
            "web",
            vec![("[server.tls]", "[web.tls]"), ("[server.tls.more]", "[web.tls.more]")],
        ),
        (
            "bin",
            "package.bin",
            vec![("[[bin]]", "[[package.bin]]"), ("\n[[bin]]", "\n[[package.bin]]")],
        ),
        (
            "package.size",
            "server.tls.big",
            vec![
                ("size.x = 1 # wide\nsize.y = 2\n", ""),
                ("\"x\" # c\n", "\"x\" # c\nbig.x = 1 # wide\nbig.y = 2\n"),
            ],
        ),
        ("package.version", "package.v", vec![("version = ", "v = ")]),
        ("name", "name", vec![]),
    ] {
        let expected = edits.iter().fold(TEXT.to_string(), |text, (old, new)| {
            assert!(text.contains(old), "{old}");
            text.replacen(old, new, 1)
        });
        let changed = moved(TEXT, from, to).unwrap();
        assert_eq!(changed.text, expected, "{from} to {to}");
    }
    let windows = TEXT.replace('\n', "\r\n");
    let changed = moved(&windows, "package.version", "server.tls.version").unwrap();
    assert_eq!(changed.text.matches('\n').count(), changed.text.matches("\r\n").count());
    assert_eq!(
        changed.changes.first().unwrap().action,
        Action::Move("server.tls.version".parse().unwrap())
    );
}

#[test]
fn a_move_that_loses_something_is_refused() {
    for (from, to, message) in [
        ("package.version", "name", "name is there already, on line 2"),
        ("package", "package.a", "this place is inside of it"),
        ("bin[0]", "x", "this is an item of a list"),
        ("name", "new.name", "there is no table at new"),
        ("name", "lists.all", "lists.all is there already"),
        ("name", "package.version.x", "package.version is no table"),
        ("missing", "x", "there is nothing at missing"),
    ] {
        let problem = moved(TEXT, from, to).unwrap_err().to_string();
        assert!(problem.contains(message), "{from} to {to}: {problem}");
    }
    let text = "a = 1 # c\nb = { x = 1 }\n";
    let problem = moved(text, "a", "b.a").unwrap_err().to_string();
    assert!(
        problem.contains("1 comment would have no place in the brackets there"),
        "{problem}"
    );
    assert_eq!(
        moved("a = 1\nb = { x = 1 }\n", "a", "b.a").unwrap().text,
        "b = { x = 1, a = 1 }\n"
    );
}

#[test]
fn a_patch_keeps_what_it_does_not_name() {
    for (patch, old, new) in [
        ("[{op: replace, path: /package/version, value: '1.1'}]", "1.0", "1.1"),
        (
            "[{op: add, path: /lists/all/1, value: x}]",
            "# one\n",
            "# one\n  \"x\",\n",
        ),
        (
            "[{op: add, path: /lists/all/-, value: x}]",
            "  \"b\",\n",
            "  \"b\",\n  \"x\",\n",
        ),
        (
            "[{op: remove, path: /bin/1}]",
            "[[bin]]\nname = \"two\" # second\n\n",
            "",
        ),
        (
            "[{op: add, path: /package/new, value: true}]",
            "size.y = 2\n",
            "size.y = 2\nnew = true\n",
        ),
        (
            "[{op: add, path: /bin/1, value: {name: new}}]",
            "\"one\"\n\n",
            "\"one\"\n\n[[bin]]\nname = \"new\"\n\n",
        ),
        (
            "[{op: copy, from: /name, path: /package/name}]",
            "size.y = 2\n",
            "size.y = 2\nname = \"shop\"\n",
        ),
        (
            "[{op: test, path: /server/tls, value: {cert: x, more: {y: 1.0}}}]",
            "",
            "",
        ),
        (
            "[{op: move, from: /bin/0, path: /bin/1}]",
            "# first\nname = \"one\"\n\n[[bin]]\nname = \"two\" # second\n",
            "name = \"two\" # second\n\n[[bin]]\n# first\nname = \"one\"\n",
        ),
    ] {
        let found = patched(TEXT, patch).unwrap().text;
        assert_eq!(found, TEXT.replacen(old, new, 1), "{patch}");
    }
    let notes = |text: &str, patch: &str| {
        let changed = patched(text, patch).unwrap();
        let notes: Vec<_> = changed.notes.iter().map(ToString::to_string).collect();
        (changed.text, notes.join("; "))
    };
    let (text, note) = notes(TEXT, "[{op: move, from: /lists/all/0, path: /lists/all/1}]");
    assert_eq!(text, TEXT.replace("  \"a\", # one\n  \"b\",\n", "  \"b\",\n  \"a\",\n"));
    assert!(
        note.contains("1 comment at /lists/all/0 does not move with it"),
        "{note}"
    );
    let (text, note) = notes("a = 1 # old\nb = 2 # new\n", "[{op: move, from: /b, path: /a}]");
    assert_eq!(text, "a = 2 # new\n");
    assert!(note.contains("1 comment at the old /a is gone"), "{note}");
    let (text, _) = notes("a = 1\n\n[t]\nx = 1\n", "[{op: replace, path: /t, value: 5}]");
    assert_eq!(text, "a = 1\nt = 5\n");
}

#[test]
fn a_wrong_patch_changes_nothing() {
    for (patch, code) in [
        ("[{op: test, path: /name, value: other}]", "test-failed"),
        ("[{op: test, path: /server/tls/more/y, value: '1'}]", "test-failed"),
        (
            "[{op: remove, path: /name}, {op: test, path: /name, value: shop}]",
            "no-such-key",
        ),
        ("[{op: add, path: /a/b, value: 1}]", "no-such-key"),
        ("[{op: add, path: /lists/all/3, value: x}]", "no-such-item"),
        ("[{op: add, path: /a, value: null}]", "no-null"),
        ("[{op: replace, path: /a, value: 1}]", "no-such-key"),
        ("[{op: move, from: /server, path: /server/tls/x}]", "wrong-patch"),
        ("[{op: move, from: /bin/0, path: /bin/0/old}]", "wrong-patch"),
        ("[{op: remove, path: ''}]", "wrong-path"),
        ("[{op: add, path: /name/x, value: 1}]", "not-a-map"),
    ] {
        assert_eq!(patched(TEXT, patch).unwrap_err().code, code, "{patch}");
    }
}
