//! The flags of `confq validate`, the definitions beside the objects, and files that are no YAML.
#![allow(clippy::unwrap_used, reason = "a test may panic")]

#[cfg(test)]
mod workplace;

use workplace::Workplace;
use workplace::json::read_json;

const SHOP: &str = "apiVersion: example.com/v1\nkind: Shop\nmetadata: {name: a}\nspec: {sizes: 1}\n";

fn definition(keys: &str) -> String {
    format!(
        "apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata: {{name: shops.example.com}}
spec:
  group: example.com
  scope: Namespaced
  names: {{kind: Shop, plural: shops}}
  versions:
    - name: v1
      served: true
      storage: true
      schema: {{openAPIV3Schema: {{type: object, properties: {{spec: {{type: object, properties: {{{keys}}}}}}}}}}}
"
    )
}

#[test]
fn a_definition_among_the_files_counts_by_itself() {
    let size = definition("size: {type: integer}");
    let place = Workplace::new(&[("crds/shop.yml", &size), ("shop.yml", SHOP), ("copy/shop.yml", &size)]);
    let line = "shop.yml:4:8: sizes is no key of spec in a Shop. Did you mean size? (unknown-key)\n";
    let summary = "1 finding in 1 of 3 files, compared with Kubernetes 1.31 to 1.38 and copy/shop.yml";
    place.run(&["validate", "."]).expect(1, line, &[summary]);
    // a pipe with both, as from helm template
    let both = format!("{size}---\n{SHOP}");
    let ran = place.run_with(&both, &["validate", "-"]);
    ran.says(1, &["compared with Kubernetes 1.31 to 1.38 and standard input"]);
    // without the object, nobody needs it
    let ran = place.run(&["validate", "crds"]);
    ran.expect(
        0,
        "",
        &["no findings in 1 file, compared with Kubernetes 1.31 to 1.38\n"],
    );
    // the cluster can add what is missing, but the user can ask for it
    place.write("shop.yml", &SHOP.replace("sizes", "size"));
    place.write(
        "crds/shop.yml",
        &size
            .replace("{size:", "{name: {type: string}, size:")
            .replace("spec: {type: object,", "spec: {type: object, required: [name],"),
    );
    std::fs::remove_file(place.path("copy/shop.yml")).unwrap();
    place.run(&["validate", "."]).says(0, &["no findings in 2 files"]);
    place
        .run(&["validate", ".", "--schema", "crds"])
        .says(1, &["1 finding in 1 of 2 files"]);
    place.write("shop.yml", SHOP);
    // the one of the user counts more
    place.write("own.yml", &definition("sizes: {type: integer}"));
    let ran = place.run(&["validate", "shop.yml", "crds", "--schema", "own.yml"]);
    ran.expect(0, "", &["compared with Kubernetes 1.31 to 1.38 and own.yml"]);
}

#[test]
fn different_definitions_of_a_kind_are_not_guessed() {
    let place = Workplace::new(&[
        ("a/crd.yml", &definition("size: {type: integer}")),
        ("b/crd.yml", &definition("other: {type: integer}")),
        ("shop.yml", SHOP),
    ]);
    let messages = [
        "example.com/v1 Shop is defined in different ways: a/crd.yml, b/crd.yml",
        "1 object without a schema, not compared: example.com/v1 Shop",
    ];
    place.run(&["validate", "."]).expect(0, "", &messages);
}

#[test]
fn a_definition_that_keeps_other_keys_or_is_a_template_does_not_count() {
    for text in [
        definition("size: {type: integer}").replace("k8s.io/v1\n", "k8s.io/v1beta1\n"),
        format!(
            "{{{{ if .x }}}}\n{}{{{{ end }}}}\n",
            definition("size: {type: integer}")
        ),
    ] {
        let place = Workplace::new(&[("crd.yml", &text), ("shop.yml", SHOP)]);
        place.run(&["validate", "shop.yml", "crd.yml"]).says(
            if text.contains("v1beta1") { 1 } else { 0 },
            &["1 object without a schema, not compared: example.com/v1 Shop"],
        );
    }
}

