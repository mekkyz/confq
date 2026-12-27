//! The functions of an expression that are written in Rust.

use super::value::{Value, null, once, text, wrong};
use jaq_core::data::JustLut;
use jaq_core::native::{Filter, Fun, run, unary, v};
use jaq_core::{Error, RunPtr, ValR, ValT};
use jaq_json::Val;
use regex_lite::{Regex, RegexBuilder};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::SystemTime;

pub(super) type Data = JustLut<Value>;

/// The part in the language of jq itself.
pub(super) const DEFINITIONS: &str = include_str!("functions.jq");
const DAY: i64 = 86_400;

/// The ones that jaq has with other results than jq, or that stop the whole program.
const NOT_FROM_JAQ: [&str; 6] = ["halt", "reverse", "escape_sh", "ltrimstr", "rtrimstr", "implode"];

/// All functions. The clock is only for questions, because a change should give the same result each time.
pub(super) fn all(has_clock: bool) -> impl Iterator<Item = Fun<Data>> {
    let of_jaq = jaq_core::funs::<Data>().chain(jaq_std::base_funs());
    let of_jaq = of_jaq.filter(|(name, ..)| !NOT_FROM_JAQ.contains(name));
    let clock: Filter<RunPtr<Data>> = ("now", v(0), |_| once(Ok(now())));
    let own = own()
        .into_iter()
        .chain(calculations())
        .chain(has_clock.then_some(clock));
    of_jaq.chain(own.map(run::<Data>))
}

fn own() -> Vec<Filter<RunPtr<Data>>> {
    vec![
        ("type", v(0), |(_, value)| once(Ok(text(type_of(&value))))),
        ("length", v(0), |(_, value)| once(length(value))),
        ("tojson", v(0), |(_, value)| once(Ok(text(value.to_json())))),
        ("fromjson", v(0), |(_, value)| once(from_json(&value))),
        ("tonumber", v(0), |(_, value)| once(to_number(value))),
        ("toboolean", v(0), |(_, value)| once(to_boolean(value))),
        ("nan", v(0), |_| once(Ok(Value(Val::from(f64::NAN))))),
        ("infinite", v(0), |_| once(Ok(Value(Val::from(f64::INFINITY))))),
        ("_is_nan", v(0), |(_, value)| {
            once(Ok(Value::from(value.as_number().is_some_and(f64::is_nan))))
        }),
        ("has", v(1), |cv| unary(cv, |value, key| has(&value, &key))),
        ("contains", v(1), |cv| {
            unary(cv, |value, part| contains(&value, &part).map(Value::from))
        }),
        ("indices", v(1), |cv| unary(cv, |value, part| indices(&value, &part))),
        ("delpaths", v(1), |cv| unary(cv, delete_all)),
        ("join", v(1), |cv| unary(cv, |list, between| join(list, &between))),
        ("bsearch", v(1), |cv| unary(cv, |list, wanted| search(&list, &wanted))),
        ("reverse", v(0), |(_, value)| once(reverse(&value))),
        super::assign::modify(),
        ("implode", v(0), |(_, value)| once(implode(&value))),
        ("ltrimstr", v(1), |cv| {
            unary(cv, |value, start| {
                Ok(without(value, &start, |words, start| words.strip_prefix(start)))
            })
        }),
        ("rtrimstr", v(1), |cv| {
            unary(cv, |value, end| {
                Ok(without(value, &end, |words, end| words.strip_suffix(end)))
            })
        }),
        ("format", v(1), |cv| {
            unary(cv, |value, name| format(&value, name.needs_text()?))
        }),
        ("_match", v(2), |mut cv| {
            let (flags, pattern) = (cv.0.pop_var(), cv.0.pop_var());
            once(matches(&cv.1, &pattern, &flags))
        }),
        ("_split", v(2), |mut cv| {
            let (flags, pattern) = (cv.0.pop_var(), cv.0.pop_var());
            once(pieces(&cv.1, &pattern, &flags))
        }),
        ("todateiso8601", v(0), |(_, value)| once(to_date(&value))),
        ("fromdateiso8601", v(0), |(_, value)| once(from_date(&value))),
    ]
}

