//! A side for each place that both sides changed, by hand and in the middle of a merge.

use super::Place;

const BASE: &str = "web:\n  image: nginx:1\n  replicas: 1\n  # one\n  port: 80\n";
const OURS: &str = "web:\n  image: nginx:2 # tested\n  replicas: 3\n  # two\n  port: 80\n";
const THEIRS: &str = "web:\n  image: nginx:3\n  # three\n  port: 80\ndb:\n  image: postgres\n";
/// Ours, and theirs for the replicas.
const MIXED: &str = "web:\n  image: nginx:2 # tested\n  # two\n  port: 80\ndb:\n  image: postgres\n";
const LIST: &str = "web.image: line 2 of ours, line 2 of theirs\nweb.replicas: line 3 of ours, gone in theirs\nthe comment of web.port: line 5 of ours, line 4 of theirs\n";

/// git has stopped, and it knows nothing about confq.
fn stopped(name: &str) -> Place {
    let place = Place::with_branches(name, BASE, OURS, THEIRS);
    place.0.run(&["merge", "--uninstall"]).says(0, &[]);
    place.git(&["merge", "other"]).says(1, &[]);
    place
}

#[test]
fn the_open_places_are_named_and_one_call_finishes_the_file() {
    let place = stopped("k8s/web.yml");
    let left = place.0.read("k8s/web.yml");
    let run = |more: &[&str]| place.0.run(&[&["merge", "k8s/web.yml"], more].concat());
    let told = "k8s/web.yml: both sides changed 3 places in different ways, choose with --ours PATH and --theirs PATH in one call\n";
    run(&[]).expect(1, LIST, &[told]);
    let ran = run(&["--dry-run"]);
    ran.expect(1, &ran.output, &[told]);
    for lines in [
        "  ours      2 |   image: nginx:2 # tested\n  theirs    2 |   image: nginx:3\n",
        "gone in theirs\n  ours      3 |   replicas: 3\nthe comment",
        "  ours      4 |   # two\n  ours      5 |   port: 80\n  theirs    3 |   # three\n",
    ] {
        assert!(ran.output.contains(lines), "{lines} is not in {}", ran.output);
    }
    let rest = LIST.lines().nth(1).unwrap().to_string() + "\n";
    let told = "k8s/web.yml: 1 place without a side left, so nothing was written\n";
    run(&["--ours", "web.image", "--ours", "web.port"]).expect(1, &rest, &[told]);
    assert_eq!(place.0.read("k8s/web.yml"), left);

    // the nearest one counts
    let sides = ["--ours", "web", "--theirs", "web.replicas"];
    run(&[&sides[..], &["--dry-run"]].concat()).expect(0, MIXED, &["solved with your choice"]);
    run(&[&sides[..], &["-o", "new.yml"]].concat()).expect(0, "", &["created new.yml\n"]);
    assert_eq!(
        (place.0.read("k8s/web.yml"), place.0.read("new.yml")),
        (left, MIXED.into())
    );
    let ran = run(&sides);
    ran.expect(0, "", &[
        "k8s/web.yml: solved with your choice: web.image (ours), web.replicas (theirs), the comment of web.port (ours), \
         and all other changes are in the file: db (theirs)\n",
        "changed k8s/web.yml\n",
        "look at it, then: git add k8s/web.yml\n",
    ]);
    assert_eq!(place.0.read("k8s/web.yml"), MIXED);
    run(&[]).expect(0, "", &["no mark of a conflict is left in it", "git add k8s/web.yml"]);
    place.git(&["add", "k8s/web.yml"]).says(0, &[]);
    run(&[]).expect(2, "", &["git has no conflict in k8s/web.yml"]);
}

