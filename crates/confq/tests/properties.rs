//! The commands that also know the `.properties` files of Java.

#[cfg(test)]
mod workplace;

use workplace::Workplace;

const SHOP: &str = "\
# the shop
server.port = 8080
server.host: shop.example

! where the files are
path=D\\:\\\\shop\\\\new
servers[0].name=a
greeting=Hello \\
    you
a\\ b=1
flag
url=http://${server.host}/${server.host.name}
";

fn place() -> Workplace {
    Workplace::new(&[
        ("shop.properties", SHOP),
        ("application.properties", "db.password=hunter1\ndb.user=shop\n"),
        ("twice.properties", "a=1\nb=2\n\\u0061=3\n"),
        ("nested.properties", "a:\n  b: 1\n"),
        ("broken.properties", "a=hunter2\\u12\n"),
        ("umlaut.properties", "a=größe\nb=x \n"),
    ])
}

#[test]
fn values_are_read_as_java_does_it() {
    let place = place();
    for (arguments, expected) in [
        (vec!["get", "shop.properties", "server.port"], "8080\n"),
        (vec!["get", "shop.properties", "\"server.port\""], "8080\n"),
        (vec!["get", "shop.properties", "servers[0].name"], "a\n"),
        (vec!["get", "shop.properties", "path"], "D:\\shop\\new\n"),
        (vec!["get", "shop.properties", "greeting"], "Hello you\n"),
        (vec!["get", "shop.properties", "a b"], "1\n"),
        (vec!["get", "shop.properties", "flag"], "\n"),
        (vec!["get", "shop.properties:9"], "Hello you\n"),
        (vec!["get", "twice.properties", "a"], "3\n"),
        (vec!["paths", "twice.properties"], "b\t2\na\t3\n"),
        (vec!["get", "nested.properties", "a.b"], "1\n"),
        (vec!["get", "application.properties", "db.password"], "hunter1\n"),
    ] {
        assert_eq!(place.run(&arguments).says(0, &[]).output, expected, "{arguments:?}");
    }
    place
        .run(&["get", "twice.properties:1"])
        .says(2, &["Java does not read a on line 1, because it is on line 3 too"]);
    place.run(&["get", "umlaut.properties", "a"]).says(
        0,
        &["programs that do not read the file as UTF-8 see other letters here"],
    );
    place
        .run(&["get", "umlaut.properties", "b"])
        .says(0, &["Java takes the blanks at the end of this value as a part of it"]);
}

#[test]
fn only_what_is_named_changes() {
    for (arguments, old, new) in [
        (vec!["set", "shop.properties", "server.port", "9090"], "8080", "9090"),
        (
            vec!["set", "shop.properties", "path", "D:\\new\\tab"],
            "D\\:\\\\shop\\\\new",
            "D:\\\\new\\\\tab",
        ),
        (
            vec!["set", "shop.properties", "greeting", " ä "],
            "Hello \\\n    you",
            "\\ \\u00E4\\u0020",
        ),
        (vec!["set", "shop.properties", "flag", "on"], "flag\n", "flag=on\n"),
        (vec!["set", "shop.properties", "a b", "2"], "b=1", "b=2"),
        (
            vec!["set", "shop.properties", "new key", "=1", "--create"],
            "name}\n",
            "name}\nnew\\ key=\\=1\n",
        ),
        (
            vec!["delete", "shop.properties", "greeting"],
            "greeting=Hello \\\n    you\n",
            "",
        ),
        (
            vec!["rename", "shop.properties", "server.port", "server.listen"],
            "server.port",
            "server.listen",
        ),
        (vec!["rename", "shop.properties", "flag", "a:b"], "flag", "a\\:b"),
        (vec!["set", "shop.properties", "path", "D:\\shop\\new"], "", ""),
    ] {
        let place = place();
        place.run(&arguments).says(0, &[]);
        assert_eq!(
            place.read("shop.properties"),
            SHOP.replacen(old, new, 1),
            "{arguments:?}"
        );
    }
}

#[test]
fn the_last_one_of_two_equal_keys_counts() {
    let place = place();
    place
        .run(&["set", "twice.properties", "a", "4"])
        .says(0, &["a is on line 1 too, and Java takes the last one"]);
    assert_eq!(place.read("twice.properties"), "a=1\nb=2\n\\u0061=4\n");
    let findings = &place.run(&["lint", "twice.properties"]).says(1, &[]).output.clone();
    let expected = "twice.properties:3:1: \\u0061 is there already on line 1, and Java takes the last one.";
    assert!(findings.starts_with(expected), "{findings}");
    place
        .run(&["delete", "twice.properties:1"])
        .says(0, &["1 line removed"]);
    assert_eq!(place.read("twice.properties"), "b=2\n\\u0061=4\n");
    place.write("twice.properties", "a=1\nb=2\na=3\n");
    place
        .run(&["delete", "twice.properties:1", "--format", "json"])
        .says(0, &[]);
    assert_eq!(place.read("twice.properties"), "b=2\na=3\n");
    place.write("twice.properties", "a=1\nb=2\na=3\n");
    // the one above it would count again
    place
        .run(&["delete", "twice.properties", "a"])
        .says(0, &["2 lines removed"]);
    assert_eq!(place.read("twice.properties"), "b=2\n");
}

#[test]
fn a_note_names_the_values_that_use_a_key() {
    let run = place().run(&["rename", "shop.properties", "server.host", "host"]);
    run.says(0, &["line 12", "still uses the old name"]);
    let run = place().run(&["rename", "shop.properties", "server.port", "port"]);
    assert!(!run.messages.contains("old name"), "{}", run.messages);
}

#[test]
fn no_message_shows_a_value_that_can_be_a_password() {
    let place = place();
    for arguments in [
        vec!["paths", "application.properties"],
        vec!["set", "application.properties", "db.password", "hunter3", "--dry-run"],
        vec!["set", "*.properties", "db.pasword", "hunter3", "--dry-run"],
        vec!["diff", "application.properties", "shop.properties"],
        vec!["get", "broken.properties", "a"],
        vec!["lint", "broken.properties"],
    ] {
        let run = place.run(&arguments);
        assert!(
            !format!("{}{}", run.output, run.messages).contains("hunter"),
            "{arguments:?}"
        );
    }
    let run = place.run_with("db.password=hunter1\n", &["paths", "-", "--language", "properties"]);
    assert_eq!(run.output, "\"db.password\"\n");
}

#[test]
fn what_java_cannot_read_and_what_confq_cannot_do_is_said() {
    let place = place();
    place
        .run(&["get", "broken.properties", "a"])
        .says(2, &["line 1", "a \\u has no four digits behind it"]);
    place.write("b.properties", "b.x=1\na=1 \\\n  2\na=3\n");
    place.run(&["sort", "b.properties", ""]).says(0, &[]);
    assert_eq!(place.read("b.properties"), "a=1 \\\n  2\na=3\nb.x=1\n");
    place
        .run(&["move", "shop.properties", "path", "x"])
        .says(2, &["this is a .properties file"]);
    place
        .run(&["set", "shop.properties", "server.port[+]", "1"])
        .says(2, &["a .properties file has only names"]);
}