fn calculations() -> Vec<Filter<RunPtr<Data>>> {
    macro_rules! of_one {
        ($($name:literal $function:expr),* $(,)?) => {
            [$(($name, v(0), (|(_, value)| {
                let function: fn(f64) -> f64 = $function;
                once(value.needs_number().map(function).map(Value::from))
            }) as RunPtr<Data>)),*]
        };
    }
    macro_rules! of_two {
        ($($name:literal $function:expr),* $(,)?) => {
            [$(($name, v(2), (|mut cv| {
                let function: fn(f64, f64) -> f64 = $function;
                let (right, left) = (cv.0.pop_var(), cv.0.pop_var());
                let numbers = left.needs_number().and_then(|left| Ok((left, right.needs_number()?)));
                once(numbers.map(|(left, right)| Value::from(function(left, right))))
            }) as RunPtr<Data>)),*]
        };
    }
    let of_one = of_one![
        "sqrt" f64::sqrt, "cbrt" f64::cbrt, "exp" f64::exp, "exp2" f64::exp2, "exp10" |x| 10f64.powf(x),
        "log" f64::ln, "log2" f64::log2, "log10" f64::log10, "fabs" f64::abs, "trunc" f64::trunc,
        "rint" f64::round_ties_even, "nearbyint" f64::round_ties_even, "sin" f64::sin, "cos" f64::cos, "tan" f64::tan,
        "asin" f64::asin, "acos" f64::acos, "atan" f64::atan, "sinh" f64::sinh, "cosh" f64::cosh, "tanh" f64::tanh,
    ];
    let of_two = of_two![
        "pow" f64::powf, "atan2" f64::atan2, "fmin" f64::min, "fmax" f64::max, "fmod" |x, y| x % y,
    ];
    of_one.into_iter().chain(of_two).collect()
}

fn type_of(value: &Value) -> &'static str {
    match &value.0 {
        Val::Null => "null",
        Val::Bool(_) => "boolean",
        Val::Num(_) => "number",
        Val::BStr(_) | Val::TStr(_) => "string",
        Val::Arr(_) => "array",
        Val::Obj(_) => "object",
    }
}

fn length(value: Value) -> ValR<Value> {
    Ok(Value::from(match &value.0 {
        Val::Null => 0,
        Val::Bool(_) => return Err(wrong(format!("{value} has no length"))),
        Val::Num(_) if value < Value::from(0usize) => return -value,
        Val::Num(_) => return Ok(value),
        Val::BStr(_) | Val::TStr(_) => value.needs_text()?.chars().count(),
        Val::Arr(items) => items.len(),
        Val::Obj(map) => map.len(),
    }))
}

fn from_json(value: &Value) -> ValR<Value> {
    let words = value.needs_text()?;
    let read = jaq_json::read::parse_single(words.as_bytes());
    read.map(Value).map_err(|_| wrong(format!("{value} is no JSON")))
}

/// Keeps the digits, so that "1.10" stays 1.10.
fn to_number(value: Value) -> ValR<Value> {
    if matches!(value.0, Val::Num(_)) {
        return Ok(value);
    }
    let words = value.needs_text()?;
    let is_number = |words: &str| {
        let has_digits = words.bytes().any(|byte| byte.is_ascii_digit());
        let is_open = words.starts_with(['.', '+']) || words.ends_with('.');
        has_digits
            && !is_open
            && words
                .bytes()
                .all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte))
    };
    if !is_number(words) || words.parse::<f64>().is_err() {
        return Err(wrong(format!("{value} is no number")));
    }
    Value::from_num(words)
}

fn to_boolean(value: Value) -> ValR<Value> {
    match (&value.0, value.as_text()) {
        (Val::Bool(_), _) => Ok(value),
        (_, Some("true")) => Ok(Value::from(true)),
        (_, Some("false")) => Ok(Value::from(false)),
        _ => Err(wrong(format!("{value} is not true or false"))),
    }
}

