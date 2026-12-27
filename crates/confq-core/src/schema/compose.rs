//! What Compose refuses in a file and its schema does not say.

use super::circles::{Edge, circles};
use super::names::{Entry, among, entries, get, is_open, names_other_files, service_names};
use super::report::{Rule, finding_at};
use crate::lint::Finding;
use crate::suggest::{closest, path_of};
use crate::tree::{Kind, NodeId, Tree};
use std::collections::{HashMap, HashSet};

const PORT: &str = "A port is a number up to 65535 or a range such as 8000-8010, as in 8080:80 or 53:53/udp.";
const RANGES: &str = "Both ranges need the same length, as in 8000-8010:80-90.";
const SIZE: &str = "A size is a number with a unit such as k, m or g, as in 512m.";
const DURATION: &str = "A duration is a number with a unit such as s, m or h, as in 90s or 1m30s.";

/// If the file is perhaps not the `whole` project, only the forms of values are looked at.
pub(super) fn mistakes(tree: &Tree, whole: bool) -> Vec<Finding<Rule>> {
    let mut found = Vec::new();
    let is_whole = whole && !names_other_files(tree, super::Program::Compose);
    for root in tree.roots() {
        for place in ["services", "jobs"] {
            let services = get(tree, root, place).map(|map| entries(tree, map)).unwrap_or_default();
            for service in services.iter().filter_map(|service| service.value) {
                add_forms(tree, service, &mut found);
            }
            if is_whole {
                add_missing_images(tree, &services, &mut found);
                found.extend(circles(tree, &based_on(tree, &services)));
            }
        }
        if is_whole {
            found.extend(circles(tree, &needed(tree, root)));
        }
    }
    found
}

/// The values below these keys of a map, `*` stands for each item of a list.
fn values(tree: &Tree, keys: &[Entry], path: &str) -> Vec<NodeId> {
    let mut steps = path.split('.');
    let first = steps.next().and_then(|first| among(keys, first));
    let mut nodes = Vec::from_iter(first);
    for step in steps {
        let next = |node: NodeId| -> Vec<NodeId> {
            if step == "*" {
                let is_list = tree.node(node).kind == Kind::List;
                let items = tree.children(node).filter(|_| is_list);
                return items.filter_map(|item| tree.resolve(item).ok()).collect();
            }
            get(tree, node, step).into_iter().collect()
        };
        nodes = nodes.into_iter().flat_map(next).collect();
    }
    nodes
}

fn add_forms(tree: &Tree, service: NodeId, found: &mut Vec<Finding<Rule>>) {
    const SIZES: [&str; 8] = [
        "mem_limit",
        "mem_reservation",
        "memswap_limit",
        "shm_size",
        "build.shm_size",
        "deploy.resources.limits.memory",
        "deploy.resources.reservations.memory",
        "volumes.*.tmpfs.size",
    ];
    const DURATIONS: [&str; 11] = [
        "stop_grace_period",
        "healthcheck.interval",
        "healthcheck.timeout",
        "healthcheck.start_period",
        "healthcheck.start_interval",
        "deploy.update_config.delay",
        "deploy.update_config.monitor",
        "deploy.rollback_config.delay",
        "deploy.rollback_config.monitor",
        "deploy.restart_policy.delay",
        "deploy.restart_policy.window",
    ];
    let keys = entries(tree, service);
    let mut add = |paths: &[&str], what: &str, wrong: fn(&str) -> Option<&'static str>| {
        for node in paths.iter().flat_map(|path| values(tree, &keys, path)) {
            // the schema says what a list and an empty value are, and that a duration is no number
            let is_other = what == "duration" && !tree.is_tagged(node, "str");
            if is_open(tree, node) || tree.value(node).is_empty() || tree.is_tagged(node, "null") || is_other {
                continue;
            }
            if let Some(fix) = wrong(&tree.value(node)) {
                let message = format!("{} is no {what} that Compose can read.", path_of(tree, node));
                found.push(finding_at(tree, Rule::WrongForm, node, message, fix.into()));
            }
        }
    };
    add(&["ports.*"], "port", wrong_port);
    add(&SIZES, "size", |text| (!is_size(text)).then_some(SIZE));
    add(&DURATIONS, "duration", |text| (!is_duration(text)).then_some(DURATION));
}

/// Of a text such as `127.0.0.1:8080:80/tcp`.
fn wrong_port(text: &str) -> Option<&'static str> {
    let (ports, protocol) = text.split_once('/').unwrap_or((text, "tcp"));
    let is_known = matches!(protocol.to_ascii_lowercase().as_str(), "" | "tcp" | "udp" | "sctp");
    let mut parts = ports.rsplit(':');
    let inner = parts.next().and_then(range);
    let outer = parts.next().filter(|outer| !outer.is_empty());
    let (Some(inner), Some(outer), true) = (
        inner,
        outer.map_or(Some(None), |outer| range(outer).map(Some)),
        is_known,
    ) else {
        return Some(PORT);
    };
    let length = |(first, last): (u16, u16)| last - first;
    // Docker takes a free one of the outer ports for a single inner one
    let is_same = outer.is_none_or(|outer| length(inner) == 0 || length(inner) == length(outer));
    (!is_same).then_some(RANGES)
}