#[test]
fn what_somebody_has_repaired_stays() {
    let place = stopped("web.yml");
    let changed = place.0.read("web.yml").replace("  port: 80\n", "  port: 81\n");
    place.0.write("web.yml", &changed);
    let told = "web.yml is not as git left it, so confq does not write over your changes";
    let ran = place.0.run(&["merge", "web.yml", "--ours", ""]);
    ran.expect(2, "", &[told, "git checkout -m web.yml brings the conflict back"]);
    assert_eq!(place.0.read("web.yml"), changed);
    place.git(&["checkout", "-m", "web.yml"]).says(0, &[]);
    place
        .0
        .run(&["merge", "web.yml", "--ours", ""])
        .says(0, &["changed web.yml"]);
    assert_eq!(place.0.read("web.yml"), OURS.to_string() + "db:\n  image: postgres\n");
}

#[test]
fn a_program_gets_the_places_as_json() {
    let place = stopped("web.yml");
    let run = |more: &[&str]| place.0.run(&[&["merge", "web.yml", "--format", "json"], more].concat());
    let ran = run(&[]);
    ran.says(1, &[]);
    let second = "{\"file\": \"web.yml\", \"path\": \"web.replicas\", \"what\": \"value\", \"base\": {\"line\": 3, \"type\": \"int\"}, \
                  \"ours\": {\"line\": 3, \"type\": \"int\"}, \"theirs\": null, \"can_take_both\": false}";
    assert!(ran.output.contains(second), "{}", ran.output);
    assert!(
        ran.output.contains("\"path\": \"web.port\", \"what\": \"comment\""),
        "{}",
        ran.output
    );
    // a value could be a password
    for value in ["nginx", "80", "tested"] {
        assert!(
            !ran.output.contains(value) && !ran.messages.contains(value),
            "{}{}",
            ran.output,
            ran.messages
        );
    }
    let ran = run(&["-n"]);
    assert!(
        ran.output.contains("\"text\": \"  image: nginx:2 # tested\"}"),
        "{}",
        ran.output
    );
    let ran = run(&["--theirs", ""]);
    let changes = "  \"changes\": [\n    {\"place\": \"web.image\", \"by\": \"theirs\"},\n    {\"place\": \"web.replicas\", \"by\": \"theirs\"},\n    \
                   {\"place\": \"the comment of web.port\", \"by\": \"theirs\"},\n    {\"place\": \"db\", \"by\": \"theirs\"}\n  ]\n}\n";
    let expected = format!("{{\n  \"written\": true,\n  \"open\": [],\n  \"reason\": null,\n{changes}");
    ran.expect(0, &expected, &[]);
    assert_eq!(place.0.read("web.yml"), THEIRS);
}

#[test]
fn three_files_can_be_answered_too() {
    let place = Place::new(&[("base.yml", BASE), ("ours.yml", OURS), ("theirs.yml", THEIRS)]);
    let run = |more: &[&str]| {
        place
            .0
            .run(&[&["merge", "base.yml", "ours.yml", "theirs.yml"], more].concat())
    };
    let tip = "take ours there: confq merge base.yml ours.yml theirs.yml --ours web.image and a side for 2 places more";
    run(&[]).says(1, &["a conflict is left: both sides changed web.image", tip]);
    run(&["--ours", "", "--theirs", "web.replicas"]).expect(0, MIXED, &["solved with your choice"]);
    let ran = run(&["--ours", "web", "--format", "json", "-o", "new.yml"]);
    ran.says(0, &["created new.yml"]);
    assert!(ran.output.starts_with("{\n  \"written\": true,"), "{}", ran.output);
    run(&["--ours", "web", "-o", "more.yml", "-n"]).says(0, &[]);
    assert!(!place.0.path("more.yml").exists());
}