fn has(value: &Value, key: &Value) -> ValR<Value> {
    match (&value.0, &key.0) {
        (Val::Obj(map), Val::TStr(_)) => Ok(Value::from(map.contains_key(&key.0))),
        (Val::Arr(items), Val::Num(_)) => {
            let place = key.needs_number()?;
            #[expect(clippy::cast_precision_loss, reason = "no list is that long")]
            Ok(Value::from(place >= 0.0 && place.trunc() < items.len() as f64))
        }
        _ => Err(wrong(format!("has cannot look for {key} in {value}"))),
    }
}

fn contains(value: &Value, part: &Value) -> Result<bool, Error<Value>> {
    let inside = |value: &Val, part: &Val| contains(&Value(value.clone()), &Value(part.clone()));
    Ok(match (&value.0, &part.0) {
        (Val::Obj(map), Val::Obj(wanted)) => {
            for (key, wanted) in wanted.iter() {
                match map.get(key) {
                    Some(value) if inside(value, wanted)? => {}
                    _ => return Ok(false),
                }
            }
            true
        }
        (Val::Arr(items), Val::Arr(wanted)) => {
            for wanted in wanted.iter() {
                // items of another kind are no mistake
                if !items.iter().any(|item| inside(item, wanted).unwrap_or(false)) {
                    return Ok(false);
                }
            }
            true
        }
        _ => match (value.as_text(), part.as_text()) {
            (Some(words), Some(wanted)) => words.contains(wanted),
            _ if type_of(value) == type_of(part) => value == part,
            _ => return Err(wrong(format!("{value} cannot contain {part}"))),
        },
    })
}

/// Where a part starts, in a text or in a list.
pub(super) fn indices(value: &Value, part: &Value) -> ValR<Value> {
    if let (Some(words), Some(wanted)) = (value.as_text(), part.as_text()) {
        if wanted.is_empty() {
            return Ok(null());
        }
        let starts = words.char_indices().enumerate();
        let starts = starts.filter(|(_, (at, _))| words.get(*at..).is_some_and(|rest| rest.starts_with(wanted)));
        return Ok(starts.map(|(number, _)| Value::from(number)).collect());
    }
    match (&value.0, &part.0) {
        (Val::Null, _) => Ok(null()),
        (Val::Arr(_), Val::Arr(wanted)) if wanted.is_empty() => Ok(null()),
        (Val::Arr(items), Val::Arr(wanted)) => {
            let starts = items.windows(wanted.len()).enumerate();
            let starts = starts.filter(|(_, items)| *items == wanted.as_slice());
            Ok(starts.map(|(number, _)| Value::from(number)).collect())
        }
        (Val::Arr(items), wanted) => {
            let found = items.iter().enumerate().filter(|(_, item)| *item == wanted);
            Ok(found.map(|(number, _)| Value::from(number)).collect())
        }
        _ => Err(wrong(format!("cannot look for {part} in {value}"))),
    }
}

/// Creates nothing on the way to a value that is not there.
pub(super) fn delete_all(value: Value, paths: Value) -> ValR<Value> {
    let paths = jaq_std::ValT::into_seq::<Vec<Value>>(paths);
    let paths = paths.map_err(|other| wrong(format!("delpaths needs a list of paths, and {other} is none")))?;
    let mut places = BTreeSet::new();
    for path in paths {
        let Val::Arr(keys) = &path.0 else {
            return Err(wrong(format!("a path is a list of keys, and {path} is none")));
        };
        add_places(&value, Vec::new(), keys, &mut places)?;
    }
    let places: Vec<&[Val]> = places.iter().map(Vec::as_slice).collect();
    Ok(Value(without_places(value.0, &places).unwrap_or_default()))
}

/// All at once, so that the numbers of the items stay right. `None` if the value itself goes.
fn without_places(value: Val, places: &[&[Val]]) -> Option<Val> {
    let mut inside: HashMap<&Val, Vec<&[Val]>> = HashMap::new();
    for place in places {
        let (key, rest) = place.split_first()?;
        inside.entry(key).or_default().push(rest);
    }
    let rest = |key: &Val, value: Val| match inside.get(key) {
        Some(places) => without_places(value, places),
        None => Some(value),
    };
    if inside.is_empty() {
        return Some(value);
    }
    Some(match value {
        Val::Arr(items) => {
            let items = Rc::unwrap_or_clone(items).into_iter().enumerate();
            let left = items.filter_map(|(number, item)| rest(&Val::from(number), item));
            Val::Arr(Rc::new(left.collect()))
        }
        Val::Obj(map) => {
            let entries = Rc::unwrap_or_clone(map).into_iter();
            let left = entries.filter_map(|(key, value)| rest(&key, value).map(|value| (key, value)));
            Val::obj(left.collect())
        }
        other => other,
    })
}