#[test]
fn strict_wants_everything_compared() {
    let place = Workplace::new(&[
        ("good/pod.yml", "apiVersion: v1\nkind: Secret\nmetadata: {name: a}\n"),
        ("object/shop.yml", SHOP),
        ("file/pod.yml", "apiVersion: v1\nkind: Secret\nmetadata: {name: a}\n"),
        ("file/values.yaml", "a: 1\n"),
        ("open/a.yml", "apiVersion: {{ .x }}\nkind: Ingress\n"),
        ("schema.json", "{\"properties\": {\"a\": {\"$ref\": \"gone.json\"}}}"),
        (
            "own/a.yml",
            "# yaml-language-server: $schema=gone.json\napiVersion: v1\nkind: Secret\nmetadata: {name: a}\n",
        ),
    ]);
    place
        .run(&["validate", "good", "--strict"])
        .expect(0, "", &["no findings in 1 file"]);
    for (words, what) in [
        (vec!["object"], "1 object"),
        (vec!["file"], "1 file"),
        (vec!["open"], "1 object"),
        (vec!["own"], "1 file"),
        (vec!["good", "object", "file"], "1 object and 1 file"),
        (vec!["file/values.yaml", "--schema", "schema.json"], "1 part"),
    ] {
        let words = [&["validate"], &*words].concat();
        place.run(&words).says(0, &[]);
        let last = format!("--strict: {what} not compared");
        place.run(&[&*words, &["--strict"]].concat()).expect(1, "", &[&last]);
    }
    // it was an error already
    place
        .run(&["validate", "file/values.yaml", "--strict"])
        .says(2, &["no file has a schema"]);
}

#[test]
fn json_counts_what_was_left_out() {
    let place = Workplace::new(&[
        ("a.yml", "apiVersion: v1\nkind: Secret\nmetadata: {nmae: a}\n"),
        ("shop.yml", SHOP),
        ("values.yaml", "a: 1\n"),
    ]);
    let output = place.run(&["validate", ".", "--format", "json"]).output;
    let part = "\"not_compared\": {\"objects\": 1, \"files\": 1, \"schema_parts\": 0}";
    assert!(output.contains(part), "{output}");
    let _ = read_json(&output);
    // scripts count the entries, so nothing else is in the list
    assert_eq!(output.matches("\"rule\"").count(), 1, "{output}");
    place
        .run(&["validate", "shop.yml", "--format", "json", "--strict"])
        .expect(1, "[]\n", &["--strict: 1 object not compared"]);
}

#[test]
fn a_built_in_schema_has_a_name() {
    let place = Workplace::new(&[
        ("stack.yml", "services: {web: {imagee: x}}\n"),
        ("helm", "{\"properties\": {\"services\": {\"type\": \"string\"}}}"),
    ]);
    let line = "standard input:1:18: imagee is no key of services.web. Did you mean image? (unknown-key)\n";
    let text = place.read("stack.yml");
    let ran = place.run_with(&text, &["validate", "-", "--schema", "compose"]);
    ran.expect(
        1,
        line,
        &["1 finding in 1 file, compared with the Compose Specification"],
    );
    let ran = place.run(&["validate", "stack.yml", "--schema", "compose"]);
    ran.says(1, &["compared with the Compose Specification"]);
    for (name, text, message) in [
        ("kubernetes", SHOP, "1 object without a schema"),
        ("github-workflow", "on: push\njobs: {}\n", "GitHub workflows"),
        (
            "github-action",
            "name: a\ndescription: b\nruns: {using: composite, steps: []}\n",
            "GitHub actions",
        ),
        ("github-dependabot", "version: 2\nupdates: []\n", "Dependabot"),
        ("gitlab-ci", "a: {script: b}\n", "GitLab CI/CD"),
        ("helm-chart", "name: a\nversion: 1.0.0\n", "Chart.yaml"),
        ("kustomization", "resources: [a.yml]\n", "Kustomize"),
    ] {
        place
            .run_with(text, &["validate", "-", "--schema", name])
            .says(0, &[message]);
    }
    // a pipe has all that the program reads
    let ran = place.run_with(
        "a: {stage: x, script: b}\n",
        &["validate", "-", "--schema", "gitlab-ci"],
    );
    ran.says(1, &[]);
    let ran = place.run(&["validate", "stack.yml", "--schema", "compsoe"]);
    ran.expect(
        2,
        "",
        &[
            "there is no file compsoe",
            "compose is the name of a schema inside of confq",
        ],
    );
    // a file with such a name was the schema before
    place.write("compose", "{\"properties\": {\"services\": {\"type\": \"string\"}}}");
    let ran = place.run(&["validate", "stack.yml", "--schema", "compose"]);
    ran.says(1, &["compared with compose"]);
}

