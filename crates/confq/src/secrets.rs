//! What an agent behind `confq mcp` only gets if it asks for exactly one value, or not at all. In a terminal, nothing of this counts.

use crate::fence;
use crate::search::hides_values;
use confq_core::lint::Finding;
use confq_core::text::Place;
use confq_core::{Kind, NodeId, Path, Tree};
use std::collections::HashSet;
use std::io::{Error, Result};

/// Files with names for their passwords. A name with a folder is only meant there.
const WITH_NAMES: [&str; 18] = [
    ".docker/config.json",
    ".dockercfg",
    ".dockerconfigjson",
    ".dockerconfig.json",
    ".kube/config",
    "kubeconfig",
    "kubeconfig.yml",
    "kubeconfig.yaml",
    "credentials",
    "credentials.toml",
    "credentials.json",
    "credentials.tfrc.json",
    ".terraformrc",
    "gh/hosts.yml",
    "secrets.yml",
    "secrets.yaml",
    "secrets.json",
    "secrets.toml",
];

/// Files that are only passwords or keys, so there is no name to show.
const WITHOUT_NAMES: [&str; 13] = [
    ".netrc",
    "_netrc",
    ".pgpass",
    "pgpass.conf",
    ".git-credentials",
    ".htpasswd",
    ".vault-token",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "id_ecdsa_sk",
    "id_ed25519_sk",
];

const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

fn is_one_of(names: &[&str], place: &str) -> bool {
    let place = place.replace('\\', "/").to_lowercase();
    let is_same = |name: &&str| {
        place
            .strip_suffix(name)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
    };
    names.iter().any(is_same)
}

/// The name, and where it leads through links.
fn is_named(names: &[&str], place: &str) -> bool {
    let real = || std::fs::canonicalize(place).is_ok_and(|real| is_one_of(names, &real.to_string_lossy()));
    fence::is_closed() && (is_one_of(names, place) || real())
}

/// True for a file whose values are all hidden, such as the settings of Docker with its passwords.
pub(crate) fn has_only_names(place: &str) -> bool {
    is_named(&WITH_NAMES, place)
}

/// An error for a file that is one large password.
pub(crate) fn check_reading(place: &str, content: &[u8]) -> Result<()> {
    if !fence::is_closed() {
        return Ok(());
    }
    let start = content.get(..200).unwrap_or(content);
    let start = String::from_utf8_lossy(start);
    let first = start.trim_start().lines().next().unwrap_or_default();
    if KEYS.iter().any(|key| first.starts_with(key)) && has_key(first) {
        return Err(Error::other("it is a private key, and confq mcp shows none"));
    }
    if is_named(&WITHOUT_NAMES, place) {
        return Err(Error::other(
            "it has only passwords or a key in it, and confq mcp shows none",
        ));
    }
    Ok(())
}

/// How a private key starts, the second one is of PuTTY.
const KEYS: [&str; 2] = ["-----BEGIN ", "PuTTY-User-Key-File"];

/// True if there is a private key anywhere in the text, such as one with spaces in front of it in a file inside of a value.
fn has_key(text: &str) -> bool {
    let [start, putty] = KEYS;
    let is_private = |name: &str| {
        let line = name.lines().next().unwrap_or_default();
        line.split("-----").next().unwrap_or_default().contains("PRIVATE KEY")
    };
    text.contains(putty) || text.split(start).skip(1).any(is_private)
}

/// The values of a file that are not shown.
#[derive(Default)]
pub(crate) struct Secrets {
    is_all: bool,
    /// These values and all below them.
    hidden: HashSet<NodeId>,
    /// The maps and lists that have one of them in it.
    around: HashSet<NodeId>,
    /// Where one of both starts.
    starts: HashSet<usize>,
}

impl Secrets {
    pub(crate) fn of(tree: &Tree) -> Secrets {
        let mut secrets = Secrets {
            is_all: tree.hides_values(),
            ..Secrets::default()
        };
        let mut open = if fence::is_closed() { parts(tree) } else { Vec::new() };
        while let Some(id) = open.pop() {
            for above in std::iter::successors(tree.parent(id), |id| tree.parent(*id)) {
                if !secrets.around.insert(above) {
                    break;
                }
            }
            if secrets.hidden.insert(id) {
                open.extend(tree.children(id));
                open.extend(tree.resolve(id).ok().filter(|real| *real != id));
            }
        }
        let all = secrets.hidden.iter().chain(&secrets.around);
        secrets.starts = all.map(|id| tree.node(*id).outer_start as usize).collect();
        secrets
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.is_all && self.hidden.is_empty()
    }

