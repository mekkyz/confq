//! Flags for what people do every day: several values at once, only what is missing, a place for new entries.
#![cfg(test)]

mod workplace;

use workplace::{Ran, Workplace};

const SHOP: &str = "x-base: &base\n  restart: always\n  deploy: {n: 1}\nservices:\n  # the page\n  web:\n    <<: *base\n    \
                    image: nginx:1\n    ports: [80, \"443\"]\n  db: *base\ncontainers:\n  - name: web\n    image: a:1\n  - name: \
                    log\n    image: b:1\nnothing: null\ntext: |\n  one\n  two\n";

/// Runs a command in a folder of its own. Returns what it says and the file afterwards.
fn change(name: &str, text: &str, arguments: &[&str]) -> (Ran, String) {
    let place = Workplace::new(&[(name, text)]);
    let ran = place.run(&[&arguments[..1], &[name], &arguments[1..]].concat());
    let after = place.read(name);
    (ran, after)
}

#[track_caller]
fn becomes(name: &str, text: &str, arguments: &[&str], expected: &str) {
    let (ran, after) = change(name, text, arguments);
    assert_eq!(ran.code, 0, "{arguments:?}: {}", ran.messages);
    assert_eq!(after, expected, "{arguments:?}");
    let place = Workplace::new(&[(name, text)]);
    let check = [&arguments[..1], &[name], &arguments[1..], &["--check"]].concat();
    assert_eq!(place.run(&check).code, i32::from(text != expected), "{check:?}");
    assert_eq!(place.read(name), text, "--check writes nothing");
}

#[track_caller]
fn stops(name: &str, text: &str, arguments: &[&str], messages: &[&str]) {
    let (ran, after) = change(name, text, arguments);
    ran.expect(2, "", messages);
    assert_eq!(after, text, "{arguments:?}");
}

#[test]
fn an_item_that_is_not_there_stops_every_command() {
    // clap checks the names of flags only in a debug build, so this one has to run in a release build too
    for arguments in [
        &["get", "l[9]"][..],
        &["paths", "l[9]"],
        &["why", "l[9]"],
        &["log", "l[9]"],
        &["delete", "l[9]"],
        &["rename", "l[9]", "z"],
        &["move", "l[9]", "z"],
        &["sort", "l[9]"],
        &["edit", "l[9]"],
        &["split", "--at", "l[9]"],
        &["set", "l[9]", "1"],
        &["set", "l[9]", "1", "--create"],
    ] {
        stops("s.yml", "l:\n  - a\nm: 1\n", arguments, &[]);
    }
}

#[test]
fn get_prints_a_line_for_each_path() {
    let place = Workplace::new(&[
        ("s.yml", SHOP),
        ("two.yml", "kind: A\nn: 1\n---\nkind: B\nn: 2\nm: 3\n"),
        ("broken.yml", "a: [1\n"),
    ]);
    let get = |arguments: &[&str]| place.run(&[&["get"], arguments].concat());
    get(&["s.yml", "containers[-1].image", "services.web.image", "x-base.restart"]).expect(
        0,
        "b:1\nnginx:1\nalways\n",
        &[],
    );
    get(&["two.yml", "n", "m", "--where", "kind=B"]).expect(0, "2\n3\n", &[]);
    get(&["two.yml", "n", "m", "--document", "2"]).expect(0, "2\n3\n", &[]);
    get(&["--path", "s.yml", "containers[-1]", "services[web=x]"]).says(2, &[]);
    get(&["--path", "s.yml", "containers[-1]", "text"]).expect(0, "containers[1]\ntext\n", &[]);
    // nobody could tell the lines apart, and a value alone is no answer to two questions
    for (paths, message) in [
        (["services.web.image", "text"], "text has several lines"),
        (["services.web.image", "services.web"], "services.web is a map"),
        (["services.web.image", "gone"], "there is nothing at gone"),
        (
            ["services.web.image", "services[*].image"],
            "services[*].image means several",
        ),
    ] {
        get(&["s.yml", paths[0], paths[1]]).expect(2, "", &[message]);
    }
    get(&["two.yml", "n", "m"]).expect(2, "", &["2 documents"]);
    get(&["two.yml", "n", "kind", "--where", "n>0"]).expect(2, "", &["2 documents have n"]);
    get(&[".", "a", "b"]).expect(2, "", &["several paths are for one file"]);
}