fn range(text: &str) -> Option<(u16, u16)> {
    let (first, last) = text.split_once('-').unwrap_or((text, text));
    let (first, last) = (first.parse().ok()?, last.parse().ok()?);
    (first <= last).then_some((first, last))
}

/// Such as `512m`, `1.5 GB` and `2e3`. A negative number stands for no limit.
fn is_size(text: &str) -> bool {
    if text.parse::<i64>().is_ok() {
        return true;
    }
    let is_unit = |sign: char| sign.is_ascii_alphabetic() && !matches!(sign, 'e' | 'E');
    let (number, unit) = text.split_at(text.find(is_unit).unwrap_or(text.len()));
    let number = number.strip_suffix(' ').unwrap_or(number);
    let unit = unit.to_ascii_lowercase();
    let is_known = match unit.strip_prefix(['k', 'm', 'g', 't', 'p']) {
        Some(rest) => matches!(rest, "" | "b" | "ib"),
        None => matches!(unit.as_str(), "" | "b"),
    };
    is_known && !number.starts_with(['-', '+']) && number.parse::<f64>().is_ok()
}

/// Such as `1m30s`, `1.5h` and `2d`.
fn is_duration(text: &str) -> bool {
    const UNITS: [&str; 9] = ["ns", "us", "\u{b5}s", "\u{3bc}s", "ms", "s", "m", "h", "d"];
    let mut rest = text.strip_prefix(['-', '+']).unwrap_or(text);
    if rest == "0" {
        return true;
    }
    let is_part = |sign: char| sign.is_ascii_digit() || sign == '.';
    while !rest.is_empty() {
        let (number, behind) = rest.split_at(rest.find(|sign| !is_part(sign)).unwrap_or(rest.len()));
        let (unit, next) = behind.split_at(behind.find(is_part).unwrap_or(behind.len()));
        if number.parse::<f64>().is_err() || !(UNITS.contains(&unit) || unit == "w") {
            return false;
        }
        rest = next;
    }
    !text.is_empty()
}

/// The service that a service `extends`, and where that is written.
fn base_of(tree: &Tree, service: NodeId) -> Option<NodeId> {
    let extends = get(tree, service, "extends")?;
    let name = match tree.node(extends).kind {
        Kind::Map => get(tree, extends, "service")?,
        _ => extends,
    };
    (!is_open(tree, name)).then_some(name)
}

fn based_on(tree: &Tree, services: &[Entry]) -> Vec<Edge> {
    let edge = |service: &Entry| {
        let node = base_of(tree, service.value?)?;
        Some(Edge {
            from: service.name.to_string(),
            to: tree.value(node).into_owned(),
            node,
        })
    };
    services.iter().filter_map(edge).collect()
}

/// Everything for which Compose starts another service first.
fn needed(tree: &Tree, root: NodeId) -> Vec<Edge> {
    let names = service_names(tree, root).into_iter();
    let started = names.filter(|used| !used.is_base && !is_open(tree, used.node));
    let edge = |used: super::names::ServiceName| Edge {
        from: used.service,
        to: used.name,
        node: used.node,
    };
    started.map(edge).collect()
}

fn add_missing_images(tree: &Tree, services: &[Entry], found: &mut Vec<Finding<Rule>>) {
    const NEEDED: [&str; 3] = ["image", "build", "provider"];
    let by_name: HashMap<&str, NodeId> = services
        .iter()
        .filter_map(|service| Some((&*service.name, service.value?)))
        .collect();
    for service in services {
        let (mut open, mut seen) = (service.value, HashSet::new());
        let mut is_missing = false;
        while let Some(value) = open.filter(|value| seen.insert(*value)) {
            let keys = entries(tree, value);
            // a typing mistake is a finding of its own, and a profile can be one that nobody starts
            let has = |key: &Entry| {
                NEEDED.contains(&&*key.name)
                    || closest(&key.name, NEEDED).is_some()
                    || key.name == "profiles"
                    || is_open(tree, key.key)
            };
            is_missing = tree.node(value).kind == Kind::Map && !tree.has_own_tag(value) && !keys.iter().any(has);
            let base = base_of(tree, value).filter(|_| is_missing);
            open = base.and_then(|base| by_name.get(&*tree.value(base)).copied());
            // a base that is not there and a circle are findings of their own
            is_missing &= base.is_none() || open.is_some_and(|open| !seen.contains(&open));
        }
        if is_missing {
            let message = format!("{} needs the key image or build.", path_of(tree, service.key));
            found.push(finding_at(
                tree,
                Rule::MissingKey,
                service.key,
                message,
                "Add one of them.".into(),
            ));
        }
    }
}