/// The same places with the numbers of the items, for a part such as `[1:3]` and for `[-1]`.
fn add_places(
    value: &Value,
    mut before: Vec<Val>,
    keys: &[Val],
    places: &mut BTreeSet<Vec<Val>>,
) -> Result<(), Error<Value>> {
    let Some((key, rest)) = keys.split_first() else {
        places.insert(before);
        return Ok(());
    };
    let key = Value(key.clone());
    if let Val::Arr(items) = &value.0 {
        if let Some((mut start, mut end)) = key.part_of(items.len())? {
            let mut rest = rest;
            // a part of a part, as in [1:][2:3]
            while let Some((next, others)) = rest.split_first()
                && let Some((from, to)) = Value(next.clone()).part_of(end - start)?
            {
                (start, end, rest) = (start + from, start + to, others);
            }
            let (wanted, rest) = match rest.split_first() {
                Some((wanted, rest)) => (Some(Value(wanted.clone()).position(end - start)?), rest),
                None => (None, rest),
            };
            let part = items.iter().enumerate().take(end).skip(start);
            for (number, item) in part.filter(|(number, _)| wanted.is_none_or(|wanted| wanted == Some(number - start)))
            {
                let mut place = before.clone();
                place.push(Val::from(number));
                add_places(&Value(item.clone()), place, rest, places)?;
            }
            return Ok(());
        }
        if key.as_number().is_some() {
            let Some((number, item)) = key.position(items.len())?.and_then(|at| Some((at, items.get(at)?))) else {
                return Ok(());
            };
            before.push(Val::from(number));
            return add_places(&Value(item.clone()), before, rest, places);
        }
    }
    if value.as_text().is_some() {
        return Err(wrong(format!(
            "{value} is a text, and only a key of a map or an item of a list can be deleted"
        )));
    }
    let inside = value.clone().index(&key)?;
    before.push(key.0);
    add_places(&inside, before, rest, places)
}

/// null is an empty text, and a number is written as it is.
fn join(list: Value, between: &Value) -> ValR<Value> {
    let items = jaq_std::ValT::into_seq::<Vec<Value>>(list);
    let items = items.map_err(|other| wrong(format!("join needs a list, and {other} is none")))?;
    let mut joined = String::new();
    for (number, item) in items.iter().enumerate() {
        if number > 0 {
            joined.push_str(between.needs_text()?);
        }
        match (&item.0, item.as_text()) {
            (_, Some(words)) => joined.push_str(words),
            (Val::Null, _) => {}
            (Val::Bool(_) | Val::Num(_), _) => joined.push_str(&item.to_json()),
            _ => return Err(wrong(format!("join cannot put {item} into a text"))),
        }
    }
    Ok(text(joined))
}

/// A list or the letters of a text from the end to the start.
fn reverse(value: &Value) -> ValR<Value> {
    if let Some(words) = value.as_text() {
        return Ok(text(words.chars().rev().collect::<String>()));
    }
    let is_empty = matches!(&value.0, Val::Null) || matches!(&value.0, Val::Obj(map) if map.is_empty());
    match &value.0 {
        Val::Arr(items) => Ok(items.iter().rev().cloned().map(Value).collect()),
        _ if is_empty => Ok([].into_iter().collect()),
        _ => Err(wrong(format!("reverse needs a list or a text, and {value} is none"))),
    }
}

fn search(list: &Value, wanted: &Value) -> ValR<Value> {
    let Val::Arr(items) = &list.0 else {
        return Err(wrong(format!("bsearch needs a sorted list, and {list} is none")));
    };
    let place = |at: usize| isize::try_from(at).unwrap_or(isize::MAX);
    Ok(Value::from(match items.binary_search(&wanted.0) {
        Ok(at) => place(at),
        Err(at) => -1 - place(at),
    }))
}

