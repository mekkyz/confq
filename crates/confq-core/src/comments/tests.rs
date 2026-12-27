use super::*;
use crate::Language;

fn edited(
    name: &str,
    text: &str,
    edit: impl Fn(&mut Editor) -> Result<()>,
) -> std::result::Result<String, &'static str> {
    let tree = Language::of_name(name).parse(text).valid().unwrap();
    let mut editor = Editor::new(&tree).unwrap();
    let done = edit(&mut editor).and_then(|()| editor.finish());
    done.map(|changed| changed.text).map_err(|problem| problem.code)
}

fn comment(
    name: &str,
    text: &str,
    path: &str,
    place: CommentPlace,
    change: &CommentChange,
) -> std::result::Result<String, &'static str> {
    edited(name, text, |editor| {
        let done = editor.comment(&[(0, path.parse().unwrap())], place, change);
        done.map(drop).map_err(|(_, problem)| problem)
    })
}

fn beside(name: &str, text: &str, path: &str) -> std::result::Result<String, &'static str> {
    comment(
        name,
        text,
        path,
        CommentPlace::Beside,
        &CommentChange::Set("new".into()),
    )
}

fn above(name: &str, text: &str, path: &str) -> std::result::Result<String, &'static str> {
    comment(
        name,
        text,
        path,
        CommentPlace::Above,
        &CommentChange::Set("new\n\nline".into()),
    )
}

fn off(name: &str, text: &str, paths: &[&str]) -> std::result::Result<String, &'static str> {
    let places: Vec<(usize, Path)> = paths.iter().map(|path| (0, path.parse().unwrap())).collect();
    edited(name, text, |editor| {
        editor.switch_off(&places).map(drop).map_err(|(_, problem)| problem)
    })
}

fn on(name: &str, text: &str, path: &str) -> std::result::Result<String, &'static str> {
    edited(name, text, |editor| {
        editor.switch_on(0, &path.parse().unwrap()).map(drop)
    })
}

