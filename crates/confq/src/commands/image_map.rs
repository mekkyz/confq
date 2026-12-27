//! Images that are a map, for `set --tag`: `repository` and `tag` in the values of Helm, `name` and `newTag` for Kustomize.

use super::image_tag::{Fit, NewTag, has_tag};
use confq_core::{Kind, NodeId, Path, Step, Tree};

/// The key of the name and the one of the tag beside it.
const FORMS: [[&str; 2]; 2] = [["repository", "tag"], ["name", "newTag"]];

/// The parts of an image in a map.
pub(super) struct ImageMap {
    /// The name can be written in more than one way, such as with its registry.
    names: Vec<String>,
    tag: Part,
    digest: Option<Part>,
}

struct Part {
    path: Path,
    node: NodeId,
    text: String,
}

/// What a new tag means for an image in a map.
pub(super) enum MapFit {
    /// The same as for an image in one text, but never [`Fit::Yes`].
    Other(Fit),
    /// The keys with their new values.
    Yes(Vec<(Path, String)>),
    /// The key `digest` would keep the old image.
    KeepsDigest,
    /// The new tag has a digest, and no key is there for it.
    NoDigest,
}

impl ImageMap {
    /// `None` for all other maps.
    pub(super) fn read(tree: &Tree, document: usize, path: &Path) -> Option<ImageMap> {
        let part = |key: &str| {
            let path = path.join(Step::Key(key.into()));
            let node = tree.resolve(tree.find(document, &path).ok()?.value).ok()?;
            let text = match &*tree.type_name(node) {
                "null" => String::new(),
                _ => tree.value(node).into_owned(),
            };
            (tree.node(node).kind == Kind::Scalar).then_some(Part { path, node, text })
        };
        let text = |key: &str| part(key).map(|part| part.text).filter(|text| !text.is_empty());
        let [(name, tag)] = FORMS
            .iter()
            .filter_map(|[name, tag]| Some((text(name)?, part(tag)?)))
            .collect::<Vec<_>>()
            .try_into()
            .ok()?;
        if has_tag(&name) {
            return None;
        }
        // Kustomize looks for `name` and writes `newName`
        let with_registry = text("registry").map(|registry| format!("{registry}/{name}"));
        Some(ImageMap {
            names: [Some(name), with_registry, text("newName")]
                .into_iter()
                .flatten()
                .collect(),
            tag,
            digest: part("digest"),
        })
    }

    /// The value that changes. An alias can lead to it from several places.
    pub(super) fn node(&self) -> NodeId {
        self.tag.node
    }

    /// False if an alias or a merge key leads to the tag.
    pub(super) fn is_written_here(&self, tree: &Tree, document: usize) -> bool {
        tree.locate_value(self.tag.node) == (document, self.tag.path.clone())
    }

    pub(super) fn fit(&self, new: &NewTag) -> MapFit {
        let old_digest = self
            .digest
            .as_ref()
            .map(|digest| digest.text.as_str())
            .unwrap_or_default();
        let image = |name: &String| {
            let tag = if self.tag.text.is_empty() { "" } else { ":" };
            let digest = if old_digest.is_empty() { "" } else { "@" };
            format!("{name}{tag}{}{digest}{old_digest}", self.tag.text)
        };
        let mut fits = self.names.iter().map(|name| new.fit(&image(name)));
        let fit = fits.find(|fit| *fit != Fit::No).unwrap_or(Fit::No);
        if !matches!(fit, Fit::Yes { .. }) {
            return MapFit::Other(fit);
        }
        let tag = (self.tag.path.clone(), new.tag().to_string());
        match (&self.digest, new.digest()) {
            (Some(_), None) if !old_digest.is_empty() => MapFit::KeepsDigest,
            (_, None) => MapFit::Yes(vec![tag]),
            (Some(digest), Some(new)) => MapFit::Yes(vec![tag, (digest.path.clone(), new.to_string())]),
            (None, Some(_)) => MapFit::NoDigest,
        }
    }
}
