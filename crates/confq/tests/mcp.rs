//! `confq mcp`, seen by a small app that shares no code with confq.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a wrong answer has to stop the test"
)]

#[cfg(test)]
mod workplace;

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::time::Instant;
use workplace::json::{Json, read_json};
use workplace::{COMPOSE, Workplace};

const NOW: &str = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}"#;

struct App {
    program: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
}

impl App {
    fn start(place: &Workplace, arguments: &[&str]) -> App {
        let mut command = place.command(&[&["mcp", "--folder", "."], arguments].concat());
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut program = command.spawn().unwrap();
        App {
            input: program.stdin.take(),
            output: BufReader::new(program.stdout.take().unwrap()),
            program,
        }
    }

    fn send(&mut self, line: impl AsRef<[u8]>) {
        let input = self.input.as_mut().unwrap();
        input.write_all(line.as_ref()).unwrap();
        input.write_all(b"\n").unwrap();
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'), "the answer is one line: {line:?}");
        line
    }

    fn answer(&mut self) -> Json {
        read_json(&self.line())
    }

    fn ask(&mut self, method: &str, more: &str) -> Json {
        self.send(format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{{{NOW}{more}}}}}"#
        ));
        self.answer().get("result").clone()
    }

    fn call(&mut self, tool: &str, arguments: &str) -> Called {
        let result = self.ask("tools/call", &format!(r#","name":"{tool}","arguments":{arguments}"#));
        assert_eq!(result.get("resultType").text(), "complete");
        let content = result.get("content").list().iter();
        Called {
            texts: content.map(|part| part.get("text").text().to_string()).collect(),
            is_error: *result.get("isError") == Json::Boolean(true),
        }
    }

    /// The exit code after the app has closed the pipe, and what is on standard error.
    fn bye(mut self) -> (Option<i32>, String) {
        drop(self.input.take());
        let mut errors = String::new();
        self.program.stderr.take().unwrap().read_to_string(&mut errors).unwrap();
        (self.program.wait().unwrap().code(), errors)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

#[derive(Debug)]
struct Called {
    texts: Vec<String>,
    is_error: bool,
}

impl Called {
    #[track_caller]
    fn json(&self) -> Json {
        assert!(!self.is_error, "{self:?}");
        read_json(&self.texts[0])
    }

    #[track_caller]
    fn fails(&self, words: &str) {
        assert!(self.is_error && self.texts[0].contains(words), "{words}: {self:?}");
    }

    fn all(&self) -> String {
        self.texts.join("\n")
    }

    #[track_caller]
    fn rows(&self) -> Vec<Found> {
        assert!(!self.is_error, "{self:?}");
        read_rows(&self.texts[0])
    }
}

/// A row of an answer with its headings.
#[derive(PartialEq, Eq, Debug)]
struct Found {
    file: String,
    document: Option<String>,
    path: String,
    line: String,
    value: String,
}

fn read_rows(text: &str) -> Vec<Found> {
    let (mut file, mut document, mut found) = (String::new(), None, Vec::new());
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("file: ") {
            (file, document) = (name.to_string(), None);
        } else if let Some(name) = line.strip_prefix("document: ") {
            document = Some(name.to_string());
        } else {
            let parts: Vec<&str> = line.split('\t').collect();
            found.push(Found {
                file: file.clone(),
                document: document.clone(),
                path: parts[0].into(),
                line: parts[1].into(),
                value: parts[2].into(),
            });
        }
    }
    found
}

/// The rows that belong to the JSON of `confq paths`.
fn rows_of(json: &Json) -> Vec<Found> {
    let row = |one: &Json| Found {
        file: one.get("file").text().into(),
        document: match one.get("document") {
            Json::Text(name) => Some(name.clone()),
            _ => None,
        },
        path: one.get("path").text().into(),
        line: one.get("line").number().into(),
        value: match (one.get("type").text(), one.get("value")) {
            ("str", Json::Text(text)) => format!("{text:?}"),
            ("null", _) => "null".into(),
            (_, Json::Text(text)) => text.clone(),
            _ => "{}".into(),
        },
    };
    json.list().iter().map(row).collect()
}

/// The same as a list of changes.
fn set(file: &str, path: &str, value: &str) -> String {
    format!(r#"{{"file":"{file}","changes":[{{"op":"set","path":"{path}","value":{value}}}]}}"#)
}

#[test]
fn a_client_of_today_needs_no_greeting() {
    let place = Workplace::new(&[("compose.yml", COMPOSE)]);
    let mut app = App::start(&place, &[]);
    let found = app.ask("server/discover", "");
    assert_eq!(found.get("supportedVersions").list(), [Json::Text("2026-07-28".into())]);
    let server = found.get("_meta").get("io.modelcontextprotocol/serverInfo");
    assert_eq!(server.get("name").text(), "confq");
    let list = app.ask("tools/list", "");
    assert_eq!(
        (list.get("ttlMs").number(), list.get("cacheScope").text()),
        ("300000", "private")
    );
    let names: Vec<&str> = list
        .get("tools")
        .list()
        .iter()
        .map(|tool| tool.get("name").text())
        .collect();
    assert_eq!(names, ["find", "check", "compare"]);
    assert_eq!(app.bye(), (Some(0), String::new()));
}

#[test]
fn an_older_client_starts_with_a_greeting() {
    let place = Workplace::new(&[("compose.yml", COMPOSE)]);
    for (asked, given) in [
        ("2025-11-25", "2025-11-25"),
        ("2024-11-05", "2024-11-05"),
        ("2026-07-28", "2025-11-25"),
        ("1.0", "2025-11-25"),
    ] {
        let mut app = App::start(&place, &["--write"]);
        let hello =
            format!(r#"{{"protocolVersion":"{asked}","capabilities":{{}},"clientInfo":{{"name":"x","version":"1"}}}}"#);
        app.send(format!(
            r#"{{"jsonrpc":"2.0","id":"a","method":"initialize","params":{hello}}}"#
        ));
        let answer = app.answer();
        assert_eq!(answer.get("id").text(), "a");
        let result = answer.get("result");
        assert_eq!(result.get("protocolVersion").text(), given);
        assert_eq!(result.get("serverInfo").get("name").text(), "confq");
        app.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        app.send(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#);
        assert_eq!(app.line(), "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n");
        app.send(r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#);
        assert_eq!(app.answer().get("result").get("tools").list().len(), 4);
        app.send(r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"find","arguments":{"file":"compose.yml"}}}"#);
        assert!(!app.line().contains("resultType"));
        assert_eq!(app.bye(), (Some(0), String::new()));
    }
}

#[test]
fn the_answers_are_the_ones_of_the_commands() {
    let files = [
        ("compose.yml", COMPOSE),
        (
            "k8s/a.yml",
            "kind: Deployment\nspec: {replicas: no, time: 1.10, x: , e: {}}\n---\nkind: Service\nspec: {replicas: 2, a: &a b, c: *a}\n",
        ),
        ("Cargo.toml", "[package]\nname = \"a\"\ndate = 2020-01-02\n"),
    ];
    let place = Workplace::new(&files);
    let mut app = App::start(&place, &[]);
    for (arguments, command) in [
        (r#"{"file":"compose.yml"}"#, &["compose.yml"][..]),
        (
            r#"{"file":"compose.yml","path":"services.web"}"#,
            &["compose.yml", "services.web"],
        ),
        (r#"{"file":"compose.yml:4"}"#, &["compose.yml:4"]),
        (r#"{"file":".","path":"[**].replicas"}"#, &[".", "[**].replicas"]),
        (r#"{"file":"**/*.toml"}"#, &["**/*.toml"]),
        (
            r#"{"file":"k8s","path":"spec.replicas","where":["kind=Service"]}"#,
            &["k8s", "spec.replicas", "--where", "kind=Service"],
        ),
        (
            r#"{"file":"k8s","path":"spec","without":["kind=Service"]}"#,
            &["k8s", "spec", "--without", "kind=Service"],
        ),
        (
            r#"{"file":"k8s/a.yml","path":"spec","document":"2"}"#,
            &["k8s/a.yml", "spec", "--document", "2"],
        ),
        (
            r#"{"file":"k8s/a.yml","document":1}"#,
            &["k8s/a.yml", "--document", "1"],
        ),
    ] {
        let ran = place.run(&[&["paths"], command, &["--format", "json"]].concat());
        let called = app.call("find", arguments);
        let expected = rows_of(&read_json(&ran.output));
        assert!(!expected.is_empty(), "{arguments}: {}", ran.messages);
        // a map with a comment has a row of its own
        let mut rows = called.rows();
        rows.retain(|row| !row.value.ends_with("keys}"));
        assert_eq!(rows, expected, "{arguments}");
    }
    let compared = place.run(&["diff", "compose.yml", "k8s/a.yml", "--format", "json"]);
    let answer = app.call("compare", r#"{"old":"compose.yml","new":"k8s/a.yml"}"#);
    assert_eq!(answer.json(), read_json(&compared.output));
    let found = |command: &str| read_json(&place.run(&[command, ".", "--format", "json"]).output);
    let expected = [found("lint"), found("validate")];
    let expected = expected.iter().flat_map(Json::list);
    let mut expected: Vec<(String, String)> = expected
        .map(|one| (one.get("path").text().into(), one.get("message").text().into()))
        .collect();
    assert!(!expected.is_empty());
    let check = app.call("check", "{}");
    for found in check.rows() {
        let place = expected
            .iter()
            .position(|(path, message)| *path == found.path && found.value.contains(message.as_str()));
        expected.remove(place.unwrap_or_else(|| panic!("{found:?}")));
    }
    assert_eq!(expected, []);
}

#[test]
fn an_answer_names_a_file_once_and_each_value_once() {
    let text = "a:\n  b: \"x\"  # never empty\n  c: [1, null]\n# keep it\nd:\n  e: \"1\\n\\t2\"\n  f: !Ref g\n";
    let place = Workplace::new(&[("a.yml", text), ("b/c.yml", "a: true\n")]);
    let mut app = App::start(&place, &[]);
    let found = app.call("find", r#"{"file":"."}"#);
    let expected = "file: a.yml\na.b\t2\t\"x\"\t# never empty\na.c[0]\t3\t1\na.c[1]\t3\tnull\nd\t5\t{2 keys}\t# keep it\n\
                    d.e\t6\t\"1\\n\\t2\"\nd.f\t7\t!Ref \"g\"\nfile: b/c.yml\na\t1\ttrue";
    assert_eq!(found.texts, [expected]);
    let outline = app.call("find", r#"{"file":"a.yml","depth":1}"#);
    assert_eq!(
        outline.texts,
        ["file: a.yml\na\t1\t{2 keys}\nd\t5\t{2 keys}\t# keep it"]
    );
    app.call("find", r#"{"file":"a.yml","depth":0}"#)
        .fails("depth has to be a number from 1");
    // the list of a usual file is about as long as the file
    let place = Workplace::new(&[("compose.yml", COMPOSE)]);
    let mut app = App::start(&place, &[]);
    let whole = app.call("find", r#"{"file":"compose.yml"}"#);
    assert!(
        whole.all().len() < COMPOSE.len() * 2,
        "{} {}",
        whole.all().len(),
        COMPOSE.len()
    );
}

/// No agent behind it can run a command or knows a flag.
#[track_caller]
fn has_no_command(called: &Called) {
    const COMMANDS: [&str; 22] = [
        "split",
        "combine",
        "check",
        "merge",
        "get",
        "set",
        "delete",
        "rename",
        "move",
        "sort",
        "edit",
        "patch",
        "paths",
        "why",
        "log",
        "diff",
        "lint",
        "validate",
        "lsp",
        "completion",
        "version",
        "docs",
    ];
    // this one is about another program
    let said = called.all().replace("docker run --env-file", "");
    for command in COMMANDS {
        assert!(!said.contains(&format!("confq {command}")), "{command}: {called:?}");
    }
    let mut flags = said.split(" --").skip(1);
    assert!(
        !flags.any(|rest| rest.starts_with(|first: char| first.is_ascii_lowercase())),
        "{called:?}"
    );
    assert!(!said.contains("curl"), "{called:?}");
    let is_private = |letter: char| ('\u{E000}'..='\u{F8FF}').contains(&letter);
    assert!(!said.contains(is_private), "{called:?}");
}

const SEVERAL: &str = "kind: Deployment
metadata: {name: web}
spec: {replicas: 1}
---
kind: Deployment
metadata: {name: db}
spec: {replicas: 1}
";

fn entries(json: &Json) -> &[(String, Json)] {
    match json {
        Json::Map(entries) => entries,
        _ => &[],
    }
}

/// The call with the argument of a tip in place of the old one.
fn follow(arguments: &str, tip: &str) -> String {
    let name = tip.split('"').nth(1).unwrap();
    let old = read_json(arguments);
    let mut fields = Vec::new();
    for (key, value) in entries(&old) {
        if key == "changes" && name == "path" {
            let step = entries(&value.list()[0]).iter().filter(|(key, _)| key != "path");
            let step: String = step
                .map(|(key, value)| format!(",\"{key}\":{}", as_json(value)))
                .collect();
            fields.push(format!("\"changes\":[{{{tip}{step}}}]"));
        } else if key != name {
            fields.push(format!("\"{key}\":{}", as_json(value)));
        }
    }
    if !fields.iter().any(|field| field.contains(tip)) {
        fields.push(tip.into());
    }
    format!("{{{}}}", fields.join(","))
}

fn as_json(value: &Json) -> String {
    match value {
        Json::Text(text) => format!("{text:?}"),
        Json::Number(number) => number.clone(),
        Json::Boolean(is_true) => is_true.to_string(),
        Json::Null => "null".into(),
        Json::List(items) => format!("[{}]", items.iter().map(as_json).collect::<Vec<_>>().join(",")),
        Json::Map(entries) => {
            let entries = entries.iter().map(|(key, value)| format!("{key:?}:{}", as_json(value)));
            format!("{{{}}}", entries.collect::<Vec<_>>().join(","))
        }
    }
}

#[test]
fn a_tip_is_a_call_that_works() {
    let place = Workplace::new(&[
        ("compose.yml", COMPOSE),
        ("k8s/a.yml", SEVERAL),
        (
            "Cargo.toml",
            "[dependencies]\nserde = { version = \"1.0\", features = [\"derive\"] }\n",
        ),
        (".env", "PORT=80\n"),
    ]);
    let mut app = App::start(&place, &["--write"]);
    let change = |file: &str, op: &str, path: &str, value: &str, more: &str| {
        let value = if value.is_empty() {
            String::new()
        } else {
            format!(r#","value":{value}"#)
        };
        format!(r#"{{"file":"{file}","changes":[{{"op":"{op}","path":"{path}"{value}}}]{more}}}"#)
    };
    for (tool, arguments, tip) in [
        (
            "find",
            r#"{"file":"compose.yml","path":"services.wbe.image"}"#.to_string(),
            r#""path": "services.web.image""#,
        ),
        (
            "find",
            r#"{"file":"compose.yml","path":"services.*.image"}"#.into(),
            r#""path": "services[*].image""#,
        ),
        (
            "find",
            r#"{"file":"compose.yml","path":".services.web"}"#.into(),
            r#""path": "services.web""#,
        ),
        (
            "find",
            r#"{"file":"compose.yml","path":"$.services[*].image"}"#.into(),
            r#""path": "services[*].image""#,
        ),
        (
            "find",
            r#"{"file":"compose.yaml","path":"services"}"#.into(),
            r#""file": "compose.yml""#,
        ),
        (
            "find",
            r#"{"file":"k8s/a.yml","path":"spec.replicas"}"#.into(),
            r#""document": "Deployment/web""#,
        ),
        (
            "find",
            r#"{"file":"k8s/a.yml","path":"spec.replicas","document":"Deployment/wbe"}"#.into(),
            r#""document": "Deployment/web""#,
        ),
        (
            "find",
            r#"{"file":"k8s","path":"spec.replicas","document":"Deployment/web"}"#.into(),
            r#""where": ["kind=Deployment", "metadata.name=web"], without "document""#,
        ),
        (
            "find",
            r#"{"file":"k8s","path":"spec.replicas","where":["knid=Deployment"]}"#.into(),
            r#""where": ["kind=Deployment"]"#,
        ),
        ("find", r#"{"file":".env","path":"PROT"}"#.into(), r#""path": "PORT""#),
        (
            "compare",
            r#"{"old":"compose.yaml","new":"k8s/a.yml"}"#.into(),
            r#""old": "compose.yml""#,
        ),
        (
            "change",
            change("compose.yml", "set", "services.web.imgae", r#""nginx""#, ""),
            r#""path": "services.web.image""#,
        ),
        (
            "change",
            change("compose.yml", "delete", "services.wbe", "", ""),
            r#""path": "services.web""#,
        ),
        (
            "change",
            change("compose.yml", "rename", ".services.web", r#""site""#, ""),
            r#""path": "services.web""#,
        ),
        (
            "change",
            change("compose.yml", "set", "services.cache.image", r#""redis""#, ""),
            r#""create": true"#,
        ),
        (
            "change",
            change("k8s/a.yml", "set", "spec.replicas", r#""3""#, ""),
            r#""document": "Deployment/web""#,
        ),
        (
            "change",
            change("k8s", "set", "spec.paused", r#""x""#, r#","create":true"#),
            r#""where": ["kind=Deployment"]"#,
        ),
        (
            "change",
            change("Cargo.toml", "set", "dependencies.serde", r#""2.0""#, ""),
            r#""path": "dependencies.serde.version""#,
        ),
        (
            "change",
            change(".env", "set", "PORT:", r#""81""#, ""),
            r#""path": "PORT""#,
        ),
    ] {
        let before = place.all();
        let failed = app.call(tool, &arguments);
        assert!(failed.is_error, "{arguments}: {failed:?}");
        assert!(failed.all().contains(tip), "{arguments}: {tip}: {failed:?}");
        has_no_command(&failed);
        assert_eq!(place.all(), before, "{arguments}");
        if tip.contains("without") {
            continue;
        }
        let right = follow(&arguments, tip);
        let done = app.call(tool, &right);
        assert!(!done.is_error, "{right}: {done:?}");
        has_no_command(&done);
        for (name, text) in before.iter().filter(|(name, _)| !name.ends_with('/')) {
            place.write(name, text);
        }
    }
}

#[test]
fn no_answer_names_a_command() {
    let place = Workplace::new(&SECRET_FILES);
    for (name, text) in [
        ("compose.yml", COMPOSE),
        ("k8s.yml", SEVERAL),
        ("broken.yml", "a: b: c\nd: x\n"),
        ("double.yml", "a: 1\na: 2\n"),
        ("conflict.yml", "<<<<<<< a\na: 1\n=======\na: 2\n>>>>>>> b\n"),
        ("clean.toml", "[dependencies]\nserde = \"1.0\"\n"),
        ("pyproject.toml", "[project]\ndependencies = [\"click>=8\"]\n"),
        ("chart.yml", "a: {{ .Values.a }}\nb: {{ b }}\n"),
        (
            "schema.yml",
            "# yaml-language-server: $schema=https://example.org/a.json\na: 1\n",
        ),
        (
            "types.yml",
            "text: a\nnumber: 1\nmap: {a: 1}\nlist: [a]\nlines: |\n  a\n  b\n",
        ),
        ("anchor.yml", "x: &x {a: 1}\ny:\n  <<: *x\n  b: 2\n"),
        ("page.md", "text\n"),
        ("package.json", "{\"a\": 1,}\n"),
    ] {
        place.write(name, text);
    }
    let mut app = App::start(&place, &["--write"]);
    let files = place.names();
    let names = files.iter().map(String::as_str).filter(|name| !name.ends_with('/'));
    // each file with every path, for a question or for one kind of change
    let mut number = 0;
    for file in names.chain([
        ".",
        "*",
        "**/*",
        "web",
        "no.yml",
        "no",
        "*.no",
        "k8s.yml:1",
        "k8s.yml:99",
    ]) {
        let mut calls = vec![
            ("check", format!(r#"{{"file":"{file}"}}"#)),
            ("compare", format!(r#"{{"old":"{file}","new":"types.yml"}}"#)),
            ("find", format!(r#"{{"file":"{file}"}}"#)),
            (
                "find",
                format!(r#"{{"file":"{file}","where":["kind=Deploymnet"],"without":["a>1"]}}"#),
            ),
            ("find", format!(r#"{{"file":"{file}","path":"a","document":"3"}}"#)),
        ];
        for path in [
            "a",
            "a.b",
            "a[0]",
            "a[-1]",
            "[*]",
            "[**].x",
            "text.x",
            "map",
            "list[+]",
            "list[+0]",
            "a | b",
            "select(.a)",
            "lines",
            "y.a",
            "/a/b",
            "dependencies.serde",
            "dependencies.click",
            "[name=x]",
            "map[a=1].b",
            "PASSWORT",
            "a..b",
            "spec.replicas",
            "server",
            "",
        ] {
            number += 1;
            if number % 2 == 0 {
                calls.push(("find", format!(r#"{{"file":"{file}","path":"{path}"}}"#)));
                continue;
            }
            let changes = [
                ("set", r#","value":"1.10""#),
                ("set", r#","value":5"#),
                ("set", r#","value":"a: b""#),
                ("set", r#","value":["x"]"#),
                ("set", r#","value":"*x # y""#),
                ("delete", ""),
                ("rename", r#","value":"q.r""#),
                ("rename", r#","value":"map""#),
                ("rename", r#","value":"new""#),
            ];
            let (op, value) = changes[number % changes.len()];
            calls.push((
                "change",
                format!(r#"{{"file":"{file}","dry_run":true,"changes":[{{"op":"{op}","path":"{path}"{value}}}]}}"#),
            ));
        }
        for (tool, arguments) in calls {
            let called = app.call(tool, &arguments);
            has_no_command(&called);
            assert!(!called.all().trim().is_empty(), "{tool} {arguments}");
        }
    }
}

#[test]
fn several_changes_are_one() {
    let place = Workplace::new(&[("compose.yml", COMPOSE)]);
    let mut app = App::start(&place, &["--write"]);
    let steps = r#"[{"op":"set","path":"services.web.image","value":"nginx:1.27"},
        {"op":"set","path":"services.web.environment.DEBUG","value":true},
        {"op":"rename","path":"services.web.ports","value":"expose"},
        {"op":"delete","path":"services.db"}]"#;
    let steps = steps.replace('\n', "");
    let trial = app.call(
        "change",
        &format!(r#"{{"file":"compose.yml","dry_run":true,"changes":{steps}}}"#),
    );
    assert_eq!(*trial.json().get("written"), Json::Boolean(false));
    assert_eq!(place.read("compose.yml"), COMPOSE);
    let changed = app
        .call("change", &format!(r#"{{"file":"compose.yml","changes":{steps}}}"#))
        .json();
    assert_eq!(*changed.get("written"), Json::Boolean(true));
    assert_eq!(changed.get("changes").list().len(), 5);
    let expected = COMPOSE
        .replace("nginx:1.25", "nginx:1.27")
        .replace("DEBUG: no", "DEBUG: true")
        .replace("ports", "expose")
        .replace("  db:\n    image: postgres\n", "");
    assert_eq!(place.read("compose.yml"), expected);

    // the first step fits, and still nothing changes
    let steps = r#"[{"op":"set","path":"services.web.image","value":"x"},{"op":"delete","path":"services.wbe"}]"#;
    let failed = app.call("change", &format!(r#"{{"file":"compose.yml","changes":{steps}}}"#));
    failed.fails("there is nothing at services.wbe");
    assert_eq!(place.read("compose.yml"), expected);
}

#[test]
fn a_new_value_is_not_deleted_by_a_step_before_it() {
    let place = Workplace::new(&[("a.yml", "a: 1\nb:\n  c: 2\n  d: [3, 4]\n")]);
    let mut app = App::start(&place, &["--write"]);
    let before = place.read("a.yml");
    for (file, deleted, set) in [
        ("a.yml", "a", "a"),
        ("a.yml", "b.c", "b"),
        ("a.yml", "b", "b.c"),
        ("a.yml", "b.d[0]", "b.d[0]"),
        ("*.yml", "a", "a"),
    ] {
        let steps = format!(r#"[{{"op":"delete","path":"{deleted}"}},{{"op":"set","path":"{set}","value":"x"}}]"#);
        let failed = app.call("change", &format!(r#"{{"file":"{file}","changes":{steps}}}"#));
        failed.fails(&format!("{set} is set, and a step before deletes something there"));
        assert!(failed.all().contains("leave out the deletion"), "{failed:?}");
        assert_eq!(place.read("a.yml"), before);
    }
    let steps =
        r#"[{"op":"set","path":"b","value":{"c":5,"e":6}},{"op":"delete","path":"b.c"},{"op":"delete","path":"a"}]"#;
    app.call("change", &format!(r#"{{"file":"a.yml","changes":{steps}}}"#))
        .json();
    assert_eq!(place.read("a.yml"), "b:\n  e: 6\n");
}

#[test]
fn a_value_keeps_the_type_that_is_meant() {
    let yaml = "number: 1\nswitch: yes\ntext: a\nquoted: 'b'\nmap:\n  a: 1\n";
    let toml = "number = 1\ntext = \"a\"\n";
    let place = Workplace::new(&[]);
    let mut app = App::start(&place, &["--write"]);
    for (file, before, path, value, after) in [
        // programs often send a text for a number
        (
            "a.yml",
            yaml,
            "number",
            r#""8080""#,
            yaml.replace("number: 1", "number: 8080"),
        ),
        ("a.yml", yaml, "number", "2", yaml.replace("number: 1", "number: 2")),
        ("a.yml", yaml, "switch", "false", yaml.replace("yes", "false")),
        (
            "a.yml",
            yaml,
            "text",
            r#""1.10""#,
            yaml.replace("text: a", "text: \"1.10\""),
        ),
        (
            "a.yml",
            yaml,
            "text",
            r#""no""#,
            yaml.replace("text: a", "text: \"no\""),
        ),
        ("a.yml", yaml, "text", "5", yaml.replace("text: a", "text: 5")),
        ("a.yml", yaml, "quoted", r#""c d""#, yaml.replace("'b'", "'c d'")),
        ("a.yml", yaml, "text", "null", yaml.replace("text: a", "text: null")),
        ("a.yml", yaml, "new", r#""3.10""#, format!("{yaml}new: \"3.10\"\n")),
        (
            "a.yml",
            yaml,
            "new",
            r#"{"a":[1,"1"]}"#,
            format!("{yaml}new:\n  a:\n    - 1\n    - \"1\"\n"),
        ),
        ("a.yml", "a:\n", "a", r#""3.10""#, "a: \"3.10\"\n".into()),
        ("a.yml", "a: null\n", "a", r#""no""#, "a: \"no\"\n".into()),
        ("a.yml", "a: [1]\n", "a", r#""[2, 3]""#, "a: [2, 3]\n".into()),
        ("a.toml", toml, "number", r#""2""#, toml.replace("= 1", "= 2")),
        ("a.toml", toml, "text", r#""2""#, toml.replace("\"a\"", "\"2\"")),
        ("a.toml", toml, "text", "[1, 2]", toml.replace("\"a\"", "[1, 2]")),
        (".env", "A=1\n", "A", "2", "A=2\n".into()),
        (".env", "A=1\n", "A", r#""x y""#, "A='x y'\n".into()),
        ("a.json", "{\"a\": 1}\n", "a", r#""x""#, "{\"a\": \"x\"}\n".into()),
    ] {
        place.write(file, before);
        let changed = app.call("change", &set(file, path, value));
        assert!(!changed.is_error, "{changed:?}");
        assert_eq!(place.read(file), after, "{path} {value}");
    }
    for (file, path, value, words) in [
        ("a.yml", "map", r#""x""#, "map is a map"),
        (".env", "A", r#"{"a": 1}"#, "holds only single texts"),
        (".env", "A", "null", "holds only single texts"),
    ] {
        place.write("a.yml", yaml);
        let before = place.all();
        app.call("change", &set(file, path, value)).fails(words);
        assert_eq!(place.all(), before);
    }
}

#[test]
fn a_text_over_a_number_loses_nothing() {
    let place = Workplace::new(&[]);
    let mut app = App::start(&place, &["--write"]);
    let mut change = |file: &str, before: &str, value: &str| {
        place.write(file, before);
        let changed = app.call("change", &set(file, "a", value));
        assert!(!changed.is_error, "{before} {value}: {changed:?}");
        let notes = changed.texts[1..].iter().flat_map(|text| text.lines());
        let notes: Vec<&str> = notes.filter(|line| line.starts_with("note: ")).collect();
        (place.read(file), notes.join("\n"))
    };
    for (before, value, after) in [
        // the number says the same
        ("1", r#""5""#, "5"),
        ("1", r#""-5""#, "-5"),
        ("1.2", r#""1.5""#, "1.5"),
        ("1", r#""1234567890123456789""#, "1234567890123456789"),
        // it does not
        ("3.10", r#""3.10""#, "\"3.10\""),
        ("01234", r#""01234""#, "\"01234\""),
        ("1.2", r#""1.30""#, "\"1.30\""),
        ("1.2", r#""2.0""#, "\"2.0\""),
        ("1", r#""1e3""#, "\"1e3\""),
        ("1", r#""0x10""#, "\"0x10\""),
        ("1", r#""123456789012345678901""#, "\"123456789012345678901\""),
        ("1", r#""true""#, "\"true\""),
        ("1", r#""null""#, "\"null\""),
        ("1", r#""[1]""#, "\"[1]\""),
        ("1", r#""\"5\"""#, "\"\\\"5\\\"\""),
        ("true", r#""no""#, "\"no\""),
        ("true", r#""5""#, "\"5\""),
        ("{}", r#""3.10""#, "\"3.10\""),
        // a number is a number
        ("x", "5", "5"),
        ("\"5\"", "5", "5"),
        ("1", "1.5", "1.5"),
        ("x", "true", "true"),
        ("1", "null", "null"),
        // JSON has no such type, so the old value says what is meant
        ("!Ref b", r#""!Ref c""#, "!Ref c"),
    ] {
        let (text, notes) = change("a.yml", &format!("a: {before}\n"), value);
        assert_eq!(text, format!("a: {after}\n"), "{before} {value}");
        assert!(notes.is_empty() || !value.starts_with('"'), "{before} {value}: {notes}");
    }
    for (file, before, value, after) in [
        ("a.json", "{\"a\": 1}\n", r#""3.10""#, "{\"a\": \"3.10\"}\n"),
        ("a.json", "{\"a\": 1}\n", r#""3""#, "{\"a\": 3}\n"),
        ("a.toml", "a = 1\n", r#""3.10""#, "a = \"3.10\"\n"),
        ("a.toml", "a = 2024-01-31\n", r#""2024-02-01""#, "a = 2024-02-01\n"),
        ("a.tf", "a = 1\n", r#""3.10""#, "a = \"3.10\"\n"),
        ("a.tf", "a = 1\n", r#""3""#, "a = 3\n"),
        (".env", "a=1\n", r#""3.10""#, "a=3.10\n"),
    ] {
        assert_eq!(change(file, before, value).0, after, "{file} {value}");
    }
    let (text, notes) = change("a.yml", "a: true\n", r#""false""#);
    assert_eq!(text, "a: \"false\"\n");
    assert_eq!(
        notes,
        "note: a.yml: a was true or false and gets a text now, send the value without quotes if it is none"
    );
    let (text, notes) = change("a.yml", "a: 1\n", "3.10");
    assert_eq!(text, "a: 3.10\n");
    assert_eq!(
        notes,
        "note: a.yml: line 1: 3.10 is read as the number 3.1, send it in quotes to keep it a text"
    );
}

#[test]
fn the_fix_of_a_finding_is_a_change_that_repairs_it() {
    let text = "python: 3.10\ncountry: no\nzip: 01234\nmode: 0644\ntime: 12:30\nversions: [1.20, 1.21]\n";
    let place = Workplace::new(&[("a.yml", text)]);
    let mut app = App::start(&place, &["--write"]);
    let mut count = 0;
    loop {
        let checked = app.call("check", r#"{"file":"a.yml"}"#);
        let Some(row) = checked.texts[0].contains('\t').then(|| checked.rows().remove(0)) else {
            break;
        };
        assert!(row.value.contains("in quotes"), "{row:?}");
        let found = app.call("find", &format!(r#"{{"file":"a.yml","path":"{}"}}"#, row.path));
        let value = found.rows().remove(0).value.replace('"', "");
        let changed = app.call("change", &set("a.yml", &row.path, &format!("\"{value}\"")));
        assert!(changed.all().contains("\"written\": true"), "{row:?}: {changed:?}");
        count += 1;
        assert!(count < 10, "{row:?}");
    }
    assert!(count > 4, "{count}: {}", place.read("a.yml"));
}

#[test]
fn nothing_changes_without_the_flag() {
    let place = Workplace::new(&[("compose.yml", COMPOSE)]);
    let mut app = App::start(&place, &[]);
    let call = set("compose.yml", "services.web.image", "1");
    app.call("change", &call).fails("without --write");
    assert_eq!(place.read("compose.yml"), COMPOSE);
}

const SECRET_FILES: [(&str, &str); 4] = [
    (".env", "HOST=a\nPASSWORD=hunter2\n"),
    ("web/.env.local", "PASSWORD=hunter2\n"),
    (".npmrc", "//r.io/:_authToken=hunter2\n"),
    ("app.ini", "[server]\nport=80\n"),
];

#[test]
fn a_password_is_only_there_for_its_own_path() {
    let place = Workplace::new(&SECRET_FILES);
    let mut app = App::start(&place, &["--write"]);
    let one = app.call("find", r#"{"file":".env","path":"PASSWORD"}"#).rows();
    assert_eq!(one[0].value, "\"hunter2\"");
    for (tool, arguments) in [
        ("find", r#"{"file":".env"}"#),
        ("find", r#"{"file":".env","path":""}"#),
        ("find", r#"{"file":".env","path":"[*]"}"#),
        ("find", r#"{"file":".env","path":"[**]"}"#),
        ("find", r#"{"file":"**/.env*","path":"PASSWORD"}"#),
        ("find", r#"{"file":".env","path":"PASSWORT"}"#),
        ("find", r#"{"file":".npmrc"}"#),
        ("find", r#"{"file":".npmrc","path":"[*]"}"#),
        ("check", r#"{"file":".env"}"#),
        ("check", r#"{"file":"**/.env*"}"#),
        ("compare", r#"{"old":".env","new":"web/.env.local"}"#),
        ("compare", r#"{"old":".env","new":"app.ini"}"#),
        ("compare", r#"{"old":"app.ini","new":".npmrc"}"#),
        (
            "change",
            r#"{"file":".env","dry_run":true,"changes":[{"op":"set","path":"PASSWORD","value":"hunter23"}]}"#,
        ),
        (
            "change",
            r#"{"file":".env","changes":[{"op":"set","path":"PASSWORT","value":"hunter23"}]}"#,
        ),
        (
            "change",
            r#"{"file":".env","changes":[{"op":"set","path":"PASSWORD","value":["hunter23"]}]}"#,
        ),
        (
            "change",
            r#"{"file":".env","changes":[{"op":"rename","path":"PASSWORD","value":"SECRET"}]}"#,
        ),
        (
            "change",
            r#"{"file":".env","changes":[{"op":"set","path":"SECRET","value":"hunter23"}]}"#,
        ),
        (
            "change",
            r#"{"file":".env","changes":[{"op":"delete","path":"SECRET"}]}"#,
        ),
    ] {
        let called = app.call(tool, arguments);
        assert!(!called.all().contains("hunter"), "{arguments}: {called:?}");
        assert!(!called.texts.is_empty(), "{arguments}");
    }
    assert_eq!(app.bye(), (Some(0), String::new()));
}

#[test]
fn a_file_with_passwords_is_quiet_in_yaml_too() {
    let text = "# hunter0 is for the shop\nPASSWORD: hunter2\nPORT: 80\n";
    let place = Workplace::new(&[
        (".env", text),
        ("web.env", "PASSWORD: hunter3\n"),
        ("a.yml", "PORT: 80\n"),
    ]);
    let mut app = App::start(&place, &["--write"]);
    let one = app.call("find", r#"{"file":".env","path":"PASSWORD"}"#);
    assert_eq!(one.rows()[0].value, "\"hunter2\"");
    assert!(!one.all().contains("hunter0"), "{one:?}");
    for (tool, arguments) in [
        ("find", r#"{"file":".env"}"#),
        ("find", r#"{"file":"*.env","path":"PASSWORD"}"#),
        (
            "find",
            r#"{"file":".env","path":"PASSWORD","where":["PASSWORD=hunter1"]}"#,
        ),
        ("compare", r#"{"old":".env","new":"web.env"}"#),
        ("compare", r#"{"old":"a.yml","new":".env"}"#),
        (
            "change",
            r#"{"file":".env","dry_run":true,"changes":[{"op":"set","path":"PASSWORD","value":"new"}]}"#,
        ),
        (
            "change",
            r#"{"file":".env","changes":[{"op":"set","path":"PORT","value":81},{"op":"delete","path":"PASSWORD"}]}"#,
        ),
    ] {
        let called = app.call(tool, arguments);
        let said = called.all().replace("PASSWORD=hunter1", "");
        assert!(!said.contains("hunter"), "{arguments}: {called:?}");
        assert!(!called.texts.is_empty(), "{arguments}");
    }
    assert_eq!(place.read(".env"), "# hunter0 is for the shop\nPORT: 81\n");
}

const SECRET: &str = "kind: Deployment
spec: {replicas: 3}
---
kind: Secret
metadata:
  name: shop
  annotations: {kubectl.kubernetes.io/last-applied-configuration: '{\"data\":\"hunter1\"}'}
data: {password: hunter2, zero: 0123, on: yes}
stringData:
  token: hunter3 # before: hunter4
  config: |
    hunter5
";

/// A name, a text, and a path to one password with what it gives.
const FULL_OF_PASSWORDS: [(&str, &str, &str); 12] = [
    ("k8s/shop.yml", SECRET, "stringData.token"),
    (
        "list.yml",
        "kind: List\nitems:\n- kind: Secret\n  data: {a: hunter2}\n",
        "items[0].data.a",
    ),
    (
        ".docker/config.json",
        "{\"auths\": {\"r.io\": {\"auth\": \"hunter2\"}}}\n",
        "auths.\\\"r.io\\\".auth",
    ),
    (
        "registry.json",
        "{\"auths\": {\"r.io\": {\"auth\": \"hunter2\"}}}\n",
        "auths.\\\"r.io\\\".auth",
    ),
    (
        ".kube/config",
        "kind: Config\nusers:\n- name: a\n  user: {token: hunter2}\n",
        "users[0].user.token",
    ),
    (
        "cluster.yml",
        "kind: Config\nusers:\n- name: a\n  user: {token: hunter2}\n",
        "users[0].user.token",
    ),
    (
        ".cargo/credentials.toml",
        "[registry]\ntoken = \"hunter2\"\n",
        "registry.token",
    ),
    ("secrets.yaml", "db: {password: hunter2}\n", "db.password"),
    (
        "account.json",
        "{\"id\": 1, \"key\": \"-----BEGIN PRIVATE KEY-----\\nhunter2\\n-----END PRIVATE KEY-----\"}\n",
        "key",
    ),
    (
        "values-in-text.yml",
        "kind: ConfigMap\ndata:\n  values: |\n    tls:\n      key: |\n        -----BEGIN RSA PRIVATE KEY-----\n        hunter2\n",
        "data.values",
    ),
    (
        "list-of-variables.yml",
        "env:\n- \"KEY=-----BEGIN EC PRIVATE KEY-----\\nhunter2\"\n- \"A=1\"\n",
        "env[0]",
    ),
    (
        "putty.yml",
        "deploy:\n  key: |\n    PuTTY-User-Key-File-3: ssh-ed25519\n    Private-MAC: hunter2\n",
        "deploy.key",
    ),
];

#[test]
fn what_is_surely_a_password_is_only_there_for_its_own_path() {
    let place = Workplace::new(&FULL_OF_PASSWORDS.map(|(name, text, _)| (name, text)));
    place.write("other.yml", "a: 1\n");
    let mut app = App::start(&place, &["--write"]);
    let before = place.all();
    for (file, _, path) in FULL_OF_PASSWORDS {
        let one = app.call("find", &format!(r#"{{"file":"{file}","path":"{path}"}}"#));
        assert!(!one.is_error && one.all().contains("hunter"), "{file}: {one:?}");
        let around = path.rsplit_once('.').map_or("[*]", |(around, _)| around);
        for (tool, arguments) in [
            ("find", format!(r#"{{"file":"{file}"}}"#)),
            ("find", format!(r#"{{"file":"{file}","path":"[*]"}}"#)),
            ("find", format!(r#"{{"file":"{file}","path":"[**]"}}"#)),
            ("find", format!(r#"{{"file":"{file}","path":"{around}"}}"#)),
            ("find", format!(r#"{{"file":"{file}*","path":"{path}"}}"#)),
            ("find", format!(r#"{{"file":"{file}","path":"{path}s"}}"#)),
            ("find", format!(r#"{{"file":"{file}","path":"{path}.x"}}"#)),
            (
                "find",
                format!(r#"{{"file":"{file}","path":"{path}","where":["{path}=hunter"]}}"#),
            ),
            ("check", format!(r#"{{"file":"{file}"}}"#)),
            ("compare", format!(r#"{{"old":"{file}","new":"other.yml"}}"#)),
            ("compare", format!(r#"{{"old":"other.yml","new":"{file}"}}"#)),
            (
                "change",
                format!(
                    r#"{{"file":"{file}","dry_run":true,"changes":[{{"op":"set","path":"{path}","value":"new"}}]}}"#
                ),
            ),
            (
                "change",
                format!(r#"{{"file":"{file}","dry_run":true,"changes":[{{"op":"delete","path":"{path}"}}]}}"#),
            ),
            (
                "change",
                format!(
                    r#"{{"file":"{file}","dry_run":true,"changes":[{{"op":"set","path":"{path}.x","value":"new"}}]}}"#
                ),
            ),
            (
                "change",
                format!(
                    r#"{{"file":"{file}","dry_run":true,"changes":[{{"op":"set","path":"{path}","value":["new"]}}]}}"#
                ),
            ),
        ] {
            let called = app.call(tool, &arguments);
            let said = called.all().replace("=hunter ", "");
            assert!(!said.contains("hunter"), "{tool} {arguments}: {called:?}");
            assert!(!called.texts.is_empty(), "{arguments}");
        }
    }
    assert_eq!(place.all(), before);
    // the rest of the file is as in any other one
    let open = app.call("find", r#"{"file":"k8s/shop.yml"}"#);
    assert!(open.all().contains('3') && open.all().contains("shop"), "{open:?}");
    let check = app.call("check", r#"{"file":"k8s/shop.yml"}"#);
    assert!(
        check.all().contains("data.on") && !check.all().contains("yes"),
        "{check:?}"
    );
    // a terminal shows it as before
    place
        .run(&["paths", "secrets.yaml"])
        .expect(0, "db.password\thunter2\n", &[]);
    let terminal = place.run(&["diff", "k8s/shop.yml", "other.yml", "--format", "json"]);
    assert!(terminal.output.contains("Secret shop"), "{}", terminal.output);
}

#[test]
fn a_file_that_is_a_password_is_not_read() {
    let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nhunter2\n-----END OPENSSH PRIVATE KEY-----\n";
    let files = [
        ("id_ed25519", key),
        ("tls/server.pem", key),
        ("notes.yml", key),
        (".netrc", "machine h login l password hunter2\n"),
        (".git-credentials", "https://me:hunter2@github.com\n"),
    ];
    let place = Workplace::new(&files);
    place.write("a.yml", "a: 1\n");
    let mut names: Vec<&str> = files.iter().map(|(name, _)| *name).collect();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(".netrc", place.path("link.yml")).unwrap();
        names.push("link.yml");
    }
    let mut app = App::start(&place, &["--write"]);
    for name in names {
        for (tool, arguments) in [
            ("find", format!(r#"{{"file":"{name}"}}"#)),
            ("find", format!(r#"{{"file":"{name}","path":"a"}}"#)),
            ("check", format!(r#"{{"file":"{name}"}}"#)),
            ("compare", format!(r#"{{"old":"a.yml","new":"{name}"}}"#)),
            ("change", set(name, "a", "2")),
        ] {
            app.call(tool, &arguments).fails("confq mcp shows none");
        }
    }
    // a message about a missing file would show each line of it
    for (tool, argument) in [("find", "file"), ("check", "file"), ("compare", "old")] {
        let arguments = format!(r#"{{"{argument}":"--files-from=.netrc"}}"#);
        app.call(tool, &arguments)
            .fails(&format!("{argument} has to be the name of a file"));
    }
    let all = app.call("find", r#"{"file":"*"}"#);
    assert!(!all.is_error && !all.all().contains("hunter"), "{all:?}");
    // the public part is no secret
    place.write("tls/server.crt.yml", "a: |\n  -----BEGIN CERTIFICATE-----\n  MII\n");
    let open = app.call("find", r#"{"file":"tls/server.crt.yml"}"#);
    assert!(open.all().contains("MII"), "{open:?}");
}

#[test]
fn nothing_outside_of_the_folder_is_there() {
    let place = Workplace::new(&[
        ("in/a.yml", "a: 1\n"),
        ("in/.git/config", "[core]\n\tbare = false\n"),
        (
            "in/named.yml",
            "# yaml-language-server: $schema=../schema.json\na: hunter2\n",
        ),
        ("in/k/kustomization.yml", "resources: [../../out.yml]\n"),
        ("out.yml", "a: hunter2\n"),
        ("schema.json", r#"{"properties": {"a": {"enum": ["hunter3"]}}}"#),
    ]);
    let mut names = vec![
        "../out.yml",
        "../no.yml",
        "..",
        "../*.yml",
        "k/../../out.yml",
        "/",
        "/etc/passwd",
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../out.yml", place.path("in/link.yml")).unwrap();
        symlink("..", place.path("in/up")).unwrap();
        names.extend(["link.yml", "up/out.yml", "up/*.yml", "up"]);
    }
    let whole = place.path("out.yml").to_str().unwrap().replace('\\', "/");
    names.push(&whole);
    let files = ["out.yml", "in/a.yml", "in/named.yml", "in/.git/config"];
    let before = files.map(|name| place.read(name));
    let mut app = App::start(&place, &["--folder", "in", "--write"]);
    for name in names {
        for (tool, arguments) in [
            ("find", format!(r#"{{"file":"{name}"}}"#)),
            ("find", format!(r#"{{"file":"{name}","path":"a"}}"#)),
            ("check", format!(r#"{{"file":"{name}"}}"#)),
            ("compare", format!(r#"{{"old":"a.yml","new":"{name}"}}"#)),
            ("change", set(name, "a", "2")),
        ] {
            app.call(tool, &arguments).fails("outside of the folder");
        }
    }
    // a pattern does not tell either if something is there
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../none", place.path("in/upper")).unwrap();
        std::fs::create_dir(place.path("in/[x]")).unwrap();
        for start in ["*/../..", "u*", "u*/in/..", "[x]/../..", "?p/in/.."] {
            let mut said = ["out", "none"].map(|name| {
                let called = app.call("find", &format!(r#"{{"file":"{start}/{name}.yml"}}"#));
                called.all().replace(&format!("{name}.yml"), "x.yml")
            });
            assert_eq!(said[0], said[1], "{start}");
            assert!(said[0].contains("outside of the folder"), "{said:?}");
            said = ["p", "pper"].map(|end| {
                let called = app.call("find", &format!(r#"{{"file":"u*{end}/x.yml"}}"#));
                called
                    .all()
                    .replace(&format!("u{end}"), "u")
                    .replace(&format!("u*{end}"), "u")
            });
            assert_eq!(said[0], said[1]);
        }
    }
    // git runs what stands there
    app.call("change", &set(".git/config", "core.bare", "true"))
        .fails("the folder .git");
    for (tool, arguments) in [
        ("find", r#"{"file":"**/*.yml"}"#),
        ("find", r#"{"file":"."}"#),
        ("check", "{}"),
    ] {
        let called = app.call(tool, arguments);
        assert!(!called.is_error && called.all().contains("a.yml"), "{called:?}");
        let allowed = called.all().replace("a: hunter2", "").replace("\"hunter2\"", "");
        assert!(!allowed.contains("hunter3"), "{called:?}");
        assert!(
            called.all().matches("hunter2").count() <= 2,
            "only the one in named.yml: {called:?}"
        );
    }
    let whole = place.path("in/a.yml").to_str().unwrap().replace('\\', "/");
    assert_eq!(app.call("find", &format!(r#"{{"file":"{whole}"}}"#)).rows().len(), 1);
    assert_eq!(files.map(|name| place.read(name)), before);
}

#[test]
fn broken_messages_do_not_stop_it() {
    let place = Workplace::new(&[("a.yml", "a: 1\n")]);
    let mut app = App::start(&place, &[]);
    for (message, code, id) in [
        (&b"x"[..], "-32700", None),
        (b"[1]", "-32700", None),
        (b"{\"id\": 7, \"method\": ", "-32700", None),
        (b"{\"id\":7,\"method\":\"x\xff\"}", "-32700", Some("7")),
        (br#"{"id":7,"method":"\ud83c"}"#, "-32700", Some("7")),
        (br#"{"id":{},"method":"tools/list"}"#, "-32600", None),
        (br#"{"id":7,"method":"tools/list"}"#, "-32602", Some("7")),
        (
            br#"{"id":7,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}"#,
            "-32602",
            Some("7"),
        ),
        (
            br#"{"id":7,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01"}}}"#,
            "-32022",
            Some("7"),
        ),
    ] {
        app.send(message);
        let answer = app.line();
        let json = read_json(&answer);
        assert_eq!(json.get("error").get("code").number(), code, "{answer}");
        assert_eq!(answer.contains("\"id\":"), id.is_some(), "{answer}");
        if let Some(id) = id {
            assert_eq!(json.get("id").number(), id);
        }
    }
    // nothing answers these
    for message in [
        "",
        "\r",
        r#"{"method":"notifications/x"}"#,
        r#"{"id":null,"method":"x"}"#,
        r#"{"id":1,"result":{}}"#,
    ] {
        app.send(message);
    }
    app.send([br#"{"id":8,"x":""#.as_slice(), &vec![b'y'; 20 << 20], b"\"}"].concat());
    assert!(app.line().contains("too large"));
    app.send(format!("{{\"id\":9,\"method\":\"nothing\",\"params\":{{{NOW}}}}}\r"));
    assert_eq!(app.answer().get("error").get("code").number(), "-32601");
    app.send(format!(
        r#"{{"id":10,"method":"tools/call","params":{{{NOW},"name":"rm"}}}}"#
    ));
    assert_eq!(app.answer().get("error").get("code").number(), "-32602");
    for (tool, arguments, words) in [
        ("find", "{}", "file is missing"),
        ("find", "[]", "not a map"),
        ("find", r#"{"file":3}"#, "file has to be a text"),
        ("find", r#"{"file":"-"}"#, "the name of a file"),
        ("find", r#"{"file":"--help"}"#, "there is no file"),
        ("find", r#"{"file":"a.yml","where":"x"}"#, "where has to be a list"),
        ("find", r#"{"name":"a.yml"}"#, "there is no argument name"),
        ("find", r#"{"file":"no.yml"}"#, "there is no file no.yml"),
    ] {
        app.call(tool, arguments).fails(words);
    }
    assert_eq!(app.bye(), (Some(0), String::new()));
}

#[test]
fn wrong_changes_say_what_is_missing() {
    let place = Workplace::new(&[("a.yml", "a: 1\n")]);
    let mut app = App::start(&place, &["--write"]);
    for (changes, words) in [
        ("[]", "nothing to do"),
        ("[3]", "a map with op and path"),
        (r#"[{"op":"set","path":"a"}]"#, "value is missing"),
        (r#"[{"op":"sett","path":"a","value":1}]"#, "set, delete or rename"),
        (r#"[{"op":"delete","path":"a","value":1}]"#, "takes no value"),
        (r#"[{"op":"rename","path":"a","value":1}]"#, "the new name as a text"),
        (r#"[{"op":"set","value":1}]"#, "path is missing"),
        (r#"[{"op":"set","path":"b.c","value":1}]"#, "\"create\": true adds"),
    ] {
        let called = app.call("change", &format!(r#"{{"file":"a.yml","changes":{changes}}}"#));
        called.fails(words);
        assert!(!called.all().contains("--create"), "{called:?}");
    }
    assert_eq!(place.read("a.yml"), "a: 1\n");
    place.write("a.tf", "a = 1\n");
    let renamed = r#"{"file":"a.tf","changes":[{"op":"rename","path":"a","value":"b"}]}"#;
    app.call("change", renamed)
        .fails("this is HCL, where this does not work, only find, check, compare, set and delete");
}

#[test]
fn an_answer_never_gets_too_large() {
    const MOST: usize = 20_000;
    let entries = |count: usize| -> String {
        let one = |number| format!("k{number}:\n  text: {}\n  more: {{a: [1, 2]}}\n", "x".repeat(50));
        (0..count).map(one).collect()
    };
    let services: String = entries(300).lines().map(|line| format!("  {line}\n")).collect();
    let place = Workplace::new(&[
        ("a.yml", &entries(2000)),
        ("services.yml", &format!("services:\n{services}")),
        ("long.yml", &format!("a: {}\nb: 1\n", "y".repeat(100_000))),
    ]);
    for number in 0..200 {
        place.write(&format!("many/{number}.yml"), "a: no\nb: {c: \"0123456789\", d: 010}\n");
        place.write(&format!("broken/{number}.yml"), "a: b: c\n");
    }
    let mut app = App::start(&place, &["--write"]);
    // an outline that fits
    let found = app.call("find", r#"{"file":"services.yml"}"#);
    let rows = found.rows();
    assert_eq!((rows.len(), rows[299].path.as_str()), (300, "services.k299"));
    assert_eq!(rows[0].value, "{2 keys}");
    assert!(
        found.texts[1].contains("an outline that is 2 steps deep"),
        "{}",
        found.texts[1]
    );
    let asked = app.call("find", r#"{"file":"services.yml","depth":1}"#);
    assert_eq!(asked.texts, ["file: services.yml\nservices\t1\t{300 keys}"]);
    // one that does not
    let found = app.call("find", r#"{"file":"a.yml"}"#);
    let rows = found.rows();
    assert_eq!(rows[1].path, "k1");
    let left_out = format!("{} more rows left out", 2000 - rows.len());
    assert!(found.texts[1].contains(&left_out), "{}", found.texts[1]);
    let long = app.call("find", r#"{"file":"long.yml"}"#).rows();
    assert!(long[0].value.ends_with("\" and 99000 more letters") && long[1].value == "1");
    for (tool, arguments) in [
        ("find", r#"{"file":"."}"#),
        ("find", r#"{"file":"a.yml","path":"[*].text"}"#),
        ("find", r#"{"file":"long.yml","path":"a"}"#),
        ("find", r#"{"file":"many"}"#),
        ("find", r#"{"file":"broken"}"#),
        ("check", "{}"),
        ("check", r#"{"file":"many"}"#),
        ("check", r#"{"file":"broken"}"#),
        ("compare", r#"{"old":"a.yml","new":"services.yml"}"#),
        ("compare", r#"{"old":"long.yml","new":"services.yml"}"#),
        ("change", r#"{"file":"broken","changes":[{"op":"delete","path":"a"}]}"#),
        (
            "change",
            r#"{"file":"many","dry_run":true,"changes":[{"op":"set","path":"a","value":"z"}]}"#,
        ),
    ] {
        let called = app.call(tool, arguments);
        let length = called.all().chars().count();
        assert!(length <= MOST && length > 0, "{tool} {arguments}: {length}");
    }
    let changed = app.call("change", &set("a.yml", "[*].text", "\"z\""));
    assert!(
        changed.all().contains("2000 values changed") && changed.all().len() < 500,
        "{changed:?}"
    );
    assert_eq!(place.read("a.yml").matches("text: z\n").count(), 2000);
}

#[test]
fn nothing_is_lost_behind_a_long_row() {
    let comment = "# a long explanation of this option, and more of it\n".repeat(400);
    let quotes = "\"\\".repeat(5000);
    let place = Workplace::new(&[
        ("top.yml", &format!("{comment}a: 1\nb: 2\nc: 3\n")),
        ("middle.yml", &format!("z: 1\n{comment}a: 1\nb: 2\n")),
        ("text.yml", &format!("data: {{text: {}}}\n", "\u{914d}".repeat(8000))),
        ("large.yml", &format!("a: {}\nb: 1\n", "\u{914d}".repeat(30_000))),
        ("quotes.yml", &format!("a: '{quotes}'\nb: 1\n")),
        ("name.yml", &format!("? {}\n: x\nb: 1\n", "k".repeat(30_000))),
        ("tag.yml", &format!("a: !{} x\nb: 1\n", "t".repeat(30_000))),
        (
            "title.yml",
            &format!("kind: A\nmetadata: {{name: {}}}\n---\nb: 1\n", "n".repeat(30_000)),
        ),
    ]);
    let mut app = App::start(&place, &[]);
    for (file, count) in [
        ("top.yml", 3),
        ("middle.yml", 3),
        ("text.yml", 1),
        ("large.yml", 2),
        ("quotes.yml", 2),
        ("name.yml", 2),
        ("tag.yml", 2),
        ("title.yml", 3),
    ] {
        let found = app.call("find", &format!(r#"{{"file":"{file}"}}"#));
        assert_eq!((found.rows().len(), found.texts.len()), (count, 1), "{file}: {found:?}");
        assert!(found.all().contains("more letters"), "{file}: {found:?}");
    }
    let top = app.call("find", r#"{"file":"top.yml"}"#);
    assert!(top.texts[0].starts_with("file: top.yml\na\t401\t1\t# a long explanation"));
    // a value that was asked for comes as a whole, or as much of it as there is space for
    let text = app.call("find", r#"{"file":"text.yml","path":"data.text"}"#).rows();
    assert_eq!(text[0].value, format!("\"{}\"", "\u{914d}".repeat(8000)));
    for (file, path) in [
        ("large.yml", "a"),
        ("quotes.yml", "a"),
        ("top.yml", "a"),
        ("name.yml", "[*]"),
    ] {
        let found = app.call("find", &format!(r#"{{"file":"{file}","path":"{path}"}}"#));
        let length = found.all().chars().count();
        assert!(
            !found.rows().is_empty() && (4000..20_000).contains(&length),
            "{file}: {length}"
        );
    }
}

#[test]
fn a_large_file_takes_no_longer_than_expected() {
    let entry = |kind: &str, value: &str| format!("kind: {kind}\ndata: {{a: {value}, b: {value}, c: {value}}}\n");
    let documents = |kind: &str, value: &str| vec![entry(kind, value); 8000].join("---\n");
    let item = format!("- {}\n", entry("Secret", "0123").trim_end().replace('\n', "\n  "));
    let place = Workplace::new(&[
        ("open.yml", &documents("ConfigMap", "0123")),
        ("old.yml", &documents("Secret", "0123")),
        ("new.yml", &documents("Secret", "0124")),
        ("list.yml", &format!("kind: List\nitems:\n{}", item.repeat(3000))),
    ]);
    let mut app = App::start(&place, &[]);
    let start = Instant::now();
    for (tool, arguments) in [
        ("check", r#"{"file":"list.yml"}"#),
        ("find", r#"{"file":"open.yml"}"#),
        ("find", r#"{"file":"old.yml"}"#),
        ("compare", r#"{"old":"old.yml","new":"new.yml"}"#),
    ] {
        let called = app.call(tool, arguments);
        assert!(!called.is_error, "{tool} {arguments}: {called:?}");
        assert!(!called.all().contains("012"), "{tool} {arguments}: {called:?}");
    }
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn compare_never_says_a_wrong_number() {
    let keys =
        |start: &str, count: usize| -> String { (0..count).map(|number| format!("{start}{number}: 1\n")).collect() };
    let place = Workplace::new(&[
        ("a.yml", "a: 1\n"),
        ("some.yml", &format!("a: 1\n{}", keys("k", 900))),
        ("many.yml", &format!("a: 1\n{}", keys("k", 3000))),
    ]);
    let mut app = App::start(&place, &[]);
    for (file, all, start) in [("some.yml", 900, "note: "), ("many.yml", 1000, "note: at least ")] {
        let called = app.call("compare", &format!(r#"{{"old":"a.yml","new":"{file}"}}"#));
        let shown = called.json().get("differences").list().len();
        let words = format!("{start}{} more differences left out", all - shown);
        assert!(called.texts[1].starts_with(&words), "{words}: {}", called.texts[1]);
    }
}

#[test]
fn compare_hides_only_what_is_in_a_secret() {
    let text = |value: &str| {
        format!(
            "kind: Secret\ndata: {{a: hunter{value}}}\n---\nkind: ConfigMap\ndata: {{a: open{value}}}\n---\nx: &x key{value}\n---\nkind: Secret\nx: &x hunter{value}\ndata: {{a: *x}}\n"
        )
    };
    let place = Workplace::new(&[("old.yml", &text("2")), ("new.yml", &text("3")), ("empty.yml", "")]);
    let mut app = App::start(&place, &["--write"]);
    let called = app.call("compare", r#"{"old":"old.yml","new":"new.yml"}"#);
    assert!(
        called.all().contains("open2") && called.all().contains("key3"),
        "{called:?}"
    );
    assert!(
        !called.all().contains("hunter") && called.all().contains("data.a"),
        "{called:?}"
    );
    for (old, new) in [("old.yml", "empty.yml"), ("empty.yml", "old.yml")] {
        let called = app.call("compare", &format!(r#"{{"old":"{old}","new":"{new}"}}"#));
        assert!(!called.is_error && !called.all().contains("hunter"), "{called:?}");
    }
    let changed = app.call(
        "change",
        r#"{"file":"old.yml","dry_run":true,"changes":[{"op":"set","path":"data.a","value":"new"}],"where":["kind=ConfigMap"]}"#,
    );
    assert!(changed.all().contains("open2"), "{changed:?}");
}

#[test]
fn a_cancelled_call_gets_no_answer_and_a_change_comes_to_its_end() {
    let place = Workplace::new(&[("a.yml", "a: 1\n")]);
    let mut app = App::start(&place, &["--write"]);
    let call = |id: usize, tool: &str, arguments: &str| {
        format!(r#"{{"id":{id},"method":"tools/call","params":{{{NOW},"name":"{tool}","arguments":{arguments}}}}}"#)
    };
    let all: Vec<String> = (1..=5).map(|id| call(id, "find", r#"{"file":"a.yml"}"#)).collect();
    let cancel = |id: usize| format!(r#"{{"method":"notifications/cancelled","params":{{"requestId":{id}}}}}"#);
    app.send([all.join("\n"), cancel(3), cancel(5), cancel(99)].join("\n"));
    for id in ["1", "2", "4"] {
        assert_eq!(app.answer().get("id").number(), id);
    }
    app.send(call(6, "change", &set("a.yml", "a", "2")));
    assert_eq!(app.bye(), (Some(0), String::new()));
    assert_eq!(place.read("a.yml"), "a: 2\n");
}

#[test]
fn all_requests_are_answered_after_the_input_has_ended() {
    let place = Workplace::new(&[("a.yml", "a: 1\n")]);
    let app = |id: usize, tool: &str, arguments: &str| {
        format!(
            "{{\"id\":{id},\"method\":\"tools/call\",\"params\":{{{NOW},\"name\":\"{tool}\",\"arguments\":{arguments}}}}}\n"
        )
    };
    let find = r#"{"file":"a.yml","path":"a"}"#;
    let input = [
        app(1, "find", find),
        app(2, "change", &set("a.yml", "a", "2")),
        app(3, "find", find),
    ];
    let ran = place.run_with(&input.concat(), &["mcp", "--folder", ".", "--write"]);
    ran.says(0, &[]);
    let answers: Vec<Json> = ran.output.lines().map(read_json).collect();
    let ids: Vec<&str> = answers.iter().map(|answer| answer.get("id").number()).collect();
    assert_eq!(ids, ["1", "2", "3"], "{}", ran.output);
    assert!(ran.output.lines().last().unwrap().contains('2'), "{}", ran.output);
    assert_eq!(place.read("a.yml"), "a: 2\n");
}

#[test]
fn settings_of_git_do_not_change_wherever_they_are() {
    let config = "[core]\n\tbare = true\n";
    let files = [
        "shop.git/config",
        ".gitconfig",
        "home/.GITCONFIG",
        ".gitmodules",
        ".config/git/config",
    ];
    let place = Workplace::new(&files.map(|name| (name, config)));
    place.write("shop.git/HEAD", "ref: refs/heads/main\n");
    place.write("shop.git/objects/x", "");
    place.write("shop.git/hooks/a.yml", "a: 1\n");
    // only looks like one
    place.write("web/config", "a: 1\n");
    place.write("web/HEAD", "x\n");
    let mut app = App::start(&place, &["--write"]);
    let before = place.all();
    for file in files {
        app.call("change", &set(file, "core.fsmonitor", "\"touch x\""))
            .fails("no settings of git");
    }
    app.call("change", &set("shop.git/hooks/a.yml", "a", "2"))
        .fails("no settings of git");
    let mut inside = App::start(&place, &["--folder", "shop.git", "--write"]);
    inside
        .call("change", &set("hooks/a.yml", "a", "2"))
        .fails("no settings of git");
    assert_eq!(place.all(), before);
    let changed = app.call("change", &set("web/config", "a", "2"));
    assert!(!changed.is_error, "{changed:?}");
}

#[test]
fn it_needs_a_folder() {
    let place = Workplace::new(&[("a.yml", "a: 1\n")]);
    place.run(&["mcp"]).says(2, &["--folder is missing"]);
    place
        .run(&["mcp", "--folder", "no"])
        .says(2, &["there is no folder no"]);
    place
        .run(&["mcp", "--folder", "a.yml"])
        .says(2, &["there is no folder a.yml"]);
}

#[test]
fn comments_that_can_have_a_password_are_one_note() {
    let place = Workplace::new(&[
        ("a.yml", "a: 1 # b: 2\n"),
        ("b.yml", "# c: hunter2\na: 1\nb: 2 # x: 1\n"),
    ]);
    let mut app = App::start(&place, &[]);
    let one = app.call("find", r#"{"file":"a.yml"}"#);
    assert_eq!(
        one.texts[1],
        "note: a.yml: line 1: this comment is not shown, because it could be an old value or a password"
    );
    let all = app.call("find", r#"{"file":"."}"#);
    assert_eq!(
        all.texts[1],
        "note: 3 comments, the first one in a.yml on line 1, are not shown, because they could be an old value or a password"
    );
}