#[test]
fn a_choice_that_means_nothing_is_wrong_use() {
    let place = stopped("web.yml");
    let run = |more: &[&str]| place.0.run(&[&["merge", "web.yml"], more].concat());
    for (more, told) in [
        (&["--ours", "db"][..], "there is nothing to choose at db"),
        (
            &["--ours", "web", "--theirs", "web.prot"],
            "there is nothing to choose at web.prot",
        ),
        (&["--ours", "web", "--theirs", "web"], "web is there with two flags"),
        (
            &["--ours", "web", "-o", "web.yml"],
            "web.yml exists, so it stays as it is",
        ),
        (&["--format", "yaml"], "--format is text or json"),
    ] {
        run(more).expect(2, "", &[told]);
    }
    place.0.run(&["merge", "-"]).expect(2, "", &["OURS is missing"]);
    place
        .0
        .write("a.tf", "<<<<<<< ours\na = 1\n=======\na = 2\n>>>>>>> theirs\n");
    place
        .0
        .run(&["merge", "a.tf"])
        .expect(2, "", &["this is HCL, and only"]);
    let place = Place::new(&[("a.yml", BASE)]);
    place
        .0
        .run(&["merge", "a.yml"])
        .expect(2, "", &["this folder is in no git repository"]);
}

#[test]
fn a_file_without_places_has_nothing_to_choose() {
    for (theirs, told) in [
        (
            "x: 3\ny: \"\n",
            "confq cannot name the open places of this file, so there is nothing to choose: theirs has a mistake in line 2",
        ),
        ("x: 1\ny: 1\n", "there is nothing to choose, because both sides"),
    ] {
        let place = Place::new(&[("base.yml", "x: 1\n"), ("ours.yml", "x: 2\n"), ("theirs.yml", theirs)]);
        let ran = place
            .0
            .run(&["merge", "base.yml", "ours.yml", "theirs.yml", "--ours", ""]);
        ran.expect(2, "", &[told]);
    }
}

/// A new neighbour of an entry that both sides took out has no side.
#[test]
fn a_conflict_that_no_side_solves_is_told_before_somebody_chooses() {
    let base = "a: 1\nb:\n  k: 1\nc: 1\n";
    let (ours, theirs) = ("a: 1\nx:\n  k: 1\nc: 2\n", "a: 1\ny:\n  k: 1\nc: 3\n");
    let place = Place::with_branches("f.yml", base, ours, theirs);
    let ran = place.git(&["merge", "other"]);
    ran.says(1, &[]);
    assert!(!ran.messages.contains("confq merge"), "{}", ran.messages);
    let told =
        "both sides changed 1 place in different ways, and more has to be repaired by hand: both sides changed b\n";
    place
        .0
        .run(&["merge", "f.yml"])
        .expect(1, "c: line 4 of ours, line 4 of theirs\n", &[told]);
    let ran = place.0.run(&["merge", "f.yml", "--ours", "c"]);
    ran.expect(1, "", &["f.yml: a conflict is left: both sides changed b\n"]);
}

/// Only ours fits: with theirs, the first key behind the dash would have to come back.
#[test]
fn nobody_is_warned_if_one_of_the_sides_is_enough() {
    let place = Place::new(&[
        ("base.yml", "- v: 1\n  name: x\n"),
        ("ours.yml", "- name: x\n"),
        ("theirs.yml", "- v: 2\n  name: x\n"),
    ]);
    let run = |more: &[&str]| {
        place
            .0
            .run(&[&["merge", "base.yml", "ours.yml", "theirs.yml"], more].concat())
    };
    assert!(run(&["--format", "json"]).output.contains("\"reason\": null"));
    run(&["--ours", ""]).expect(0, "- name: x\n", &["solved with your choice: [name=x].v (ours)"]);
    run(&["--theirs", ""]).says(
        1,
        &["a conflict is left: the first key of an item cannot be taken from one side"],
    );
}

#[test]
fn a_file_that_one_side_took_out_has_no_places() {
    let place = Place::with_branches("f.yml", BASE, OURS, THEIRS);
    place.git(&["rm", "-q", "f.yml"]).says(0, &[]);
    place.git(&["commit", "-q", "-m", "gone"]).says(0, &[]);
    place.git(&["merge", "other"]).says(1, &[]);
    place
        .0
        .run(&["merge", "f.yml"])
        .expect(2, "", &["f.yml is gone in ours"]);
}