fn implode(value: &Value) -> ValR<Value> {
    let Val::Arr(numbers) = &value.0 else {
        return Err(wrong(format!("implode needs a list of numbers, and {value} is none")));
    };
    let letter = |number: &Val| {
        let number = jaq_std::ValT::as_isize(number).and_then(|number| u32::try_from(number).ok());
        number.and_then(char::from_u32)
    };
    let words: Option<String> = numbers.iter().map(letter).collect();
    words
        .map(text)
        .ok_or_else(|| wrong("implode needs the numbers of letters"))
}

/// Anything else than two texts stays as it is.
fn without(value: Value, part: &Value, strip: for<'a> fn(&'a str, &str) -> Option<&'a str>) -> Value {
    let rest = value
        .as_text()
        .zip(part.as_text())
        .and_then(|(words, part)| strip(words, part));
    rest.map(text).unwrap_or(value)
}

fn format(value: &Value, name: &str) -> ValR<Value> {
    let words = || value.clone().into_string().as_text().unwrap_or_default().to_string();
    let bytes = || jaq_std::ValT::as_bytes(value).map_or_else(|| words().into_bytes(), <[u8]>::to_vec);
    Ok(text(match name {
        "text" => words(),
        "json" => value.to_json(),
        "csv" => row(value, name, ",", |words| format!("\"{}\"", words.replace('"', "\"\"")))?,
        "tsv" => row(value, name, "\t", |words| {
            let words = words.replace('\\', "\\\\").replace('\t', "\\t");
            words.replace('\n', "\\n").replace('\r', "\\r")
        })?,
        "html" => {
            let words = words().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            words.replace('\'', "&#39;").replace('"', "&quot;")
        }
        "uri" => bytes().iter().fold(String::new(), |mut words, byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(byte) {
                words.push(char::from(*byte));
            } else {
                // writing to a String cannot fail
                let _ = write!(words, "%{byte:02X}");
            }
            words
        }),
        "sh" => {
            let one = |value: &Value| match (&value.0, value.as_text()) {
                (_, Some(words)) => Ok(format!("'{}'", words.replace('\'', "'\\''"))),
                (Val::Arr(_) | Val::Obj(_), _) => Err(wrong(format!("@sh cannot write {value} as one word"))),
                _ => Ok(value.to_json()),
            };
            match &value.0 {
                Val::Arr(items) => {
                    let words = items.iter().map(|item| one(&Value(item.clone())));
                    words.collect::<Result<Vec<_>, _>>()?.join(" ")
                }
                _ => one(value)?,
            }
        }
        "base64" => to_base64(&bytes()),
        "base64d" => {
            let bytes = from_base64(&bytes()).ok_or_else(|| wrong(format!("{value} is no base64")))?;
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => return Err(wrong(format!("there is no format {name}"))),
    }))
}

/// One line of a table.
fn row(value: &Value, name: &str, between: &str, quoted: fn(&str) -> String) -> Result<String, Error<Value>> {
    let Val::Arr(items) = &value.0 else {
        return Err(wrong(format!(
            "@{name} needs a list for each line, and {value} is none"
        )));
    };
    let cell = |item: &Val| {
        let item = Value(item.clone());
        match (&item.0, item.as_text()) {
            (_, Some(words)) => Ok(quoted(words)),
            (Val::Null, _) => Ok(String::new()),
            (Val::Arr(_) | Val::Obj(_), _) => Err(wrong(format!("@{name} cannot write {item} into one cell"))),
            _ => Ok(item.to_json()),
        }
    };
    Ok(items.iter().map(cell).collect::<Result<Vec<_>, _>>()?.join(between))
}

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn to_base64(bytes: &[u8]) -> String {
    let four = |three: &[u8]| {
        let byte = |at: usize| u32::from(three.get(at).copied().unwrap_or_default());
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        let letter = move |at: usize| {
            let letter = LETTERS.get((bits >> (18 - 6 * at) & 63) as usize).copied();
            char::from(letter.unwrap_or(b'='))
        };
        let count = three.len() + 1;
        (0..4).map(move |at| if at < count { letter(at) } else { '=' })
    };
    bytes.chunks(3).flat_map(four).collect()
}