    pub(crate) fn hides(&self, value: NodeId) -> bool {
        self.is_all || self.hidden.contains(&value)
    }

    /// True if there is such a value at this path or below it.
    pub(crate) fn hides_at(&self, tree: &Tree, document: usize, path: &Path) -> bool {
        let is_there = |id: NodeId| self.hidden.contains(&id) || self.around.contains(&id);
        self.is_all || !self.is_empty() && tree.find(document, path).is_ok_and(|found| is_there(found.value))
    }

    /// True if such a value starts here, or a map or a list with one. Without a place, nobody knows.
    pub(crate) fn hides_place(&self, place: Option<Place>) -> bool {
        self.is_all || !self.is_empty() && place.is_none_or(|place| self.starts.contains(&place.offset))
    }
}

/// Takes the messages away that name such a value. Only for `confq mcp`.
pub(crate) fn hide_in<AnyRule>(place: &str, tree: &Tree, findings: &mut [Finding<AnyRule>]) {
    if !fence::is_closed() {
        return;
    }
    let is_quiet = hides_values(place);
    let secrets = Secrets::of(tree);
    if !is_quiet && secrets.is_empty() {
        return;
    }
    let mut values = single_values(tree);
    values.retain(|(_, value)| is_quiet || secrets.hides(*value));
    for finding in findings {
        let next = values.partition_point(|(start, _)| *start <= finding.place.offset);
        let before = next.checked_sub(1).and_then(|before| values.get(before));
        let behind = values.get(next).filter(|(start, _)| *start < finding.end.offset);
        for (_, value) in before.into_iter().chain(behind) {
            hide_value(finding, &tree.value(tree.resolve(*value).unwrap_or(*value)));
        }
    }
}

fn hide_value<AnyRule>(finding: &mut Finding<AnyRule>, text: &str) {
    let names_it = |message: &str| !text.is_empty() && message.contains(text);
    if names_it(&finding.message) {
        finding.message = "This value can be a password, so the message about it is not shown.".into();
    }
    if names_it(&finding.fix) {
        finding.fix = "If it is a text, write it in quotes.".into();
    }
}

/// All values but maps and lists, each with the start of its key or of itself, sorted by that.
fn single_values(tree: &Tree) -> Vec<(usize, NodeId)> {
    let start = |id: NodeId| tree.node(id).outer_start as usize;
    let mut values = Vec::new();
    for root in tree.documents().iter().filter_map(|document| document.root) {
        values.push((start(root), root));
        for id in tree.below(root) {
            match tree.node(id).kind {
                Kind::Map => values.extend(tree.entries(id).map(|(key, value)| (start(key), value))),
                Kind::List => values.extend(tree.children(id).map(|item| (start(item), item))),
                Kind::Scalar | Kind::Alias => {}
            }
        }
    }
    values.retain(|(_, value)| !tree.node(*value).is_collection());
    values.sort_by_key(|(start, _)| *start);
    values
}

/// The parts of a tree with passwords: what is in a Secret of Kubernetes, the users of a kubeconfig, the logins of Docker and private keys.
fn parts(tree: &Tree) -> Vec<NodeId> {
    let text = tree.text();
    let has = |word: &str| text.contains(word);
    let (has_secret, has_logins, has_keys) = (has("Secret"), has("auths"), KEYS.into_iter().any(has));
    let mut parts = Vec::new();
    let mut add = |value: NodeId| parts.push(value);
    for root in tree.documents().iter().filter_map(|document| document.root) {
        if text_at(tree, root, "kind").is_some_and(|kind| kind == "Config") {
            entry(tree, root, "users").into_iter().for_each(&mut add);
        }
        if has_logins {
            entry(tree, root, "auths").into_iter().for_each(&mut add);
        }
        if !has_secret && !has_keys {
            continue;
        }
        for id in tree.below(root) {
            match tree.node(id).kind {
                Kind::Map if has_secret && text_at(tree, id, "kind").is_some_and(|kind| kind == "Secret") => {
                    let annotations = entry(tree, id, "metadata").and_then(|about| entry(tree, about, "annotations"));
                    let copy = annotations.and_then(|annotations| entry(tree, annotations, LAST_APPLIED));
                    let values = ["data", "stringData"]
                        .into_iter()
                        .filter_map(|key| entry(tree, id, key));
                    values.chain(copy).for_each(&mut add);
                }
                Kind::Scalar if has_keys && has_key(&tree.value(id)) => add(id),
                _ => {}
            }
        }
    }
    parts
}