#[test]
fn a_note_says_that_another_file_can_have_a_name() {
    let wrong = "services: {web: {image: x, depends_on: [cache], ports: [x]}, other: {}}\n";
    let place = Workplace::new(&[
        ("compose.yml", wrong),
        ("compose.prod.yml", "services: {cache: {image: x}}\n"),
    ]);
    let port = "compose.yml:1:57: services.web.ports[0] is no port that Compose can read.";
    let ran = place.run(&["validate", "compose.yml"]);
    let note = "compose.yml: 2 mistakes with names or images are left out, because compose.prod.yml can repair them";
    ran.says(1, &[note, "1 finding"]);
    assert!(ran.output.starts_with(port), "{}", ran.output);
    std::fs::remove_file(place.path("compose.prod.yml")).unwrap();
    place.run(&["validate", "compose.yml"]).says(1, &["3 findings"]);
    place.write(".env", "COMPOSE_FILE=a.yml:compose.yml\n");
    place
        .run(&["validate", "compose.yml"])
        .says(1, &["because a file that .env names can repair them"]);
}

const SCHEMA: &str = r#"{
  "additionalProperties": false,
  "properties": {
    "port": {"type": "integer", "maximum": 100},
    "debug": {"type": "boolean"},
    "level": {"enum": ["low", "high"]},
    "names": {"type": "array"},
    "web": {"type": "object", "properties": {"port": {"type": "integer"}}, "additionalProperties": false}
  }
}
"#;

#[test]
fn other_formats_fit_a_schema_too() {
    let place = Workplace::new(&[("schema.json", SCHEMA)]);
    let run = |name: &str, text: &str| {
        place.write(name, text);
        place.run(&["validate", name, "--schema", "schema.json"])
    };
    for (name, text) in [
        (
            "a.toml",
            "port = 0x10\ndebug = true\nlevel = \"low\"\nnames = []\n[web]\nport = 1_0\n",
        ),
        (".env", "port=80\ndebug=true\nlevel=low\n"),
        ("a.ini", "port = 80\ndebug = true\n[web]\nport = 1\n"),
        (
            "a.tf",
            "port = 80\ndebug = var.x\nlevel = \"${var.y}\"\nnames = [1]\nweb {\n  port = 1\n}\n",
        ),
    ] {
        run(name, text).expect(0, "", &["no findings in 1 file, compared with schema.json"]);
    }
    let wrong = "port = \"80\"\ndebug = 1\nlevel = \"hihg\"\nnames = \"a\"\n[web]\nprot = 1\n";
    let expected = "a.toml:1:8: port is a text, but it has to be a whole number. Remove the quotes. (wrong-type)
a.toml:2:9: debug is a number, but it has to be true or false. Look for a typing mistake. (wrong-type)
a.toml:3:9: level has a value that is not allowed. Did you mean high? (wrong-value)
a.toml:4:9: names is a text, but it has to be a list. Write it as a list, in brackets. (wrong-type)
a.toml:6:1: prot is no key of web. Did you mean port? (unknown-key)
";
    run("a.toml", wrong).expect(1, expected, &["5 findings"]);
    let env = run(".env", "port=geheim1\ndebug=ture\nport2=geheim2\n");
    let expected = ".env:1:6: port is a text, but it has to be a whole number. Look for a typing mistake. (wrong-type)
.env:2:7: debug is a text, but it has to be true or false. Look for a typing mistake. (wrong-type)
.env:3:1: port2 is no key of this file. The keys there are port, debug, level, names, web. (unknown-key)
";
    assert!(!format!("{}{}", env.output, env.messages).contains("geheim"));
    assert_eq!(env.output.lines().count(), expected.lines().count(), "{}", env.output);
    run("a.ini", "port = 101\n").says(1, &["1 finding"]);
    let hcl = run("a.tf", "port = \"a\"\nweb {\n  prot = 1\n}\n");
    assert_eq!(hcl.output.lines().count(), 2, "{}", hcl.output);
    // a comment allows a finding there too
    run("a.toml", "other = 1 # confq: ignore unknown-key\n").says(0, &["no findings"]);
    let ran = place.run(&["validate", "a.tf"]);
    ran.expect(
        2,
        "",
        &["1 file without a schema, not compared: a.tf", "--schema FILE names one"],
    );
}