#[test]
fn a_comment_beside_a_value_stands_behind_it() {
    for (name, before, path, after) in [
        ("a.yml", "a: 1\nb: 2\n", "a", "a: 1 # new\nb: 2\n"),
        ("a.yml", "a: 1", "a", "a: 1 # new"),
        ("a.yml", "a: 1\r\nb: 2\r\n", "a", "a: 1 # new\r\nb: 2\r\n"),
        // the column and the blanks stay
        ("a.yml", "a: 1      # old\n", "a", "a: 1      # new\n"),
        ("a.yml", "a: 1\t#old\n", "a", "a: 1\t#new\n"),
        ("a.yml", "a: 1 #\n", "a", "a: 1 # new\n"),
        ("a.yml", "a: 1  # x\nb: 2\n", "b", "a: 1  # x\nb: 2  # new\n"),
        ("a.yml", "a: 1  \n", "a", "a: 1  # new\n"),
        // a sign without a blank in front is a part of the text
        ("a.yml", "a: x#y\n", "a", "a: x#y # new\n"),
        ("a.yml", "a:\nb: 1\n", "a", "a: # new\nb: 1\n"),
        ("a.yml", "a:\n  b: 1\n", "a", "a: # new\n  b: 1\n"),
        ("a.yml", "a: &x\n  b: 1\nc: *x\n", "a", "a: &x # new\n  b: 1\nc: *x\n"),
        ("a.yml", "a: |\n  # text\nb: 1\n", "a", "a: | # new\n  # text\nb: 1\n"),
        ("a.yml", "a: >-2 # old\n    text\n", "a", "a: >-2 # new\n    text\n"),
        ("a.yml", "a: one\n  two\nb: 1\n", "a", "a: one\n  two # new\nb: 1\n"),
        (
            "a.yml",
            "a: \"one\n  # two\"\nb: 1\n",
            "a",
            "a: \"one\n  # two\" # new\nb: 1\n",
        ),
        ("a.yml", "a: [1, 2]\n", "a", "a: [1, 2] # new\n"),
        ("a.yml", "a: [\n  1,\n  2\n]\n", "a", "a: [ # new\n  1,\n  2\n]\n"),
        ("a.yml", "a: [1,\n  2]\n", "a", "a: [1,\n  2] # new\n"),
        ("a.yml", "a: [1,\n  2]\n", "a[0]", "a: [1, # new\n  2]\n"),
        ("a.yml", "- a\n- b: 1\n  c: 2\n", "[0]", "- a # new\n- b: 1\n  c: 2\n"),
        ("a.yml", "- a\n- b: 1\n  c: 2\n", "[1].b", "- a\n- b: 1 # new\n  c: 2\n"),
        ("a.yml", "-\n  b: 1\n", "[0]", "- # new\n  b: 1\n"),
        ("a.yml", "a: 'x # y'\n", "a", "a: 'x # y' # new\n"),
        ("a.yml", "? a\n: 1\n", "a", "? a\n: 1 # new\n"),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  \"b\": {\n    \"c\": 2\n  }\n}\n",
            "a",
            "{\n  \"a\": 1, // new\n  \"b\": {\n    \"c\": 2\n  }\n}\n",
        ),
        (
            "a.jsonc",
            "{\n  \"b\": {\n    \"c\": 2\n  }\n}\n",
            "b",
            "{\n  \"b\": { // new\n    \"c\": 2\n  }\n}\n",
        ),
        (
            "a.jsonc",
            "{\n  \"a\": 1 /* old */,\n  \"b\": 2\n}\n",
            "a",
            "{\n  \"a\": 1 /* new */,\n  \"b\": 2\n}\n",
        ),
        (
            "a.json",
            "{\n  // one\n  \"a\": 1\n}\n",
            "a",
            "{\n  // one\n  \"a\": 1 // new\n}\n",
        ),
        ("a.toml", "[a]\nb = 1\n", "a", "[a] # new\nb = 1\n"),
        ("a.toml", "[a]\nb = 1\n", "a.b", "[a]\nb = 1 # new\n"),
        ("a.toml", "b = [\n  1,\n]\n", "b", "b = [ # new\n  1,\n]\n"),
        ("a.toml", "b = [\n  1,\n]\n", "b[0]", "b = [\n  1, # new\n]\n"),
        (
            "a.toml",
            "b = \"\"\"\n# x\n\"\"\"\n",
            "b",
            "b = \"\"\"\n# x\n\"\"\" # new\n",
        ),
        (
            "a.toml",
            "[[a]]\nb = 1\n[[a]]\nb = 2\n",
            "a[1]",
            "[[a]]\nb = 1\n[[a]] # new\nb = 2\n",
        ),
        (
            "a.tf",
            "resource \"a\" \"b\" {\n  c = 1\n}\n",
            "resource.a.b",
            "resource \"a\" \"b\" { # new\n  c = 1\n}\n",
        ),
        (
            "a.tf",
            "resource \"a\" \"b\" {\n  c = 1 // x\n  d = 2\n}\n",
            "resource.a.b.d",
            "resource \"a\" \"b\" {\n  c = 1 // x\n  d = 2 // new\n}\n",
        ),
        (".env", "A=1 # old\n", "A", "A=1 # new\n"),
        (".env", "A='1' # old\n", "A", "A='1' # new\n"),
        ("a.ini", "[s]\na = 1 ; old\n", "s.a", "[s]\na = 1 ; new\n"),
    ] {
        assert_eq!(beside(name, before, path).as_deref(), Ok(after), "{path} in {before:?}");
        assert_eq!(
            beside(name, after, path).as_deref(),
            Ok(after),
            "twice: {path} in {before:?}"
        );
        let gone = comment(name, after, path, CommentPlace::Beside, &CommentChange::Delete).unwrap();
        assert!(!gone.contains("new"), "{gone:?}");
        let has_no_old = !before.contains("old") && !before.contains("1  \n") && !before.contains("1 #\n");
        assert!(!has_no_old || gone == before, "{gone:?} is not {before:?}");
    }
}

