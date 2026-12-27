//! `confq update`: expressions with the syntax of jq that change files.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test may panic"
)]

mod workplace;

use workplace::Workplace;
use workplace::json::{Json, read_json};

const SHOP: &str = "\
# shop
base: &base
  restart: always # why

services:
  web:
    <<: *base
    image: 'nginx:1.27' # the page
    ports: [\"80:80\", 443]
    replicas: 1
  db:
    image: \"postgres:17\"
    memory: 512Mi
copy: *base
users:
  # the first one
  - name: bob # b
    age: 17
  - name: ann
    age: 30
version: 1.10
time: 1e3
day: 2026-12-24
key: !Ref Secret
";

const OBJECTS: &str = "\
kind: Deployment
metadata: {name: web}
spec:
  replicas: 2 # two
---
kind: Service
metadata: {name: web}
---
kind: Deployment
metadata: {name: job}
spec:
  replicas: 4
";

fn place() -> Workplace {
    Workplace::new(&[("shop.yml", SHOP), ("k8s/objects.yml", OBJECTS)])
}

/// Changes a file and compares it with the old text, in which these parts have changed.
#[track_caller]
fn check(name: &str, before: &str, expression: &str, changes: &[(&str, &str)]) {
    let place = Workplace::new(&[(name, before)]);
    let mut expected = before.to_string();
    for (old, new) in changes {
        assert_eq!(expected.matches(old).count(), 1, "{old:?}");
        expected = expected.replacen(old, new, 1);
    }
    place.run(&["update", name, expression]).says(0, &[]);
    assert_eq!(place.read(name), expected, "{expression}");
}

#[test]
fn only_what_is_different_is_written() {
    for (expression, changes) in [
        (".services.web.replicas += 1", vec![("replicas: 1", "replicas: 2")]),
        (
            ".services[].image |= sub(\":.*\"; \":2\")",
            vec![("nginx:1.27", "nginx:2"), ("postgres:17", "postgres:2")],
        ),
        (
            "(.users[] | select(.name == \"bob\") | .age) = 18",
            vec![("age: 17", "age: 18")],
        ),
        (
            ".services.db.memory |= \"\\((rtrimstr(\"Mi\") | tonumber) / 2)Mi\"",
            vec![("512Mi", "256Mi")],
        ),
        (
            ".users |= map(select(.age > 20))",
            vec![("  # the first one\n  - name: bob # b\n    age: 17\n", "")],
        ),
        (
            "del(.users[0].age, .services.web.ports[0])",
            vec![("    age: 17\n", ""), ("[\"80:80\", 443]", "[443]")],
        ),
        (".services.web.ports += [8080]", vec![("443]", "443, 8080]")]),
        (
            "(.services[] | .replicas) //= 3",
            vec![("memory: 512Mi\n", "memory: 512Mi\n    replicas: 3\n")],
        ),
        (
            ".services.db.deploy.replicas = 2",
            vec![("memory: 512Mi\n", "memory: 512Mi\n    deploy:\n      replicas: 2\n")],
        ),
        // a text stays a text, and a date a date
        (".version |= tostring", vec![("1.10", "\"1.10\"")]),
        (".day |= sub(\"2026\"; \"2027\")", vec![("2026-12-24", "2027-12-24")]),
        (".services.web.image = 5", vec![("'nginx:1.27'", "5")]),
        // numbers that nobody has touched keep their digits
        (". = .", vec![]),
        (".. |= .", vec![]),
        ("map_values(.)", vec![]),
        // the tag stays in front of a text
        (".key = \"Other\"", vec![("!Ref Secret", "!Ref Other")]),
        ("del(.key)", vec![("key: !Ref Secret\n", "")]),
    ] {
        check("shop.yml", SHOP, expression, &changes);
    }
}

#[test]
fn every_format_can_change() {
    let toml = "[package]\nname = 'shop' # n\nversion = \"1.2.3\"\nday = 2026-01-01\n[dependencies]\na = { version = \"1\", features = [\"x\"] }\n";
    check(
        "Cargo.toml",
        toml,
        ".package.version |= (split(\".\") | .[2] |= (tonumber + 1 | tostring) | join(\".\")) | .dependencies.a.version = \"2\"",
        &[("1.2.3", "1.2.4"), ("\"1\"", "\"2\"")],
    );
    check(
        "Cargo.toml",
        toml,
        ".package.day |= sub(\"01-01\"; \"02-03\")",
        &[("2026-01-01", "2026-02-03")],
    );
    let json = "{\n  // why\n  \"a\": 1,\n  \"list\": [1, 2]\n}\n";
    check(
        "a.json",
        json,
        ".a += 1 | .list += [3]",
        &[("1,\n", "2,\n"), ("[1, 2]", "[1, 2, 3]")],
    );
    let lines = "{\"a\":1}\n{\"a\":2}\n";
    let place = Workplace::new(&[("a.jsonl", lines)]);
    place
        .run(&["update", "a.jsonl", ".a += 1", "--all-documents"])
        .says(0, &[]);
    assert_eq!(place.read("a.jsonl"), "{\"a\":2}\n{\"a\":3}\n");
    let hcl = "resource \"a\" \"b\" {\n  size  = var.size # s\n  count = 2\n}\n";
    check("main.tf", hcl, ".resource.a.b[0].count *= 2", &[("= 2", "= 4")]);
    check(
        ".env",
        "# c\nPORT=8080\nNAME=\"a b\"\n",
        ".PORT |= (tonumber + 1)",
        &[("8080", "8081")],
    );
    check(
        "app.ini",
        "[server]\nport = 80 \n",
        ".server.port |= (tonumber + 1)",
        &[("80", "81")],
    );
    check(
        "post.md",
        "---\ntitle: A # t\n---\n# Page A\n",
        ".title |= ascii_downcase",
        &[("A # t", "a # t")],
    );
    check("windows.yml", "a: 1\r\nb: 2\r\n", ".b = 3", &[("2", "3")]);
    let place = Workplace::new(&[]);
    place
        .run_with("a: 1 # c\n", &["update", "-", ".a += 1"])
        .expect(0, "a: 2 # c\n", &[]);
}

/// The way in which other tools destroy a file: without the brackets, only one entry is left.
#[test]
fn a_part_never_replaces_the_document() {
    let place = place();
    for (expression, messages) in [
        (
            ".users[] | select(.name == \"bob\") | .age = 18",
            vec![
                "only a part",
                "update shop.yml '(.users[] | select(.name == \"bob\") | .age) = 18'\n",
            ],
        ),
        (
            ".services | .web.replicas += 1",
            vec!["'(.services | .web.replicas) += 1'\n"],
        ),
        (".users[0] | del(.age)", vec!["'del(.users[0] | .age)'\n"]),
        (
            ".services.db | .memory = \"1Gi\" | .replicas = 1",
            vec!["'(.services.db) |= (.memory = \"1Gi\" | .replicas = 1)'\n"],
        ),
        (
            ".version = 2 | .services.db | .replicas = 1",
            vec!["'.version = 2 | (.services.db | .replicas) = 1'\n"],
        ),
        (
            ".services",
            vec!["17 of 17 values would be lost", "update needs the whole document back"],
        ),
        (
            "{version}",
            vec!["16 of 17 values would be lost", "'. |= ({version})'\n"],
        ),
        (".users", vec!["the document is a map and would become a list"]),
        (
            ".version",
            vec!["the document is a map and would become a single value"],
        ),
        (
            ".users[]",
            vec!["2 results, and only one can be the new document", "confq query"],
        ),
        (".version = (1, 2)", vec!["2 results"]),
        ("(.users[]) | .age = 18", vec!["'((.users[]) | .age) = 18'\n"]),
        (
            ".users[] | # why\n .age = 18",
            vec!["only a part", "(.a[] | select(.b) | .c) = 1"],
        ),
        ("(.version + 1) = 1", vec!["the left side of a change has to be a path"]),
        ("empty", vec!["gives no result, so there is nothing to write"]),
        ("select(.version > 5) | .version = 1", vec!["gives no result"]),
    ] {
        place.run(&["update", "shop.yml", expression]).expect(2, "", &messages);
        assert_eq!(place.read("shop.yml"), SHOP, "{expression}");
    }
    // the tips do what they say
    place
        .run(&[
            "update",
            "shop.yml",
            "(.services.db) |= (.memory = \"1Gi\" | .replicas = 1)",
        ])
        .says(0, &[]);
    assert_eq!(
        place.read("shop.yml"),
        SHOP.replace("memory: 512Mi\n", "memory: 1Gi\n    replicas: 1\n")
    );
    place
        .run(&["update", "shop.yml", ". |= {version}"])
        .says(2, &["cannot be deleted", "&base"]);
}

#[test]
fn a_step_that_keeps_the_document_is_no_part() {
    let list = "- {name: a, n: 1}\n- {name: b, n: 2}\n";
    check("list.yml", list, ".[0].n = 5", &[("n: 1", "n: 5")]);
    check(
        "list.yml",
        list,
        "map(.n += 1)",
        &[("n: 1", "n: 9"), ("n: 2", "n: 3"), ("n: 9", "n: 2")],
    );
    let one = "a: 1\nb: {c: 2}\n";
    check("one.yml", one, "del(.b) | .a = 2", &[("b: {c: 2}\n", ""), ("1", "2")]);
    check("one.yml", one, "select(.a == 1) | .a = 2", &[("1", "2")]);
    check("one.yml", one, ".b.c as $c | .a = $c", &[("1", "2")]);
    check("one.yml", one, "if .a == 1 then .a = 3 else . end", &[("1", "3")]);
    check(
        "one.yml",
        one,
        "with_entries(if .key == \"a\" then .value = 7 else . end)",
        &[("1", "7")],
    );
    check("one.yml", one, ". + {a: 4}", &[("1", "4")]);
}

#[test]
fn anchors_aliases_and_merge_keys_stay() {
    let note = "the alias *base gets the new value too";
    for (expression, changes, notes) in [
        (".base.restart = \"never\"", vec![("always", "never")], vec![note]),
        // the same new value in all places of the anchor
        (
            "(.. | objects | select(.restart) | .restart) = \"never\"",
            vec![("always", "never")],
            vec![note],
        ),
        (".base.new = 1", vec![("# why\n", "# why\n  new: 1\n")], vec![note]),
        (
            ".services.web.new = 1",
            vec![("replicas: 1\n", "replicas: 1\n    new: 1\n")],
            vec![],
        ),
        ("del(.copy)", vec![("copy: *base\n", "")], vec![]),
    ] {
        check("shop.yml", SHOP, expression, &changes);
        let place = place();
        place.run(&["update", "shop.yml", expression]).says(0, &notes);
    }
    let place = place();
    for (expression, message) in [
        (
            ".copy.restart = \"never\"",
            "copy.restart comes from the alias on line 14, change it at the anchor &base",
        ),
        (
            ".services.web.restart = \"never\"",
            "services.web.restart comes from the alias on line 7",
        ),
        ("del(.copy.restart)", "copy.restart comes from the alias"),
        ("del(.base)", "base cannot be deleted"),
        (".services |= [.[]]", "services has an anchor or an alias in it"),
        (".key = 5", "key has the tag !Ref, which an expression does not see"),
        (
            ".other = .key",
            "other would get the value of another place that has the tag !Ref",
        ),
        (".other = [{a: .key}]", "that has the tag !Ref"),
    ] {
        place.run(&["update", "shop.yml", expression]).expect(2, "", &[message]);
        assert_eq!(place.read("shop.yml"), SHOP, "{expression}");
    }
    let numbers = "a: &a 5\nb: *a\nc: *a\n";
    check("n.yml", numbers, ".[] += 1", &[("5", "6")]);
    check("n.yml", numbers, ".a = 6 | .b = 7", &[("5", "6"), ("b: *a", "b: 7")]);
    check("n.yml", numbers, ".b = 7", &[("b: *a", "b: 7")]);
}

#[test]
fn items_in_another_order_take_their_comments_along() {
    let users = "  # the first one\n  - name: bob # b\n    age: 17\n  - name: ann\n    age: 30\n";
    let sorted = "  - name: ann\n    age: 30\n  # the first one\n  - name: bob # b\n    age: 17\n";
    check(
        "shop.yml",
        SHOP,
        ".users |= [{name: \"eve\"}] + .",
        &[("users:\n", "users:\n  - name: eve\n")],
    );
    for (expression, new) in [
        (".users |= sort_by(.name)", sorted.to_string()),
        (".users |= .[1:] + .[:1]", sorted.to_string()),
        (
            ".users |= (sort_by(.name) | .[0].age = 31 | .[1].x = 1.10)",
            sorted.replace("30", "31").replace("17\n", "17\n    x: 1.10\n"),
        ),
    ] {
        check("shop.yml", SHOP, expression, &[(users, &new)]);
    }
    let list = "l: &l\n  - !Ref a # A\n  - &b 1.10 # B\n  # day\n  - 2026-01-02\n  - *b\nm: *l\n";
    check(
        "a.yml",
        list,
        ".l |= [.[2], .[0], .[1], .[3]]",
        &[
            ("  # day\n  - 2026-01-02\n", ""),
            ("  - !Ref a", "  # day\n  - 2026-01-02\n  - !Ref a"),
        ],
    );
    check(
        "a.json",
        "{\n  \"a\": [\n    1, // one\n    2 // two\n  ]\n}\n",
        ".a |= reverse",
        &[("1, // one\n    2 // two", "2, // two\n    1 // one")],
    );
    let place = Workplace::new(&[("a.yml", list), ("a.toml", "l = [\n  1, # A\n  2, # B\n]\n")]);
    for (name, expression, message) in [
        ("a.toml", ".l |= reverse", "l would have its items in another order"),
        // nobody knows where the tag of an item belongs that is another one
        (
            "a.yml",
            ".l |= [\"x\", \"c\", .[1], .[2], .[3]]",
            "l has the tag !Ref in it",
        ),
        (
            "a.yml",
            ".l |= [.[0], .[0], .[1], .[2], .[3]]",
            "l has the tag !Ref in it",
        ),
        (
            "a.yml",
            ".l |= [.[1], .[0], .[2], .[2], .[3]]",
            "2026-01-02 is a date or a number in this file",
        ),
    ] {
        let before = place.read(name);
        place.run(&["update", name, expression]).expect(2, "", &[message]);
        assert_eq!(place.read(name), before, "{expression}");
    }
}

#[test]
fn a_change_that_would_lose_comments_stops() {
    let place = place();
    for (expression, messages) in [
        (
            ".people = .users | del(.users)",
            ["users would become people and lose the comments", "'confq rename'"],
        ),
        (
            ".services.users = .users | del(.users)",
            ["users would become services.users", "'confq move'"],
        ),
    ] {
        place.run(&["update", "shop.yml", expression]).expect(2, "", &messages);
        assert_eq!(place.read("shop.yml"), SHOP, "{expression}");
    }
    // without comments there is nothing to lose
    check(
        "list.yml",
        "a: [c, a, b]\n",
        ".a |= sort",
        &[("[c, a, b]", "[a, b, c]")],
    );
    check(
        "list.yml",
        "a:\n  - 1 # one\n  - 2 # two\n",
        ".a[] += 1",
        &[("2 #", "3 #"), ("1 #", "2 #")],
    );
}

#[test]
fn a_key_like_a_typing_mistake_needs_a_flag() {
    let place = place();
    let ran = place.run(&["update", "shop.yml", ".servces.web.image = \"x\""]);
    ran.expect(
        2,
        "",
        &[
            "there is no key servces, and it looks like a typo of services",
            "did you mean confq update shop.yml '.services.web.image = \"x\"'",
            "--create adds it as a new key",
        ],
    );
    assert_eq!(place.read("shop.yml"), SHOP);
    let ran = place.run(&["update", "shop.yml", ".servces.web.image = \"x\"", "--create"]);
    ran.says(0, &["servces  new"]);
}

#[test]
fn several_documents_and_files_change_together_or_not_at_all() {
    let place = place();
    place.write("k8s/other.yml", "kind: Deployment\nspec: {replicas: 8}\n");
    let before = place.all();
    for (arguments, messages) in [
        (
            vec!["k8s/objects.yml", ".spec.replicas = 3"],
            vec!["changes 3 documents", "--all-documents"],
        ),
        (
            vec!["k8s", ".metadata.x = 3", "--create"],
            vec!["changes 3 documents", "--all-documents"],
        ),
        (
            vec!["k8s", ".spec.replicas = 3", "--all-documents"],
            vec![".spec would be a new key", "--create"],
        ),
        (
            vec!["k8s", ".spec.replicas = 3", "--where", "kind=Deploment"],
            vec!["no document with kind=Deploment", "kind=Deployment"],
        ),
        (
            vec![
                "k8s",
                ".spec.replicas |= (if . > 4 then error(\"no\") else 1 end)",
                "--where",
                "spec",
            ],
            vec!["other.yml: no"],
        ),
        (
            vec!["k8s", ".a = 1", "--document", "1"],
            vec!["--document is for one file"],
        ),
    ] {
        let ran = place.run(&[&["update"], arguments.as_slice()].concat());
        ran.expect(2, "", &messages);
        assert_eq!(place.all(), before, "{arguments:?}");
    }
    let ran = place.run(&[
        "update",
        "k8s",
        ".spec.replicas *= 2",
        "--where",
        "kind=Deployment",
        "-n",
    ]);
    ran.expect(
        0,
        "k8s/objects.yml:4   spec.replicas  2 -> 4\nk8s/objects.yml:12  spec.replicas  4 -> 8\nk8s/other.yml:2     spec.replicas  8 -> 16\n",
        &["3 values in 2 files would change. Nothing was written."],
    );
    assert_eq!(place.all(), before);
    let ran = place.run(&["update", "k8s", ".spec.replicas *= 2", "--where", "kind=Deployment"]);
    ran.expect(0, "", &["3 values in 2 files changed"]);
    assert_eq!(
        place.read("k8s/objects.yml"),
        OBJECTS
            .replace("replicas: 4", "replicas: 8")
            .replace("replicas: 2", "replicas: 4")
    );
    assert_eq!(place.read("k8s/other.yml"), "kind: Deployment\nspec: {replicas: 16}\n");
    // a document without a result stays
    place.write("k8s/objects.yml", OBJECTS);
    let ran = place.run(&[
        "update",
        "k8s/objects.yml",
        "select(.kind == \"Service\") | .spec.type = \"NodePort\"",
    ]);
    ran.says(
        0,
        &["2 documents stay as they are, because the expression gives no result there"],
    );
    assert_eq!(
        place.read("k8s/objects.yml"),
        OBJECTS.replace(
            "Service\nmetadata: {name: web}\n",
            "Service\nmetadata: {name: web}\nspec: {type: NodePort}\n"
        )
    );
}

#[test]
fn a_script_gets_the_changes_as_json() {
    let place = place();
    let expression = "del(.users[0]) | .users[0].age += 1 | .new = [1]";
    let ran = place.run(&["update", "shop.yml", expression, "--format", "json", "-n"]);
    let expected = r##"{
  "written": false,
  "changes": [
    {"file": "shop.yml", "document": null, "path": "users[0]", "change": "removed", "old": "name: bob # b\nage: 17", "old_line": 17, "comments": [{"line": 16, "text": "# the first one"}]},
    {"file": "shop.yml", "document": null, "path": "users[0].age", "change": "changed", "old": "30", "old_line": 20, "new": "31", "new_line": 17},
    {"file": "shop.yml", "document": null, "path": "new", "change": "added", "new": "- 1", "new_line": 22}
  ],
  "skipped": []
}
"##;
    ran.expect(0, expected, &[]);
    assert_eq!(place.read("shop.yml"), SHOP);
    let ran = place.run(&["update", "shop.yml", ".version = 1.10", "--format", "json"]);
    ran.expect(
        0,
        "{\n  \"written\": false,\n  \"changes\": [],\n  \"skipped\": []\n}\n",
        &[],
    );
    let ran = place.run(&["update", "shop.yml", ".version = 2", "--format", "json"]);
    assert!(
        ran.output.contains("\"written\": true") && ran.output.contains("\"new_line\": 21"),
        "{}",
        ran.output
    );
    assert!(
        !ran.output.contains("1.10"),
        "values are only for a trial: {}",
        ran.output
    );
    let ran = place.run(&["update", "shop.yml", ".version | .", "--format", "json"]);
    assert_eq!(ran.code, 2);
    assert!(ran.output.starts_with("{\n  \"errors\": ["), "{}", ran.output);
}

