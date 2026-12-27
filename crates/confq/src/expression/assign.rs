//! Changes work as in jq: first the paths on the left side are looked up, and then the values there change. jaq goes another way, on which
//! `.a[]? = 1` would add an `a` with null, and `first(.a[]) = 1` is not possible.

use super::functions::{Data, delete_all};
use super::value::{Value, first, null, once};
use jaq_core::load::lex::StrPart;
use jaq_core::load::parse::{BinaryOp, Def, Pattern, Term};
use jaq_core::path::{Opt, Part, Path};
use jaq_core::{Bind, Cv, ValT, ValX, ValXs};

type Code<'code> = Term<&'code str>;

/// The new value of a change. It is looked up once, for the document as it was.
const NEW_VALUE: &str = "$__new";
const MODIFY: &str = "_modify";

/// The same expression with functions in place of `=`, `|=` and the others.
pub(super) fn with_functions<'code>(term: Code<'code>) -> Code<'code> {
    let boxed = |term: Box<Code<'code>>| Box::new(with_functions(*term));
    let all = |terms: Vec<Code<'code>>| terms.into_iter().map(with_functions).collect();
    match term {
        Term::BinOp(left, operator, right) => {
            let (left, right) = (boxed(left), boxed(right));
            let old_and = |operator| {
                let new = Term::Var(NEW_VALUE);
                Term::BinOp(Box::new(Term::Id), operator, Box::new(new))
            };
            let change = match operator {
                BinaryOp::Update => return Term::Call(MODIFY, vec![*left, *right]),
                BinaryOp::Assign => Term::Var(NEW_VALUE),
                BinaryOp::UpdateMath(math) => old_and(BinaryOp::Math(math)),
                BinaryOp::UpdateAlt => old_and(BinaryOp::Alt),
                BinaryOp::Pipe(pattern) => {
                    let pattern = pattern.map(in_pattern);
                    return Term::BinOp(left, BinaryOp::Pipe(pattern), right);
                }
                other => return Term::BinOp(left, other, right),
            };
            let change = Term::Call(MODIFY, vec![*left, change]);
            Term::BinOp(right, BinaryOp::Pipe(Some(Pattern::Var(NEW_VALUE))), Box::new(change))
        }
        Term::Str(format, parts) => {
            let part = |part| match part {
                StrPart::Term(term) => StrPart::Term(with_functions(term)),
                other => other,
            };
            Term::Str(format, parts.into_iter().map(part).collect())
        }
        Term::Arr(inside) => Term::Arr(inside.map(boxed)),
        Term::Obj(entries) => {
            let entry =
                |(key, value): (Code<'code>, Option<Code<'code>>)| (with_functions(key), value.map(with_functions));
            Term::Obj(entries.into_iter().map(entry).collect())
        }
        Term::Neg(term) => Term::Neg(boxed(term)),
        Term::Label(name, term) => Term::Label(name, boxed(term)),
        Term::Fold(name, source, pattern, steps) => Term::Fold(name, boxed(source), in_pattern(pattern), all(steps)),
        Term::TryCatch(term, catch) => Term::TryCatch(boxed(term), catch.map(boxed)),
        Term::IfThenElse(cases, other) => {
            let case = |(condition, then)| (with_functions(condition), with_functions(then));
            Term::IfThenElse(cases.into_iter().map(case).collect(), other.map(boxed))
        }
        Term::Def(definitions, term) => Term::Def(definitions.into_iter().map(in_definition).collect(), boxed(term)),
        Term::Call(name, arguments) => Term::Call(name, all(arguments)),
        Term::Path(term, Path(parts)) => {
            let part = |(part, optional): (Part<Code<'code>>, Opt)| {
                let part = match part {
                    Part::Index(index) => Part::Index(with_functions(index)),
                    Part::Range(start, end) => Part::Range(start.map(with_functions), end.map(with_functions)),
                };
                (part, optional)
            };
            Term::Path(boxed(term), Path(parts.into_iter().map(part).collect()))
        }
        Term::Id | Term::Recurse | Term::Num(_) | Term::Break(_) | Term::Var(_) => term,
    }
}

pub(super) fn in_definition(definition: Def<&str>) -> Def<&str> {
    Def {
        body: with_functions(definition.body),
        ..definition
    }
}

fn in_pattern(pattern: Pattern<&str>) -> Pattern<&str> {
    match pattern {
        Pattern::Var(name) => Pattern::Var(name),
        Pattern::Arr(patterns) => Pattern::Arr(patterns.into_iter().map(in_pattern).collect()),
        Pattern::Obj(entries) => {
            let entry = |(key, pattern)| (with_functions(key), in_pattern(pattern));
            Pattern::Obj(entries.into_iter().map(entry).collect())
        }
    }
}

/// `_modify(paths; change)`. Its two arguments are not evaluated yet.
pub(super) fn modify() -> (&'static str, Box<[Bind]>, jaq_core::RunPtr<Data>) {
    (MODIFY, vec![Bind::Fun(()), Bind::Fun(())].into(), run)
}

fn run(mut call: Cv<Data>) -> ValXs<Value> {
    let (change, change_context) = call.0.pop_fun();
    let (paths, paths_context) = call.0.pop_fun();
    let mut value = call.1;
    let mut modify = || -> ValX<Value> {
        let found = paths.paths((paths_context.clone(), (value.clone(), Default::default())));
        // all of them first, because then nobody else holds the value and it changes without a copy
        let found: Vec<_> = found.map(|one| one.map(|(_, path)| path)).collect::<Result<_, _>>()?;
        let (mut value, mut gone) = (std::mem::replace(&mut value, null()), Vec::new());
        for path in found {
            // the last key is the first one of this list
            let mut path: Vec<Value> = path.iter().cloned().collect();
            path.reverse();
            let old = path.iter().try_fold(value.clone(), |value, key| value.index(key))?;
            match first(change.run((change_context.clone(), old)))? {
                Some(new) => value = with_value(value, &path, Value(new))?,
                None => gone.push(path.into_iter().collect()),
            }
        }
        if gone.is_empty() {
            return Ok(value);
        }
        Ok(delete_all(value, gone.into_iter().collect())?)
    };
    match modify() {
        Ok(value) => once(Ok(value)),
        Err(problem) => Box::new(std::iter::once(Err(problem))),
    }
}

/// Adds the maps and lists around the new value if they are missing.
fn with_value<'a>(value: Value, path: &[Value], new: Value) -> ValX<'a, Value> {
    let Some((key, rest)) = path.split_first() else {
        return Ok(new);
    };
    value.map_index(key, Opt::Essential, |inside| {
        std::iter::once(with_value(inside, rest, new.clone()))
    })
}
