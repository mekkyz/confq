//! `confq convert` keeps the data and the comments, and says what is lost.
//!
//! The same was tried with thousands of random files, which `PyYAML`, `tomllib` and `json` of Python read too.

#[cfg(test)]
mod workplace;

use workplace::Workplace;

const YAML: &str = "\
# the shop
name: shop  # shown

# where it runs
server: # all
  port: 8080
  version: 1.10
  mail: \"no\"
  day: 2024-01-01
  text: |
    one
      two
  # the tags
  tags: [a, \"22:22\"]
list:
  # first
  - name: x # c
  - name: y
# end
";
const TOML: &str = "\
# the shop
name = \"shop\" # shown

# where it runs
[server] # all
port = 8080
version = 1.10
mail = \"no\"
day = 2024-01-01
text = \"\"\"
one
  two
\"\"\"
# the tags
tags = [\"a\", \"22:22\"]

# first
[[list]]
name = \"x\" # c

[[list]]
name = \"y\"
# end
";
const JSON: &str = "\
{
  \"name\": \"shop\",
  \"server\": {
    \"port\": 8080,
    \"version\": 1.10,
    \"mail\": \"no\",
    \"day\": \"2024-01-01\",
    \"text\": \"one\\n  two\\n\",
    \"tags\": [
      \"a\",
      \"22:22\"
    ]
  },
  \"list\": [
    {
      \"name\": \"x\"
    },
    {
      \"name\": \"y\"
    }
  ]
}
";

#[test]
fn each_language_gets_its_own_form() {
    let place = Workplace::new(&[("a.yml", YAML), ("a.toml", TOML), ("a.json", JSON)]);
    let run = place.run(&["convert", "a.yml", "--to", "toml", "--strict"]);
    assert_eq!(run.says(0, &[]).output, TOML);
    let run = place.run(&["convert", "a.yml", "--to", "json"]);
    run.says(
        0,
        &[
            "lost: 8 comments, because JSON has none",
            "the type of the date server.day (line 9)",
        ],
    );
    assert_eq!(run.output, JSON);
    let run = place.run(&["convert", "a.toml", "--to", "json"]);
    assert_eq!(run.output, JSON);
    // back again, all comments are there
    let back = place
        .run(&["convert", "a.toml", "--to", "yaml", "--strict"])
        .says(0, &[])
        .output
        .clone();
    for (_, comment) in YAML.lines().filter_map(|line| line.split_once('#')) {
        assert!(back.contains(&format!("#{comment}")), "{comment} in {back}");
    }
    assert!(back.contains("mail: \"no\"\n") && back.contains("- \"22:22\"\n") && back.contains("version: 1.10\n"));
    assert!(back.contains("  text: |\n    one\n      two\n"), "{back}");
}

#[test]
fn what_is_lost_has_a_name() {
    let text = "a: &x {k: 1}\nb: *x\nc: !Ref z\nd:\n  <<: *x\n1: one\ne: ~\nf: no\n";
    let place = Workplace::new(&[("a.yml", text)]);
    let losses = [
        "the anchor &x on line 1",
        "the tag !Ref on line 3",
        "the merge key << on line 5",
        "the type of the key 1 on line 6",
        "what programs with YAML 1.1 read for no on line 8",
        "the key e (line 7), because TOML has no null",
    ];
    let run = place.run(&["convert", "a.yml", "--to", "toml"]);
    run.says(0, &losses);
    assert_eq!(
        run.output,
        "c = \"z\"\n1 = \"one\"\nf = \"no\"\n\n[a]\nk = 1\n\n[b]\nk = 1\n\n[d]\nk = 1\n"
    );
    let strict = place.run(&["convert", "a.yml", "--to", "toml", "--strict", "-o", "a.toml"]);
    strict.expect(2, "", &losses);
    assert_eq!(place.names(), ["a.yml"]);
}

#[test]
fn a_file_that_is_there_stays() {
    let place = Workplace::new(&[
        ("a.ini", "; x\n[s]\nport = 80\n"),
        ("there.yml", "b: 2\n"),
        (".env", "A=no\n"),
    ]);
    place
        .run(&["convert", "a.ini", "--to", "yaml", "-o", "new.yml"])
        .says(0, &["created new.yml"]);
    assert_eq!(place.read("new.yml"), "# x\ns:\n  port: \"80\"\n");
    for output in ["there.yml", "a.ini"] {
        place.run(&["convert", "a.ini", "--to", "json", "-o", output]).expect(
            2,
            "",
            &["is there already, and confq convert overwrites nothing"],
        );
    }
    assert_eq!(place.read("there.yml"), "b: 2\n");
    assert_eq!(place.run(&["convert", ".env", "--to", "yaml"]).output, "A: \"no\"\n");
    let pipe = place.run_with("a = 1\n", &["convert", "-", "--language", "toml", "--to", "json"]);
    assert_eq!(pipe.output, "{\n  \"a\": 1\n}\n");
}

#[test]
fn what_has_no_form_stops() {
    let place = Workplace::new(&[
        ("two.yml", "a: 1\n---\nb: 2\n"),
        ("list.yml", "- 1\n"),
        ("null.yml", "a: [1, ~]\n"),
        ("large.json", "{\"a\": 12345678901234567890}\n"),
        ("inf.toml", "a = inf\n"),
        ("twice.yml", "a: 1\na: 2\n"),
        ("chart.yaml", "{{ if .x }}\na: 1\n{{ end }}\n"),
        ("main.tf", "a = var.x\n"),
        ("endless.yml", "a: &a [*a]\n"),
        ("page.md", "---\na: 1\n---\n"),
        ("a.toml", "a = 1\n"),
    ]);
    for (name, to, message) in [
        (
            "two.yml",
            "json",
            "this file has 2 documents, and only one can be converted",
        ),
        ("list.yml", "toml", "TOML is always a map"),
        ("null.yml", "toml", "the list a (line 1) has a null, and TOML has none"),
        ("large.json", "toml", "is larger than 64 bits"),
        ("inf.toml", "json", "a (line 1) is inf, and JSON has no such number"),
        ("twice.yml", "json", "appears twice"),
        ("chart.yaml", "json", "a template has no data before it runs"),
        (
            "main.tf",
            "yaml",
            "this is HCL, and its expressions have no form in another language",
        ),
        ("endless.yml", "json", ""),
        ("page.md", "json", "cannot read only the YAML at the top"),
        ("a.toml", "toml", "this file is TOML already"),
        ("a.toml", "xml", "--to is yaml, json or toml, not \"xml\""),
    ] {
        place.run(&["convert", name, "--to", to]).expect(2, "", &[message]);
    }
    let large = place.run(&["convert", "large.json", "--to", "yaml"]);
    assert_eq!(large.output, "a: 12345678901234567890\n");
    place.run(&["convert", "a.toml"]).says(2, &["--to is missing"]);
}