#[test]
fn nothing_shows_a_password_of_an_env_file() {
    let env = "PORT=80\nPASSWORD=hunter2\n";
    let place = Workplace::new(&[(".env", env)]);
    for (expression, code) in [
        (".PASSWORD = \"s3cret\"", 0),
        (".PASWORD = \"s3cret\"", 2),
        (".PASSWORD | . = \"s3cret\"", 2),
        ("{a: \"s3cret\"}", 2),
        (".PASSWORD = s3cret", 2),
        (".PASSWORD = null", 2),
        (".PASSWORD += 1", 2),
        (".PORT += 1", 2),
        ("., \"s3cret\"", 2),
    ] {
        for flags in [vec!["-n"], vec!["-n", "--format", "json"], vec![]] {
            place.write(".env", env);
            let ran = place.run(&[&["update", ".env", expression], flags.as_slice()].concat());
            assert_eq!(ran.code, code, "{expression}: {}", ran.messages);
            let all = format!("{}{}", ran.output, ran.messages);
            assert!(
                !all.contains("hunter2") && !all.contains("s3cret"),
                "{expression}: {all}"
            );
        }
    }
}

#[test]
fn a_change_has_no_clock_and_no_variables_without_a_flag() {
    let mut place = place();
    place.set("TAG", "2.1");
    place.run(&["update", "shop.yml", ".version = now"]).expect(
        2,
        "",
        &["there is no function now", "a change has no clock"],
    );
    place
        .run(&["update", "shop.yml", ".version = $ENV.TAG"])
        .expect(2, "", &["--env TAG allows it"]);
    place
        .run(&["update", "shop.yml", ".version = $ENV.TAG", "--env", "TAG"])
        .says(0, &[]);
    assert_eq!(place.read("shop.yml"), SHOP.replace("1.10", "\"2.1\""));
}