fn entry(tree: &Tree, map: NodeId, key: &str) -> Option<NodeId> {
    let mut entries = tree.entries(tree.resolve(map).ok()?);
    let (_, value) = entries.find(|(name, _)| tree.key_name(*name).is_some_and(|name| name == key))?;
    Some(value)
}

fn text_at(tree: &Tree, map: NodeId, key: &str) -> Option<String> {
    let value = tree.resolve(entry(tree, map, key)?).ok()?;
    (tree.node(value).kind == Kind::Scalar).then(|| tree.value(value).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use confq_core::parse;

    #[test]
    fn the_name_says_if_a_file_has_passwords() {
        for name in [
            ".docker/config.json",
            "home/.Docker/config.json",
            "home\\.kube\\config",
            "KUBECONFIG",
            "a/secrets.yaml",
        ] {
            assert!(is_one_of(&WITH_NAMES, name), "{name}");
        }
        for name in [
            "config.json",
            "docker/config.json",
            "my-secrets.yaml",
            "compose.yml",
            "config",
        ] {
            assert!(!is_one_of(&WITH_NAMES, name), "{name}");
        }
        assert!(is_one_of(&WITHOUT_NAMES, "home/.ssh/id_ed25519"));
        assert!(!is_one_of(&WITHOUT_NAMES, "home/.ssh/id_ed25519.pub"));
    }

    #[test]
    fn the_text_says_which_values_are_hidden() {
        let key = "-----BEGIN RSA PRIVATE KEY-----";
        for (text, expected) in [
            ("kind: Secret\ndata: {a: x}\nstringData:\n  b: x\ntype: Opaque\n", 2),
            ("kind: Secret\nx: &d {a: x}\ndata: *d\n", 1),
            (
                "kind: List\nitems:\n- kind: Secret\n  data: {a: x}\n- kind: ConfigMap\n  data: {a: y}\n",
                1,
            ),
            ("kind: ConfigMap\ndata: {a: Secret}\n", 0),
            ("kind: SealedSecret\nspec: {encryptedData: {a: x}}\n", 0),
            ("kind: Config\nusers: [{name: a, user: {token: x}}]\n", 1),
            ("{\"auths\": {\"r.io\": {\"auth\": \"x\"}}}\n", 1),
            (&format!("tls: |\n  {key}\n  x\nother: a PRIVATE KEY\n"), 1),
            (&format!("a: |\n  tls:\n    {key}\nb: [\"KEY={key}\\nx\"]\n"), 2),
            ("a: \"-----BEGIN RSA PRIVATE\n  KEY-----\"\n", 1),
            ("a: PuTTY-User-Key-File-3\n", 1),
            ("a: -----BEGIN CERTIFICATE----- and no PRIVATE KEY\n", 0),
            (
                &format!("kind: Secret\nmetadata: {{annotations: {{{LAST_APPLIED}: x}}}}\n"),
                1,
            ),
        ] {
            assert_eq!(parts(&parse(text)).len(), expected, "{text}");
        }
    }

    #[test]
    fn a_message_belongs_to_the_value_where_it_starts() {
        let text = "a: 1\nb: [x, {c: 2}]\nd: *e\n";
        let tree = parse(text);
        let found: Vec<(usize, &str)> = single_values(&tree)
            .into_iter()
            .map(|(start, id)| (start, tree.raw(tree.node(id).span)))
            .collect();
        assert_eq!(found, [(0, "1"), (9, "x"), (13, "2"), (20, "*e")]);
    }
}
