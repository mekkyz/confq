//! Names that lead back to where they started, such as two jobs that need each other.

use super::report::{Rule, finding_at};
use crate::lint::Finding;
use crate::suggest::path_of;
use crate::text::listed;
use crate::tree::{NodeId, Tree};
use std::collections::HashMap;

/// A name in `from` that leads to another one, and where it is written.
pub(super) struct Edge {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) node: NodeId,
}

/// A finding at the name that closes each circle.
pub(super) fn circles(tree: &Tree, edges: &[Edge]) -> Vec<Finding<Rule>> {
    let mut next: HashMap<&str, Vec<&Edge>> = HashMap::new();
    for edge in edges {
        next.entry(&edge.from).or_default().push(edge);
    }
    let of = |name: &str| next.get(name).map(Vec::as_slice).unwrap_or_default();
    // false while the names behind it are looked at
    let mut done: HashMap<&str, bool> = HashMap::new();
    let mut found = Vec::new();
    for edge in edges {
        if done.contains_key(edge.from.as_str()) {
            continue;
        }
        done.insert(&edge.from, false);
        // a list in place of calls, because a file can have a long row of names
        let mut way = vec![(edge.from.as_str(), of(&edge.from).iter())];
        while let Some((name, rest)) = way.last_mut() {
            let Some(edge) = rest.next() else {
                done.insert(name, true);
                way.pop();
                continue;
            };
            match done.get(edge.to.as_str()) {
                Some(true) => {}
                Some(false) => {
                    let names = way.iter().map(|(name, _)| *name);
                    let circle: Vec<&str> = names.skip_while(|name| *name != edge.to).collect();
                    found.push(finding(tree, edge, &circle));
                }
                None => {
                    done.insert(&edge.to, false);
                    way.push((&edge.to, of(&edge.to).iter()));
                }
            }
        }
    }
    found
}

fn finding(tree: &Tree, edge: &Edge, circle: &[&str]) -> Finding<Rule> {
    const MOST_SHOWN: usize = 8;
    let message = format!("{} leads back to {}.", path_of(tree, edge.node), edge.to);
    let fix = if circle.len() < 2 {
        "Take the name out.".to_string()
    } else {
        let names: Vec<String> = circle.iter().map(ToString::to_string).collect();
        format!(
            "None of these can be the first one: {}. Take a name out.",
            listed(&names, MOST_SHOWN)
        )
    };
    finding_at(tree, Rule::Circle, edge.node, message, fix)
}
