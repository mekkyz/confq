//! Reads an expression, and explains what is wrong with it.

use super::assign::in_definition;
use super::functions::{DEFINITIONS, Data, all};
use super::shape::Shape;
use super::value::Value;
use confq_core::json::string;
use confq_core::suggest::closest;
use jaq_core::compile::Undefined;
use jaq_core::load::lex::{self, Lexer, Token};
use jaq_core::load::parse::{self, Def, Parser};
use jaq_core::load::{Arena, File, Loader, span};
use jaq_core::{Compiler, Ctx, Filter, Vars};

/// The name of the whole expression.
const WHOLE: &str = "_whole";
const VARIABLES: [&str; 2] = ["$ENV", "$__file"];

/// What an expression can do.
pub(super) struct Program {
    filter: Filter<Data>,
    pub(super) shape: Shape,
}

/// A mistake in the expression itself.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) struct Mistake {
    pub(super) message: String,
    /// Alone, for a file whose values no message shows.
    pub(super) place: String,
    pub(super) tip: String,
    /// The whole expression as it was probably meant.
    pub(super) right: Option<String>,
}

impl Mistake {
    pub(super) fn new((code, part): (&str, &str), message: impl Into<String>, tip: impl Into<String>) -> Mistake {
        Mistake {
            message: message.into(),
            place: place(code, part),
            tip: tip.into(),
            right: None,
        }
    }
}

impl Program {
    pub(super) fn read(code: &str, has_clock: bool, variables: &[&str]) -> Result<Program, Mistake> {
        let tokens = Lexer::new(code).lex().map_err(|mistakes| not_read(code, &mistakes))?;
        if let Some(Token(word @ ("import" | "include" | "module"), _)) = tokens.first() {
            return Err(Mistake::new((code, word), "an expression cannot load other files", ""));
        }
        super::shape::check_variables(code, &tokens, variables)?;
        let definitions = jaq_core::load::parse(DEFINITIONS, |parser| parser.defs()).unwrap_or_default();
        let known: Vec<&str> = definitions.iter().map(|one| one.name).collect();
        let functions: Vec<_> = all(has_clock).collect();
        let known: Vec<&str> = known.into_iter().chain(functions.iter().map(|one| one.0)).collect();
        let term = Parser::new(&tokens).parse(|parser| parser.term()).map_err(|mistakes| {
            let mistake = mistakes.into_iter().next();
            let mistake = mistake.map(|(expected, found)| (expected, Token::opt_as_str(found, code)));
            mistake
                .map(|mistake| not_understood(code, &mistake))
                .unwrap_or_default()
        })?;
        let whole = Def {
            name: WHOLE,
            args: Vec::new(),
            body: term,
        };
        let definitions = definitions.into_iter().chain([whole]).map(in_definition);
        let arena = Arena::default();
        // it only calls the last one of the definitions
        let modules = Loader::new(definitions).load(&arena, File { code: WHOLE, path: () });
        let modules = modules.map_err(|_| Mistake::default())?;
        let compiler = Compiler::default().with_funs(functions).with_global_vars(VARIABLES);
        let filter = compiler.compile(modules).map_err(|mistakes| {
            let mistakes: Vec<_> = mistakes.into_iter().flat_map(|(_, mistakes)| mistakes).collect();
            unknown(code, &mistakes, &known, has_clock)
        })?;
        Ok(Program {
            filter,
            shape: Shape::of(code, &tokens),
        })
    }

    pub(super) fn run<'run>(
        &'run self,
        value: Value,
        environment: Value,
        file: Value,
    ) -> impl Iterator<Item = jaq_core::ValX<'run, Value>> {
        let context = Ctx::<Data>::new(&self.filter.lut, Vars::new([environment, file]));
        self.filter.id.run((context, value))
    }
}

/// `at character 12`, or with the line if there are several.
pub(super) fn place(code: &str, part: &str) -> String {
    let before = code.get(..span(code, part).start).unwrap_or(code);
    let (lines, last) = match before.rsplit_once('\n') {
        Some((lines, last)) => (lines.matches('\n').count() + 2, last),
        None => (1, before),
    };
    let column = last.chars().count() + 1;
    if lines > 1 {
        format!("on line {lines} at character {column}")
    } else {
        format!("at character {column}")
    }
}