#[test]
fn a_date_and_an_infinite_number_stay_what_they_are() {
    let yaml = "day: 2026-01-02\nlimit: .inf\nother: 1\n";
    check("a.yml", yaml, ".other = .day", &[("other: 1", "other: 2026-01-02")]);
    check("a.yml", yaml, ".other = .limit", &[("other: 1", "other: .inf")]);
    check(
        "a.yml",
        yaml,
        ".other = \"2026-05-05\"",
        &[("other: 1", "other: \"2026-05-05\"")],
    );
    let toml = "day = 2026-01-02T10:00:00Z\ntime = 07:32:00\nlimit = inf\nother = \"x\"\n";
    check("a.toml", toml, ".other = .day", &[("\"x\"", "2026-01-02T10:00:00Z")]);
    check("a.toml", toml, ".time |= sub(\"32\"; \"33\")", &[("32", "33")]);
    check("a.toml", toml, ".time = \"5\"", &[("07:32:00", "\"5\"")]);
    let place = Workplace::new(&[("a.toml", toml)]);
    let ran = place.run(&["update", "a.toml", ".copy = {day}"]);
    let message = "2026-01-02T10:00:00Z is a date or a number in this file, and in the new copy it would be a text";
    ran.expect(2, "", &[message]);
}

#[test]
fn nothing_is_added_on_the_way_to_a_missing_value() {
    for expression in [
        ".missing[]? = 1",
        "(.missing | select(.a) | .b) = 1",
        "del(.missing.a.b)",
        ".missing.a |= empty",
    ] {
        check("shop.yml", SHOP, expression, &[]);
    }
    check("shop.yml", SHOP, "first(.users[]).age = 18", &[("age: 17", "age: 18")]);
}

