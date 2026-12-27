//! What stays and what changes if a place gets new data.

use crate::{Changed, Editor, Json, ReadAs, Result, SetOptions, parse_as, parse_named};

fn assigned(name: &str, text: &str, path: &str, value: &str) -> Result<Changed> {
    let tree = parse_named(name, text).valid()?;
    let mut editor = Editor::new(&tree)?;
    editor.assign(0, &path.parse()?, value)?;
    editor.finish()
}

fn yaml(text: &str, path: &str, value: &str) -> String {
    assigned("x.yml", text, path, value).map_or_else(|problem| problem.to_string(), |changed| changed.text)
}

fn notes(text: &str, path: &str, value: &str) -> Vec<String> {
    let changed = assigned("x.yml", text, path, value).unwrap();
    changed.notes.iter().map(ToString::to_string).collect()
}

const WEB: &str = "\
# the shop
web:
  # img
  image: nginx:1   # pin
  ports: [80]
  env:
    A: 1 # a

    # about b
    B: 'x'
  l:
  - {name: a, v: 1.10} # one
  - name: b # two
    v: 2.0
# end
";

/// Changes one text in the file for each pair.
fn with(text: &str, changes: &[(&str, &str)]) -> String {
    changes.iter().fold(text.to_string(), |text, (old, new)| {
        assert_eq!(text.matches(old).count(), 1, "{old:?} in {text}");
        text.replace(old, new)
    })
}

#[test]
fn what_stays_keeps_every_byte() {
    let data = r#"{"image": "nginx:1", "ports": [80], "env": {"A": 1, "B": "x"}, "l": [{"name": "a", "v": 1.1}, {"name": "b", "v": 2}]}"#;
    assert_eq!(yaml(WEB, "web", data), WEB);
    assert_eq!(yaml(WEB, "", &format!("{{\"web\": {data}}}")), WEB);
    for (old, new, changes) in [
        ("nginx:1", "nginx:2", &[("nginx:1 ", "nginx:2 ")][..]),
        ("[80]", "[80, 443]", &[("[80]", "[80, 443]")]),
        ("\"B\": \"x\"", "\"B\": \"y\"", &[("'x'", "'y'")]),
        ("\"B\": \"x\"", "\"B\": 7", &[("'x'", "7")]),
        ("\"A\": 1, ", "", &[("    A: 1 # a\n\n", "")]),
        (", \"B\": \"x\"", "", &[("\n    # about b\n    B: 'x'\n", "")]),
        ("1.1}", "1.2}", &[("1.10", "1.2")]),
        (
            "\"v\": 2}",
            "\"v\": 2, \"w\": [1]}",
            &[("    v: 2.0\n", "    v: 2.0\n    w:\n      - 1\n")],
        ),
        (
            "\"l\": [",
            "\"l\": [{\"name\": \"no\"}, ",
            &[("  - {name: a", "  - name: \"no\"\n  - {name: a")],
        ),
        (
            "\"l\": [",
            "\"m\": {\"x\": {\"z\": []}}, \"l\": [",
            &[("    v: 2.0\n", "    v: 2.0\n  m:\n    x:\n      z: []\n")],
        ),
        (
            "{\"name\": \"a\", \"v\": 1.1}, ",
            "",
            &[("  - {name: a, v: 1.10} # one\n", "")],
        ),
    ] {
        assert!(data.contains(old), "{old}");
        assert_eq!(
            yaml(WEB, "web", &data.replace(old, new)),
            with(WEB, changes),
            "{old} to {new}"
        );
    }
}

