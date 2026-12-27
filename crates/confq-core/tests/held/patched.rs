//! A patch with many operations gives the same as one patch for each of them.

use super::*;
use confq_core::{Editor, json::string};

fn pointer(path: &Path) -> String {
    let steps = path.steps().iter().map(|step| match step {
        PathStep::Index(index) => format!("/{index}"),
        step => format!(
            "/{}",
            step.as_key().unwrap_or_default().replace('~', "~0").replace('/', "~1")
        ),
    });
    steps.collect()
}

/// One operation for some of the values, in any order.
fn operations(tree: &Tree, numbers: &mut random::Numbers) -> Vec<String> {
    const VALUES: &[&str] = &[
        "1",
        "\"no\"",
        "\"a # b\"",
        "null",
        "{\"k\": [1, {\"m\": \"x\"}]}",
        "[]",
        "\"one\\ntwo\"",
        "2.50",
    ];
    let mut all: Vec<String> = Vec::new();
    for target in targets(tree).into_iter().filter(|target| target.document == 0) {
        let node = tree.node(target.node);
        let (path, value) = (pointer(&target.path), numbers.pick(VALUES));
        let operation = |name: &str, path: String| {
            format!(
                "{{\"op\": \"{name}\", \"path\": {}, \"value\": {value}}}",
                string(&path)
            )
        };
        let around = tree.parent(target.node);
        let is_in_map = around.is_some_and(|around| tree.node(around).kind == Kind::Map);
        all.extend(match (node.kind, numbers.below(5)) {
            (Kind::Map, 0 | 1) => Some(operation(
                "add",
                format!("{path}/{}", ["new", "no", "a~1b"][numbers.below(3)]),
            )),
            (Kind::List, 0 | 1) => Some(operation("add", format!("{path}/-"))),
            (Kind::Scalar, 0 | 1) if !path.is_empty() => Some(operation("replace", path)),
            (Kind::Scalar, 2) if is_in_map => Some(operation("add", path)),
            (_, 3) if is_in_map => Some(format!("{{\"op\": \"remove\", \"path\": {}}}", string(&path))),
            _ => None,
        });
    }
    for index in (1..all.len()).rev() {
        all.swap(index, numbers.below(index + 1));
    }
    all
}

/// Returns how many operations were made.
pub fn patched(text: &str, numbers: &mut random::Numbers) -> usize {
    let tree = yaml(text);
    if !tree.problems().is_empty() {
        return 0;
    }
    let (mut one, mut count) = (Editor::new(&tree).unwrap(), 0);
    let mut made = Vec::new();
    // an operation can need something that another one has taken away
    for operation in operations(&tree, numbers) {
        if one.patch(0, &format!("[{operation}]")).is_ok() {
            made.push(operation);
            count += 1;
        }
    }
    let all = format!("[\n{}\n]", made.join(",\n"));
    let mut together = Editor::new(&tree).unwrap();
    if let Err(problem) = together.patch(0, &all) {
        panic!("{problem}: {all} in\n{text:?}");
    }
    assert_eq!(together.text(), one.text(), "{all} in\n{text:?}");
    match (together.finish(), one.finish()) {
        (Ok(together), Ok(one)) => {
            assert_eq!(together.changes, one.changes, "{all} in\n{text:?}");
            let notes =
                |changed: &confq_core::Changed| changed.notes.iter().map(ToString::to_string).collect::<Vec<_>>();
            assert_eq!(notes(&together), notes(&one), "{all} in\n{text:?}");
        }
        (together, one) => assert_eq!(together.is_err(), one.is_err(), "{all} in\n{text:?}"),
    }
    count
}