#[test]
fn the_file_gets_the_line_breaks_that_git_writes() {
    let place = Place::with_branches("k8s/web.yml", BASE, OURS, THEIRS);
    place.0.run(&["merge", "--uninstall"]).says(0, &[]);
    place.0.write(".git/info/attributes", "/k8s/*.yml text eol=crlf\n");
    place.git(&["checkout", "-q", "other", "--", "."]).says(0, &[]);
    place.git(&["reset", "-q", "--hard"]).says(0, &[]);
    place.git(&["merge", "other"]).says(1, &[]);
    place
        .0
        .run(&["merge", "k8s/web.yml", "--ours", "web", "--theirs", "web.replicas"])
        .says(0, &["changed"]);
    assert_eq!(place.0.read("k8s/web.yml"), MIXED.replace('\n', "\r\n"));
}

#[test]
fn a_merge_of_git_names_the_command_for_this_folder() {
    let place = Place::with_branches("k8s/web.yml", BASE, OURS, THEIRS);
    for (folder, file) in [("k8s", "web.yml"), (".", "k8s/web.yml"), ("more", "../k8s/web.yml")] {
        place.0.write("more/a", "");
        let told = format!(
            "k8s/web.yml: both sides changed 3 places in different ways, this names them: confq merge {file}\n"
        );
        place.git(&["-C", folder, "merge", "other"]).says(1, &[&told]);
        place.git(&["merge", "--abort"]).says(0, &[]);
    }
}

/// The log of a build server is often public.
#[test]
fn no_message_shows_a_value() {
    let block = "a: 1\nweb:\n  key: hunter1 # hunter1\n  # hunter1\n  port: hunter1\nlast: 1\n";
    let list = "- key: hunter1\n  a: 1\n- key: b\n  a: 1\n";
    let texts = "- hunter1\n- b\n";
    let json = "{\n  \"key\": \"hunter1\", // hunter1\n  \"list\": [\n    \"hunter1\"\n  ]\n}\n";
    let script = "run: |\n  login hunter1\n  make\n";
    let anchors = "a: &hunter1 hunter1\nb: *hunter1\n";
    let same = |text: &str| (text.replace("hunter1", "hunter2"), text.replace("hunter1", "hunter3"));
    let mut cases: Vec<(&str, &str, (String, String))> = vec![
        ("a.yml", block, same(block)),
        ("a.yml", list, same(list)),
        ("a.yml", texts, same(texts)),
        ("a.json", json, same(json)),
        ("a.yml", script, same(script)),
        (
            "a.toml",
            "[x]\nk = \"hunter1\" # hunter1\n",
            same("[x]\nk = \"hunter1\" # hunter1\n"),
        ),
        (
            "a.toml",
            "k = [\n  \"hunter1\",\n]\n",
            same("k = [\n  \"hunter1\",\n]\n"),
        ),
        (".env", "K=hunter1\n", same("K=hunter1\n")),
        ("a.ini", "[x]\nk = hunter1\n", same("[x]\nk = hunter1\n")),
        ("a.yml", anchors, same(anchors)),
        (
            "a.yml",
            "x: 1\n",
            (format!("x: 2\n{texts}"), "x: 3\nhunter2 hunter2\n".into()),
        ),
        ("a.yml", "x: 1\n", ("x: 2\nb: *hunter2\n".into(), "x: 3\n".into())),
        ("a.yml", "x: 1\n", ("x: 2\nb: \"hunter2\n".into(), "x: 3\n".into())),
        (
            "a.json",
            "{\"x\": \"hunter1\"}\n",
            ("{\"x\": \"hunter2\"}\n".into(), "{\"x\": hunter3}\n".into()),
        ),
        ("a.txt", "hunter1\n", ("hunter2\n".into(), "hunter3\n".into())),
        ("a.yml", "k: hunter1\n", ("- hunter2\n".into(), "hunter3\n".into())),
        (
            "a.yml",
            "k: {{ hunter1 }}\n",
            ("k: {{ hunter2 }}\n".into(), "k: {{ hunter3 }}\n".into()),
        ),
    ];
    cases.push((
        "a.yml",
        list,
        (list.replace("hunter1", "hunter2"), "- key: b\n  a: 1\n".into()),
    ));
    for (name, base, (ours, theirs)) in cases {
        let place = Place::with_branches(name, base, &ours, &theirs);
        place.0.run(&["merge", "--uninstall"]).says(0, &[]);
        place.git(&["merge", "other"]).says(1, &[]);
        let left = place.0.read(name);
        for more in [
            &[][..],
            &["--format", "json"],
            &["--ours", ""],
            &["--theirs", "", "--format", "json"],
        ] {
            place.0.write(name, &left);
            let ran = place.0.run(&[&["merge", name], more].concat());
            let said = ran.output + &ran.messages;
            assert!(!said.contains("hunt"), "{more:?} {ours}\n{said}");
        }
        // git calls it with three files, and here the result is what was asked for
        for (file, text) in [("base", base), ("ours", &ours), ("theirs", &theirs)] {
            place.0.write(&format!("{file}-{name}"), text);
        }
        let files = ["base", "ours", "theirs"].map(|file| format!("{file}-{name}"));
        let ran = place.0.run(&["merge", &files[0], &files[1], &files[2]]);
        assert!(!ran.messages.contains("hunt"), "{ours}\n{}", ran.messages);
    }
}