#[test]
fn a_toml_file_can_name_its_schema() {
    let place = Workplace::new(&[
        ("schema.json", SCHEMA),
        ("a.toml", "#:schema ./schema.json\n\nprot = 1\n"),
        ("b.toml", "prot = 1\n#:schema ./schema.json\n"),
    ]);
    let line = "a.toml:3:1: prot is no key of this file. Did you mean port? (unknown-key)\n";
    place
        .run(&["validate", "a.toml", "b.toml"])
        .expect(1, line, &["not compared: b.toml"]);
}

#[test]
fn cargo_and_pyproject_have_a_schema() {
    let cargo = "[package]\nname = \"a\"\nedition = \"2039\"\nbrand-new = 1\n[lib]\ncrate_type = [\"cdylib\"]\n[dev_dependencies]\n\
                 a = {version = \"1\", default_features = false}\n[package.metadata.x]\ny = 1\n[lints.clippy]\nall = \"warn\"\n";
    let python = "[project]\nname = \"a\"\nversion = \"1\"\nhomepage = \"x\"\n[lint]\na = 1\n[tool.other]\na = 1\n[tool.black]\ntarget_version = [\"py399\"]\nrequired-version = 26\n[tool.ruff]\n\
                  lint.select = [\"NEW123\"]\n[tool.mypy]\nallow_untyped_defs = true\nstrict = \"true\"\n[tool.uv]\ndev-dependencies = []\n";
    let place = Workplace::new(&[("Cargo.toml", cargo), ("web/pyproject.toml", python)]);
    let note = "brand-new is a key that this version of confq does not know, so it is not checked";
    let names = "no findings in 2 files, compared with the schema for Cargo.toml and the schema for pyproject.toml";
    place.run(&["validate", "**/*.toml"]).expect(0, "", &[note, names]);
    place.run(&["validate", "."]).expect(0, "", &[note, names]);
    let cargo = "[package]\nname = \"a\"\nedtion = \"2021\"\n[dependencies]\na = {verson = \"1\"}\n[profile.release]\npanic = \"abrot\"\n";
    let python =
        "[project]\nname = 1\nauthor = []\n[tool.ruff]\nlin-length = 100\n[tool.uv]\ndev-dependencies = \"a\"\n";
    place.write("Cargo.toml", cargo);
    place.write("web/pyproject.toml", python);
    let expected = "Cargo.toml:3:1: edtion is no key of package. Did you mean edition? (unknown-key)
Cargo.toml:5:6: verson is no key of dependencies.a. Did you mean version? (unknown-key)
Cargo.toml:7:9: profile.release.panic has a value that is not allowed. Did you mean abort? (wrong-value)
web/pyproject.toml:2:8: project.name is a number, but it has to be a text. Write it in quotes. (wrong-type)
web/pyproject.toml:3:1: author is no key of project. Did you mean authors? (unknown-key)
web/pyproject.toml:5:1: lin-length is no key of tool.ruff. Did you mean line-length? (unknown-key)
web/pyproject.toml:7:20: tool.uv.dev-dependencies is a text, but it has to be a list. Write it as a list, in brackets. (wrong-type)
";
    place.run(&["validate", "**/*.toml"]).expect(1, expected, &[]);
    place.run(&["validate", "."]).expect(1, expected, &[]);
    place
        .run(&["validate", "web", "--exclude", "web"])
        .says(2, &["no Cargo.toml or pyproject.toml"]);
}