fn from_base64(words: &[u8]) -> Option<Vec<u8>> {
    let words = words.trim_ascii();
    let words = words.strip_suffix(b"=").unwrap_or(words);
    let words = words.strip_suffix(b"=").unwrap_or(words);
    let mut bytes = Vec::new();
    for four in words.chunks(4) {
        let mut bits = 0;
        for at in 0..4 {
            let number = four
                .get(at)
                .map_or(Some(0), |byte| LETTERS.iter().position(|letter| letter == byte));
            bits = bits << 6 | u32::try_from(number?).ok()?;
        }
        let [_, three @ ..] = bits.to_be_bytes();
        if four.len() == 1 {
            return None;
        }
        bytes.extend(three.iter().take(four.len() - 1));
    }
    Some(bytes)
}

/// Whether all places are meant and empty ones too.
type Pattern = (Regex, bool, bool);

thread_local! {
    /// The last one with its words, because it is often the same for each entry.
    static LAST_PATTERN: RefCell<Option<([String; 2], Pattern)>> = const { RefCell::new(None) };
}

fn pattern(pattern: &Value, flags: &Value) -> Result<Pattern, Error<Value>> {
    let words = [pattern.needs_text()?, flags.needs_text()?];
    let last = LAST_PATTERN.with_borrow(|last| {
        let (known, pattern) = last.as_ref()?;
        (*known == words).then(|| pattern.clone())
    });
    if let Some(last) = last {
        return Ok(last);
    }
    let read = read_pattern(words)?;
    LAST_PATTERN.set(Some((words.map(str::to_string), read.clone())));
    Ok(read)
}

fn read_pattern([words, flags]: [&str; 2]) -> Result<Pattern, Error<Value>> {
    let mut builder = RegexBuilder::new(words);
    let (mut is_for_all, mut takes_empty) = (false, true);
    for flag in flags.chars() {
        match flag {
            'g' => is_for_all = true,
            'i' => drop(builder.case_insensitive(true)),
            'x' => drop(builder.ignore_whitespace(true)),
            'n' => takes_empty = false,
            'p' => drop(builder.dot_matches_new_line(true)),
            // every pattern is in this mode, and the longest match has no flag here
            's' => {}
            _ => {
                return Err(wrong(format!(
                    "there is no flag {flag} for a pattern, only g, i, n, p, s and x"
                )));
            }
        }
    }
    let read = builder.build();
    let read = read.map_err(|problem| {
        let hint = if words.contains("(?=") || words.contains("(?!") || words.contains("(?<") {
            ", and a look around such as (?=x) is not possible"
        } else {
            ""
        };
        wrong(format!(
            "the pattern {} cannot be read: {problem}{hint}",
            text(words).to_json()
        ))
    })?;
    Ok((read, is_for_all, takes_empty))
}

/// Each place where the pattern fits, as jq describes it: with its letters and not its bytes.
fn matches(value: &Value, wanted: &Value, flags: &Value) -> ValR<Value> {
    let words = value.needs_text()?;
    let (pattern, is_for_all, takes_empty) = pattern(wanted, flags)?;
    let mut count = Letters::default();
    let mut found = Vec::new();
    for captures in pattern.captures_iter(words) {
        let mut parts = Vec::new();
        for (part, name) in captures.iter().zip(pattern.capture_names()) {
            let (offset, length, string) = match part {
                Some(part) => (
                    Value::from(count.until(words, part.start())),
                    part.as_str().chars().count(),
                    text(part.as_str()),
                ),
                None => (Value::from(-1isize), 0, null()),
            };
            parts.push([
                ("offset", offset),
                ("length", Value::from(length)),
                ("string", string),
                ("name", name.map_or_else(null, text)),
            ]);
        }
        let mut parts = parts.into_iter();
        let Some([offset, length, string, _]) = parts.next() else {
            continue;
        };
        if !takes_empty && captures.get(0).is_some_and(|whole| whole.as_str().is_empty()) {
            continue;
        }
        let captures: Vec<Value> = parts.map(map).collect::<Result<_, _>>()?;
        found.push(map([
            offset,
            length,
            string,
            ("captures", captures.into_iter().collect()),
        ])?);
        if !is_for_all {
            break;
        }
    }
    Ok(found.into_iter().collect())
}