const LISTS: &str = "web:\n  ports:\n    - \"80\"\n  env: # all\n    - name: A\n      value: 1\n  tag: 1\n";

/// Ours and theirs add an item to each list, and theirs also changes the tag.
fn with_lists() -> Place {
    let with = |port: &str, name: &str| {
        let port = format!("    - \"80\"\n    - \"{port}\"\n");
        let name = format!("value: 1\n    - name: {name}\n");
        LISTS.replace("    - \"80\"\n", &port).replace("value: 1\n", &name)
    };
    Place::new(&[
        ("base.yml", LISTS),
        ("ours.yml", &with("81", "B")),
        ("theirs.yml", &with("82", "C").replace("tag: 1", "tag: 2")),
    ])
}

#[test]
fn a_list_can_take_the_new_items_of_both() {
    let place = with_lists();
    let run = |more: &[&str]| {
        place
            .0
            .run(&[&["merge", "base.yml", "ours.yml", "theirs.yml"], more].concat())
    };
    let merged = "web:\n  ports:\n    - \"80\"\n    - \"81\"\n    - \"82\"\n  env: # all\n    - name: A\n      value: 1\n    - name: B\n    - name: C\n  tag: 2\n";
    run(&["--both", ""]).expect(
        0,
        merged,
        &["solved with your choice: web.ports (both), web.env (both)"],
    );
    let json = run(&["--format", "json"]).output;
    assert_eq!(json.matches("\"can_take_both\": true").count(), 2, "{json}");
    let ours = merged.replace("    - \"82\"\n", "");
    let told = "with ours for the list web.ports, 1 item of theirs is not in the file: line 4";
    run(&["--both", "web", "--ours", "web.ports"]).expect(0, &ours, &[told]);
}