#[test]
fn a_comment_that_cannot_stand_beside_is_refused() {
    for (name, text, path, code) in [
        ("a.yml", "a: [1, 2]\n", "a[0]", "no-place"),
        ("a.yml", "a: [1, 2]\n", "a[1]", "no-place"),
        ("a.yml", "a: {b: 1}\n", "a.b", "no-place"),
        ("a.yml", "- b: 1\n  c: 2\n", "[0]", "no-place"),
        ("a.yml", "a: 1\n", "", "wrong-path"),
        ("a.yml", "a: &x {b: 1}\nc: *x\n", "c.b", "through-alias"),
        ("a.yml", "a: [ # one\n  1\n] # two\n", "a", "no-place"),
        ("a.json", "{\n  \"a\": 1\n}\n", "a", "no-comments-in-json"),
        ("package.json", "{\n  \"a\": 1\n}\n", "a", "no-comments-in-json"),
        ("a.jsonl", "{\"a\": 1}\n{\"a\": 2}\n", "a", "no-comments-in-json"),
        ("a.toml", "[a.b]\nc = 1\n", "a", "no-line"),
        ("a.toml", "a = { b = 1, c = 2 }\n", "a.b", "no-place"),
        ("a.tf", "a = <<EOT\nx\nEOT\n", "a", "no-place"),
        ("a.tf", "a \"b\" {}\n", "a", "no-line"),
        (".env", "A=1\n", "A", "no-place"),
        ("a.ini", "[s]\na = 1\n", "s.a", "no-place"),
        ("a.ini", "[s]\na = 1\n", "s", "no-place"),
        ("setup.cfg", "[s]\na = 1 ; old\n", "s.a", "no-place"),
        (".babelrc", "{\n  \"a\": 1\n}\n", "a", "no-comments-in-json"),
    ] {
        assert_eq!(beside(name, text, path), Err(code), "{path} in {text:?}");
    }
    // for YAML, // is a text
    let json = "{\n  // x\n  \"a\": 1,\n  \"b\": 2\n}\n";
    assert_eq!(beside("a.yml", json, "b"), Err("json-comment"));
}

#[test]
fn comments_above_stand_in_the_column_of_the_entry() {
    for (name, before, path, after) in [
        ("a.yml", "a: 1\nb: 2\n", "a", "# new\n#\n# line\na: 1\nb: 2\n"),
        (
            "a.yml",
            "a:\r\n  b: 2\r\n",
            "a.b",
            "a:\r\n  # new\r\n  #\r\n  # line\r\n  b: 2\r\n",
        ),
        ("a.yml", "a: 1\n# old\nb: 2\n", "b", "a: 1\n# new\n#\n# line\nb: 2\n"),
        (
            "a.yml",
            "a: 1\n\n#old\n#more\nb: 2\n",
            "b",
            "a: 1\n\n#new\n#\n#line\nb: 2\n",
        ),
        (
            "a.yml",
            "a: 1\n# old\n\nb: 2\n",
            "b",
            "a: 1\n# old\n\n# new\n#\n# line\nb: 2\n",
        ),
        ("a.yml", "a:\n- b: 1\n", "a[0].b", "a:\n# new\n#\n# line\n- b: 1\n"),
        ("a.yml", "a: |\n  x\nb: 1\n", "b", "a: |\n  x\n# new\n#\n# line\nb: 1\n"),
        ("a.yml", "\u{FEFF}a: 1\n", "a", "\u{FEFF}# new\n#\n# line\na: 1\n"),
        (
            "a.yml",
            "a: [\n  1\n]\n",
            "a[0]",
            "a: [\n  # new\n  #\n  # line\n  1\n]\n",
        ),
        (
            "a.jsonc",
            "{\n\t\"a\": 1\n}\n",
            "a",
            "{\n\t// new\n\t//\n\t// line\n\t\"a\": 1\n}\n",
        ),
        ("a.toml", "[a.b]\nc = 1\n", "a.b", "# new\n#\n# line\n[a.b]\nc = 1\n"),
        (
            "a.tf",
            "a \"b\" {\n  c = 1\n}\n",
            "a.b.c",
            "a \"b\" {\n  # new\n  #\n  # line\n  c = 1\n}\n",
        ),
        (".env", "export A=1\n", "A", "# new\n#\n# line\nexport A=1\n"),
        ("a.ini", "[s]\na = 1\n", "s.a", "[s]\n; new\n;\n; line\na = 1\n"),
        (
            "a.ini",
            "[s]\n# x\n\na = 1\n",
            "s",
            "# new\n#\n# line\n[s]\n# x\n\na = 1\n",
        ),
        (
            ".gitconfig",
            "[remote \"o\"]\n\turl = x\n",
            "remote.o.url",
            "[remote \"o\"]\n\t; new\n\t;\n\t; line\n\turl = x\n",
        ),
    ] {
        assert_eq!(above(name, before, path).as_deref(), Ok(after), "{path} in {before:?}");
        assert_eq!(
            above(name, after, path).as_deref(),
            Ok(after),
            "twice: {path} in {before:?}"
        );
        let gone = comment(name, after, path, CommentPlace::Above, &CommentChange::Delete).unwrap();
        assert!(gone == before || before.contains("old"), "{gone:?} is not {before:?}");
    }
}

