//! What GitHub refuses in a workflow and its definitions do not say.

use super::circles::{Edge, circles};
use super::names::{Entry, entries, get, is_open, named};
use super::report::{Rule, finding_at};
use crate::lint::{Cure, Finding, MissingKey};
use crate::suggest::{closest, path_of};
use crate::tree::{Kind, NodeId, Tree};
use std::collections::{HashMap, HashSet};

pub(super) fn mistakes(tree: &Tree) -> Vec<Finding<Rule>> {
    let mut found = Vec::new();
    for root in tree.roots() {
        let jobs = get(tree, root, "jobs")
            .map(|jobs| entries(tree, jobs))
            .unwrap_or_default();
        found.extend(circles(tree, &needs(tree, &jobs)));
        for steps in jobs.iter().filter_map(|job| get(tree, job.value?, "steps")) {
            add_same_steps(tree, steps, &mut found);
        }
        let events = get(tree, root, "on")
            .map(|events| entries(tree, events))
            .unwrap_or_default();
        for event in &events {
            let Some(value) = event.value else { continue };
            match &*event.name {
                "schedule" => add_times(tree, value, &mut found),
                "workflow_dispatch" => add_choices(tree, value, &mut found),
                "push" | "pull_request" | "pull_request_target" | "merge_group" | "workflow_run" => {
                    add_filters(tree, value, &mut found);
                }
                _ => {}
            }
        }
    }
    found
}

/// GitHub does not look at capital letters.
fn needs(tree: &Tree, jobs: &[Entry]) -> Vec<Edge> {
    let mut edges = Vec::new();
    for job in jobs {
        let Some(needs) = job.value.and_then(|job| get(tree, job, "needs")) else {
            continue;
        };
        let names = match tree.node(needs).kind {
            Kind::List => named(tree, needs),
            Kind::Scalar => vec![(needs, tree.value(needs))],
            _ => Vec::new(),
        };
        edges.extend(names.into_iter().map(|(node, name)| Edge {
            from: job.name.to_lowercase(),
            to: name.to_lowercase(),
            node,
        }));
    }
    edges
}

fn add_same_steps(tree: &Tree, steps: NodeId, found: &mut Vec<Finding<Rule>>) {
    let (mut known, mut seen) = (HashMap::new(), HashSet::new());
    for (index, step) in tree.children(steps).enumerate() {
        let id = tree.resolve(step).ok().and_then(|step| get(tree, step, "id"));
        // an alias of a step has the same id in the same place
        let Some(id) = id.filter(|id| !is_open(tree, *id) && seen.insert(*id)) else {
            continue;
        };
        if let Some(first) = known.insert(tree.value(id).to_lowercase(), index) {
            let message = format!("{} is also the id of steps[{first}].", path_of(tree, id));
            let fix = "Each step of a job needs an id of its own.".to_string();
            found.push(finding_at(tree, Rule::SameItem, id, message, fix));
        }
    }
}

fn add_times(tree: &Tree, schedule: NodeId, found: &mut Vec<Finding<Rule>>) {
    let items = tree.children(schedule).filter_map(|item| tree.resolve(item).ok());
    for time in items.filter_map(|item| get(tree, item, "cron")) {
        if is_open(tree, time) || tree.value(time).is_empty() {
            continue;
        }
        if let Some(fix) = wrong_time(&tree.value(time)) {
            let message = format!("{} is no time that GitHub can read.", path_of(tree, time));
            found.push(finding_at(tree, Rule::WrongForm, time, message, fix));
        }
    }
}

/// What is wrong with a time such as `30 5 * * 1-5`. Only what no reader of such times takes.
fn wrong_time(time: &str) -> Option<String> {
    // some readers take 7 for Sunday
    const PARTS: [(&str, u32, u32); 5] = [
        ("minute", 0, 59),
        ("hour", 0, 23),
        ("day of the month", 1, 31),
        ("month", 1, 12),
        ("day of the week", 0, 7),
    ];
    let parts: Vec<&str> = time.split_whitespace().collect();
    if parts.len() != PARTS.len() {
        return Some(
            "It needs five parts: minute, hour, day of the month, month and day of the week, as in 30 5 * * 1.".into(),
        );
    }
    let is_number = |word: &&str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    PARTS.iter().zip(parts).find_map(|((name, least, most), part)| {
        let is_right = |word: &str| {
            word.parse::<u32>()
                .is_ok_and(|number| (*least..=*most).contains(&number))
        };
        for item in part.split(',') {
            let (range, step) = item
                .split_once('/')
                .map_or((item, None), |(range, step)| (range, Some(step)));
            if range.split('-').filter(is_number).any(|word| !is_right(word)) {
                return Some(format!("The {name} is a number from {least} to {most}."));
            }
            if step
                .filter(is_number)
                .is_some_and(|step| step.bytes().all(|byte| byte == b'0'))
            {
                return Some(format!("The step behind / of the {name} is at least 1."));
            }
        }
        None
    })
}

fn add_choices(tree: &Tree, event: NodeId, found: &mut Vec<Finding<Rule>>) {
    let inputs = get(tree, event, "inputs")
        .map(|inputs| entries(tree, inputs))
        .unwrap_or_default();
    for input in &inputs {
        let Some(value) = input.value else { continue };
        let is_choice = get(tree, value, "type").is_some_and(|kind| tree.value(kind) == "choice");
        let keys = entries(tree, value);
        // a typing mistake is a finding of its own
        if !is_choice || keys.iter().any(|key| closest(&key.name, ["options"]).is_some()) {
            continue;
        }
        let message = format!("{} is a choice, so it also needs options.", path_of(tree, input.key));
        let options = MissingKey {
            name: "options".into(),
            value: None,
            is_text: false,
            is_default: false,
        };
        let mut finding = finding_at(tree, Rule::MissingKey, input.key, message, "Add a list of them.".into());
        finding.cure = Some(Cure::Keys(vec![options]));
        found.push(finding);
    }
}

fn add_filters(tree: &Tree, event: NodeId, found: &mut Vec<Finding<Rule>>) {
    let keys = entries(tree, event);
    let filled = |name: &str| {
        let mut keys = keys.iter().filter(|key| key.name == name);
        keys.find(|key| key.value.is_some_and(|value| is_filled(tree, value)))
    };
    for (name, other) in [
        ("branches", "branches-ignore"),
        ("tags", "tags-ignore"),
        ("paths", "paths-ignore"),
    ] {
        if let (Some(_), Some(key)) = (filled(name), filled(other)) {
            let message = format!("{} cannot stand beside {name}.", path_of(tree, key.key));
            let fix = format!("Write what is left out into {name}, with a ! in front.");
            found.push(finding_at(tree, Rule::Forbidden, key.key, message, fix));
        }
    }
}

fn is_filled(tree: &Tree, value: NodeId) -> bool {
    match tree.node(value).kind {
        Kind::Scalar => !tree.value(value).is_empty() && !tree.is_tagged(value, "null"),
        _ => tree.children(value).next().is_some(),
    }
}
