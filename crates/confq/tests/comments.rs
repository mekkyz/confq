//! `confq comment` and `confq set --comment` as somebody types them.

#[cfg(test)]
mod workplace;

use workplace::Workplace;

const SHOP: &str = "\
# the shop
services:
  web:
    image: nginx:1.27   # the page
    # password: hunter2
    ports: [\"8080:80\"]
  db:
    image: postgres:17
name: shop
";

const OBJECTS: &str = "\
kind: Deployment
spec:
  replicas: 3
---
kind: Service
spec:
  replicas: 1
";

const HIDDEN: &str = "this comment is not shown, because it could be an old value or a password";

fn place() -> Workplace {
    Workplace::new(&[
        ("shop.yml", SHOP),
        ("k8s/a.yml", OBJECTS),
        ("k8s/b.yml", "kind: Deployment\nspec:\n  replicas: 3   # x\n"),
        (
            "k8s/c.yml",
            "a: {{ .b }}\n{{- if .c }}\nspec:\n  replicas: 1\n{{- end }}\n",
        ),
        ("package.json", "{\n  \"a\": 1\n}\n"),
        ("tsconfig.json", "{\n  \"a\": 1\n}\n"),
        (".env", "A=1\nB=2\n"),
        ("page.md", "---\ntitle: a\n---\n\n# title: b\n"),
    ])
}

#[test]
fn without_a_text_the_comments_are_printed() {
    let place = place();
    place
        .run(&["comment", "shop.yml", "services.web.image"])
        .expect(0, "# the page\n", &[]);
    place.run(&["comment", "shop.yml:4"]).expect(0, "# the page\n", &[]);
    let hidden = format!("shop.yml: line 5: {HIDDEN}");
    place
        .run(&["comment", "shop.yml", "services.web.ports"])
        .expect(0, "", &[&hidden]);
    place
        .run(&["comment", "shop.yml", "name"])
        .expect(0, "", &["shop.yml: name has no comment"]);
    place
        .run(&["comment", "shop.yml", "services[*].image"])
        .expect(0, "services.web.image\t# the page\n", &[]);
    let json = "[\n  {\"file\": \"shop.yml\", \"document\": null, \"path\": \"services.web.ports\", \"line\": 6, \
                \"comments\": [{\"line\": 5, \"text\": null}]}\n]\n";
    place
        .run(&["comment", "shop.yml", "services.web.ports", "--format", "json"])
        .expect(0, json, &[]);
    assert_eq!(place.read("shop.yml"), SHOP);
}

#[test]
fn a_text_is_written_beside_or_above() {
    let place = place();
    let web = ["comment", "shop.yml", "services.web.image"];
    place
        .run(&[&web[..], &["pinned"]].concat())
        .says(0, &["1 line changed"]);
    assert_eq!(place.read("shop.yml"), SHOP.replace("# the page", "# pinned"));
    place
        .run(&[&web[..], &["pinned"]].concat())
        .says(0, &["stays as it is"]);
    place
        .run(&[&web[..], &["one\ntwo\n", "--above"]].concat())
        .says(0, &["2 lines added"]);
    let both = SHOP.replace(
        "    image: nginx:1.27   # the page",
        "    # one\n    # two\n    image: nginx:1.27   # pinned",
    );
    assert_eq!(place.read("shop.yml"), both);
    place.run(&[&web[..], &["--delete"]].concat()).says(0, &[]);
    place.run(&[&web[..], &["--delete", "--above"]].concat()).says(0, &[]);
    assert_eq!(place.read("shop.yml"), SHOP.replace("   # the page", ""));
}

#[test]
fn a_comment_that_says_more_is_not_replaced() {
    let place = place();
    let ports = ["comment", "shop.yml", "services.web.ports", "x", "--above"];
    place.run(&ports).says(
        2,
        &[
            "looks like a switched-off entry",
            "--above --add keeps it",
            "--above --delete removes it",
        ],
    );
    place
        .run(&["comment", "shop.yml", "services", "x", "--above"])
        .says(2, &["can be about the whole file"]);
    assert_eq!(place.read("shop.yml"), SHOP);
    place
        .run(&["comment", "shop.yml", "services.web.ports", "x", "--add"])
        .says(0, &["1 line added"]);
    assert_eq!(place.read("shop.yml"), SHOP.replace("    ports", "    # x\n    ports"));
}

#[test]
fn a_place_without_room_is_refused_with_the_way_out() {
    let place = place();
    for (file, path, messages) in [
        (
            ".env",
            "B",
            &[
                "take a comment beside a value of a .env file",
                "confq comment .env B x --above puts it",
            ][..],
        ),
        (
            "package.json",
            "a",
            &["this is JSON without comments, and most programs refuse"][..],
        ),
        (
            "shop.yml",
            "services.web.ports[0]",
            &["something else follows on the same line"][..],
        ),
        ("shop.yml", "", &["this is the whole document"][..]),
        ("shop.yml", "nam", &["did you mean confq comment shop.yml name x"][..]),
    ] {
        let before = place.read(file);
        place.run(&["comment", file, path, "x"]).says(2, messages);
        assert_eq!(place.read(file), before);
    }
    place.run(&["comment", "tsconfig.json", "a", "x"]).says(0, &[]);
    assert_eq!(place.read("tsconfig.json"), "{\n  \"a\": 1 // x\n}\n");
    place.run(&["comment", ".env", "B", "x", "--above"]).says(0, &[]);
    assert_eq!(place.read(".env"), "A=1\n# x\nB=2\n");
    place.run(&["comment", "page.md", "title", "x"]).says(0, &[]);
    assert_eq!(place.read("page.md"), "---\ntitle: a # x\n---\n\n# title: b\n");
}

#[test]
fn wrong_use_is_named() {
    let place = place();
    for (words, message) in [
        (&["shop.yml"][..], "PATH is missing"),
        (&["shop.yml", "name", "a", "b"], "\"b\" is one argument too many"),
        (
            &["shop.yml", "name", "a\nb"],
            "a comment beside a value has only one line",
        ),
        (&["shop.yml", "name", "# a"], "comes without its sign"),
        (&["shop.yml", "name", ""], "the text of the comment is empty"),
        (&["shop.yml", "name", "--above"], "TEXT is missing for --above"),
        (&["shop.yml", "name", "-n"], "TEXT is missing for --dry-run"),
        (&["shop.yml", "name", "a", "--off"], "--off takes no text"),
        (&["shop.yml", "name", "--off", "--on"], "use --off or --on, not both"),
        (
            &["shop.yml", "name", "--off", "--above"],
            "use --off or --above, not both",
        ),
        (
            &["shop.yml", "name", "a", "--above", "--beside"],
            "use --above or --beside, not both",
        ),
        (&["shop.yml", "[**].image", "--on"], "--on needs the key or the number"),
        (
            &["shop.yml:4", "--on", "--where", "name"],
            "FILE:LINE is one comment already",
        ),
        (
            &["shop.yml", "name", "a", "--format", "xml"],
            "--format is text or json",
        ),
    ] {
        place.run(&[&["comment"], words].concat()).says(2, &[message]);
    }
    assert_eq!(place.read("shop.yml"), SHOP);
}

#[test]
fn many_files_change_or_none() {
    let place = place();
    let call = [
        "comment",
        "k8s",
        "spec.replicas",
        "never less than 3",
        "--where",
        "kind=Deployment",
    ];
    let list = "k8s/a.yml:3  spec.replicas  new comment: # never less than 3\nk8s/b.yml:3  spec.replicas  ... -> # never less than 3\n";
    let ran = place.run(&[&call[..], &["-n"]].concat());
    ran.says(
        0,
        &[
            "2 comments in 2 files would change",
            "k8s/c.yml is a template and is left out",
        ],
    );
    assert_eq!(ran.output, list);
    place
        .run(&[&call[..], &["--check"]].concat())
        .says(1, &["2 comments in 2 files would change"]);
    assert_eq!(place.read("k8s/a.yml"), OBJECTS);
    place.run(&call).says(0, &["2 comments in 2 files changed"]);
    let after = OBJECTS.replace("replicas: 3", "replicas: 3 # never less than 3");
    assert_eq!(place.read("k8s/a.yml"), after);
    assert_eq!(
        place.read("k8s/b.yml"),
        "kind: Deployment\nspec:\n  replicas: 3   # never less than 3\n"
    );
    place.run(&call).says(0, &["2 are so already"]);
    // one file without room stops all of them
    place.write("k8s/d.yml", "kind: Deployment\nspec: {replicas: 3, a: 1}\n");
    let other = ["comment", "k8s", "spec.replicas", "other", "--where", "kind=Deployment"];
    place.run(&other).says(2, &["k8s/d.yml", "nothing was written"]);
    assert_eq!(place.read("k8s/a.yml"), after);
}

#[test]
fn json_names_each_change() {
    let place = place();
    let ran = place.run(&[
        "comment",
        "shop.yml",
        "services[*].image",
        "new",
        "--format",
        "json",
        "-n",
    ]);
    let output = "{\n  \"written\": false,\n  \"changes\": [\n    {\"file\": \"shop.yml\", \"document\": null, \"path\": \
                  \"services.web.image\", \"change\": \"comment\", \"old_comment\": \"# the page\", \"new_comment\": \"# new\", \
                  \"old_line\": 4, \"new_line\": 4},\n    {\"file\": \"shop.yml\", \"document\": null, \"path\": \
                  \"services.db.image\", \"change\": \"comment\", \"new_comment\": \"# new\", \"old_line\": 8, \"new_line\": 8}\n  \
                  ],\n  \"skipped\": []\n}\n";
    assert_eq!((ran.code, ran.output.as_str()), (0, output));
    let ran = place.run(&["comment", "shop.yml", "services.db", "--off", "--format", "json"]);
    assert!(
        ran.output.contains("\"change\": \"off\", \"old_line\": 7"),
        "{}",
        ran.output
    );
    let ran = place.run(&["comment", "shop.yml", "services.db", "--on", "--format", "json"]);
    assert!(
        ran.output.contains("\"change\": \"on\", \"new_line\": 7"),
        "{}",
        ran.output
    );
    assert_eq!(place.read("shop.yml"), SHOP);
}

#[test]
fn an_entry_goes_off_and_on() {
    let place = place();
    let off = SHOP.replace("  db:\n    image: postgres:17", "  # db:\n  #   image: postgres:17");
    place
        .run(&["comment", "shop.yml", "services.db", "--off"])
        .says(0, &["2 lines changed"]);
    assert_eq!(place.read("shop.yml"), off);
    place
        .run(&["comment", "shop.yml", "services.db", "--on"])
        .says(0, &["2 lines changed"]);
    assert_eq!(place.read("shop.yml"), SHOP);
    place
        .run(&["comment", "shop.yml", "services.db", "--on"])
        .says(0, &["it is on already"]);
    place
        .run(&["comment", "shop.yml", "services.dx", "--on"])
        .says(2, &["no comment here has a switched-off services.dx"]);
    place
        .run(&["comment", "shop.yml", "services[*].image", "--off"])
        .says(0, &["services.db.image   switched off"]);
    place
        .run(&["comment", "shop.yml", "services[*].image", "--on"])
        .says(0, &["services.db.image   switched on"]);
    assert_eq!(place.read("shop.yml"), SHOP);
}

#[test]
fn a_line_chooses_one_of_two_switched_off_entries() {
    let place = place();
    place.write("two.yml", "x:\n  # a: 1\n  # a: 2\n  b: 1\n");
    let tip = "confq comment two.yml:2 --on takes the one on line 2";
    place
        .run(&["comment", "two.yml", "x.a", "--on"])
        .says(2, &["on the lines 2 and 3", tip]);
    place
        .run(&["comment", "two.yml:3", "--on"])
        .says(0, &["two.yml:3  x.a  switched on"]);
    assert_eq!(place.read("two.yml"), "x:\n  # a: 1\n  a: 2\n  b: 1\n");
    let tip = "confq comment two.yml x.a --off is the first step";
    place
        .run(&["comment", "two.yml", "x.a", "--on"])
        .says(2, &["x.a is there already on line 3", tip]);
}

#[test]
fn the_only_document_with_the_comment_is_meant() {
    let place = place();
    let off = OBJECTS.replace("spec:\n  replicas: 3", "spec: {}\n  # replicas: 3");
    place.write("two.yml", &off);
    place.run(&["comment", "two.yml", "spec.replicas", "--on"]).says(0, &[]);
    assert_eq!(place.read("two.yml"), OBJECTS);
    let both = OBJECTS.replace("  replicas", "  a: 1\n  # replicas");
    place.write("two.yml", &both);
    place
        .run(&["comment", "two.yml", "spec.replicas", "--on"])
        .says(2, &["choose one with --document"]);
    place
        .run(&["comment", "two.yml", "spec.replicas", "--on", "--all-documents"])
        .says(0, &[]);
    assert_eq!(
        place.read("two.yml"),
        OBJECTS.replace("  replicas", "  a: 1\n  replicas")
    );
}

#[test]
fn a_file_of_only_comments_gets_its_entry_back() {
    let place = place();
    for (name, text, path) in [
        ("only.yml", "# a: 1\n", "a"),
        ("only.toml", "# [a.b]\n# c = 1\n", "a.b"),
        ("only.env", "# A=1\n", "A"),
        ("only.ini", "; [s]\n; a = 1\n", "s"),
    ] {
        place.write(name, text);
        place.run(&["comment", name, path, "--on"]).says(0, &[]);
        assert_eq!(place.read(name), text.replace("# ", "").replace("; ", ""));
    }
}

#[test]
fn set_writes_a_value_with_its_comment() {
    let place = place();
    let text = "steps:\n- uses: a/b@v4  # v4\n- uses: c/d@v1\n";
    place.write("w.yml", text);
    let ran = place.run(&["set", "w.yml", "steps[0].uses", "a/b@11bd719", "--comment", "v4.2.2"]);
    ran.says(0, &["1 line changed"]);
    assert!(
        !ran.messages.contains("the comment behind the value stays"),
        "{}",
        ran.messages
    );
    assert_eq!(place.read("w.yml"), text.replace("v4  # v4", "11bd719  # v4.2.2"));
    place
        .run(&["set", "w.yml", "steps[+]", "{uses: e/f@v2}", "--comment", "v2"])
        .says(0, &[]);
    assert!(place.read("w.yml").ends_with("- {uses: e/f@v2}  # v2\n"));
    // the value alone is right already
    place
        .run(&["set", "w.yml", "steps[1].uses", "c/d@v1", "--comment", "v1"])
        .says(0, &[]);
    assert!(place.read("w.yml").contains("- uses: c/d@v1  # v1\n"));
    let ran = place.run(&[
        "set",
        "k8s",
        "spec.replicas",
        "3",
        "--comment",
        "y",
        "--where",
        "kind=Deployment",
        "-n",
    ]);
    let list = "k8s/a.yml:3  spec.replicas  comment changed\nk8s/b.yml:3  spec.replicas  comment changed\n";
    assert_eq!((ran.code, ran.output.as_str()), (0, list));
    // both or nothing
    place
        .run(&["set", ".env", "B", "3", "--comment", "x"])
        .says(2, &["as a part of the value"]);
    assert_eq!(place.read(".env"), "A=1\nB=2\n");
    for (words, message) in [
        (
            &["name", "a", "x", "b", "--comment", "c"][..],
            "--comment is for one PATH with its VALUE",
        ),
        (&["name", "a", "--comment", "a\nb"], "has only one line"),
        (
            &["name", "a:1", "--tag", "--comment", "a"],
            "use --comment or --tag, not both",
        ),
    ] {
        place.run(&[&["set", "shop.yml"], words].concat()).says(2, &[message]);
    }
    assert_eq!(place.read("shop.yml"), SHOP);
}

#[test]
fn a_pipe_gets_the_changed_text() {
    let place = place();
    let ran = place.run_with("a: 1\nb: 2\n", &["comment", "-", "a", "x"]);
    ran.expect(0, "a: 1 # x\nb: 2\n", &[]);
}

#[test]
fn a_key_that_a_merge_key_brings_is_named() {
    let place = place();
    place.write("m.yml", "x: &x {a: 1}\ny:\n  <<: *x\n  a: 2\n");
    place
        .run(&["comment", "m.yml", "y.a", "--off"])
        .says(0, &["y.a is still there, because << takes it from &x"]);
}