#[test]
fn a_comment_above_that_is_about_more_than_the_entry_stays() {
    for text in [
        "# old\na: 1\n",
        "x: 1\n# b: 2\na: 1\n",
        "x: 1\n# ----\n# Old\n# ----\na: 1\n",
    ] {
        assert_eq!(above("a.yml", text, "a"), Err("keeps-comment"), "{text:?}");
        let add = CommentChange::Add("new".into());
        let added = comment("a.yml", text, "a", CommentPlace::Above, &add).unwrap();
        assert_eq!(added, text.replace("a: 1", "# new\na: 1"));
        assert_eq!(comment("a.yml", &added, "a", CommentPlace::Above, &add), Ok(added));
    }
    assert_eq!(above("a.yml", "a: {b: 1}\n", "a.b"), Err("no-place"));
    assert_eq!(above("a.yml", "--- {a: 1}\n", "a"), Err("no-place"));
}

#[test]
fn a_text_that_could_end_the_comment_is_refused() {
    let set = |place, text: &str| comment("a.yml", "a: 1\n", "a", place, &CommentChange::Set(text.into()));
    for text in ["", " ", "a\nb", "# a", "a\rb: 2", "a\u{85}b: 2", "a\u{2028}b: 2", "a\0"] {
        assert_eq!(set(CommentPlace::Beside, text), Err("comment-text"), "{text:?}");
    }
    for text in ["#1 priority", "a # b", "it's \"x", "é 中", "tab\there"] {
        assert_eq!(set(CommentPlace::Beside, text), Ok(format!("a: 1 # {text}\n")));
    }
    let inside = CommentChange::Set("a */ b".into());
    let json = "{\n  \"a\": 1 /* x */\n}\n";
    assert_eq!(
        comment("a.jsonc", json, "a", CommentPlace::Beside, &inside),
        Err("comment-text")
    );
    let action = CommentChange::Set("{{ .x }}".into());
    let template = "a: 1\n{{- if .x }}\nb: 1\n{{- end }}\n";
    assert_eq!(
        comment("a.yml", template, "a", CommentPlace::Beside, &action),
        Err("template-action")
    );
}