#[test]
fn a_default_is_only_for_what_is_missing() {
    let place = Workplace::new(&[
        ("s.yml", SHOP),
        ("two.yml", "kind: A\n---\nkind: B\nn: 2\n"),
        ("broken.yml", "a: [1\n"),
        ("empty.yml", ""),
        (".env", "A=\nB=1\n"),
    ]);
    let get = |arguments: &[&str]| place.run(&[&["get"], arguments, &["--default", "7"]].concat());
    for (file, path, expected) in [
        ("s.yml", "gone", "7\n"),
        ("s.yml", "gone.deeper[3].x", "7\n"),
        ("s.yml", "nothing", "7\n"),
        ("s.yml", "containers[9]", "7\n"),
        ("s.yml", "containers[name=x].image", "7\n"),
        ("s.yml", "services.web.image", "nginx:1\n"),
        ("s.yml", "text", "one\ntwo\n"),
        ("empty.yml", "a", "7\n"),
        (".env", "C", "7\n"),
        // an empty text is a value
        (".env", "A", "\n"),
    ] {
        get(&[file, path]).expect(0, expected, &[]);
    }
    get(&["s.yml", "gone", "services.web.image", "nothing"]).expect(0, "7\nnginx:1\n7\n", &[]);
    get(&["two.yml", "n", "--where", "kind=A"]).expect(0, "7\n", &[]);
    get(&["s.yml", "servics.web.image"]).expect(0, "7\n", &["but there is services.web.image"]);
    get(&["broken.yml", "a"]).says(2, &["broken.yml"]);
    get(&["gone.yml", "a"]).expect(2, "", &["there is no file gone.yml"]);
    get(&["two.yml", "kind"]).expect(2, "", &["2 documents"]);
    get(&["two.yml", "n", "--document", "9"]).expect(2, "", &["there is no document 9"]);
    get(&["s.yml", "services[*].image"]).expect(2, "", &["--default is for one value"]);
}

#[test]
fn data_is_json_without_the_places() {
    let place = Workplace::new(&[
        ("s.yml", SHOP),
        ("k/a.yml", "v: {b: [1, '2']}\n"),
        ("k/b.yml", "v: ~\n"),
    ]);
    let get = |arguments: &[&str]| place.run(&[&["get", "--format", "data"], arguments].concat());
    get(&["s.yml", "text"]).expect(0, "\"one\\ntwo\\n\"\n", &[]);
    get(&["s.yml", "services.web.ports"]).expect(0, "[80, \"443\"]\n", &[]);
    get(&["s.yml", "services.web.ports", "nothing", "gone", "--default", "[8]"]).expect(
        0,
        "[80, \"443\"]\n[8]\n[8]\n",
        &[],
    );
    get(&["s.yml", "containers[*].name"]).expect(0, "\"web\"\n\"log\"\n", &[]);
    get(&["k", "v"]).expect(0, "{\"b\": [1, \"2\"]}\nnull\n", &[]);
    get(&["s.yml", "text", "--path"]).expect(2, "", &["--format data prints only values"]);
    let whole = place.run(&["get", "s.yml", "services.web.ports", "text", "--format", "json"]);
    assert_eq!(whole.output.matches("\"data\": ").count(), 2, "{}", whole.output);
    assert!(
        whole.output.contains("\"path\": \"text\", \"line\": "),
        "{}",
        whole.output
    );
}

