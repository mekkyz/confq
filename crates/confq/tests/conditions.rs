//! Conditions with other signs than `=`, and items that are counted from the end.
#![cfg(test)]

mod workplace;

use workplace::Workplace;

const SHOP: &str = "base: &base\n  restart: always\nservices:\n  web:\n    image: nginx:1.27\n    replicas: 3\n    \
                    ports: [80, 443]\n  db:\n    image: postgres:16\n    replicas: 1\n    ports: [5432]\n  \
                    job:\n    image: shop/job:2\n";

fn place() -> Workplace {
    Workplace::new(&[("shop.yml", SHOP)])
}

#[test]
fn numbers_and_patterns_choose_entries() {
    let place = place();
    let images = |conditions: &[&str]| {
        let ran = place.run(&[&["get", "shop.yml", "services[*].image"], conditions].concat());
        assert_eq!(ran.code, 0, "{conditions:?}: {}", ran.messages);
        let names = ran
            .output
            .lines()
            .map(|line| line.split(':').next().unwrap().to_string());
        names.collect::<Vec<_>>().join(" ")
    };
    for (conditions, expected) in [
        (vec!["--where", "services[*].replicas>1"], "nginx"),
        (vec!["--where", "services[*].replicas>=1"], "nginx postgres"),
        (vec!["--where", "services[*].replicas<3"], "postgres"),
        (vec!["--where", "services[*].replicas <= 3"], "nginx postgres"),
        (vec!["--without", "services[*].replicas>1"], "postgres shop/job"),
        // as with --without services[*].replicas=1, a missing key has another value too
        (vec!["--where", "services[*].replicas!=1"], "nginx shop/job"),
        (vec!["--without", "services[*].replicas=1"], "nginx shop/job"),
        (vec!["--without", "services[*].replicas!=1"], "postgres"),
        (vec!["--where", "services[*].image~=*:1*"], "nginx postgres"),
        (vec!["--without", "services[*].image~=shop/*"], "nginx postgres"),
        (
            vec!["--where", "services[*].replicas>2", "--or", "services[*].image~=shop/*"],
            "nginx shop/job",
        ),
        (
            vec![
                "--where",
                "services[*].replicas>2",
                "--or",
                "services[*].replicas=1",
                "--without",
                "services[*].ports[*]=443",
            ],
            "postgres",
        ),
        (
            vec!["--or=services.web.replicas=3", "--where=services[*].replicas=1"]
                .into_iter()
                .rev()
                .collect(),
            "nginx postgres shop/job",
        ),
    ] {
        assert_eq!(images(&conditions), expected, "{conditions:?}");
    }
    for (conditions, message) in [
        (vec!["--or", "a=1"], "--or needs a --where in front of it"),
        (vec!["--without", "a=1", "--or", "b=1"], "--or belongs to a --where"),
        (
            vec!["--where", "services[*].replicas>x"],
            "--where compares with > only numbers",
        ),
        (
            vec!["--where", "services[*].image != \"nginx:1.27\""],
            "--where 'services[*].image!=nginx:1.27'",
        ),
    ] {
        let ran = place.run(&[&["get", "shop.yml", "services[*].image"], &conditions[..]].concat());
        ran.expect(2, "", &[message]);
    }
    // a star behind = is a star, as before
    let ran = place.run(&[
        "get",
        "shop.yml",
        "services[*].image",
        "--where",
        "services[*].image=nginx:*",
    ]);
    ran.expect(0, "", &["did you mean", "--where 'services[*].image~=nginx:*'"]);
}

#[test]
fn the_same_signs_choose_documents_for_a_change() {
    let two = "kind: A\nspec: {n: 1}\n---\nkind: B\nspec: {n: 5}\n---\nkind: C\nspec: {n: 9}\n";
    for (conditions, expected) in [
        (
            vec!["--where", "spec.n>=5"],
            two.replace("n: 5", "n: 0").replace("n: 9", "n: 0"),
        ),
        (
            vec!["--where", "kind!=B"],
            two.replace("n: 1", "n: 0").replace("n: 9", "n: 0"),
        ),
        (
            vec!["--where", "kind=A", "--or", "kind=C"],
            two.replace("n: 1", "n: 0").replace("n: 9", "n: 0"),
        ),
        (
            vec!["--where", "kind~=*", "--where", "spec.n<2"],
            two.replace("n: 1", "n: 0"),
        ),
    ] {
        for file in ["f.yml", "."] {
            let place = Workplace::new(&[("f.yml", two)]);
            place
                .run(&[&["set", file, "spec.n", "0"], &conditions[..]].concat())
                .says(0, &[]);
            assert_eq!(place.read("f.yml"), expected, "{file} {conditions:?}");
        }
    }
    // a value that is nowhere is most likely a mistake
    let place = Workplace::new(&[("f.yml", two)]);
    place
        .run(&["set", "f.yml", "spec.n", "0", "--where", "kind!=D"])
        .says(2, &["nothing here has kind=D, so --where leaves out nothing"]);
    place
        .run(&["set", "f.yml", "spec.n", "0", "--where", "spec.n>9"])
        .says(2, &["no document has spec.n>9"]);
    assert_eq!(place.read("f.yml"), two);
    // and no message shows a value of .env
    place.write(".env", "PIN=1234\nA=1\n");
    let ran = place.run(&["set", ".env", "A", "2", "--where", "PIN<1000"]);
    ran.says(2, &["no document has PIN<<value>"]);
    assert!(!ran.messages.contains("1000"), "{}", ran.messages);
}

