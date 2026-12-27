//! What an agent behind `confq mcp` only gets if it asks for exactly one value, or not at all. In a terminal, nothing of this counts.

use crate::fence;
use crate::search::hides_values;
use confq_core::lint::Finding;
use confq_core::{Kind, NodeId, Path, Tree};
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
    if is_key(String::from_utf8_lossy(start).trim_start()) {
        return Err(Error::other("it is a private key, and confq mcp shows none"));
    }
    if is_named(&WITHOUT_NAMES, place) {
        return Err(Error::other(
            "it has only passwords or a key in it, and confq mcp shows none",
        ));
    }
    Ok(())
}

fn is_key(text: &str) -> bool {
    let first = text.lines().next().unwrap_or_default();
    first.starts_with("-----BEGIN ") && first.contains("PRIVATE KEY") || first.starts_with("PuTTY-User-Key-File")
}

/// The values of a file that are not shown.
#[derive(Default)]
pub(crate) struct Secrets {
    is_all: bool,
    /// Everything below one of these is hidden.
    parts: Vec<NodeId>,
}

impl Secrets {
    pub(crate) fn of(tree: &Tree) -> Secrets {
        let is_wanted = fence::is_closed();
        Secrets {
            is_all: tree.hides_values(),
            parts: if is_wanted { parts(tree) } else { Vec::new() },
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        !self.is_all && self.parts.is_empty()
    }

    pub(crate) fn hides(&self, tree: &Tree, value: NodeId) -> bool {
        self.is_all || self.is_below_part(tree, value)
    }

    fn is_below_part(&self, tree: &Tree, value: NodeId) -> bool {
        if self.parts.is_empty() {
            return false;
        }
        let mut around = std::iter::successors(Some(value), |id| tree.parent(*id));
        around.any(|id| self.parts.contains(&id))
    }

    /// True if there is such a value at this path, or below it, in one of the documents.
    pub(crate) fn hides_at(&self, tree: &Tree, path: &Path) -> bool {
        let is_there = |value: NodeId| {
            let has_part =
                |part: &NodeId| std::iter::successors(Some(*part), |id| tree.parent(*id)).any(|id| id == value);
            self.is_below_part(tree, value) || self.parts.iter().any(has_part)
        };
        let mut found = (0..tree.documents().len()).filter_map(|number| tree.find(number, path).ok());
        self.is_all || !self.parts.is_empty() && found.any(|found| is_there(found.value))
    }
}

/// Takes the messages away that name such a value. Only for `confq mcp`.
pub(crate) fn hide_in<AnyRule>(place: &str, tree: &Tree, findings: &mut [Finding<AnyRule>]) {
    if !fence::is_closed() {
        return;
    }
    let is_quiet = hides_values(place);
    let secrets = Secrets::of(tree);
    for finding in findings.iter_mut().filter(|_| is_quiet || !secrets.is_empty()) {
        let there = tree.locate_line(finding.place.line, Some(finding.place.column));
        let Ok(found) = there.and_then(|(document, path)| tree.find(document, &path)) else {
            continue;
        };
        let value = found.value;
        if tree.node(value).is_collection() || !is_quiet && !secrets.hides(tree, value) {
            continue;
        }
        let text = tree.value(value);
        let names_it = |message: &str| !text.is_empty() && message.contains(&*text);
        if names_it(&finding.message) {
            finding.message = "This value can be a password, so the message about it is not shown.".into();
        }
        if names_it(&finding.fix) {
            finding.fix = "If it is a text, write it in quotes.".into();
        }
    }
}

/// The parts of a tree with passwords: what is in a Secret of Kubernetes, the users of a kubeconfig, the logins of Docker and private keys.
fn parts(tree: &Tree) -> Vec<NodeId> {
    let text = tree.text();
    let has = |word: &str| text.contains(word);
    let (has_secret, has_key) = (has("Secret"), has("PRIVATE KEY"));
    let mut parts = Vec::new();
    let mut add = |value: NodeId| {
        parts.push(value);
        parts.extend(tree.resolve(value).ok().filter(|real| *real != value));
    };
    for root in tree.documents().iter().filter_map(|document| document.root) {
        if text_at(tree, root, "kind").is_some_and(|kind| kind == "Config") {
            entry(tree, root, "users").into_iter().for_each(&mut add);
        }
        if has("auths") {
            entry(tree, root, "auths").into_iter().for_each(&mut add);
        }
        if !has_secret && !has_key {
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
                Kind::Scalar if has_key && tree.value(id).lines().any(is_key) => add(id),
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
            ("kind: Secret\nx: &d {a: x}\ndata: *d\n", 2),
            (
                "kind: List\nitems:\n- kind: Secret\n  data: {a: x}\n- kind: ConfigMap\n  data: {a: y}\n",
                1,
            ),
            ("kind: ConfigMap\ndata: {a: Secret}\n", 0),
            ("kind: SealedSecret\nspec: {encryptedData: {a: x}}\n", 0),
            ("kind: Config\nusers: [{name: a, user: {token: x}}]\n", 1),
            ("{\"auths\": {\"r.io\": {\"auth\": \"x\"}}}\n", 1),
            (&format!("tls: |\n  {key}\n  x\nother: a PRIVATE KEY\n"), 1),
            (
                &format!("kind: Secret\nmetadata: {{annotations: {{{LAST_APPLIED}: x}}}}\n"),
                1,
            ),
        ] {
            assert_eq!(parts(&parse(text)).len(), expected, "{text}");
        }
    }
}
