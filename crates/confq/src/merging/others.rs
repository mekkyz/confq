//! Looks for mistakes in what git joined in a TOML, HCL, `.env` or INI file.

use super::Version;
use confq_core::Language;
use confq_core::lint::{Finding, Rule, lint_all_in};
use confq_core::text::decode;

/// What is wrong in the joined text.
pub(super) enum Found {
    /// None of the three versions has this mistake.
    Mistake(String),
    /// One of them could not be read before.
    Unclear(String),
    Nothing,
}

pub(super) fn look(versions: &[Version; 3], joined: &[u8], language: Language) -> Found {
    let mut before = Vec::new();
    for (name, version) in ["the base", "ours", "theirs"].into_iter().zip(versions) {
        let found = mistakes(&version.content, language);
        // the first mistake of this kind hides all others
        if let Some(mistake) = found.iter().find(|one| hides_others(one, language)) {
            return Found::Unclear(format!("{name} has a mistake in line {}", mistake.place.line));
        }
        before.push(found);
    }
    let after = mistakes(joined, language);
    let count = |all: &[Finding], name: &str| all.iter().filter(|one| name_of(one) == name).count();
    let is_new = |mistake: &&Finding| {
        let name = name_of(mistake);
        let [base, ours, theirs] = [0, 1, 2].map(|at| before.get(at).map_or(0, |all| count(all, name)));
        let known = ours.max(theirs).max((ours + theirs).saturating_sub(base));
        count(&after, name) > known
    };
    match after.iter().rfind(is_new) {
        Some(mistake) => {
            let message = mistake.message.trim_end_matches('.');
            let line = mistake.place.line;
            Found::Mistake(format!("line {line} has a mistake that no version had: {message}"))
        }
        None => Found::Nothing,
    }
}

fn hides_others(mistake: &Finding, language: Language) -> bool {
    mistake.rule == Rule::Syntax || !matches!(language, Language::Settings(_))
}

fn mistakes(content: &[u8], language: Language) -> Vec<Finding> {
    let Ok(text) = decode(content) else {
        return Vec::new();
    };
    let mut found = lint_all_in(text.as_bytes(), language, &[]).findings;
    found.retain(|one| matches!(one.rule, Rule::Syntax | Rule::DuplicateKey));
    found
}

/// The same for the same key, because the numbers of the lines change.
fn name_of(mistake: &Finding) -> &str {
    let (name, _) = mistake.message.split_once(" is there already").unwrap_or_default();
    name
}
