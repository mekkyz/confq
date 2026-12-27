//! TOML and JSON at the top of Markdown files, and the block of Python files.

#[cfg(test)]
mod workplace;

use workplace::Workplace;

const TOML: &str =
    "+++\ntitle = \"First\"  # shown\ndraft = true\n\n[params]\ntags = [\"a\"]\n+++\n\n# Hello\n\n+++\ntitle = 1\n";
const JSON: &str = "{\n  \"title\": \"First }\",\n  \"draft\": true\n}\n\n# Hello\n";
const PYTHON: &str = "\
#!/usr/bin/env python
# /// script
# requires-python = \">=3.11\"
#\x20
# dependencies = [
#   \"requests<3\", # http
#
#   \"rich\",
# ]
# ///
import requests
dependencies = ['no']
";

fn place() -> Workplace {
    Workplace::new(&[
        ("toml.md", TOML),
        ("windows.md", &TOML.replace('\n', "\r\n")),
        ("json.md", JSON),
        ("script.py", PYTHON),
        ("plain.py", "print(1)\n"),
        ("page.md", "# Hello\n"),
        ("open.md", "+++\na = 1\n"),
        ("open.py", "# /// script\n# a = 1\n"),
        ("twice.py", "# /// script\n# ///\n\n# /// script\n# ///\n"),
        ("broken.py", "# /// script\n# a = 1\n# a = 2\n# ///\n"),
    ])
}

#[test]
fn values_have_the_lines_of_the_file() {
    let place = place();
    for (arguments, expected) in [
        (
            vec!["paths", "toml.md"],
            "title\tFirst\ndraft\ttrue\nparams.tags[0]\ta\n",
        ),
        (vec!["get", "windows.md", "params.tags[0]"], "a\n"),
        (vec!["get", "toml.md:2"], "First\n"),
        (vec!["get", "json.md", "title"], "First }\n"),
        (vec!["get", "json.md:3"], "true\n"),
        (vec!["get", "script.py", "dependencies[name=rich]"], "rich\n"),
        (vec!["get", "script.py:6"], "requests<3\n"),
        (vec!["get", "--path", "script.py:3:3"], "requires-python\n"),
        (vec!["get", "*.py", "requires-python"], ">=3.11\n"),
    ] {
        let run = place.run(&arguments);
        assert_eq!(run.output, expected, "{arguments:?} {}", run.messages);
    }
    for (name, line, message) in [
        (
            "toml.md",
            8,
            "line 8 is below the TOML at the top, which ends on line 6",
        ),
        (
            "json.md",
            6,
            "line 6 is below the JSON at the top, which ends on line 4",
        ),
        (
            "script.py",
            11,
            "line 11 is below the block # /// script, which ends on line 9",
        ),
        ("script.py", 1, "there is no value on line 1"),
    ] {
        place.run(&["get", &format!("{name}:{line}")]).says(2, &[message]);
    }
}

#[test]
fn only_the_lines_of_the_change_are_different() {
    for (name, arguments, old, new) in [
        (
            "toml.md",
            vec!["set", "toml.md", "title", "Second"],
            "\"First\"",
            "\"Second\"",
        ),
        (
            "toml.md",
            vec!["delete", "toml.md", "title"],
            "title = \"First\"  # shown\n",
            "",
        ),
        (
            "toml.md",
            vec!["rename", "toml.md", "draft", "hidden"],
            "draft",
            "hidden",
        ),
        (
            "toml.md",
            vec!["set", "toml.md", "params.x", "1"],
            "[\"a\"]\n",
            "[\"a\"]\nx = 1\n",
        ),
        (
            "windows.md",
            vec!["set", "windows.md", "draft", "false"],
            "true",
            "false",
        ),
        ("json.md", vec!["set", "json.md", "draft", "false"], "true", "false"),
        (
            "json.md",
            vec!["set", "json.md", "a", "x"],
            "true\n",
            "true,\n  \"a\": \"x\"\n",
        ),
        ("json.md", vec!["move", "json.md", "draft", "hidden"], "draft", "hidden"),
        (
            "script.py",
            vec!["set", "script.py", "dependencies[+]", "httpx"],
            "#   \"rich\",\n",
            "#   \"rich\",\n#   \"httpx\",\n",
        ),
        (
            "script.py",
            vec![
                "set",
                "script.py",
                "dependencies[name=requests]",
                "requests<4",
                "requires-python",
                ">=3.12",
            ],
            "",
            "",
        ),
    ] {
        let place = place();
        let before = place.read(name);
        place.run(&arguments).says(0, &[]);
        let expected = if old.is_empty() {
            before.replace("<3", "<4").replace("3.11", "3.12")
        } else {
            before.replacen(old, new, 1)
        };
        assert_eq!(place.read(name), expected, "{arguments:?}");
    }
}