#[test]
fn an_entry_goes_off_and_comes_back_with_the_same_bytes() {
    for (name, before, path, after) in [
        ("a.yml", "a: 1\nb: 2\n", "a", "# a: 1\nb: 2\n"),
        ("a.yml", "a: 1 # x\nb: 2", "b", "a: 1 # x\n# b: 2"),
        (
            "a.yml",
            "x:\r\n  a:\r\n    b: 1\r\n\r\n    # in a\r\n    c: 2\r\n  d: 1\r\n",
            "x.a",
            "x:\r\n  # a:\r\n  #   b: 1\r\n  #\r\n  #   # in a\r\n  #   c: 2\r\n  d: 1\r\n",
        ),
        (
            "a.yml",
            "a:\n  b: 1\n  # end of a\nc: 1\n",
            "a",
            "# a:\n#   b: 1\n#   # end of a\nc: 1\n",
        ),
        (
            "a.yml",
            "a: |\n  x\n\n    y\n\nb: 1\n",
            "a",
            "# a: |\n#   x\n#\n#     y\n\nb: 1\n",
        ),
        ("a.yml", "a: |+\n  x\n\n\nb: 1\n", "a", "# a: |+\n#   x\n#\n#\nb: 1\n"),
        ("a.yml", "x:\n  a: 1\ny: 1\n", "x.a", "x: {}\n  # a: 1\ny: 1\n"),
        ("a.yml", "x: # why\n- 1\ny: 1\n", "x[0]", "x: [] # why\n# - 1\ny: 1\n"),
        (
            "a.yml",
            "- a\n- b: 1\n  c: 2\n- d\n",
            "[1]",
            "- a\n# - b: 1\n#   c: 2\n- d\n",
        ),
        ("a.yml", "a: [\n  1,\n  2\n]\n", "a[0]", "a: [\n  # 1,\n  2\n]\n"),
        ("a.yml", "a: \"x\n  y\"\nb: 1\n", "a", "# a: \"x\n#   y\"\nb: 1\n"),
        (
            "a.yml",
            "# old text\n# b: 3\na: 1\nb: 2\n",
            "a",
            "# old text\n# b: 3\n# a: 1\nb: 2\n",
        ),
        ("a.yml", "a: 1\n---\nb: 2\n", "a", ""),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  \"b\": 2\n}\n",
            "a",
            "{\n  // \"a\": 1,\n  \"b\": 2\n}\n",
        ),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  \"b\": 2 // x\n}\n",
            "b",
            "{\n  \"a\": 1\n  // \"b\": 2 // x\n}\n",
        ),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  \"b\": 2,\n}\n",
            "b",
            "{\n  \"a\": 1,\n  // \"b\": 2,\n}\n",
        ),
        (
            "a.jsonc",
            "{\n  \"a\": {\n    \"b\": 2\n  }\n}\n",
            "a.b",
            "{\n  \"a\": {\n    // \"b\": 2\n  }\n}\n",
        ),
        (
            "a.toml",
            "[a]\nb = 1\nc = 2\n\n[d]\ne = 1\n",
            "a",
            "# [a]\n# b = 1\n# c = 2\n\n[d]\ne = 1\n",
        ),
        (
            "a.toml",
            "[a]\nb = [\n  1,\n]\nc = 2\n",
            "a.b",
            "[a]\n# b = [\n#   1,\n# ]\nc = 2\n",
        ),
        ("a.toml", "x = 1\n[a.b]\nc = 1\n", "a.b", "x = 1\n# [a.b]\n# c = 1\n"),
        (
            "a.toml",
            "[[a]]\nb = 1\n[[a]]\nb = 2\n",
            "a[1]",
            "[[a]]\nb = 1\n# [[a]]\n# b = 2\n",
        ),
        (
            "a.toml",
            "a = \"\"\"\nx\n\n  y\n\"\"\"\nb = 1\n",
            "a",
            "# a = \"\"\"\n# x\n#\n#   y\n# \"\"\"\nb = 1\n",
        ),
        (
            "a.tf",
            "a \"b\" {\n  c = 1\n}\nd \"e\" {\n}\n",
            "a.b",
            "# a \"b\" {\n#   c = 1\n# }\nd \"e\" {\n}\n",
        ),
        (
            "a.tf",
            "a \"b\" {\n  c = <<EOT\nx\nEOT\n  d = 1\n}\n",
            "a.b.c",
            "a \"b\" {\n#   c = <<EOT\n# x\n# EOT\n  d = 1\n}\n",
        ),
        (".env", "A=1\nB=2\n", "A", "# A=1\nB=2\n"),
        (".env", "A=\"1\nx\"\nB=2\n", "A", "# A=\"1\n# x\"\nB=2\n"),
        ("a.ini", "[s]\na = 1\nb = 2\n", "s.b", "[s]\na = 1\n; b = 2\n"),
        (
            "a.ini",
            "[s]\na = 1\nb = 2\n\n[t]\nc = 1\n",
            "s",
            "; [s]\n; a = 1\n; b = 2\n\n[t]\nc = 1\n",
        ),
        (
            ".gitconfig",
            "[a]\n\tb = 1\n[remote \"o\"]\n\turl = x\n",
            "remote.o",
            "[a]\n\tb = 1\n; [remote \"o\"]\n; \turl = x\n",
        ),
    ] {
        if after.is_empty() {
            assert_eq!(off(name, before, &[path]), Err("last-entry"), "{before:?}");
            continue;
        }
        let gone = off(name, before, &[path]);
        assert_eq!(gone.as_deref(), Ok(after), "{path} in {before:?}");
        assert_eq!(on(name, after, path).as_deref(), Ok(before), "{path} in {after:?}");
    }
}