#[test]
fn the_last_item_is_minus_one_in_every_command() {
    let place = place();
    let last = "services.web.ports[-1]";
    place.run(&["get", "shop.yml", last]).expect(0, "443\n", &[]);
    place
        .run(&["get", "--path", "shop.yml", last])
        .expect(0, "services.web.ports[1]\n", &[]);
    place
        .run(&["paths", "shop.yml", last])
        .expect(0, "services.web.ports[1]\t443\n", &[]);
    place.run(&["why", "shop.yml", last]).says(0, &[]);
    place
        .run(&["get", "shop.yml", "services[*].ports[-1]"])
        .expect(0, "443\n5432\n", &[]);
    place.run(&["get", "shop.yml", "services.web.ports[-3]"]).expect(
        2,
        "",
        &["there is nothing at services.web.ports[-3]: the list has 2 items"],
    );
    place.run(&["set", "shop.yml", last, "8443"]).says(0, &[]);
    assert_eq!(place.read("shop.yml"), SHOP.replace("443", "8443"));
    place
        .run(&["delete", "shop.yml", "services[*].ports[-1]"])
        .says(0, &["services.web.ports[1]"]);
    let expected = SHOP.replace("[80, 443]", "[80]").replace("[5432]", "[]");
    assert_eq!(place.read("shop.yml"), expected);
    place.write("jobs.yml", "jobs:\n  - {b: 1, a: 2}\n  - {b: 3, a: 4}\n");
    place.run(&["sort", "jobs.yml", "jobs[-1]"]).says(0, &[]);
    place.run(&["rename", "jobs.yml", "jobs[-2].a", "c"]).says(0, &[]);
    place.run(&["move", "jobs.yml", "jobs[-1].b", "b"]).says(0, &[]);
    assert_eq!(place.read("jobs.yml"), "jobs:\n  - {b: 1, c: 2}\n  - {a: 4}\nb: 3\n");
    for (name, text, path, expected) in [
        ("a.toml", "a = [1, 2]\n", "a[-1]", "a = [1, 7]\n"),
        ("a.tf", "a = [1, 2]\n", "a[-1]", "a = [1, 7]\n"),
        ("a.json", "{\"a\": [1, 2]}\n", "a[-2]", "{\"a\": [7, 2]}\n"),
        (
            "a.ini",
            "[s]\na[] = 1\na[] = 2\n",
            "s.a[][-1]",
            "[s]\na[] = 1\na[] = 7\n",
        ),
        (
            "b.toml",
            "[[p]]\nn = 1\n[[p]]\nn = 2\n",
            "p[-1].n",
            "[[p]]\nn = 1\n[[p]]\nn = 7\n",
        ),
    ] {
        place.write(name, text);
        place.run(&["set", name, path, "7"]).says(0, &[]);
        assert_eq!(place.read(name), expected);
    }
}

#[test]
fn an_item_that_is_missing_is_the_reason_for_without() {
    let place = place();
    let add = |port: &str| {
        let condition = format!("services.web.ports[*]={port}");
        place.run(&[
            "set",
            "shop.yml",
            "services.web.ports[+]",
            port,
            "--without",
            &condition,
        ])
    };
    add("8443").says(0, &["changed shop.yml"]);
    let once = SHOP.replace("443]", "443, 8443]");
    assert_eq!(place.read("shop.yml"), once);
    add("8443").says(0, &["left out by --without"]);
    assert_eq!(place.read("shop.yml"), once);
    // another value is still a likely mistake, also if the new one has it in it
    let ran = place.run(&[
        "set",
        "shop.yml",
        "services.web.ports[+]",
        "9090",
        "--without",
        "services.web.ports[*]=90",
    ]);
    ran.says(2, &["so --without leaves out nothing"]);
    let ran = place.run(&[
        "set",
        "shop.yml",
        "services.web.ports[+]",
        "90",
        "--without",
        "services.web.ports[*]=91",
    ]);
    ran.says(2, &["so --without leaves out nothing"]);
}

#[test]
fn log_takes_the_last_item_of_today() {
    let place = Workplace::new(&[("a.yml", "l:\n  - name: x\n    v: 1\n")]);
    let git = |arguments: &[&str]| {
        let all = [&["-c", "user.name=a", "-c", "user.email=a@example.com"], arguments].concat();
        let ran = place.finish(place.command_of("git", &all).output().unwrap());
        assert_eq!(ran.code, 0, "{}", ran.messages);
    };
    git(&["init", "-q", "."]);
    git(&["add", "."]);
    git(&["commit", "-qm", "first"]);
    place.write("a.yml", "l:\n  - name: x\n    v: 1\n  - name: y\n    v: 2\n");
    git(&["commit", "-qam", "second"]);
    for path in ["l[-1].v", "l[v>1].v"] {
        let ran = place.run(&["log", "a.yml", path, "--format", "json"]);
        ran.says(0, &[]);
        assert!(
            ran.output.contains("second") && !ran.output.contains("first"),
            "{path}: {}",
            ran.output
        );
    }
}