#[test]
fn a_folder_has_its_cargo_and_pyproject_only_for_their_own_schemas() {
    let place = Workplace::new(&[
        ("Cargo.toml", "[package]\nname = \"a\"\nedtion = \"2021\"\n"),
        ("other.toml", "a = 1\n"),
        ("k/web.yml", "a: 1\n"),
        ("schema.json", "{\"required\": [\"b\"]}"),
        // a template of cookiecutter is no TOML before it has run
        ("t/pyproject.toml", "[project]\nname = {{ cookiecutter.name }}\n"),
    ]);
    let ran = place.run(&["validate", "."]);
    ran.says(1, &["t/pyproject.toml: template", "1 finding in 1 file"]);
    assert!(
        ran.output.starts_with("Cargo.toml:3:1: edtion") && !ran.output.contains("other.toml"),
        "{}",
        ran.output
    );
    // a schema of your own is only for the YAML files, and so is one inside of confq
    let ran = place.run(&["validate", ".", "--schema", "schema.json"]);
    assert!(ran.code == 1 && ran.output.lines().count() == 1, "{}", ran.output);
    assert!(ran.output.starts_with("k/web.yml:"), "{}", ran.output);
    let ran = place.run(&["validate", ".", "--schema", "compose"]);
    assert!(
        !ran.output.contains(".toml") && !ran.messages.contains(".toml"),
        "{}{}",
        ran.output,
        ran.messages
    );
    // for lint, a folder means its YAML files as before
    place.run(&["lint", "."]).says(0, &["no findings in 1 file"]);
}

const COMPOSE: &str = "# mine\nservices:\n  web:   # keep\n    imagee: nginx   # too\n    restart: allways\n    # no other word is close\n    \
                       network: x\n";

#[test]
fn fix_repairs_only_what_is_clear() {
    let place = Workplace::new(&[("compose.yml", COMPOSE)]);
    let findings = place.run(&["validate", "."]).output;
    let ran = place.run(&["validate", ".", "--fix", "-n"]);
    assert_eq!(place.read("compose.yml"), COMPOSE);
    ran.says(1, &["--fix would repair 1 finding in 1 file, nothing was written"]);
    assert!(
        ran.output.contains("+    image: nginx   # too") && ran.output.ends_with(&findings),
        "{}",
        ran.output
    );
    let ran = place.run(&["validate", ".", "--fix"]);
    ran.says(1, &["changed compose.yml", "repaired 1 finding in 1 file"]);
    let expected = COMPOSE.replace("imagee", "image");
    assert_eq!(place.read("compose.yml"), expected);
    // the second run finds nothing to do
    let ran = place.run(&["validate", ".", "--fix"]);
    assert!(!ran.messages.contains("repaired"), "{}", ran.messages);
    assert_eq!(place.read("compose.yml"), expected);
    place.run(&["validate", ".", "--fix", "--format", "json"]).says(1, &[]);
}

#[test]
fn a_repair_that_brings_another_finding_is_not_made() {
    let schema = r#"{"additionalProperties": false, "properties": {"port": {"type": "integer"}, "level": {"enum": ["low", "high"]}, "items":
        {"items": {"additionalProperties": false, "properties": {"name": {}, "size": {}}}}}}"#;
    let place = Workplace::new(&[("schema.json", schema)]);
    let fix = |name: &str, text: &str| {
        place.write(name, text);
        place.run(&["validate", name, "--schema", "schema.json", "--fix"]);
        place.read(name)
    };
    // a text is no port, but the word beside it can be repaired
    assert_eq!(fix("a.yml", "prot: tcp\nlevel: hihg\n"), "prot: tcp\nlevel: high\n");
    // both cannot get the same name
    assert_eq!(fix("a.yml", "prot: 1\npotr: 2\n"), "prot: 1\npotr: 2\n");
    assert_eq!(fix("a.yml", "prot: 1\nport: 2\n"), "prot: 1\nport: 2\n");
    // a comment allows it, and --ignore too
    let allowed = "prot: 1 # confq: ignore unknown-key\n";
    assert_eq!(fix("a.yml", allowed), allowed);
    place.write("a.yml", "prot: 1\n");
    place
        .run(&[
            "validate",
            "a.yml",
            "--schema",
            "schema.json",
            "--fix",
            "--ignore",
            "unknown-key",
        ])
        .says(0, &[]);
    assert_eq!(place.read("a.yml"), "prot: 1\n");
    // deep keys below a renamed one, several documents, anchors, JSON, TOML and .env
    assert_eq!(
        fix("a.yml", "itmes:\n  - nmae: 1 # one\n---\nprot: 1\n"),
        "items:\n  - nmae: 1 # one\n---\nport: 1\n".replace("items", "itmes")
    );
    assert_eq!(
        fix("a.yml", "items:\n  - &a {nmae: 1}\n  - *a\n"),
        "items:\n  - &a {name: 1}\n  - *a\n"
    );
    assert_eq!(
        fix("a.json", "{\n  \"prot\": 1,\n  \"level\": \"Low\"\n}\n"),
        "{\n  \"port\": 1,\n  \"level\": \"low\"\n}\n"
    );
    assert_eq!(
        fix("a.toml", "prot = 1 # x\nlevel = 'Low'\n"),
        "port = 1 # x\nlevel = 'low'\n"
    );
    assert_eq!(
        fix(".env", "export prot=1\nlevel=\"Low\"\n"),
        "export port=1\nlevel=\"low\"\n"
    );
}

