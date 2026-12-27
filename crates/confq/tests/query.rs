//! `confq query`: expressions with the syntax of jq that change nothing.
#![allow(clippy::unwrap_used, clippy::panic, reason = "a test may panic")]

mod workplace;

use workplace::Workplace;

const SHOP: &str = "\
# shop
base: &base
  restart: always # why
services:
  web:
    <<: *base
    image: 'nginx:1.27' # the page
    ports: [\"80:80\", 443]
    my-key: 1
  db:
    image: postgres
version: 1.10
large: 12345678901234567890123
time: 1e3
day: 2026-12-24
key: !Ref Secret
";

const OBJECTS: &str = "\
kind: Deployment
metadata: {name: web}
spec: {replicas: 2}
---
kind: Service
metadata: {name: web}
---
kind: Deployment
metadata: {name: job}
spec: {replicas: 4}
";

fn place() -> Workplace {
    Workplace::new(&[
        ("shop.yml", SHOP),
        ("k8s/objects.yml", OBJECTS),
        ("k8s/other.yml", "kind: Secret\n"),
        (".env", "# c\nPORT=8080\nPASSWORD=hunter2\n"),
        (
            "Cargo.toml",
            "[package]\nname = 'shop'\nday = 2026-01-02\n[dependencies]\na = '1'\nb = '2'\n",
        ),
        ("app.ini", "[server]\nport = 80\n"),
        ("main.tf", "resource \"a\" \"b\" {\n  size = var.size\n  count = 2\n}\n"),
        ("data.json", "{\n  // why\n  \"list\": [1, 2],\n}\n"),
        ("post.md", "---\ntitle: Hello\n---\n# Page\n"),
    ])
}

#[test]
fn each_result_is_one_line() {
    let place = place();
    for (file, expression, expected) in [
        ("shop.yml", ".services | keys[]", "db\nweb\n"),
        ("shop.yml", ".services.web.image", "nginx:1.27\n"),
        // untouched numbers keep their digits
        (
            "shop.yml",
            ".version, .large, .time, .day",
            "1.10\n12345678901234567890123\n1e3\n2026-12-24\n",
        ),
        (
            "shop.yml",
            ".large + 1, 10 / 2, \"\\(10 / 2)\", .version + 1",
            "12345678901234567890124\n5\n5\n2.1\n",
        ),
        // merge keys are followed
        (
            "shop.yml",
            ".services.web",
            "{\"image\":\"nginx:1.27\",\"ports\":[\"80:80\",443],\"my-key\":1,\"restart\":\"always\"}\n",
        ),
        (
            "shop.yml",
            "[.services[] | select(.ports) | .image]",
            "[\"nginx:1.27\"]\n",
        ),
        ("k8s/objects.yml", ".spec.replicas", "2\nnull\n4\n"),
        (".env", "(.PORT | tonumber) + 1", "8081\n"),
        (
            "Cargo.toml",
            ".package.day, (.dependencies | length)",
            "2026-01-02\n2\n",
        ),
        ("app.ini", ".server.port", "80\n"),
        (
            "main.tf",
            ".resource.a.b[0]",
            "{\"size\":\"${var.size}\",\"count\":2}\n",
        ),
        ("data.json", ".list | add", "3\n"),
        ("post.md", ".title", "Hello\n"),
        // a single result can have several lines
        ("shop.yml", "\"a\\nb\"", "a\nb\n"),
        ("shop.yml", "\"a\\nb\\n\"", "a\nb\n"),
        ("shop.yml", "input_filename", "shop.yml\n"),
    ] {
        place.run(&["query", file, expression]).expect(0, expected, &[]);
    }
    let json = "\"web\"\n[1,\"a\\nb\"]\nnull\n";
    let ran = place.run(&["query", "shop.yml", "\"web\", [1, \"a\\nb\"], null", "--format", "json"]);
    ran.expect(0, json, &[]);
    let ran = place.run(&["query", "shop.yml", "\"a\\nb\", 1"]);
    ran.expect(2, "", &["a result has several lines", "--format json writes each one"]);
    let ran = place.run_with("[a]\nb = 1\n", &["query", "-", ".a.b", "--language", "toml"]);
    ran.expect(0, "1\n", &[]);
}

#[test]
fn documents_are_asked_one_after_the_other() {
    let place = place();
    let all = |arguments: &[&str], output: &str, notes: &[&str]| {
        place.run(&[&["query"], arguments].concat()).expect(0, output, notes);
    };
    all(&["k8s/objects.yml", ".kind", "--document", "2"], "Service\n", &[]);
    all(
        &["k8s/objects.yml", ".spec.replicas", "--where", "kind=Deployment"],
        "2\n4\n",
        &[],
    );
    all(&["k8s/objects.yml", ".kind", "--without", "spec"], "Service\n", &[]);
    all(
        &["k8s", "\"\\(input_filename) \\(.kind)\"", "--without", "kind=Service"],
        "k8s/objects.yml Deployment\nk8s/objects.yml Deployment\nk8s/other.yml Secret\n",
        &[],
    );
    all(&["k8s/*.yml", "select(.kind == \"Secret\") | .kind"], "Secret\n", &[]);
    // nothing found is no error
    all(
        &["shop.yml", "empty"],
        "",
        &["note: shop.yml: the expression finds nothing, 1 document looked at"],
    );
    all(
        &["k8s/objects.yml", ".kind", "--where", "kind=Deploment"],
        "",
        &[
            "no document with kind=Deploment, 3 documents looked at",
            "did you mean",
            "kind=Deployment",
        ],
    );
    all(
        &["shop.yml", ".servces.web.image"],
        "null\n",
        &["there is no servces.web.image, did you mean confq query shop.yml .services.web.image"],
    );
    let ran = place.run(&["query", "k8s", ".kind", "--document", "1"]);
    ran.expect(2, "", &["--document is for one file"]);
}

#[test]
fn a_tag_in_the_result_is_named() {
    let place = place();
    let note = "note: the tag !Ref is not in the result, because an expression sees only the value behind it";
    for expression in [".key", "{a: .key}"] {
        assert!(place.run(&["query", "shop.yml", expression]).messages.contains(note));
    }
    assert_eq!(place.run(&["query", "shop.yml", ".version"]).messages, "");
}

#[test]
fn a_mistake_in_an_expression_has_its_place_and_a_tip() {
    let place = place();
    for (expression, messages) in [
        (
            "services.web.image",
            vec![
                "there is no function services (at character 1",
                "query shop.yml .services.web.image\n",
            ],
        ),
        (
            "services[*].image",
            vec!["at character 10: * is there", "query shop.yml '.services[].image'\n"],
        ),
        (".x = services.web", vec!["query shop.yml '.x = .services.web'\n"]),
        (
            ".services.web.my-key",
            vec!["so my-key is no key", "'.services.web.\"my-key\"'\n"],
        ),
        (".a | selct(.b)", vec!["at character 6", "'.a | select(.b)'\n"]),
        (".a && .b", vec!["& does not belong here", "'.a and .b'\n"]),
        (".a || .b", vec!["|| does not belong here", "'.a or .b'\n"]),
        (".a == 'x'", vec!["at character 7: ' does not", "a text stands in \""]),
        (".a[1", vec!["at character 3: the [ has no ]"]),
        (".a |\n  (1", vec!["on line 2 at character 3: the ( has no )"]),
        ("\"a", vec!["at character 1: this text has no closing \""]),
        (
            ".a |",
            vec!["at character 5: it ends, and a value or a path such as .name is missing"],
        ),
        (
            "test(\"a\"; 1; 2)",
            vec!["test takes another number of arguments than 3"],
        ),
        ("$x", vec!["there is no variable $x"]),
        ("input", vec!["there is no function input", "there is no next one"]),
        ("import \"a\" as a; 1", vec!["an expression cannot load other files"]),
        ("$ENV.HOME", vec!["can be passwords", "--env HOME allows it"]),
        ("env", vec!["can be passwords", "--env NAME allows it"]),
        ("\"\\($ENV.HOME)\"", vec!["can be passwords"]),
        (
            ".services.web.image + 1",
            vec![
                "shop.yml: cannot calculate \"nginx:1.27\" + 1",
                "tonumber makes a number",
            ],
        ),
        (".version.x", vec!["1.10 has no keys, so \"x\" cannot be looked up"]),
        (".services[0]", vec!["the key of a map is a text, and 0 is none"]),
        ("1 / 0", vec!["cannot divide 1 by 0"]),
        ("del(.services.web.image[0:1])", vec!["is a text, and only a key"]),
        ("[nan]", vec!["infinite or no number"]),
        ("error(\"why\")", vec!["shop.yml: why"]),
        ("test(1)", vec!["this needs a text"]),
        ("\"a\" | test(\"a\"; 2)", vec!["the flags of a pattern are a text"]),
        (
            ".services.web.image | test(\"(?=x)\")",
            vec!["the pattern \"(?=x)\" cannot be read"],
        ),
    ] {
        place.run(&["query", "shop.yml", expression]).expect(2, "", &messages);
    }
    place.run(&["query", ".services", "shop.yml"]).expect(
        2,
        "",
        &["the file comes first", "did you mean confq query shop.yml .services\n"],
    );
    place.run(&["query", "shop.yml"]).expect(2, "", &["EXPR is missing"]);
    place
        .run(&["query", ".a"])
        .expect(2, "", &["EXPR is missing", "confq query FILE '.name'"]);
}

#[test]
fn only_named_variables_can_be_read() {
    let mut place = place();
    place.set("TAG", "2.1");
    let ran = place.run(&[
        "query",
        "shop.yml",
        "$ENV.TAG, env.TAG, ($ENV | length)",
        "--env",
        "TAG",
    ]);
    ran.expect(0, "2.1\n2.1\n1\n", &[]);
    place
        .run(&["query", "shop.yml", "$ENV.HOME", "--env", "TAG"])
        .expect(2, "", &["--env HOME allows it"]);
    place.run(&["query", "shop.yml", "1", "--env", "NOT_THERE"]).expect(
        2,
        "",
        &["there is no variable NOT_THERE in the environment"],
    );
}

#[test]
fn no_message_shows_a_value_of_an_env_file() {
    let place = place();
    for expression in [
        ".PASSWORD + 1",
        ".PASSWORD | tonumber",
        ".PASSWORD.x",
        ".PORT = hunter2",
        "hunter2",
        ".PASSWORD == 'hunter2'",
    ] {
        let ran = place.run(&["query", ".env", expression]);
        assert_eq!(ran.code, 2, "{expression}");
        assert!(!ran.messages.contains("hunter2"), "{}", ran.messages);
    }
    place.run(&["query", ".env", ".PORT + 1"]).expect(
        2,
        "",
        &["every value of this file is a text, and (.PORT | tonumber) + 1 calculates with it"],
    );
}

/// Several at once, because each one that never ends takes ten seconds.
#[test]
fn an_expression_without_an_end_stops() {
    let place = place();
    let expressions = [
        ("def f: f; f", "no result after 10 seconds"),
        ("last(repeat(1))", "no result after 10 seconds"),
        ("repeat(1)", "more than 1000000 results"),
        ("def f: 1 + f; f", "needs too much memory"),
        ("reduce range(5000) as $i (0; [.])", "more than 200 levels"),
        ("\"x\" * 1e12", "longer than 100 MiB"),
        ("[limit(3; repeat(1))] | .[1e12] = 1", "would be too long"),
    ];
    std::thread::scope(|scope| {
        for (expression, message) in expressions {
            let place = &place;
            scope.spawn(move || {
                for command in ["query", "update"] {
                    let ran = place.run(&[command, "shop.yml", expression]);
                    ran.expect(2, "", &[message]);
                }
            });
        }
    });
    assert_eq!(place.read("shop.yml"), SHOP);
}

#[test]
fn a_file_that_cannot_be_asked_is_named() {
    let place = place();
    place.write("t.yml", "a: {{ .x }}\n{{- if .y }}\nb: 1\n{{- end }}\n");
    place.write("k8s/broken.yml", "a: [1\n");
    place
        .run(&["query", "t.yml", ".a"])
        .expect(2, "", &["t.yml: this is a template"]);
    // the others still answer
    let ran = place.run(&["query", "k8s", ".kind", "--where", "kind=Secret"]);
    assert_eq!((ran.code, ran.output.as_str()), (2, "Secret\n"), "{}", ran.messages);
    assert!(ran.messages.contains("k8s/broken.yml"));
    place
        .run(&["query", "nope.yml", ".a"])
        .expect(2, "", &["there is no file nope.yml"]);
}

/// Each case is a run of its own, so several go at once.
#[test]
fn the_results_are_the_ones_of_jq() {
    let text = include_str!("expressions.txt");
    let (mut document, mut cases) = (String::new(), Vec::new());
    for block in text.split("\n\n").skip(1) {
        let (first, rest) = block.split_once('\n').unwrap_or((block, ""));
        if let Some(new) = block.trim_end().strip_prefix("document ") {
            document = new.to_string();
            continue;
        }
        let results: String = rest
            .lines()
            .filter_map(|line| line.strip_prefix("= "))
            .filter(|result| *result != "nothing")
            .map(|result| format!("{result}\n"))
            .collect();
        cases.push((document.clone(), first.to_string(), rest.starts_with('!'), results));
    }
    assert!(cases.len() > 300, "{}", cases.len());
    let check = |cases: &[(String, String, bool, String)]| {
        for (document, expression, is_error, results) in cases {
            let place = Workplace::new(&[("a.json", document)]);
            let ran = place.run(&["query", "a.json", expression, "--format", "json"]);
            assert_eq!(
                ran.code,
                if *is_error { 2 } else { 0 },
                "{expression}: {}",
                ran.messages
            );
            if !is_error {
                assert_eq!(&ran.output, results, "{expression}");
            }
        }
    };
    std::thread::scope(|scope| {
        for part in cases.chunks(cases.len().div_ceil(8)) {
            scope.spawn(move || check(part));
        }
    });
}