/// With the 1 MB of stack that Windows gives a program.
#[test]
fn many_levels_do_not_stop_the_program() {
    for (depth, code) in [(190, 0), (250, 2), (50_000, 2)] {
        let text = format!("{}1{}", "[".repeat(depth), "]".repeat(depth));
        let place = Workplace::new(&[("a.json", &text)]);
        let ran = place.run_with_small_stack("", &["query", "a.json", "length"]);
        ran.expect(0, "1\n", &[]);
        let message = if code == 0 { "" } else { "more than 200 levels" };
        for arguments in [["query", "a.json", "."], ["update", "a.json", ". += [2]"]] {
            place.run_with_small_stack("", &arguments).says(code, &[message]);
        }
    }
}

#[test]
fn thousands_of_changes_are_quick() {
    let mut text = String::new();
    (0..3000).for_each(|number| text += &format!("- name: n{number} # c\n  v: {}\n", number % 2));
    let place = Workplace::new(&[("a.yml", &text)]);
    let start = std::time::Instant::now();
    place
        .run(&["update", "a.yml", "del(.[] | select(.v == 0))"])
        .says(0, &["removed"]);
    assert_eq!(place.read("a.yml").lines().count(), 3000);
    let expression = ".[] |= (.name += \"x\" | .v += 1 | .a = \"b\" | .c = 2)";
    place.run(&["update", "a.yml", expression]).says(0, &[]);
    let after = place.read("a.yml");
    assert!(
        after.starts_with("- name: n1x # c\n  v: 2\n  a: b\n  c: 2\n"),
        "{after:.100}"
    );
    let seconds = start.elapsed().as_secs();
    assert!(seconds < 60, "{seconds} seconds");
}