#[test]
fn an_item_is_found_again_by_its_data_its_name_or_its_place() {
    for (text, value, expected) in [
        ("- a # 1\n- b # 2\n", "[a, b, c]", "- a # 1\n- b # 2\n- c\n"),
        ("- a # 1\n- b # 2\n", "[x, a, z, b]", "- x\n- a # 1\n- z\n- b # 2\n"),
        ("- a # 1\n- b # 2\n- c # 3\n", "[a, c]", "- a # 1\n- c # 3\n"),
        (
            "- a # 1\n- b # 2\n- c # 3\n",
            "[c, a, b]",
            "- c # 3\n- a # 1\n- b # 2\n",
        ),
        // the place decides if nothing else does
        (
            "- a # 1\n- b # 2\n- c # 3\n",
            "[a, x, c]",
            "- a # 1\n- x # 2\n- c # 3\n",
        ),
        (
            "- name: a # 1\n  v: 1\n- name: b # 2\n  v: 2\n",
            "[{name: b, v: 3}, {name: a, v: 1}]",
            "- name: b # 2\n  v: 3\n- name: a # 1\n  v: 1\n",
        ),
        (
            "- id: 1 # 1\n  v: 1\n- id: 2 # 2\n  v: 2\n",
            "[{id: 0}, {id: 2, v: 5}]",
            "- id: 0\n- id: 2 # 2\n  v: 5\n",
        ),
        // no usual name, but each item has another port
        (
            "- port: 80 # 1\n  tls: false\n- port: 443 # 2\n  tls: true\n",
            "[{port: 443, tls: false}]",
            "- port: 443 # 2\n  tls: false\n",
        ),
        // a new name for the same thing
        (
            "- name: a # 1\n  image: x\n  port: 80\n",
            "[{name: b, image: x, port: 80}]",
            "- name: b # 1\n  image: x\n  port: 80\n",
        ),
        ("[a, b, c]\n", "[c, a]", "[c, a]\n"),
        ("[a, a, b]\n", "[a, b, b]", "[a, b, b]\n"),
    ] {
        assert_eq!(yaml(text, "", value), expected, "{text:?} to {value}");
    }
}