#[test]
fn if_missing_adds_nothing_twice() {
    let port = |value: &'static str| ["set", "services.web.ports[+]", value, "--if-missing"];
    becomes("s.yml", SHOP, &port("80"), SHOP);
    becomes("s.yml", SHOP, &port("\"443\""), SHOP);
    becomes("s.yml", SHOP, &port("90"), &SHOP.replace("\"443\"]", "\"443\", 90]"));
    becomes("s.yml", SHOP, &["set", "services.web.image", "x", "--if-missing"], SHOP);
    // also if << brings the key, or if it has no value
    becomes(
        "s.yml",
        SHOP,
        &["set", "services.web.restart", "x", "--if-missing"],
        SHOP,
    );
    becomes("s.yml", SHOP, &["set", "nothing", "x", "--if-missing"], SHOP);
    let tty = SHOP.replace("\"443\"]\n", "\"443\"]\n    tty: true\n");
    becomes(
        "s.yml",
        SHOP,
        &["set", "services.web.tty", "true", "--if-missing"],
        &tty,
    );
    let both = [
        "set",
        "containers[+]",
        "{image: a:1, name: web}",
        "containers[+]",
        "{name: x}",
        "--if-missing",
    ];
    becomes(
        "s.yml",
        SHOP,
        &both,
        &SHOP.replace("image: b:1\n", "image: b:1\n  - {name: x}\n"),
    );
    let restart = ["set", "containers[*].tag", "1", "--if-missing"];
    let text = "containers:\n  - {a: 1}\n  - {a: 2, tag: 5}\n";
    becomes("c.yml", text, &restart, &text.replace("{a: 1}", "{a: 1, tag: 1}"));
    stops(
        "s.yml",
        SHOP,
        &["set", "services.web.imgae", "x", "--if-missing"],
        &["looks like a typo of image"],
    );
    for (name, text, path, there, new, expected) in [
        ("a.toml", "l = [1, 2]\n", "l[+]", "2", "3", "l = [1, 2, 3]\n"),
        ("a.tf", "l = [1, 2]\n", "l[+]", "2", "3", "l = [1, 2, 3]\n"),
        (
            "a.json",
            "{\"l\": [\"a\"]}\n",
            "l[+]",
            "a",
            "b",
            "{\"l\": [\"a\", \"b\"]}\n",
        ),
        (
            "a.ini",
            "[s]\nl[] = 1\n",
            "s.l[][+]",
            "1",
            "2",
            "[s]\nl[] = 1\nl[] = 2\n",
        ),
        (".env", "A=1\n", "B", "", "2", "A=1\nB=2\n"),
    ] {
        if !there.is_empty() {
            becomes(name, text, &["set", path, there, "--if-missing"], text);
        }
        becomes(name, text, &["set", path, new, "--if-missing"], expected);
    }
    // an alias is the item that it leads to
    let aliases = "b: &b {v: 1}\nl:\n  - *b\nm:\n  - <<: *b\n";
    for (list, value) in [("l[+]", "*b"), ("l[+]", "{v: 1}"), ("m[+]", "{<<: *b}")] {
        becomes(
            "a.yml",
            aliases,
            &["set", list, value, "--yaml", "--if-missing"],
            aliases,
        );
    }
    // a single block is an item too
    let block = "r \"b\" \"c\" {\n  t {\n    n = 1\n  }\n}\n";
    becomes(
        "a.tf",
        block,
        &["set", "r.b.c.t[+].n", "1", "--create", "--if-missing"],
        block,
    );
    // a folder needs --create for a new key, as always
    let place = Workplace::new(&[("k/a.yml", "kind: A\n"), ("k/b.yml", "kind: A\nv: 1\n")]);
    let set = ["set", "k", "v", "5", "--if-missing", "--create", "--where", "kind=A"];
    place.run(&set).says(0, &["1 value in 1 file changed, 1 is so already"]);
    assert_eq!(
        (place.read("k/a.yml"), place.read("k/b.yml")),
        ("kind: A\nv: 5\n".into(), "kind: A\nv: 1\n".into())
    );
}

#[test]
fn if_exists_forgives_only_what_is_gone() {
    let without_image = SHOP.replace("    image: nginx:1\n", "");
    let paths = ["delete", "services.web.tty", "services.web.image", "--if-exists"];
    becomes("s.yml", SHOP, &paths, &without_image);
    for path in [
        "services.web.tty",
        "gone.a.b",
        "containers[7]",
        "containers[name=x]",
        "gone[*].x",
        "[**].gone",
    ] {
        becomes("s.yml", SHOP, &["delete", path, "--if-exists"], SHOP);
    }
    becomes(
        "s.yml",
        SHOP,
        &["delete", "services", "--where", "kind=X", "--if-exists"],
        SHOP,
    );
    stops(
        "s.yml",
        SHOP,
        &["delete", "services.web.imgae", "--if-exists"],
        &["did you mean confq delete s.yml services.web.image --if-exists"],
    );
    stops("s.yml", "a: [1\n", &["delete", "b", "--if-exists"], &["s.yml"]);
    stops(
        "s.yml",
        SHOP,
        &["delete", "gone", "--document", "7", "--if-exists"],
        &["there is no document 7"],
    );
    stops(
        "s.yml",
        "a: 1\na: 2\n",
        &["delete", "a", "--if-exists"],
        &["appears twice"],
    );
    // a --without that leaves out nothing still stops
    let text = "s:\n  a: {p: 1, q: 2}\n";
    for file in ["a.yml", "."] {
        let place = Workplace::new(&[("a.yml", text)]);
        let delete = ["delete", file, "s[*].p", "--without", "s[*].other", "--if-exists"];
        place.run(&delete).says(2, &["so --without leaves out nothing"]);
        assert_eq!(place.read("a.yml"), text);
    }
    let place = Workplace::new(&[("k/a.yml", "a: 1\nb: 2\n"), ("k/b.yml", "b: 1\n")]);
    place
        .run(&["delete", "k", "gone", "--if-exists"])
        .says(0, &["none of the 2 files has gone"]);
    place
        .run(&["delete", "k", "gone", "a", "--if-exists"])
        .says(0, &["1 value in 1 file changed"]);
    assert_eq!(place.read("k/a.yml"), "b: 2\n");
    place
        .run(&["delete", "k/gone.yml", "a", "--if-exists"])
        .says(2, &["there is no file"]);
}