/// Each change in the list has to be one that the text shows on its line.
#[test]
fn the_list_of_changes_is_what_was_written() {
    let text = "l:\n  # one\n  - name: a1\n    v: 1.10\n  - name: b1 # two\n    v: 20\n  - name: c1\n    v: 30\nm: {x: 41, y: 42}\nn: [51, 52, 53]\no:\n  - p1\n  - p2 # p\n  - p3\n";
    let place = Workplace::new(&[]);
    let mut count = 0;
    for expression in [
        ".l[].v += 7",
        ".l |= map(select(.v < 5 or .v > 25) | .v += 7)",
        ".l |= (reverse | .[1].v = 77)",
        ".l |= .[1:] + [{name: \"d1\", v: 99}]",
        ".l |= [{name: \"d1\"}] + . | .m.z = 43 | del(.m.x)",
        ".n |= map(select(. != 52)) | .o |= .[1:] + [\"p4\"]",
        ".n[1] = 59 | .n += [60, 61] | .o[1] = \"q2\"",
        ".o |= sort_by(. != \"p3\") | .m = [71]",
        ".l[1].name = \"b2\" | .l[0].v = 1.1",
        ".o = {a: 81} | .l[2] = 82",
    ] {
        place.write("a.yml", text);
        let ran = place.run(&["update", "a.yml", expression, "--format", "json", "-n"]);
        assert_eq!(ran.code, 0, "{expression}: {}", ran.messages);
        let report = read_json(&ran.output);
        place.run(&["update", "a.yml", expression]).says(0, &[]);
        let after = place.read("a.yml");
        for change in report.get("changes").list() {
            let Json::Map(fields) = change else {
                panic!("{change:?}")
            };
            for (field, line, text) in [("old", "old_line", text), ("new", "new_line", after.as_str())] {
                let Some((_, value)) = fields.iter().find(|(name, _)| name == field) else {
                    continue;
                };
                let number: usize = change.get(line).number().parse().unwrap();
                let first = value.text().lines().next().unwrap_or_default();
                // a map or a list starts below its key, and a comment can be between them
                let mut shown = text.lines().skip(number - 1).take(3);
                let is_there = shown.any(|line| line.contains(first));
                assert!(is_there, "{expression}: {first} is not on line {number}\n{text}");
                count += 1;
            }
        }
        // nothing else has changed
        let wanted = place.run(&["query", "a.yml", ".", "--format", "json"]).output;
        place.write("a.yml", text);
        assert_eq!(
            place.run(&["query", "a.yml", expression, "--format", "json"]).output,
            wanted
        );
    }
    assert!(count > 25, "only {count} values were compared");
}

