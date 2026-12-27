//! Names that a file uses and does not have, if no other file can have them.

use super::built_in::BuiltIn;
use crate::fence;
use crate::output::plural;
use confq_core::lint::Finding;
use confq_core::schema::{Program, Rule, other_mistakes, unknown_names};
use confq_core::{Tree, is_yaml_name};
use std::path::{Path, PathBuf};

/// Objects of Kubernetes are compared by their kinds.
pub(super) fn program_of(schema: BuiltIn) -> Option<Program> {
    match schema {
        BuiltIn::Workflow => Some(Program::Workflow),
        BuiltIn::Compose => Some(Program::Compose),
        BuiltIn::GitLab => Some(Program::GitLab),
        BuiltIn::Kubernetes | BuiltIn::Kustomize | BuiltIn::Action | BuiltIn::Chart | BuiltIn::Dependabot => None,
        BuiltIn::Cargo | BuiltIn::Pyproject => None,
    }
}

/// Names that are not in a file and no findings, because another file can have them.
pub(super) struct LeftOut {
    count: usize,
    /// The other file, if one was found.
    other: Option<String>,
}

impl LeftOut {
    pub(super) fn note(&self, file: &str) -> String {
        let count = plural(self.count, "mistake");
        let other = self.other.as_deref().unwrap_or("another file");
        let (are, them) = if self.count == 1 { ("is", "it") } else { ("are", "them") };
        format!("{file}: {count} with names or images {are} left out, because {other} can repair {them}")
    }
}

/// `is_whole` says that no other file belongs to this one.
pub(super) fn add_unknown_names(
    schema: BuiltIn,
    (file, is_whole): (&str, bool),
    tree: &Tree,
    findings: &mut Vec<Finding<Rule>>,
) -> Option<LeftOut> {
    let program = program_of(schema)?;
    // GitLab looks for this name by itself, and other files are parts
    let is_first = || Path::new(file).file_name().is_some_and(|name| name == ".gitlab-ci.yml");
    if program == Program::GitLab && !is_whole && !is_first() {
        return None;
    }
    let all = |whole| {
        [
            unknown_names(tree, program, whole),
            other_mistakes(tree, program, whole),
        ]
        .concat()
    };
    let (mut found, mut left_out) = (all(true), None);
    if program == Program::Compose && !is_whole && !found.is_empty() {
        let count = found.len();
        match others_around(file) {
            Others::None => {}
            Others::Beside => found = all(false),
            Others::Close(other) => {
                found = other_mistakes(tree, program, false);
                let count = count.saturating_sub(found.len());
                left_out = (count > 0).then_some(LeftOut { count, other });
            }
        }
    }
    findings.extend(found);
    findings.sort_by_key(|finding| finding.place.offset);
    left_out
}

/// Other Compose files that can belong to the same project, because `docker compose -f` puts files together.
enum Others {
    None,
    /// In a folder next to the one of the file. Often they are other projects.
    Beside,
    /// Such as `compose.prod.yml` in the same folder, or any one in the folder above. With its name, if there is one.
    Close(Option<String>),
}

fn others_around(file: &str) -> Others {
    let Ok(file) = std::path::absolute(file) else {
        return Others::Close(None);
    };
    let (Some(folder), Some(name)) = (file.parent(), file.file_name().and_then(|name| name.to_str())) else {
        return Others::Close(None);
    };
    let above = folder.parent().map(names_in).unwrap_or_default();
    // it can say which files belong together
    let is_named = || std::fs::read_to_string(folder.join(".env")).is_ok_and(|text| text.contains("COMPOSE_FILE"));
    let mut names = names_in(folder);
    names.sort();
    names.retain(|other| other != name && (is_part(other) || !is_whole(name) && is_whole(other)));
    if !is_whole(name) || !names.is_empty() {
        return Others::Close(names.into_iter().next());
    }
    if is_named() {
        return Others::Close(Some("a file that .env names".into()));
    }
    if let Some(other) = above.iter().find(|other| is_whole(other) || is_part(other)) {
        return Others::Close(Some(format!("../{other}")));
    }
    let beside = above.iter().filter_map(|name| Some(folder.parent()?.join(name)));
    let mut beside = beside.filter(|other| other != folder && other.is_dir());
    let has_one = |other: PathBuf| names_in(&other).iter().any(|name| is_whole(name) || is_part(name));
    if beside.any(has_one) {
        Others::Beside
    } else {
        Others::None
    }
}

fn names_in(folder: &Path) -> Vec<String> {
    let folder = Some(folder).filter(|folder| fence::is_open(folder));
    let entries = folder
        .map(std::fs::read_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(Result::ok);
    entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

/// True for a name that Compose looks for by itself.
fn is_whole(name: &str) -> bool {
    matches!(
        name,
        "compose.yml" | "compose.yaml" | "docker-compose.yml" | "docker-compose.yaml"
    )
}

/// True for a name such as `compose.prod.yml`.
fn is_part(name: &str) -> bool {
    let rest = name.strip_prefix("docker-").unwrap_or(name).strip_prefix("compose");
    is_yaml_name(name) && !is_whole(name) && rest.is_some_and(|rest| rest.starts_with(['.', '-', '_']))
}