#[test]
fn several_entries_go_off_at_once() {
    let json = "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n";
    assert_eq!(
        off("a.jsonc", json, &["b", "c"]).as_deref(),
        Ok("{\n  \"a\": 1\n  // \"b\": 2,\n  // \"c\": 3\n}\n")
    );
    let yaml = "x:\n  a: 1\n  b:\n    c: 1\ny: 2\n";
    assert_eq!(
        off("a.yml", yaml, &["x.b.c", "x.b", "x.a"]).as_deref(),
        Ok("x: {}\n  # a: 1\n  # b:\n  #   c: 1\ny: 2\n")
    );
}

#[test]
fn comments_of_other_people_are_switched_on_if_it_is_clear_what_belongs() {
    for (name, before, path, after) in [
        ("a.yml", "x:\n  b: 1\n#  a: 1\n", "x.a", "x:\n  b: 1\n  a: 1\n"),
        ("a.yml", "x:\n  b: 1\n  #a: 1\n", "x.a", "x:\n  b: 1\n  a: 1\n"),
        ("a.yml", "x:\n#   a: 1\ny: 1\n", "x.a", "x:\n  a: 1\ny: 1\n"),
        (
            "a.yml",
            "# only for tests\n# a: 1\n# and this too\nb: 1\n",
            "a",
            "# only for tests\na: 1\n# and this too\nb: 1\n",
        ),
        (
            "a.yml",
            "# a:\n#   c: 1\n#\n# d: 1\nb: 1\n",
            "a",
            "a:\n  c: 1\n#\n# d: 1\nb: 1\n",
        ),
        ("a.yml", "# a:\n# - 1\n# - 2\nb: 1\n", "a", "a:\n- 1\n- 2\nb: 1\n"),
        ("a.yml", "l:\n- a\n# - b\n- c\n", "l[1]", "l:\n- a\n- b\n- c\n"),
        ("a.yml", "# a: 1\n", "a", "a: 1\n"),
        (
            "a.yml",
            "x:\n  # a: 1\ny:\n  # a: 2\n",
            "y.a",
            "x:\n  # a: 1\ny:\n  a: 2\n",
        ),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  // \"b\": 2\n  \"c\": 3\n}\n",
            "b",
            "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n",
        ),
        (
            ".env",
            "# the port\n#PORT=80\nA=1\n",
            "PORT",
            "# the port\nPORT=80\nA=1\n",
        ),
        (
            "a.toml",
            "[a]\nb = 1\n# c = 2\n# [d]\n# c = 3\n",
            "a.c",
            "[a]\nb = 1\nc = 2\n# [d]\n# c = 3\n",
        ),
    ] {
        assert_eq!(on(name, before, path).as_deref(), Ok(after), "{path} in {before:?}");
    }
    for (name, text, path, code) in [
        ("a.yml", "# a: 1\n# a: 2\nb: 1\n", "a", "several-switched-off"),
        ("a.yml", "# a: 1\na: 2\n", "a", "is-on"),
        ("a.yml", "# a word\nb: 2\n", "a", "no-switched-off"),
        ("a.yml", "# a: [1\nb: 2\n", "a", "no-switched-off"),
        ("a.yml", "x: 1\n# a: 1\n", "x.a", "no-switched-off"),
        ("a.yml", "# a: *y\nb: 2\n", "a", "unknown-alias"),
        ("a.toml", "[a]\nb = 1\n\n# [d]\n# c = 3\n", "a.c", "inside-switched-off"),
    ] {
        assert_eq!(on(name, text, path), Err(code), "{path} in {text:?}");
    }
    assert_eq!(on("a.yml", "a: 1\n", "a").as_deref(), Ok("a: 1\n"));
    let by_line = |text: &str, line| edited("a.yml", text, |editor| editor.switch_on_line(line).map(drop));
    assert_eq!(
        by_line("# a: 1\n# a: 2\nb: 1\n", 2).as_deref(),
        Ok("# a: 1\na: 2\nb: 1\n")
    );
    assert_eq!(by_line("# a: 1\n", 3), Err("no-switched-off"));
}