#[test]
fn a_new_entry_goes_where_it_is_wanted() {
    let text = "# top\nservices:\n  # the page\n  web:\n    image: a # x\n    ports:\n      # one\n      - 80\n      - 443\n\n  \
                db:\n    image: b\n";
    let port = |place: &[&'static str]| [&["set", "services.web.ports[+]", "90"], place].concat();
    let at_front = text.replace("      # one\n", "      - 90\n      # one\n");
    let between = text.replace("      - 443\n", "      - 90\n      - 443\n");
    becomes("a.yml", text, &port(&["--first"]), &at_front);
    becomes("a.yml", text, &port(&["--before", "services.web.ports[1]"]), &between);
    becomes("a.yml", text, &port(&["--after", "services.web.ports[0]"]), &between);
    let at_end = text.replace("- 443\n", "- 443\n      - 90\n");
    becomes("a.yml", text, &port(&["--after", "services.web.ports[-1]"]), &at_end);
    let cache = ["set", "services.cache.image", "c", "--create"];
    let new = "  cache:\n    image: c\n\n";
    becomes(
        "a.yml",
        text,
        &[&cache[..], &["--before", "services.db"]].concat(),
        &text.replace("  db:\n", &format!("{new}  db:\n")),
    );
    becomes(
        "a.yml",
        text,
        &[&cache[..], &["--first"]].concat(),
        &text.replace("  # the page\n", &format!("{new}  # the page\n")),
    );
    becomes(
        "a.yml",
        text,
        &["set", "name", "x", "--first"],
        &text.replace("# top\n", "# top\nname: x\n"),
    );
    for (name, text, arguments, expected) in [
        (
            "b.yml",
            "l:\n  - a: 1\n    b: 2\n  - b: 3\n",
            vec!["l[0].id", "5", "--first"],
            "l:\n  - id: 5\n    a: 1\n    b: 2\n  - b: 3\n",
        ),
        (
            "b.yml",
            "l:\n  - a: 1\n    b: 2\n  - b: 3\n",
            vec!["l[*].id", "5", "--create", "--before", "l[*].b"],
            "l:\n  - a: 1\n    id: 5\n    b: 2\n  - id: 5\n    b: 3\n",
        ),
        (
            "b.yml",
            "m: {a: 1, b: 2} # c\n",
            vec!["m.c", "5", "--before", "m.b"],
            "m: {a: 1, c: 5, b: 2} # c\n",
        ),
        (
            "b.yml",
            "l:\n- 1\n- 2",
            vec!["l[+]", "5", "--before", "l[1]"],
            "l:\n- 1\n- 5\n- 2",
        ),
        (
            "b.yml",
            "l:\n- 1\n- 2\n",
            vec!["l[+]", "a\nb", "--text", "--first"],
            "l:\n- |-\n  a\n  b\n- 1\n- 2\n",
        ),
        (
            "c.json",
            "{\n  \"a\": 1,\n  \"b\": 2\n}\n",
            vec!["c", "x", "--first"],
            "{\n  \"c\": \"x\",\n  \"a\": 1,\n  \"b\": 2\n}\n",
        ),
        ("c.json", "[1, 2]\n", vec!["[+]", "5", "--before", "[1]"], "[1, 5, 2]\n"),
        (
            "c.jsonc",
            "{\n  // one\n  \"a\": 1, // x\n  // two\n  \"b\": 2\n}\n",
            vec!["c", "3", "--before", "b"],
            "{\n  // one\n  \"a\": 1, // x\n  \"c\": 3,\n  // two\n  \"b\": 2\n}\n",
        ),
        (
            "d.toml",
            "[p]\nn = \"a\"\n# v\nv = 1\n",
            vec!["p.e", "2", "--yaml", "--before", "p.v"],
            "[p]\nn = \"a\"\ne = 2\n# v\nv = 1\n",
        ),
        (
            "d.toml",
            "l = [\n  1, # one\n  2,\n]\n",
            vec!["l[+]", "5", "--before", "l[1]"],
            "l = [\n  1, # one\n  5,\n  2,\n]\n",
        ),
        (
            "d.toml",
            "[[b]]\nn = \"x\"\n\n[[b]]\nn = \"y\"\n",
            vec!["b[+].n", "z", "--create", "--before", "b[1]"],
            "[[b]]\nn = \"x\"\n\n[[b]]\nn = \"z\"\n\n[[b]]\nn = \"y\"\n",
        ),
        (
            "d.tf",
            "r \"x\" \"y\" {\n  l = [1]\n  tag {\n    n = 1\n  }\n}\n",
            vec!["r.x.y.tag[+].n", "0", "--create", "--first"],
            "r \"x\" \"y\" {\n  l = [1]\n  tag {\n    n = 0\n  }\n  tag {\n    n = 1\n  }\n}\n",
        ),
        (
            ".env",
            "A=1\n# b\nB=2\n",
            vec!["C", "3", "--before", "B"],
            "A=1\nC=3\n# b\nB=2\n",
        ),
        (
            "e.ini",
            "[a]\nx = 1\n\n[b]\ny = 2\n",
            vec!["c.z", "3", "--create", "--before", "b"],
            "[a]\nx = 1\n\n[c]\nz = 3\n\n[b]\ny = 2\n",
        ),
    ] {
        becomes(name, text, &[&["set"], &arguments[..]].concat(), expected);
    }
}

#[test]
fn many_new_entries_find_their_places_at_once() {
    let text = |line: &str| -> String {
        let service = |number| format!("  k{number}:\n{line}    ports: [1, 2] # {number}\n");
        (0..2000).map(service).collect()
    };
    let start = std::time::Instant::now();
    let (ran, after) = change(
        "a.yml",
        &format!("s:\n{}", text("")),
        &["set", "s[*].tty", "5", "--create", "--first"],
    );
    assert_eq!(ran.code, 0, "{}", ran.messages);
    assert_eq!(after, format!("s:\n{}", text("    tty: 5\n")));
    let seconds = start.elapsed().as_secs_f32();
    assert!(seconds < 40.0, "{seconds} seconds");
}

#[test]
fn a_place_is_only_for_something_new_beside_another_entry() {
    let text = "a: 1\nl: [1, 2]\nm: {b: 1}\n";
    for (arguments, message) in [
        (vec!["a", "5", "--first"], "a is there already"),
        (vec!["l[0]", "5", "--before", "l[1]"], "l[0] is there already"),
        (
            vec!["l[+]", "5", "--before", "m"],
            "l[+] and m are not in the same map or list",
        ),
        (vec!["l[+]", "5", "--before", "l[9]"], "the list has 2 items"),
        (vec!["l[+]", "5", "l[+]", "6", "--first"], "--first is for one PATH"),
        (
            vec!["l[+]", "5", "--first", "--before", "l[0]"],
            "use --first or --before, not both",
        ),
    ] {
        stops("a.yml", text, &[&["set"], &arguments[..]].concat(), &[message]);
    }
    let (ran, after) = change(
        "a.toml",
        "[a]\nx = 1\n\n[b]\ny = 1\n",
        &["set", "t", "1", "--after", "a"],
    );
    ran.says(2, &["a key would be a part of the table above it"]);
    assert_eq!(after, "[a]\nx = 1\n\n[b]\ny = 1\n");
    // an anchor has to stand in front of its alias
    let anchors = "a: &x 1\nb: 2\n";
    stops(
        "a.yml",
        anchors,
        &["set", "c", "*x", "--yaml", "--first"],
        &["c cannot be put there"],
    );
    becomes(
        "a.yml",
        anchors,
        &["set", "c", "*x", "--yaml", "--before", "b"],
        "a: &x 1\nc: *x\nb: 2\n",
    );
}

#[test]
fn the_list_of_changes_names_the_new_number() {
    let place = Workplace::new(&[("a.yml", "l: [1, 2]\n")]);
    let ran = place.run(&["set", "a.yml", "l[+]", "0", "--first", "--format", "json", "--dry-run"]);
    assert!(ran.output.contains("\"path\": \"l[0]\""), "{}", ran.output);
}

#[test]
fn create_adds_an_item_with_its_name() {
    let end = |more: &str| SHOP.replace("image: b:1\n", &format!("image: b:1\n{more}"));
    becomes(
        "s.yml",
        SHOP,
        &[
            "set",
            "containers[name=new].image",
            "c:1",
            "containers[name=new].env.A",
            "1",
            "--create",
        ],
        &end("  - name: new\n    image: c:1\n    env:\n      A: 1\n"),
    );
    becomes(
        "s.yml",
        SHOP,
        &["set", "containers[name=log].image", "c:1", "--create"],
        &SHOP.replace("b:1", "c:1"),
    );
    becomes(
        "s.yml",
        SHOP,
        &[
            "set",
            "containers[name=new].image",
            "c:1",
            "--create",
            "--before",
            "containers[name=log]",
        ],
        &SHOP.replace("  - name: log\n", "  - name: new\n    image: c:1\n  - name: log\n"),
    );
    // a name that looks like a number is a text beside other texts, and a number beside numbers
    becomes(
        "s.yml",
        SHOP,
        &["set", "containers[name=5].x", "1", "--create"],
        &end("  - name: \"5\"\n    x: 1\n"),
    );
    becomes(
        "p.yml",
        "l:\n  - id: 1\n",
        &["set", "l[id=2].x", "1", "--create"],
        "l:\n  - id: 1\n  - id: 2\n    x: 1\n",
    );
    becomes(
        "p.yml",
        "a: 1\n",
        &["set", "l[name=x].port", "1", "--create"],
        "a: 1\nl:\n  - name: x\n    port: 1\n",
    );
    becomes(
        "b.toml",
        "[[bin]]\nname = \"a\"\npath = \"a.rs\"\n",
        &["set", "bin[name=b].path", "b.rs", "--create"],
        "[[bin]]\nname = \"a\"\npath = \"a.rs\"\n\n[[bin]]\nname = \"b\"\npath = \"b.rs\"\n",
    );
    becomes(
        "c.json",
        "{\"l\": [{\"name\": \"a\"}]}\n",
        &["set", "l[name=b].x", "1", "--create"],
        "{\"l\": [{\"name\": \"a\"}, {\"name\": \"b\", \"x\": 1}]}\n",
    );
    stops(
        "s.yml",
        SHOP,
        &["set", "containers[name=new].image", "x"],
        &["the items have the name \"web\", \"log\"", "--create adds it"],
    );
    stops(
        "s.yml",
        SHOP,
        &["set", "containers[name=new]", "{image: x}", "--create"],
        &["needs the key name with this value"],
    );
    // in a folder, a container of this name is not added to every object without one
    let other = "kind: D\nc: [{name: log}]\n";
    let place = Workplace::new(&[("k/a.yml", "kind: D\nc: [{name: web}]\n"), ("k/b.yml", other)]);
    let set = ["set", "k", "c[name=web].tty", "true", "--create", "--where", "kind=D"];
    place.run(&set).says(0, &["1 value in 1 file changed", "k/b.yml"]);
    assert_eq!(place.read("k/b.yml"), other);
    // --if-missing takes all of the new item
    let whole = [
        "set",
        "containers[name=new]",
        "{name: new, image: c}",
        "--create",
        "--if-missing",
    ];
    becomes("s.yml", SHOP, &whole, &end("  - {name: new, image: c}\n"));
    // a list of texts gets no map
    stops(
        "p.yml",
        "l: [a, b]\n",
        &["set", "l[name=c].x", "1", "--create"],
        &["there is nothing at l[name=c]"],
    );
}

#[test]
fn the_list_of_changes_names_new_items() {
    let text = "s:\n  a: {l: [{name: q}]}\n  c: {}\n";
    let (ran, _) = change("a.yml", text, &["set", "s[*].l[name=b].v", "1", "--create"]);
    for place in ["s.a.l[1].name", "s.c.l[0].name", "s.a.l[1].v", "s.c.l[0].v"] {
        assert!(ran.messages.contains(place), "{}", ran.messages);
    }
}

#[test]
fn override_gives_a_map_its_own_value() {
    let own = |line: &str| SHOP.replace("\"443\"]\n", &format!("\"443\"]\n    {line}\n"));
    let restart = ["set", "services.web.restart", "unless-stopped"];
    stops(
        "s.yml",
        SHOP,
        &restart,
        &[
            "comes from the alias on line 7",
            "services.web.restart unless-stopped --override writes it into the map itself",
        ],
    );
    becomes(
        "s.yml",
        SHOP,
        &[&restart[..], &["--override"]].concat(),
        &own("restart: unless-stopped"),
    );
    // the old value is a text, so the new one is too
    becomes(
        "s.yml",
        SHOP,
        &["set", "services.web.restart", "no", "--override"],
        &own("restart: \"no\""),
    );
    // the map deploy comes from there too, so a key in it would hide the others
    for path in ["services.web.deploy.n", "services.db.restart"] {
        stops(
            "s.yml",
            SHOP,
            &["set", path, "5", "--override"],
            &["comes from the alias"],
        );
    }
    let two = "b: &b {r: 1}\ns:\n  w: {<<: *b}\n  v: {<<: *b, r: 2}\n";
    becomes(
        "t.yml",
        two,
        &["set", "s[*].r", "5", "--override"],
        "b: &b {r: 1}\ns:\n  w: {<<: *b, r: 5}\n  v: {<<: *b, r: 5}\n",
    );
    // the anchor of the old value stays only there, and its type goes with the new one
    for (old, new, written) in [
        ("&r \"no\"", "always", "\"always\""),
        ("&r 'no'", "a: b", "'a: b'"),
        ("&r 1", "2", "2"),
        ("&r !t x", "y", "!t y"),
        ("!t &r x", "y", "!t y"),
        ("&r x", "&q y", "\"&q y\""),
        ("&r 1", "&q 2", "&q 2"),
        ("&r {n: 1}", "[1]", "[1]"),
    ] {
        let text = format!("b: &b\n  r: {old}\nc:\n  <<: *b\nd: *r\n");
        let own = text.replace("<<: *b\n", &format!("<<: *b\n  r: {written}\n"));
        becomes("t.yml", &text, &["set", "c.r", new, "--override"], &own);
    }
}

#[test]
fn check_writes_nothing_and_says_if_something_would_change() {
    let place = Workplace::new(&[
        ("a.yml", "b: 1\na: secret\n"),
        ("k/a.yml", "v: 1\n"),
        ("k/b.yml", "v: 2\n"),
        (
            "p.json",
            "[{\"op\": \"replace\", \"path\": \"/a\", \"value\": \"secret\"}]",
        ),
        ("q.json", "[{\"op\": \"remove\", \"path\": \"/a\"}]"),
        ("t.json", "[{\"op\": \"test\", \"path\": \"/a\", \"value\": 1}]"),
    ]);
    let before = place.all();
    for (code, arguments) in [
        (1, vec!["set", "a.yml", "b", "2"]),
        (0, vec!["set", "a.yml", "b", "1"]),
        (1, vec!["delete", "a.yml", "b"]),
        (2, vec!["delete", "a.yml", "c"]),
        (0, vec!["delete", "a.yml", "c", "--if-exists"]),
        (1, vec!["rename", "a.yml", "b", "c"]),
        (1, vec!["move", "a.yml", "b", "c"]),
        (1, vec!["sort", "a.yml", ""]),
        (0, vec!["sort", "k/a.yml", ""]),
        (1, vec!["patch", "a.yml", "q.json"]),
        (0, vec!["patch", "a.yml", "p.json"]),
        (1, vec!["patch", "a.yml", "t.json"]),
        (1, vec!["set", "k", "v", "1"]),
        (0, vec!["set", "k", "v", "2", "--where", "v=2"]),
        (1, vec!["set", "a.yml", "b", "2", "--dry-run"]),
        (1, vec!["set", "a.yml", "a", "x", "--format", "json"]),
    ] {
        let ran = place.run(&[&arguments[..], &["--check"]].concat());
        assert_eq!(ran.code, code, "{arguments:?}: {}", ran.messages);
        let has_values = arguments.contains(&"--dry-run");
        assert!(
            has_values || !format!("{}{}", ran.output, ran.messages).contains("secret"),
            "{arguments:?}"
        );
        assert!(
            ran.output.is_empty() || arguments.len() > 4,
            "{arguments:?}: {}",
            ran.output
        );
    }
    let piped = place.run_with("b: 1\n", &["set", "-", "b", "2", "--check"]);
    piped.expect(1, "", &["would change"]);
    assert_eq!(place.all(), before);
}

#[test]
fn several_files_come_from_a_choice_or_a_list() {
    let place = Workplace::new(&[
        ("k/a.yml", "v: 1\n"),
        ("k/b/c.yml", "v: 1\n"),
        ("k/d.toml", "v = 1\n"),
        ("k/e.yml", "v: 1\n"),
        ("list.txt", "k/b/c.yml\r\n\nk/a.yml\nk/b/../a.yml\n./k/a.yml\n"),
        ("wrong.txt", "k/a.yml\nk/gone.yml\n"),
        ("broken.txt", "k/a.yml\nlist.yml\n"),
        ("list.yml", "a: [1\n"),
        ("x/{p,q}/r.yml", "v: 8\n"),
    ]);
    let get = |arguments: &[&str]| place.run(&[&["get"], arguments].concat());
    get(&["k/{a,b/c}.yml", "v"]).expect(0, "1\n1\n", &[]);
    get(&["k/{a.yml,d.toml}", "v", "--path"]).expect(0, "k/a.yml:1\tv\nk/d.toml:1\tv\n", &[]);
    get(&["k/{a,gone}.yml", "v"]).says(2, &["there is no file k/gone.yml"]);
    get(&["{k,none}/*.yml", "v"]).expect(0, "1\n1\n", &[]);
    get(&["{none,no}/*.yml", "v"]).expect(2, "", &["no file matches the pattern {none,no}/*.yml"]);
    // a folder that has this name wins, as before
    get(&["x/{p,q}/*.yml", "v"]).expect(0, "8\n", &[]);
    get(&["--files-from", "list.txt", "v", "--path"]).expect(0, "k/b/c.yml:1\tv\nk/a.yml:1\tv\n", &[]);
    place
        .run(&["set", "k/{a,b/c}.yml", "v", "2"])
        .says(0, &["2 values in 2 files changed"]);
    assert_eq!(
        (place.read("k/a.yml"), place.read("k/e.yml")),
        ("v: 2\n".into(), "v: 1\n".into())
    );
    place
        .run(&["set", "--files-from", "list.txt", "v", "3"])
        .says(0, &["2 values in 2 files changed"]);
    place
        .run_with("k/e.yml\0k/d.toml\0", &["set", "v", "3", "--files-from=-"])
        .says(0, &["2 values in 2 files changed"]);
    let all = ["k/a.yml", "k/b/c.yml", "k/e.yml", "k/d.toml"].map(|name| place.read(name));
    assert_eq!(all, ["v: 3\n", "v: 3\n", "v: 3\n", "v = 3\n"]);
    // all or none
    for list in ["wrong.txt", "broken.txt"] {
        place.run(&["set", "--files-from", list, "v", "4"]).says(2, &[]);
        assert_eq!(place.read("k/a.yml"), "v: 3\n");
    }
    for (input, message) in [("", "is empty"), ("-\n", "standard input is no file")] {
        place
            .run_with(input, &["set", "--files-from", "-", "v", "4"])
            .expect(2, "", &[message]);
    }
    place
        .run_with("k/a.yml\n", &["set", "--files-from", "-", "v", "--stdin"])
        .expect(2, "", &["standard input can be the file or the value, not both"]);
    let twice = ["get", "--files-from", "list.txt", "--files-from", "list.txt", "v"];
    place.run(&twice).expect(2, "", &["only one list"]);
    place
        .run(&["get", "v", "--files-from"])
        .expect(2, "", &["flag needs an argument: --files-from"]);
}

#[test]
fn a_list_of_files_hides_the_values_of_one_with_passwords() {
    let place = Workplace::new(&[(".env", "A=1\n"), ("list.txt", ".env\n")]);
    let ran = place.run(&["set", "--files-from", "list.txt", "B", "hunter2"]);
    assert_ne!(ran.code, 0);
    assert!(!ran.messages.contains("hunter2"), "{}", ran.messages);
}

#[test]
fn sort_goes_as_deep_as_asked() {
    let text = "b:\n  d: 1\n  c: {z: 1, y: 2}\na:\n  - {n: 1, m: 2}\n  - 3\n";
    let sorted = "a:\n  - {m: 2, n: 1}\n  - 3\nb:\n  c: {y: 2, z: 1}\n  d: 1\n";
    becomes("a.yml", text, &["sort", "", "--deep"], sorted);
    becomes(
        "a.yml",
        text,
        &["sort", "a", "--deep"],
        &text.replace("{n: 1, m: 2}", "{m: 2, n: 1}"),
    );
    becomes(
        "a.yml",
        text,
        &["sort", "[**].c", "--deep"],
        &text.replace("{z: 1, y: 2}", "{y: 2, z: 1}"),
    );
    becomes(
        "a.json",
        "{\"b\": {\"d\": 1, \"c\": 2}, \"a\": 1}\n",
        &["sort", "", "--deep"],
        "{\"a\": 1, \"b\": {\"c\": 2, \"d\": 1}}\n",
    );
    becomes(
        "a.toml",
        "b = 1\na = {d = 1, c = 2}\n\n[t]\nz = 1\ny = 2\n",
        &["sort", "", "--deep"],
        "a = {c = 2, d = 1}\nb = 1\n\n[t]\ny = 2\nz = 1\n",
    );
    stops(
        "a.yml",
        text,
        &["sort", "", "--deep", "--values"],
        &["use --deep or --values"],
    );
}

#[test]
fn standard_input_can_be_yaml() {
    let place = Workplace::new(&[("a.yml", "a: x\nb: 1\n")]);
    let set = |arguments: &[&str]| {
        place.run_with(
            "c: 1\nd: [2]\n",
            &[&["set", "a.yml", "a", "--stdin"], arguments].concat(),
        )
    };
    set(&["--yaml"]).says(0, &[]);
    assert_eq!(place.read("a.yml"), "a:\n  c: 1\n  d: [2]\nb: 1\n");
    // also in place of the map, because nobody takes a map for a password
    set(&["--yaml"]).says(0, &[]);
    place.write("a.yml", "a: x\nb: 1\n");
    set(&[]).says(0, &["could also be a map or a list, --yaml reads it as one"]);
    assert_eq!(place.read("a.yml"), "a: |-\n  c: 1\n  d: [2]\nb: 1\n");
    place.write(".env", "A=1\n");
    let env = place.run_with("c: 1\n", &["set", ".env", "A", "--stdin"]);
    assert!(!env.messages.contains("--yaml"), "{}", env.messages);
    let quiet = place.run_with("hunter: 2", &["set", "a.yml", "b", "--stdin", "--text"]);
    assert!(!quiet.messages.contains("--yaml reads"), "{}", quiet.messages);
}