#[test]
fn fix_never_shows_a_password_and_needs_a_file() {
    let schema = r#"{"additionalProperties": false, "properties": {"password": {}}}"#;
    let place = Workplace::new(&[("schema.json", schema), (".env", "pasword=geheim1\n")]);
    for more in [vec!["-n"], vec![]] {
        let ran = place.run(&[&["validate", ".env", "--schema", "schema.json", "--fix"], &*more].concat());
        assert!(
            !format!("{}{}", ran.output, ran.messages).contains("geheim1"),
            "{}{}",
            ran.output,
            ran.messages
        );
    }
    assert_eq!(place.read(".env"), "password=geheim1\n");
    let ran = place.run_with("a: 1\n", &["validate", "-", "--schema", "schema.json", "--fix"]);
    ran.expect(2, "", &["--fix changes files, so it cannot repair standard input"]);
}

#[cfg(unix)]
#[test]
fn fix_follows_a_link_only_if_it_is_named() {
    let place = Workplace::new(&[("far/compose.txt", "services: {a: {imagee: x}}\n")]);
    std::fs::create_dir(place.path("near")).unwrap();
    std::os::unix::fs::symlink(place.path("far/compose.txt"), place.path("near/compose.yml")).unwrap();
    place.run(&["validate", "near/*.yml", "--fix"]).says(1, &[]);
    assert!(place.read("far/compose.txt").contains("imagee"));
    place
        .run(&["validate", "near/compose.yml", "--fix"])
        .says(0, &["repaired 1 finding"]);
    assert!(!place.read("far/compose.txt").contains("imagee"));
}

#[test]
fn fix_keeps_everything_around_a_word_in_awkward_files() {
    let schema = r##"{"additionalProperties": false, "properties": {"port": {"type": "integer"}, "level": {"enum": ["low", "high"]},
        "web": {"$ref": "#"}, "list": {"items": {"$ref": "#"}}}}"##;
    let place = Workplace::new(&[("schema.json", schema)]);
    for (name, wrong) in [
        (
            "a.yml",
            "# top\nprot: 1 # why\n# level\nlevel:   hihg   # keep  \n\n\n# end",
        ),
        ("a.yml", "web: {prot: 1, levle: low, web: {prot: 2}} # x\n"),
        (
            "a.yml",
            "web: &a # one\n  prot: 1\nlist:\n  - *a\n  - <<: *a\n    levle: low\n",
        ),
        ("a.yml", "level: &l hihg\nweb: {level: *l}\n"),
        (
            "a.yml",
            "---\nprot: 1\n...\n---\n# two\nlevel: low\n---\nweb:\n  levle: low\n",
        ),
        ("a.yml", "\u{feff}prot: 1\r\nlevel: hihg # é\r\n"),
        ("a.yml", "? prot\n: 1\nlevel: !!str hihg\n"),
        ("a.yml", "list:\n- prot: 1\n  levle: low\n-   prot: 2"),
        (
            "a.toml",
            "# t\nprot = 1 # a\n\n[web]\nlevle = \"low\" # b\n[[list]]\nprot = 0x1F\n[[list]]\nlevel = 'hihg'\n",
        ),
        ("a.toml", "web.prot = 1\nlist = [{prot = 1}, {levle = \"low\"}]\n"),
        ("a.toml", "[wbe]\nport = 1\n[wbe.web]\nlevel = \"low\" # x\n"),
    ] {
        place.write(name, wrong);
        let ran = place.run(&["validate", name, "--schema", "schema.json", "--fix"]);
        let words = [("prot", "port"), ("levle", "level"), ("hihg", "high"), ("wbe", "web")];
        let right = words
            .iter()
            .fold(wrong.to_string(), |text, (wrong, right)| text.replace(wrong, right));
        assert_eq!(place.read(name), right, "{}{}", ran.output, ran.messages);
        assert_eq!(ran.code, 0, "{}", ran.output);
    }
}