#[test]
fn an_entry_that_would_not_come_back_stays() {
    for (name, text, path, code) in [
        ("a.yml", "a: 1\n", "a", "last-entry"),
        ("a.yml", "- a: 1\n  b: 2\n", "[0].a", "shared-line"),
        ("a.yml", "a: {b: 1}\n", "a.b", "shared-line"),
        // the comment below would be a part of the text
        ("a.yml", "a: x\n#   more\nb: 1\n", "a", "no-way-back"),
        ("a.yml", "a: &x 1\nb: *x\n", "a", "unknown-alias"),
        (
            "a.yml",
            "x:\n  a:\n    b: 1\n \n    c: 1\n  d: 1\n",
            "x.a",
            "other-blanks",
        ),
        ("a.json", "{\n  \"a\": 1,\n  \"b\": 2\n}\n", "a", "no-comments-in-json"),
        ("a.tf", "p {\n  a = 1\n}\np {\n  a = 2\n}\n", "p[0]", "other-data"),
        ("a.toml", "[a]\nb = 1\n[c]\nd = 1\n[a.e]\nf = 1\n", "a", "other-data"),
    ] {
        assert_eq!(off(name, text, &[path]), Err(code), "{path} in {text:?}");
    }
}

#[test]
fn thousands_of_entries_go_off_and_on_at_once() {
    let start = std::time::Instant::now();
    let numbers = 0..600;
    let entry = |number| format!("  s{number}:\n    image: a{number} # x\n    # image: old\n    l:\n    - {number}\n");
    let text = format!("services:\n{}", numbers.clone().map(entry).collect::<String>());
    let tree = crate::parse(&text);
    for key in ["image", "l[0]"] {
        let path = |number| (0, format!("services.s{number}.{key}").parse().unwrap());
        let places: Vec<(usize, Path)> = numbers.clone().map(path).collect();
        let mut editor = Editor::new(&tree).unwrap();
        assert_eq!(editor.switch_off(&places).unwrap().len(), 600);
        let off = editor.finish().unwrap().text;
        let without = crate::parse(&off);
        let mut editor = Editor::new(&without).unwrap();
        // two comments with the same key are looked at one by one
        assert_eq!(editor.switch_on_all(&places).is_none(), key == "image");
        let bare = off.replace("    # image: old\n", "");
        let without = crate::parse(&bare);
        let mut editor = Editor::new(&without).unwrap();
        assert_eq!(editor.switch_on_all(&places).unwrap(), places);
        assert_eq!(editor.finish().unwrap().text, text.replace("    # image: old\n", ""));
    }
    let seconds = start.elapsed().as_secs_f32();
    assert!(seconds < 10.0, "{seconds} seconds");
}