fn in_expression(code: &str, part: &str, message: &str, tip: &str) -> Mistake {
    let message = format!("the expression has a mistake {}: {message}", place(code, part));
    Mistake::new((code, part), message, tip)
}

/// The code with another text in place of a part.
fn replaced(code: &str, part: &str, new: &str) -> String {
    let place = span(code, part);
    let (before, after) = (code.get(..place.start), code.get(place.end..));
    format!("{}{new}{}", before.unwrap_or_default(), after.unwrap_or_default())
}

fn not_read(code: &str, mistakes: &[lex::Error<&str>]) -> Mistake {
    use lex::Expect;
    let Some((expected, rest)) = mistakes.first() else {
        return Mistake::default();
    };
    let first = rest.chars().next().map(String::from).unwrap_or_default();
    match expected {
        Expect::Delim(open) if *open == "\"" => in_expression(code, open, "this text has no closing \"", ""),
        // `[*]` and `[name=web]` end here too
        Expect::Delim(open) if rest.is_empty() => {
            let close = match *open {
                "(" => ")",
                "[" => "]",
                _ => "}",
            };
            in_expression(code, open, &format!("the {open} has no {close}"), "")
        }
        Expect::Escape => {
            let tip = r#"a \ in a text is written twice, as in "\\d""#;
            in_expression(code, rest, r"a \ in front of this letter means nothing", tip)
        }
        Expect::Unicode => in_expression(code, rest, r"\u needs four digits such as \u00e4", ""),
        Expect::Digit => in_expression(code, rest, "a digit is missing", ""),
        Expect::Ident => in_expression(code, rest, "a name is missing", ""),
        _ => {
            let tip = match first.as_str() {
                "'" => "a text stands in \", as in .name == \"web\"",
                "&" => "and joins two conditions",
                "`" => "a text stands in \"",
                _ => "",
            };
            let is_condition = first == "&" && code.matches("&&").count() == 1;
            Mistake {
                right: is_condition.then(|| code.replace("&&", "and")),
                ..in_expression(code, rest, &format!("{first} does not belong here"), tip)
            }
        }
    }
}

fn not_understood(code: &str, (expected, found): &parse::Error<&str>) -> Mistake {
    use parse::Expect;
    let wanted = match expected {
        Expect::Just(word) => (*word).to_string(),
        Expect::Var => "a variable such as $x".into(),
        Expect::Pattern => "a variable such as $x behind as".into(),
        Expect::ElseOrEnd => "else or end".into(),
        Expect::CommaOrRBrack => ", or ]".into(),
        Expect::CommaOrRBrace => ", or }".into(),
        Expect::SemicolonOrRParen => "; or )".into(),
        Expect::Term => "a value or a path such as .name".into(),
        Expect::Key => "a key".into(),
        Expect::Ident => "a name".into(),
        Expect::Arg => "an argument".into(),
        Expect::Str => "a text".into(),
        _ => String::new(),
    };
    // a block starts with its bracket
    let word: String = match found.chars().next() {
        Some(open @ ('(' | '[' | '{' | '"')) => open.into(),
        _ => (*found).to_string(),
    };
    let message = match (word.is_empty(), wanted.is_empty()) {
        (true, true) => "it ends too early".to_string(),
        (true, false) => format!("it ends, and {wanted} is missing"),
        (false, true) => format!("{word} does not belong here"),
        (false, false) => format!("{word} is there, and {wanted} is missing"),
    };
    let (tip, right) = match word.as_str() {
        "||" => ("or joins two conditions", Some("or")),
        "!" => ("not stands behind a |, as in .ready | not", None),
        "=~" => ("test compares with a pattern, as in .name | test(\"^web\")", None),
        "===" => ("== compares two values", Some("==")),
        _ => ("", None),
    };
    Mistake {
        right: right
            .filter(|_| !code.trim_end().ends_with(*found))
            .map(|right| replaced(code, found, right)),
        ..in_expression(code, found, &message, tip)
    }
}