#[test]
fn both_sides_are_only_taken_if_nothing_else_changed_in_the_list() {
    for theirs in [
        // an old item is another one, or gone
        "l:\n  - a2\n  - b\n  - d\n",
        "l:\n  - b\n  - d\n",
        // the same name for two different items
        "l:\n  - a\n  - b\n  - name: c\n    v: 2\n",
        // the comment of the list
        "l: # x\n  - a\n  - b\n  - d\n",
    ] {
        let ours = "l:\n  - a\n  - b\n  - name: c\n    v: 1\n";
        let place = Place::new(&[
            ("base.yml", "l:\n  - a\n  - b\n"),
            ("ours.yml", ours),
            ("theirs.yml", theirs),
        ]);
        let ran = place
            .0
            .run(&["merge", "base.yml", "ours.yml", "theirs.yml", "--both", "l"]);
        ran.says(
            1,
            &["both sides can only be taken for a list where each one only added items"],
        );
    }
    let place = Place::new(&[("base.yml", "a: 1\n"), ("ours.yml", "a: 2\n"), ("theirs.yml", "a: 3\n")]);
    let ran = place
        .0
        .run(&["merge", "base.yml", "ours.yml", "theirs.yml", "--both", "a"]);
    ran.says(1, &["and a is not like that"]);
}

#[test]
fn a_choice_that_nobody_needs_is_no_mistake() {
    let base = "steps:\n  - uses: a@v1\n  - uses: b@v1\nz: 1\n";
    let place = Place::new(&[
        ("base.yml", base),
        ("ours.yml", &base.replace("a@v1", "a@v2")),
        ("theirs.yml", &base.replace("b@v1", "b@v2")),
    ]);
    let run = |path: &str| {
        place
            .0
            .run(&["merge", "base.yml", "ours.yml", "theirs.yml", "--ours", path])
    };
    let merged = base.replace("@v1", "@v2");
    let told = "nothing was to choose at steps, because the changes of both sides are in the file";
    run("steps").expect(0, &merged, &[told]);
    run("z").expect(2, "", &["there is nothing to choose at z"]);
}

/// An item can have another number in ours than in the base.
#[test]
fn an_item_is_shown_where_it_is_in_each_version() {
    let place = Place::new(&[
        ("base.yml", "steps:\n  - uses: a@v1\n  - run: make\n"),
        ("ours.yml", "steps:\n  - uses: new@v1\n  - uses: a@v2\n  - run: make\n"),
        ("theirs.yml", "steps:\n  - uses: a@v3\n  - run: make\n"),
    ]);
    let run = |more: &[&str]| {
        place
            .0
            .run(&[&["merge", "base.yml", "ours.yml", "theirs.yml"], more].concat())
    };
    let json = run(&["--format", "json"]).output;
    let lines = "\"base\": {\"line\": 2, \"type\": \"str\"}, \"ours\": {\"line\": 3, \"type\": \"str\"}, \"theirs\": {\"line\": 2, \"type\": \"str\"}";
    assert!(
        json.contains("\"path\": \"steps[0].uses\"") && json.contains(lines),
        "{json}"
    );
    let merged = "steps:\n  - uses: new@v1\n  - uses: a@v3\n  - run: make\n";
    run(&["--theirs", "steps[0]"]).expect(0, merged, &["steps[0].uses (theirs)"]);
}

#[test]
fn a_conflict_in_toml_is_solved_with_a_side() {
    let base = "[dependencies]\nserde = \"1.0\"\ntokio = \"1.0\"\n";
    let ours = "[dependencies]\nserde = \"1.1\" # tested\ntokio = \"1.0\"\n";
    let theirs = "[dependencies]\nserde = \"1.2\"\ntokio = \"1.3\"\n";
    let place = Place::with_branches("Cargo.toml", base, ours, theirs);
    place.git(&["merge", "other"]).says(1, &[]);
    let list = "dependencies.serde: line 2 of ours, line 2 of theirs\n";
    place
        .0
        .run(&["merge", "Cargo.toml"])
        .expect(1, list, &["both sides changed 1 place"]);
    let ran = place.0.run(&["merge", "Cargo.toml", "--theirs", "dependencies.serde"]);
    ran.expect(
        0,
        "",
        &["dependencies.serde (theirs), and all other changes are in the file: dependencies.tokio (theirs)"],
    );
    assert_eq!(place.0.read("Cargo.toml"), theirs);
}