#[test]
fn a_change_that_moves_the_end_is_refused() {
    let place = place();
    for name in ["toml.md", "script.py"] {
        let before = place.read(name);
        let end = if name == "toml.md" { "x\n+++\ny" } else { "x\n///\ny" };
        let run = place.run(&["set", name, "a", end]);
        if name == "toml.md" {
            run.says(
                2,
                &["after this change, the TOML at the top would start or end at another line"],
            );
            assert_eq!(place.read(name), before);
        } else {
            // only the last line of this kind ends the block
            assert_eq!(place.run(&["get", name, "a"]).code, 0, "{}", run.messages);
        }
    }
}

#[test]
fn create_adds_yaml_to_a_page_without_any() {
    let place = place();
    place.run(&["set", "page.md", "title", "Hi"]).says(
        2,
        &[
            "this Markdown file has no YAML at the top",
            "confq set page.md title Hi --create adds it",
        ],
    );
    place
        .run(&["set", "page.md", "title", "Hi", "params.a", "1", "--create"])
        .says(0, &[]);
    assert_eq!(
        place.read("page.md"),
        "---\ntitle: Hi\nparams:\n  a: 1\n---\n\n# Hello\n"
    );
    for (before, after) in [
        ("", "---\ntitle: Hi\n---\n"),
        ("\nx\n", "---\ntitle: Hi\n---\n\nx\n"),
        ("x\r\n", "---\r\ntitle: Hi\r\n---\r\n\r\nx\r\n"),
    ] {
        place.write("new.md", before);
        place.run(&["set", "new.md", "title", "Hi", "--create"]).says(0, &[]);
        assert_eq!(place.read("new.md"), after, "{before:?}");
    }
    let run = place.run_with("x\n", &["set", "-", "a", "1", "--create", "--language", "markdown"]);
    assert_eq!(run.output, "---\na: 1\n---\n\nx\n");
    let run = place.run_with("a: 1\n", &["set", "-", "b", "1", "--create"]);
    assert_eq!(run.output, "a: 1\nb: 1\n", "a pipe can be read only once");
    // only one of many files could be meant without a page
    place.write("new.md", "x\n");
    place.run(&["set", "new*.md", "a", "1", "--create"]);
    assert_eq!(place.read("new.md"), "x\n");
}

#[test]
fn what_cannot_be_read_is_explained() {
    let place = place();
    for (name, message) in [
        (
            "open.md",
            "the TOML at the top has no end, a second line +++ is missing",
        ),
        ("open.py", "the block # /// script has no end, a line # /// is missing"),
        ("twice.py", "there are two blocks # /// script, and only one is allowed"),
        ("plain.py", "this Python file has no block # /// script"),
        (
            "broken.py",
            "line 3, column 3: \"a\" is already there with another value",
        ),
    ] {
        place.run(&["get", name, "a"]).says(2, &[message]);
        place.run(&["set", name, "a", "1", "--create"]).says(2, &[message]);
    }
    let note = "plain.py has no block # /// script and is left out";
    place.run(&["set", "p*.py", "a", "1"]).says(2, &[note]);
    let run = place.run(&["lint", "broken.py"]);
    assert!(run.output.starts_with("broken.py:3:3: "), "{}", run.output);
    place
        .run(&["lint", "toml.md", "json.md", "script.py"])
        .says(0, &["no findings in 3 files"]);
    place.run(&["log", "script.py"]).says(
        2,
        &["confq log cannot read only the block # /// script of a Python file"],
    );
    place.write("new.md", &TOML.replace("true", "false").replace("Hello", "Hi"));
    let run = place.run(&["diff", "toml.md", "new.md"]);
    assert_eq!(run.output, "~ draft: true -> false\n");
    run.says(
        1,
        &["only the TOML at the top is compared, the text below it is different too"],
    );
}