/// Names that jq knows and that are missing here on purpose.
fn why_missing(name: &str, has_clock: bool) -> Option<&'static str> {
    Some(match name {
        "input" | "inputs" | "input_line_number" => "each document is asked alone, so there is no next one",
        "now" if !has_clock => "a change has no clock, so that it gives the same result each time",
        "debug" | "stderr" => "an expression cannot print something on the way",
        "halt" | "halt_error" => "an expression cannot stop the program, error(\"why\") says what is wrong",
        "load" | "load_str" | "import" | "include" | "get_search_list" | "modulemeta" => {
            "an expression cannot read other files"
        }
        "strftime" | "strptime" | "strflocaltime" | "mktime" | "gmtime" | "localtime" | "date" | "dateadd"
        | "datesub" | "dateadd_seconds" => "for a time there are only now, todate and fromdate",
        "getpath_or_null" | "$__loc__" | "$__prog_args" | "ltrimstr_all" => "",
        "strenv" | "envsubst" => "$ENV.NAME is the variable NAME, with the flag --env NAME",
        "sort_keys" => "confq sort changes the order of the keys",
        "eval" | "splitdoc" | "document_index" | "tag" | "style" | "anchor" | "alias" | "explode" | "line_comment"
        | "head_comment" | "foot_comment" => "this word is only known by yq",
        _ => return None,
    })
}

fn unknown(code: &str, mistakes: &[(&str, Undefined)], known: &[&str], has_clock: bool) -> Mistake {
    let Some((name, what)) = mistakes.first() else {
        return Mistake::default();
    };
    let place = place(code, name);
    let count = match what {
        Undefined::Filter(count) => *count,
        Undefined::Var => {
            return Mistake::new(
                (code, name),
                format!("there is no variable {name} ({place} of the expression)"),
                "",
            );
        }
        _ => {
            return Mistake::new(
                (code, name),
                format!("there is no {name} ({place} of the expression)"),
                "",
            );
        }
    };
    let message = format!("there is no function {name} ({place} of the expression)");
    if let Some(why) = why_missing(name, has_clock).filter(|why| !why.is_empty()) {
        return Mistake::new((code, name), message, why);
    }
    if known.contains(name) {
        let message = format!("{name} takes another number of arguments than {count} ({place} of the expression)");
        return Mistake::new(
            (code, name),
            message,
            "they stand in brackets with ; between them, as in sub(\"a\"; \"b\")",
        );
    }
    let (start, end) = (span(code, name).start, span(code, name).end);
    let (before, after) = (
        code.get(..start).unwrap_or_default(),
        code.get(end..).unwrap_or_default(),
    );
    // .app-name is a subtraction
    let is_word = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-');
    let left = before.trim_end_matches(is_word);
    let right = after.trim_start_matches(is_word);
    if before.ends_with('-') && left.ends_with('.') && left.len() + 1 < before.len() {
        let key = code.get(left.len()..code.len() - right.len()).unwrap_or_default();
        let message = format!("- calculates here, so {key} is no key ({place} of the expression)");
        return Mistake {
            right: Some(format!("{left}{}{right}", string(key))),
            ..Mistake::new((code, name), message, "a key with a - in it stands in \"")
        };
    }
    let is_path = after.starts_with(['.', '[']);
    let similar = closest(name, known.iter().copied().filter(|name| !name.starts_with('_')));
    if let Some(similar) = similar.filter(|_| !is_path) {
        return Mistake {
            right: Some(replaced(code, name, similar)),
            ..Mistake::new((code, name), message, "")
        };
    }
    if count > 0 {
        return Mistake::new((code, name), message, "");
    }
    // the last one first, so that the places of the others stay right
    let mut names: Vec<usize> = mistakes
        .iter()
        .filter(|(_, what)| matches!(what, Undefined::Filter(0)))
        .map(|(name, _)| span(code, name).start)
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut right = code.to_string();
    names.into_iter().rev().for_each(|at| right.insert(at, '.'));
    Mistake {
        right: Some(right),
        ..Mistake::new(
            (code, name),
            message,
            format!("a key has a . in front of it here, and a text stands in \": .{name} or \"{name}\""),
        )
    }
}
