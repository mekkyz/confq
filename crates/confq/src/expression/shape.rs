//! How the steps of an expression belong together: which ones lead to a part of the document, and which ones keep all of it.

use super::program::{Mistake, place};
use jaq_core::load::lex::{StrPart, Tok, Token};
use jaq_core::load::span;

const CHANGES: [&str; 8] = ["=", "|=", "+=", "-=", "*=", "/=", "%=", "//="];
const LEAD_TO_PARTS: [&str; 6] = ["first", "last", "nth", "limit", "getpath", "recurse"];

/// What an expression for a change would do with the rest of the document.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) struct Shape {
    /// True if a change comes behind a step to a part, as in `.users[] | .age = 18`.
    pub(super) is_part: bool,
    /// The right form of such an expression.
    pub(super) right: Option<String>,
    /// True if each step is a change, so that whatever goes was meant.
    pub(super) keeps_rest: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// The place of its sign.
    Change(usize),
    Delete,
    /// Only a part of the document is left behind it.
    Part,
    /// The same document, or nothing.
    Same,
    Other,
}

type Tokens<'code> = [Token<&'code str>];

impl Shape {
    pub(super) fn of(code: &str, tokens: &Tokens) -> Shape {
        let steps = split(tokens);
        let kinds: Vec<Step> = steps.iter().map(|step| kind(code, step)).collect();
        let keeps_rest = kinds
            .iter()
            .all(|kind| matches!(kind, Step::Change(_) | Step::Delete | Step::Same));
        let is_change = |kind: &Step| matches!(kind, Step::Change(_) | Step::Delete);
        let mut behind = kinds.iter().skip_while(|kind| **kind != Step::Part);
        Shape {
            is_part: behind.any(is_change),
            right: right_form(code, &steps, &kinds),
            keeps_rest,
        }
    }
}

/// The steps between the signs `|` that are not in brackets or between `if` and `end`.
fn split<'tokens, 'code>(tokens: &'tokens Tokens<'code>) -> Vec<&'tokens Tokens<'code>> {
    let (mut depth, mut is_definition) = (0usize, false);
    tokens
        .split(|Token(word, _)| {
            match *word {
                "if" => depth += 1,
                "end" => depth = depth.saturating_sub(1),
                "def" => is_definition = true,
                ";" => is_definition = false,
                _ => {}
            }
            *word == "|" && depth == 0 && !is_definition
        })
        .collect()
}

fn kind(code: &str, step: &Tokens) -> Step {
    let Some(Token(first, _)) = step.first() else {
        return Step::Other;
    };
    if matches!(*first, "def" | "if" | "reduce" | "foreach" | "label")
        || step.iter().any(|Token(word, _)| *word == "as")
    {
        return Step::Other;
    }
    if let Some(Token(sign, _)) = step
        .iter()
        .find(|Token(word, kind)| is_sign(kind) && CHANGES.contains(word))
    {
        return Step::Change(span(code, sign).start);
    }
    if step
        .iter()
        .any(|Token(word, kind)| is_sign(kind) && !word.starts_with('.') && !matches!(*word, "?" | ":"))
    {
        return Step::Other;
    }
    if let [Token(_, Tok::Block(inside))] = step
        && first.starts_with('(')
    {
        // the closing bracket is one of the tokens
        let inside = split(inside.split_last().map_or(&[], |(_, inside)| inside));
        let kinds: Vec<Step> = inside.iter().map(|step| kind(code, step)).collect();
        let is_path = kinds.iter().all(|kind| matches!(kind, Step::Part | Step::Same));
        return if is_path && kinds.contains(&Step::Part) {
            Step::Part
        } else {
            Step::Other
        };
    }
    match (*first, step.len()) {
        ("del" | "delpaths", 2) => Step::Delete,
        (".", 1) | ("select", 2) => Step::Same,
        (first, _) if first.starts_with('.') || LEAD_TO_PARTS.contains(&first) => Step::Part,
        _ => Step::Other,
    }
}

fn is_sign(kind: &Tok<&str>) -> bool {
    matches!(kind, Tok::Sym)
}

/// The part of the code from one token to another one.
fn between<'code>(code: &'code str, start: &Token<&str>, end: usize) -> &'code str {
    code.get(span(code, start.0).start..end).unwrap_or_default().trim_end()
}

fn right_form(code: &str, steps: &[&Tokens], kinds: &[Step]) -> Option<String> {
    let part = kinds.iter().position(|kind| *kind == Step::Part)?;
    let behind = kinds.get(part..)?;
    let change = part
        + behind
            .iter()
            .position(|kind| !matches!(kind, Step::Part | Step::Same))?;
    let (first, step) = (steps.get(part)?.first()?, steps.get(change)?);
    let start = step.first()?;
    let before = code.get(..span(code, first.0).start)?;
    // up to the sign | in front of the change
    let path = between(code, first, span(code, start.0).start)
        .strip_suffix('|')?
        .trim_end();
    if change + 1 < kinds.len() {
        let rest = code.get(span(code, start.0).start..)?.trim_end();
        let is_change = matches!(kinds.get(change)?, Step::Change(_) | Step::Delete);
        return is_change.then(|| format!("{before}({path}) |= ({rest})"));
    }
    match kinds.get(change)? {
        Step::Change(sign) => {
            let target = between(code, start, *sign);
            Some(format!("{before}({path} | {target}) {}", code.get(*sign..)?.trim_end()))
        }
        Step::Delete => {
            let block = step.get(1)?.0;
            let inside = block.strip_prefix('(')?.strip_suffix(')')?;
            Some(format!("{before}del({path} | {inside})"))
        }
        _ => None,
    }
}

/// Without the flag, a variable would be null, and nobody would notice.
pub(super) fn check_variables(code: &str, tokens: &Tokens, given: &[&str]) -> Result<(), Mistake> {
    let mut before = None;
    for (number, Token(word, kind)) in tokens.iter().enumerate() {
        let is_all = *word == "$ENV" || *word == "env" && matches!(kind, Tok::Word) && before != Some("def");
        if is_all {
            let name = tokens.get(number + 1).and_then(|next| next.0.strip_prefix('.'));
            let name = name.filter(|name| !name.is_empty());
            let is_missing = name.map_or(given.is_empty(), |name| !given.contains(&name));
            if is_missing {
                let message = format!(
                    "the variables of the environment can be passwords, so {word} knows only the ones that a flag names ({} of the expression)",
                    place(code, word)
                );
                let tip = format!("--env {} allows it", name.unwrap_or("NAME"));
                return Err(Mistake::new((code, word), message, tip));
            }
        }
        before = Some(*word);
        match kind {
            Tok::Block(tokens) => check_variables(code, tokens, given)?,
            Tok::Str(parts) => {
                for part in parts {
                    if let StrPart::Term(token) = part {
                        check_variables(code, std::slice::from_ref(token), given)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}