#[test]
fn new_entries_look_like_the_ones_beside_them() {
    for (text, path, value, expected) in [
        (
            "- \"80:80\"\n",
            "",
            r#"["80:80", "22:22", "x"]"#,
            "- \"80:80\"\n- \"22:22\"\n- \"x\"\n",
        ),
        ("- '80:80'\n", "", r#"["80:80", "x"]"#, "- '80:80'\n- 'x'\n"),
        (
            "- a\n",
            "",
            r#"["a", "no", "22:22", "x"]"#,
            "- a\n- \"no\"\n- \"22:22\"\n- x\n",
        ),
        ("- {a: 1}\n", "", r#"[{"a": 1}, {"a": 2}]"#, "- {a: 1}\n- {a: 2}\n"),
        (
            "- a: 1\n",
            "",
            r#"[{"a": 1}, {"a": 2, "b": {"c": 3}}]"#,
            "- a: 1\n- a: 2\n  b:\n    c: 3\n",
        ),
        // four spaces, and blank lines between the entries
        (
            "a:\n    b: 1\n\nc:\n    d: 2\n",
            "",
            r#"{"a": {"b": 1}, "c": {"d": 2}, "e": {"f": {"g": 3}}}"#,
            "a:\n    b: 1\n\nc:\n    d: 2\n\ne:\n    f:\n      g: 3\n",
        ),
        (
            "- a: 1\n\n- a: 2\n",
            "",
            "[{a: 0}, {a: 1}, {a: 2}]",
            "- a: 0\n\n- a: 1\n\n- a: 2\n",
        ),
        ("a: 1", "", "{a: 1, b: 2}", "a: 1\nb: 2"),
        (
            "a:\r\n  b: 1\r\n",
            "a",
            "{b: 1, c: {d: 2}}",
            "a:\r\n  b: 1\r\n  c:\r\n    d: 2\r\n",
        ),
        (
            "a: {b: 1}\n",
            "a",
            r#"{"b": 1, "c": {"d": "no"}}"#,
            "a: {b: 1, c: {d: \"no\"}}\n",
        ),
        ("a: {b: 1} # c\n", "a", "{}", "a: {} # c\n"),
        ("a:\n  b: 1\n", "a", "{x: 1, z: 2}", "a:\n  x: 1\n  z: 2\n"),
    ] {
        assert_eq!(yaml(text, path, value), expected, "{text:?} to {value}");
    }
}

#[test]
fn a_comment_that_somebody_typed_stands_where_it_was_typed() {
    for (text, value) in [
        ("- 1 # c\n- 2\n", "- 1\n- 2 # c\n"),
        ("- 1\n- # c\n-\n", "- 1\n- 2 # c\n"),
        ("a: 1 # c\nb: 2\n", "b: 2\na: 1 # c\n"),
        ("a: 1 # c\nb: 2 # d\n", "a: 1 # c\n# d\nb: 3\n"),
    ] {
        let tree = crate::parse(text);
        let mut editor = Editor::new(&tree).unwrap();
        let options = SetOptions {
            read_as: ReadAs::Yaml,
            creates_path: false,
        };
        editor.set(0, &"".parse().unwrap(), value, options).unwrap();
        assert_eq!(editor.finish().unwrap().text, value, "{text:?}");
    }
}

#[test]
fn an_alias_follows_its_anchor_and_goes_only_if_it_has_to() {
    let note = |name: &str| format!("the alias *{name} gets the new value too");
    let goes = "line 3, column 7: the alias *b goes, because the new value here is another one";
    let base = "base: &b\n  r: 1 # c\ncopy: *b\n";
    for (text, data, expected, notes) in [
        (
            base,
            r#"{"base": {"r": 2}, "copy": {"r": 2}}"#,
            base.replace('1', "2"),
            vec![format!("line 3, column 7: {}", note("b"))],
        ),
        (
            base,
            r#"{"base": {"r": 2}, "copy": {"r": 1}}"#,
            "base: &b\n  r: 2 # c\ncopy:\n  r: 1\n".into(),
            vec![goes.into()],
        ),
        (
            "base: &b\n  r: 1\nweb:\n  <<: *b\n  x: 1\n",
            r#"{"base": {"r": 2, "s": 1}, "web": {"r": 2, "s": 1, "x": 3}}"#,
            "base: &b\n  r: 2\n  s: 1\nweb:\n  <<: *b\n  x: 3\n".into(),
            vec![format!("line 4, column 7: {}", note("b"))],
        ),
        (
            "a: &b {x: 1, y: &z [1, 2]}\nc: *z\nd: [*b, 3]\n",
            r#"{"a": {"x": 1, "y": [5, 2]}, "c": [5, 2], "d": [{"x": 1, "y": [5, 2]}, 4]}"#,
            "a: &b {x: 1, y: &z [5, 2]}\nc: *z\nd: [*b, 4]\n".into(),
            vec![
                format!("line 2, column 4: {}", note("z")),
                format!("line 3, column 5: {}", note("b")),
            ],
        ),
    ] {
        assert_eq!(yaml(text, "", data), expected, "{data}");
        assert_eq!(self::notes(text, "", data), notes, "{data}");
    }
}

#[test]
fn many_values_of_different_kinds_give_the_same_as_single_ones() {
    let text = "a: x # c\nb: 'y'\nc: !Ref z\nd: 1.10\ne: |\n  one\nf: [no]\n";
    let keys = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];
    let values = [
        "\"no\"",
        "2",
        "\"w\"",
        "true",
        "\"one\\ntwo\\n\"",
        "[1]",
        "\"010\"",
        "7",
        "\"a: b\"",
        "null",
        "\"\"",
        "{\"x\": 1}",
    ];
    let pairs: Vec<_> = keys.iter().zip(values).collect();
    let tree = crate::parse(text);
    let mut one_by_one = Editor::new(&tree).unwrap();
    for (key, value) in &pairs {
        one_by_one.assign(0, &key.parse().unwrap(), value).unwrap();
    }
    let mut at_once = Editor::new(&tree).unwrap();
    let place = |(key, value): &(&&str, &str)| ((0, key.parse().unwrap()), value.to_string());
    at_once
        .assign_each(&pairs.iter().map(place).collect::<Vec<_>>())
        .unwrap();
    assert_eq!(at_once.text(), one_by_one.text());
}

#[test]
fn quotes_that_somebody_typed_stay() {
    for (value, read_as, expected) in [
        ("'x'", ReadAs::Yaml, "- \"a\"\n- 'x'\n"),
        ("'x'", ReadAs::LikeBefore, "- \"a\"\n- 'x'\n"),
        ("'x'", ReadAs::Data, "- \"a\"\n- \"x\"\n"),
        ("x", ReadAs::Yaml, "- \"a\"\n- x\n"),
        ("x", ReadAs::LikeBefore, "- \"a\"\n- \"x\"\n"),
        ("x", ReadAs::Text, "- \"a\"\n- \"x\"\n"),
    ] {
        let tree = crate::parse("- \"a\"\n");
        let mut editor = Editor::new(&tree).unwrap();
        let options = SetOptions {
            read_as,
            creates_path: false,
        };
        editor.set(0, &"[+]".parse().unwrap(), value, options).unwrap();
        assert_eq!(editor.finish().unwrap().text, expected, "{value} {read_as:?}");
    }
}

#[test]
fn json_keeps_its_lines_and_its_comments() {
    let text =
        "{\n  // one\n  \"a\": {\n    \"b\": 1.10 // two\n  },\n  \"l\": [1, 2],\n  /* three */\n  \"c\": \"x\"\n}\n";
    for (value, expected) in [
        (r#"{"a": {"b": 1.1}, "l": [1, 2], "c": "x"}"#, text.to_string()),
        (r#"{"a": {"b": 2}, "l": [1, 2], "c": "x"}"#, text.replace("1.10", "2")),
        (
            r#"{"a": {"b": 1.1, "d": {"e": [1], "f": {"g": 1}}}, "l": [1, 3, 2], "c": "x"}"#,
            text.replace(
                "1.10 // two",
                "1.10, // two\n    \"d\": {\n      \"e\": [1],\n      \"f\": {\n        \"g\": 1\n      }\n    }",
            )
            .replace("[1, 2]", "[1, 3, 2]"),
        ),
        (
            r#"{"a": {"b": 1.1}, "l": [1, 2], "c": "x", "d": {"e": [1], "f": {"g": 1}}}"#,
            text.replace(
                "\"x\"\n",
                "\"x\",\n  \"d\": {\n    \"e\": [1],\n    \"f\": {\n      \"g\": 1\n    }\n  }\n",
            ),
        ),
        (r#"{"a": {"b": 1.1}, "c": "x"}"#, text.replace("  \"l\": [1, 2],\n", "")),
    ] {
        let found = assigned("x.jsonc", text, "", value).unwrap().text;
        assert_eq!(found, expected, "{value}");
        assert!(parse_as(&found, Json::WithComments).problems().is_empty());
    }
}

#[test]
fn aliases_and_merge_keys_are_never_broken_in_silence() {
    let text = "base: &b\n  a: 1 # base\n  c: 2\nweb:\n  <<: *b\n  image: x # img\nalso: *b\nlist: [*b, 3]\n";
    let same = r#"{"a": 1, "c": 2, "image": "x"}"#;
    assert_eq!(yaml(text, "web", same), text);
    assert_eq!(
        yaml(text, "web", &same.replace("\"c\": 2", "\"c\": 5")),
        text.replace("# img\n", "# img\n  c: 5\n"),
        "the own key counts more"
    );
    // without the key that << brings, only a map of its own is left
    assert_eq!(
        yaml(text, "web", r#"{"a": 1, "image": "x"}"#),
        text.replace("  <<: *b\n  image: x # img\n", "  a: 1\n  image: x\n")
    );
    let found = notes(text, "web", r#"{"a": 1, "image": "x"}"#).join("\n");
    assert!(found.contains("the merge key << goes with the old value"), "{found}");
    assert!(found.contains("# img"), "{found}");
    let list = r#"[{"a": 1, "c": 2}, 4]"#;
    assert_eq!(yaml(text, "list", list), text.replace("*b, 3]", "*b, 4]"));
    let list = r#"[{"a": 1, "c": 3}, 3]"#;
    assert_eq!(yaml(text, "list", list), text.replace("[*b, 3]", "[{a: 1, c: 3}, 3]"));
    assert_eq!(
        notes(text, "list", list),
        ["line 8, column 8: the alias *b goes, because the new value here is another one"]
    );
    // the anchor stays, and what it changes is said
    let base = r#"{"a": 1, "c": 3}"#;
    assert_eq!(yaml(text, "base", base), text.replace("c: 2", "c: 3"));
    let found = notes(text, "base", base);
    assert_eq!(found.len(), 3, "{found:?}");
    let inner = "a:\n  b: &x {k: 1}\n  c: 1\nd: *x\n";
    assert_eq!(
        yaml(inner, "a", r#"{"b": {"k": 2}, "c": 1}"#),
        inner.replace("k: 1", "k: 2")
    );
    assert_eq!(
        notes(inner, "a", r#"{"b": {"k": 2}, "c": 1}"#),
        ["line 4, column 4: the alias *x gets the new value too"]
    );
    let gone = assigned("x.yml", inner, "a", r#"{"c": 1}"#).unwrap_err();
    assert_eq!(gone.code, "lost-anchor", "{gone}");
}

#[test]
fn the_form_of_new_data_counts_only_if_somebody_typed_it() {
    let set = |text: &str, value: &str, read_as| {
        let tree = crate::parse(text);
        let mut editor = Editor::new(&tree).unwrap();
        let options = SetOptions {
            read_as,
            creates_path: false,
        };
        editor.set(0, &"a".parse().unwrap(), value, options).unwrap();
        editor.finish().unwrap().text
    };
    let text = "a:\n  v: 1.10 # v\n  r: no # r\n  s: \"no\" # s\n  t: !x y # t\n";
    for (value, read_as, changes) in [
        ("{v: 1.1, r: 'no', s: 'no', t: y}", ReadAs::Data, &[][..]),
        ("{v: 1.1, r: 'no', s: no, t: y}", ReadAs::LikeBefore, &[("1.10", "1.1")]),
        (
            "{v: 1.10, r: 'no', s: no, t: y}",
            ReadAs::Yaml,
            &[("r: no", "r: 'no'"), ("\"no\"", "no")],
        ),
        ("{v: 1.10, r: no, s: 'no', t: !z y}", ReadAs::Yaml, &[("!x", "!z")]),
        (
            "{v: 1.10, r: yes, s: 'no', t: y}",
            ReadAs::LikeBefore,
            &[("r: no", "r: yes")],
        ),
        (
            "{v: 1.10, r: no, s: 'no', t: y, m: no}",
            ReadAs::LikeBefore,
            &[("# t\n", "# t\n  m: no\n")],
        ),
        (
            "{v: 1.10, r: no, s: 'no', t: y, m: 22:22}",
            ReadAs::LikeBefore,
            &[("# t\n", "# t\n  m: \"22:22\"\n")],
        ),
        (
            "{v: 1.10, r: no, s: 'no', t: y, m: 22:22}",
            ReadAs::Yaml,
            &[("# t\n", "# t\n  m: 22:22\n")],
        ),
    ] {
        assert_eq!(set(text, value, read_as), with(text, changes), "{value} {read_as:?}");
    }
}

#[test]
fn a_comment_beside_the_last_child_goes_with_it() {
    let text = "cfg:\n  y:\n    z: 1 # about z\n    k: 1.10 # about k\n";
    for (path, value, expected) in [
        (
            "cfg.y",
            "{z: 2, new: 3}",
            "cfg:\n  y:\n    z: 2 # about z\n    new: 3\n",
        ),
        ("cfg.y", "5", "cfg:\n  y: 5\n"),
        ("cfg.y", "{}", "cfg:\n  y: {}\n"),
        ("cfg", "[1]", "cfg:\n  - 1\n"),
    ] {
        assert_eq!(yaml(text, path, value), expected, "{path} {value}");
        let found = notes(text, path, value).join("\n");
        assert!(
            found.contains("goes with the old value") && found.contains("# about"),
            "{found}"
        );
    }
    // in brackets or on the line of the key, it is about the whole value
    assert_eq!(yaml("a: {b: 1} # c\n", "a", "5"), "a: 5 # c\n");
}

#[test]
fn every_language_has_the_same_way_in() {
    for (name, text, path, value, expected) in [
        (
            "x.toml",
            "[a] # one\nb = 1.10 # two\nd = [\n  1, # three\n]\n",
            "",
            r#"{"a": {"b": 1.1, "d": [1, 2], "e": "x"}}"#,
            "[a] # one\nb = 1.10 # two\nd = [\n  1, # three\n  2,\n]\ne = \"x\"\n",
        ),
        ("x.toml", "a = 'x' # c\n", "a", "y", "a = 'y' # c\n"),
        (
            "x.toml",
            "a = {b = 1} # c\n",
            "a",
            "b: 2\nc: [x]\n",
            "a = {b = 2, c = [\"x\"]} # c\n",
        ),
        (
            "x.tf",
            "locals {\n  a = { # one\n    b = 1 # two\n  }\n}\n",
            "locals.a",
            r#"{"b": 1, "c": "${var.x}"}"#,
            "locals {\n  a = { # one\n    b = 1 # two\n    c = var.x\n  }\n}\n",
        ),
        (
            ".env",
            "# one\nA=1 # two\nB=x\nC=3\n",
            "",
            r#"{"A": 1, "B": "y z", "D": true}"#,
            "# one\nA=1 # two\nB='y z'\nD=true\n",
        ),
        (".env", "A=1\n", "A", "2", "A=2\n"),
        (
            "x.ini",
            "; top\n[a]\n; one\nb = 1\nc = 2\n\n[d]\ne = 3\n",
            "",
            r#"{"a": {"b": "1", "c": "5", "f": "6"}, "d": {"e": "3"}}"#,
            "; top\n[a]\n; one\nb = 1\nc = 5\nf = 6\n\n[d]\ne = 3\n",
        ),
        ("x.ini", "[a]\nb = 1\nc = 2\n", "a", r#"{"b": "1"}"#, "[a]\nb = 1\n"),
        ("x.json", "{\"a\": [1, 2]}\n", "a[+]", "x", "{\"a\": [1, 2, \"x\"]}\n"),
    ] {
        let found =
            assigned(name, text, path, value).map_or_else(|problem| problem.to_string(), |changed| changed.text);
        assert_eq!(found, expected, "{name} {path} {value}");
    }
}

#[test]
fn a_place_that_cannot_change_changes_nothing() {
    let tree = crate::parse("a: 1\nb: {c: 2}\n");
    let mut editor = Editor::new(&tree).unwrap();
    let values = [("a", "5"), ("x.y", "1")].map(|(path, value)| ((0, path.parse().unwrap()), value.to_string()));
    assert!(editor.assign_each(&values).is_err());
    assert_eq!(editor.text(), tree.text());
    for value in ["", "{a: ", "1\n---\n2"] {
        assert!(editor.assign(0, &"a".parse().unwrap(), value).is_err(), "{value:?}");
    }
}

#[test]
fn thousands_of_differences_are_written_quickly() {
    let entry = |number: usize| {
        format!("  - name: s{number} # {number}\n    image: nginx:{number}\n    ports: [80, 443]\n    v: 1.10\n")
    };
    let text = format!("services:\n{}", (0..6000).map(entry).collect::<String>());
    let item = |number: usize| {
        let more = if number % 6 == 1 { ", \"new\": {\"a\": 1}" } else { "" };
        let image = if number % 6 == 2 { 0 } else { number };
        format!("{{\"name\": \"s{number}\", \"image\": \"nginx:{image}\", \"ports\": [80, 443], \"v\": 1.1{more}}}")
    };
    let kept = (0..6000).filter(|number| number % 6 != 3);
    let data = format!("{{\"services\": [{}]}}", kept.map(item).collect::<Vec<_>>().join(", "));
    let start = std::time::Instant::now();
    let changed = yaml(&text, "", &data);
    assert_eq!(changed.lines().count(), 1 + 5000 * 4 + 2 * 1000);
    assert_eq!(changed.matches("nginx:0\n").count(), 1001);
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}

#[test]
fn the_keys_get_another_order_only_if_somebody_asks_for_it() {
    let text = "b: 1 # one\n# two\na:\n  y: 1.10\n  x: [1] # three\nc: 3\n";
    let data = r#"{"a": {"x": [1], "y": 1.1}, "c": 4, "b": 1}"#;
    let set = |read_as| {
        let tree = crate::parse(text);
        let mut editor = Editor::new(&tree).unwrap();
        let options = SetOptions {
            read_as,
            creates_path: false,
        };
        editor.set(0, &"".parse().unwrap(), data, options).unwrap();
        editor.finish().unwrap().text
    };
    assert_eq!(set(ReadAs::Data), text.replace("c: 3", "c: 4"));
    assert_eq!(
        set(ReadAs::OrderedData),
        "# two\na:\n  x: [1] # three\n  y: 1.10\nc: 4\nb: 1 # one\n"
    );
}
