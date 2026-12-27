//! Merge conflicts in JSON, TOML and HCL, where a line of git is never a part of the text.

use super::Repair;
use crate::lines::lines;
use crate::problem::Problem;
use crate::tree::Tree;

/// Each version of a merge conflict that can be read.
pub(super) fn without_conflicts(tree: &Tree) -> Vec<Repair> {
    let place = tree.problems().iter().find(|problem| problem.code == "merge-conflict");
    let place = place.and_then(|problem| problem.place);
    let versions = ["first", "second"].map(|name| {
        let mut side = None;
        let mut text = String::with_capacity(tree.text().len());
        for line in lines(tree.text()) {
            let is_mark = |mark: &str| line.starts_with(mark);
            if is_mark("<<<<<<<") {
                side = Some("first");
            } else if side.is_some() && is_mark("|||||||") {
                // what both versions come from
                side = Some("before");
            } else if side.is_some() && is_mark("=======") {
                side = Some("second");
            } else if side.is_some() && is_mark(">>>>>>>") {
                side = None;
            } else if side.is_none_or(|side| side == name) {
                text.push_str(line);
            }
        }
        let message = "git left a conflict in this file that nobody has solved yet";
        let hint = format!("this keeps the {name} version of each conflict and removes the other one");
        let cause = Problem {
            place,
            ..Problem::new("merge-conflict", message, hint)
        };
        Repair {
            causes: vec![cause],
            text,
        }
    });
    let is_whole = |repair: &Repair| tree.read_again(&repair.text).problems().is_empty();
    versions.into_iter().filter(is_whole).collect()
}