fn map<const COUNT: usize>(entries: [(&str, Value); COUNT]) -> ValR<Value> {
    Value::from_map(entries.into_iter().map(|(name, value)| (text(name), value)))
}

/// Counts the letters in front of a place, without starting at the first one each time.
#[derive(Default)]
struct Letters {
    at: usize,
    count: usize,
}

impl Letters {
    fn until(&mut self, words: &str, place: usize) -> usize {
        if place < self.at {
            *self = Letters::default();
        }
        self.count += words.get(self.at..place).unwrap_or_default().chars().count();
        self.at = place;
        self.count
    }
}

/// The texts between the matches, and the matches themselves.
fn pieces(value: &Value, wanted: &Value, flags: &Value) -> ValR<Value> {
    let words = value.needs_text()?;
    let found = matches(value, wanted, flags)?;
    let number = |found: &Value, name: &str| found.clone().index(&text(name))?.needs_number();
    let mut rest = words.chars();
    let (mut at, mut pieces) = (0, Vec::new());
    for found in jaq_std::ValT::into_seq::<Vec<Value>>(found).unwrap_or_default() {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "it was a place in the text"
        )]
        let (offset, length) = (number(&found, "offset")? as usize, number(&found, "length")? as usize);
        pieces.push(text(rest.by_ref().take(offset.saturating_sub(at)).collect::<String>()));
        pieces.push(found);
        rest.by_ref().take(length).for_each(drop);
        at = offset + length;
    }
    pieces.push(text(rest.as_str()));
    Ok(pieces.into_iter().collect())
}

fn now() -> Value {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    Value::from(since.unwrap_or_default().as_secs_f64())
}

/// Such as 2026-12-24T18:00:00Z, for the seconds since 1970.
fn to_date(value: &Value) -> ValR<Value> {
    const LAST: f64 = 253_402_300_800.0;
    let seconds = value.needs_number()?.floor();
    if !(-62_167_219_200.0..LAST).contains(&seconds) {
        return Err(wrong(format!("{value} is no date between the years 0 and 9999")));
    }
    #[expect(clippy::cast_possible_truncation, reason = "the number was checked")]
    let seconds = seconds as i64;
    let (day, time) = (seconds.div_euclid(DAY), seconds.rem_euclid(DAY));
    // the days are counted from 1 March of the year 0, so that a leap day is the last one
    let day = day + 719_468;
    let (era, day) = (day.div_euclid(146_097), day.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (
        day - (153 * month + 2) / 5 + 1,
        if month < 10 { month + 3 } else { month - 9 },
    );
    let year = year + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    Ok(text(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    )))
}

/// The seconds since 1970 for such a date in UTC.
fn from_date(value: &Value) -> ValR<Value> {
    let words = value.needs_text()?;
    let failure = || wrong(format!("{value} is no date such as \"2026-12-24T18:00:00Z\""));
    let numbers = || {
        let (date, time) = words.strip_suffix('Z')?.split_once('T')?;
        let read = |words: &str, sign: char| {
            let parts = words.split(sign);
            let is_number = |part: &&str| part.len() >= 2 && part.bytes().all(|byte| byte.is_ascii_digit());
            let parts = parts.map(|part| Some(part).filter(is_number)?.parse::<i64>().ok());
            <[i64; 3]>::try_from(parts.collect::<Option<Vec<_>>>()?).ok()
        };
        Some((read(date, '-')?, read(time, ':')?))
    };
    let ([year, month, day], [hour, minute, second]) = numbers().ok_or_else(failure)?;
    let is_right =
        year <= 9999 && (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60 && second < 60;
    if !is_right {
        return Err(failure());
    }
    let year = if month <= 2 { year - 1 } else { year };
    let (era, year) = (year.div_euclid(400), year.rem_euclid(400));
    let day = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day = era * 146_097 + year * 365 + year / 4 - year / 100 + day - 719_468;
    let seconds = day * DAY + hour * 3600 + minute * 60 + second;
    Ok(Value::from(isize::try_from(seconds).map_err(|_| failure())?))
}