#[test]
fn entries_that_share_a_bracket_or_a_comma_come_back_at_once() {
    let paths =
        |names: &[&str]| -> Vec<(usize, Path)> { names.iter().map(|name| (0, name.parse().unwrap())).collect() };
    for (name, text, wanted) in [
        (
            "a.yml",
            "x:\n  a: 1\n  b: 2\ny:\n- a: 1\n  b: 2\n",
            vec!["x.a", "x.b", "y[0].b"],
        ),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n",
            vec!["b", "c"],
        ),
        (
            "a.jsonc",
            "{\n  \"a\": 1,\n  \"b\": 2,\n  \"c\": 3\n}\n",
            vec!["a", "b", "c"],
        ),
        ("a.toml", "[a]\nb = 1\nc = 2\n[d.e]\nf = 1\n", vec!["a.c", "d.e"]),
    ] {
        let tree = Language::of_name(name).parse(text).valid().unwrap();
        let places = paths(&wanted);
        let mut editor = Editor::new(&tree).unwrap();
        editor.switch_off(&places).unwrap();
        let off = editor.finish().unwrap().text;
        let without = tree.read_again(&off);
        let mut editor = Editor::new(&without).unwrap();
        assert_eq!(editor.switch_on_all(&places), Some(places), "{off}");
        assert_eq!(editor.finish().unwrap().text, text);
    }
}

#[test]
fn an_alias_keeps_its_value() {
    let twice = "a: &x 1\nb: &x 2\nc: *x\n";
    assert_eq!(off("a.yml", twice, &["b"]), Err("other-data"));
    assert_eq!(on("a.yml", &twice.replace("b:", "# b:"), "b"), Err("other-data"));
    let unused = "a: &x 1\nb: *x\nc: &x 2\n";
    assert_eq!(
        off("a.yml", unused, &["c"]).as_deref(),
        Ok("a: &x 1\nb: *x\n# c: &x 2\n")
    );
    assert_eq!(
        beside("a.yml", twice, "a").as_deref(),
        Ok("a: &x 1 # new\nb: &x 2\nc: *x\n")
    );
}

#[test]
fn several_comments_above_go_only_if_each_is_about_its_entry() {
    let places =
        |paths: &[&str]| -> Vec<(usize, Path)> { paths.iter().map(|path| (0, path.parse().unwrap())).collect() };
    let delete = |text: &str, paths: &[&str]| {
        edited("a.yml", text, |editor| {
            let done = editor.comment(&places(paths), CommentPlace::Above, &CommentChange::Delete);
            done.map(drop).map_err(|(_, problem)| problem)
        })
    };
    let text = "# about the file\na: 1\n# about b\nb: 1\n";
    assert_eq!(delete(text, &["a", "b"]), Err("keeps-comment"));
    assert_eq!(delete(text, &["a"]).as_deref(), Ok("a: 1\n# about b\nb: 1\n"));
    assert_eq!(
        delete(&format!("x: 1\n{text}"), &["a", "b"]).as_deref(),
        Ok("x: 1\na: 1\nb: 1\n")
    );
}

#[test]
fn a_text_with_other_line_breaks_keeps_them() {
    assert_eq!(
        above("a.yml", "a: 1\rb: 2\r", "b").as_deref(),
        Ok("a: 1\r# new\r#\r# line\rb: 2\r")
    );
    assert_eq!(off("a.yml", "a: 1\rb: 2\r", &["a"]).as_deref(), Ok("# a: 1\rb: 2\r"));
    assert_eq!(on("a.yml", "# a: 1\rb: 2\r", "a").as_deref(), Ok("a: 1\rb: 2\r"));
}
