//! The action for GitHub, whose steps are small scripts for bash.
#![cfg(unix)]

#[cfg(test)]
mod workplace;

#[cfg(test)]
use std::path::Path;
#[cfg(test)]
use workplace::{Ran, Workplace};

#[cfg(test)]
fn action() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../action.yml")).unwrap()
}

/// Runs the step that checks the files as the runner of GitHub does.
#[cfg(test)]
fn check(place: &Workplace, inputs: &[(&str, &str)]) -> Ran {
    let script = place.run(&["get", "action.yml", "runs.steps[1].run"]).output;
    let program = Path::new(env!("CARGO_BIN_EXE_confq")).parent().unwrap();
    let mut command = place.command_of("bash", &["--noprofile", "--norc", "-eo", "pipefail", "-c", &script]);
    command.env("PATH", format!("{}:/usr/bin:/bin", program.display()));
    for name in ["FILES", "CHECK", "EXCLUDE", "IGNORE"] {
        let given = inputs.iter().find(|(input, _)| *input == name);
        let usual = if name == "CHECK" { "lint" } else { "" };
        command.env(name, given.map_or(usual, |(_, value)| value));
    }
    place.finish(command.output().unwrap())
}

#[test]
fn the_action_starts_lint_validate_or_both() {
    let compose = "services:\n  web:\n    image: nginx:1\n    prots: [\"80:80\"]\n    environment: {DEBUG: no}\n";
    let place = Workplace::new(&[
        ("compose.yml", compose),
        ("other/a.yml", "a: no\n"),
        ("action.yml", &action()),
    ]);
    let (lint, validate) = ("title=boolean-word", "title=unknown-key");
    for (inputs, code, findings) in [
        (vec![], 1, vec![lint]),
        (vec![("CHECK", "validate")], 1, vec![validate]),
        (vec![("CHECK", "both")], 1, vec![lint, validate]),
        (vec![("CHECK", "both"), ("IGNORE", "boolean-word")], 1, vec![validate]),
        (vec![("CHECK", "both"), ("IGNORE", "unknown-key")], 1, vec![lint]),
        (
            vec![("CHECK", "both"), ("IGNORE", "unknown-key, boolean-word")],
            0,
            vec![],
        ),
        (vec![("IGNORE", "boolean-word")], 0, vec![]),
        // as before, a wrong name is an error
        (vec![("IGNORE", "unknown-key")], 2, vec![]),
        (vec![("CHECK", "both"), ("IGNORE", "bolean-word")], 2, vec![validate]),
    ] {
        let files = [("FILES", "compose.yml other"), ("EXCLUDE", "vendor,x")];
        let ran = check(&place, &[&files, inputs.as_slice()].concat());
        assert_eq!(ran.code, code, "{inputs:?}: {}{}", ran.output, ran.messages);
        for finding in [lint, validate] {
            assert_eq!(
                ran.output.contains(finding),
                findings.contains(&finding),
                "{inputs:?}: {}",
                ran.output
            );
        }
    }
    let wrong = check(&place, &[("FILES", "."), ("CHECK", "all")]);
    assert_eq!(
        (wrong.code, wrong.output.contains("lint, validate or both, not all")),
        (2, true)
    );
}

#[test]
fn the_action_knows_the_rules_of_validate() {
    let names = confq_core::schema::Rule::ALL
        .map(confq_core::schema::Rule::name)
        .join(" | ");
    assert!(action().contains(&format!("{names}) owner=validate")), "{names}");
}