/// What `query` says about the old file has to be in the new one, and `query` never writes.
#[test]
fn the_new_file_has_the_data_that_the_expression_gives() {
    let texts = [
        SHOP,
        "a: [1, 2, 3] # l\nb: {c: x, d: [y, z]}\ne:\n  - f: 1 # one\n    g: [a]\n  - f: 2\n  # end\n",
        "{\"a\": 1, \"b\": [\"x\", {\"c\": null}], \"d\": {\"e\": true}}\n",
    ];
    let expressions = [
        "(.. | numbers) += 1",
        "(.. | strings) |= ascii_upcase",
        "del(.. | numbers)",
        "del(.. | select(. == null))",
        "with_entries(.value |= .)",
        ".zz = {a: [1, {b: null}], c: \"\"}",
        "[paths] as $all | .count = ($all | length)",
        "(.. | arrays) += [\"new\"]",
        "(.. | arrays) |= .[1:]",
        "(.. | arrays) |= .[:-1]",
        "del(.a, .b)",
        ".a |= [.]",
        ".b.x.y = \"a: b\"",
        ".e[1].f = \"yes\"",
        ". * {b: {c: 1}, zz: {y: \"x #y\"}}",
    ];
    let mut changed = 0;
    for text in texts {
        let place = Workplace::new(&[("a.yml", text)]);
        for expression in expressions {
            place.write("a.yml", text);
            let wanted = place.run(&["query", "a.yml", expression, "--format", "json"]);
            assert_eq!(place.read("a.yml"), text);
            let ran = place.run(&["update", "a.yml", expression, "--create"]);
            if ran.code != 0 {
                assert_eq!(place.read("a.yml"), text, "{expression}");
                assert!(
                    !ran.messages.contains("mistake in confq"),
                    "{expression}: {}",
                    ran.messages
                );
                continue;
            }
            changed += 1;
            let sorted = |file: &str| {
                let ran = place.run(&[
                    "query",
                    file,
                    "walk(if type == \"object\" then to_entries | sort | from_entries else . end)",
                ]);
                ran.output
            };
            place.write("wanted.json", &wanted.output);
            assert_eq!(
                sorted("a.yml"),
                sorted("wanted.json"),
                "{expression}\n{}",
                place.read("a.yml")
            );
        }
    }
    assert!(changed > 25, "only {changed} changes");
}
