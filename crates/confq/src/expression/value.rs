//! The values that an expression works with. The numbers and the comparison are the ones of jaq, and the changes behave as in jq.

use super::json::{Depth, write};
use crate::output::plural;
use jaq_core::path::Opt;
use jaq_core::val::Range;
use jaq_core::{Error, Exn, ValR, ValT, ValX};
use jaq_json::{Map, Num, Val};
use std::cell::Cell;
use std::fmt::{Display, Formatter};
use std::ops::{Add, Div, Mul, Neg, Rem, Sub};
use std::rc::Rc;

/// Behind a message about a text where a number is needed, for the tip about `tonumber`.
pub(super) const TEXT_IS_NO_NUMBER: &str = "because a text is no number";
/// A longer list or text is a mistake, such as `.a[1e9] = 1`.
const LONGEST_LIST: usize = 1_000_000;
const LONGEST_TEXT: usize = 100 << 20;
/// From here on, a number with a point has no digit for each whole number.
const EXACT_UNTIL: f64 = 1e17;

thread_local! {
    static HIDES_VALUES: Cell<bool> = const { Cell::new(false) };
}

/// From now on, a message only says what kind of value it is.
pub(super) fn hide_values() {
    HIDES_VALUES.set(true);
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Value(pub(super) Val);

type Items<'a> = Box<dyn Iterator<Item = ValX<'a, Value>> + 'a>;

pub(super) fn wrong(message: impl Into<String>) -> Error<Value> {
    Error::str(message.into())
}

pub(super) fn text(value: impl Into<String>) -> Value {
    Value::from(value.into())
}

pub(super) fn null() -> Value {
    Value(Val::Null)
}

fn list(items: Vec<Val>) -> Value {
    Value(Val::Arr(Rc::new(items)))
}

/// A whole number stays one, so that 10 / 2 is 5 and not 5.0.
fn tidy(value: Val) -> Value {
    Value(match value {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the number is small enough and has no digits behind the point"
        )]
        Val::Num(Num::Float(number)) if number.fract() == 0.0 && number.abs() < EXACT_UNTIL => {
            Val::from(number as isize)
        }
        other => other,
    })
}

impl Value {
    /// What it is, for a message.
    pub(super) fn kind(&self) -> &'static str {
        match &self.0 {
            Val::Null => "null",
            Val::Bool(true) => "true",
            Val::Bool(false) => "false",
            Val::Num(_) => "a number",
            Val::BStr(_) | Val::TStr(_) => "a text",
            Val::Arr(_) => "a list",
            Val::Obj(_) => "a map",
        }
    }

    pub(super) fn as_text(&self) -> Option<&str> {
        match &self.0 {
            Val::BStr(bytes) | Val::TStr(bytes) => std::str::from_utf8(bytes).ok(),
            _ => None,
        }
    }

    pub(super) fn needs_text(&self) -> Result<&str, Error<Value>> {
        self.as_text()
            .ok_or_else(|| wrong(format!("this needs a text, and {self} is none")))
    }

    pub(super) fn as_number(&self) -> Option<f64> {
        jaq_std::ValT::as_f64(self)
    }

    pub(super) fn needs_number(&self) -> Result<f64, Error<Value>> {
        self.as_number()
            .ok_or_else(|| wrong(format!("this needs a number, and {self} is none")))
    }

    /// The JSON text, with null for what is no number, as in jq.
    pub(super) fn to_json(&self) -> String {
        let mut json = String::new();
        // only the results have a limit for their depth
        let _ = write(&self.0, &mut json, Depth::Any);
        json
    }

    /// The position of an item, `None` in front of the first one. A number such as 1.5 is cut off, as in jq.
    pub(super) fn position(&self, length: usize) -> Result<Option<usize>, Error<Value>> {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a number that is too large becomes the largest one"
        )]
        let place = self.needs_number()?.floor() as i64;
        if place >= 0 {
            return Ok(usize::try_from(place).ok());
        }
        let from_end = usize::try_from(place.unsigned_abs()).unwrap_or(usize::MAX);
        Ok(length.checked_sub(from_end))
    }

    fn no_key(&self, key: &Value) -> Error<Value> {
        wrong(match (&self.0, &key.0) {
            (Val::Arr(_), Val::TStr(_)) => format!("{self} has no keys, so {key} cannot be looked up"),
            (Val::Obj(_), _) => format!("the key of a map is a text, and {key} is none"),
            (_, Val::Num(_)) => format!("{self} has no items, so number {key} cannot be looked up"),
            _ => format!("{self} has no keys, so {key} cannot be looked up"),
        })
    }

    fn is_slice(key: &Value) -> bool {
        matches!(key.0, Val::Obj(_))
    }

    /// The two ends of `{"start": 1, "end": 2}`, as `path` writes `[1:2]`.
    fn ends(key: &Value) -> [Option<Value>; 2] {
        ["start", "end"].map(|name| match &key.0 {
            Val::Obj(map) => map.get(&text(name).0).cloned().map(Value),
            _ => None,
        })
    }

    /// The first item and the one behind the last, `None` for a key that is no part such as `[1:2]`.
    pub(super) fn part_of(&self, length: usize) -> Result<Option<(usize, usize)>, Error<Value>> {
        let [start, end] = Value::ends(self);
        let part = Value::is_slice(self).then(|| Value::cut(&(start.as_ref()..end.as_ref()), length));
        part.transpose()
    }

    fn cut(range: &Range<&Value>, length: usize) -> Result<(usize, usize), Error<Value>> {
        let end = |value: Option<&Value>, open: usize, is_end: bool| match value {
            None | Some(Value(Val::Null)) => Ok(open),
            Some(value) => {
                let number = value.needs_number()?;
                // jq takes an item that is only partly inside
                let number = if is_end { number.ceil() } else { number.floor() };
                Ok(tidy(Val::from(number)).position(length)?.unwrap_or(0).min(length))
            }
        };
        let (start, stop) = (end(range.start, 0, false)?, end(range.end, length, true)?);
        Ok((start, stop.max(start)))
    }

    /// Without a copy of the values, or a long sum of maps would copy all of them each time.
    fn calculate(self, other: Value, sign: &str, run: fn(Val, Val) -> jaq_json::ValR) -> ValR<Value> {
        let is_possible = matches!(
            (&self.0, &other.0, sign),
            (Val::Num(_), Val::Num(_), _)
                | (Val::Null, _, "+")
                | (_, Val::Null, "+")
                | (Val::TStr(_), Val::TStr(_), "+" | "/")
                | (Val::Arr(_), Val::Arr(_), "+" | "-")
                | (Val::Obj(_), Val::Obj(_), "+" | "*")
        );
        if is_possible {
            return run(self.0, other.0)
                .map(tidy)
                .map_err(|problem| wrong(problem.to_string()));
        }
        let is_text = |value: &Value| matches!(value.0, Val::TStr(_) | Val::BStr(_));
        let is_number = |value: &Value| matches!(value.0, Val::Num(_));
        let both = [&self, &other];
        let is_about_text = both.iter().any(|value| is_text(value));
        let why = if is_about_text && both.iter().all(|value| is_text(value) || is_number(value)) {
            TEXT_IS_NO_NUMBER.to_string()
        } else {
            format!("because that does not work with {} and {}", self.kind(), other.kind())
        };
        Err(wrong(format!("cannot calculate {self} {sign} {other}, {why}")))
    }

    fn check_not_zero(&self, divisor: &Value) -> Result<(), Error<Value>> {
        if divisor.as_number() == Some(0.0) && self.as_number().is_some() {
            return Err(wrong(format!("cannot divide {self} by 0")));
        }
        Ok(())
    }

    fn repeat(&self, count: &Value) -> Option<ValR<Value>> {
        let (words, count) = (self.as_text()?, count.as_number()?);
        if count <= 0.0 {
            return Some(Ok(if count < 0.0 { null() } else { text("") }));
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a number that is too large becomes the largest one"
        )]
        let count = count.max(1.0) as usize;
        let is_short = count
            .checked_mul(words.len())
            .is_some_and(|length| length <= LONGEST_TEXT);
        Some(if is_short {
            Ok(text(words.repeat(count)))
        } else {
            Err(wrong("the text would be longer than 100 MiB"))
        })
    }
}

/// For messages: a single value as it is, and the size of the others.
impl Display for Value {
    fn fmt(&self, to: &mut Formatter) -> std::fmt::Result {
        const LONGEST: usize = 30;
        match &self.0 {
            Val::Arr(items) => write!(to, "a list with {}", plural(items.len(), "item")),
            Val::Obj(map) => write!(to, "a map with {}", plural(map.len(), "key")),
            Val::Num(_) | Val::TStr(_) | Val::BStr(_) if HIDES_VALUES.get() => to.write_str(self.kind()),
            Val::TStr(_) | Val::BStr(_) => {
                let words = self.as_text().unwrap_or_default();
                let start: String = words.chars().take(LONGEST).collect();
                let end = if start.len() < words.len() { "..." } else { "" };
                to.write_str(&text(start + end).to_json())
            }
            _ => to.write_str(&self.to_json()),
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Value {
        Value(Val::from(value))
    }
}

impl From<isize> for Value {
    fn from(value: isize) -> Value {
        Value(Val::from(value))
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Value {
        Value(Val::from(value))
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Value {
        tidy(Val::from(value))
    }
}

impl From<String> for Value {
    fn from(value: String) -> Value {
        Value(Val::from(value))
    }
}

impl From<Range<Value>> for Value {
    fn from(range: Range<Value>) -> Value {
        let end = |value: Option<Value>| value.unwrap_or_else(null).0;
        let ends = [("start", end(range.start)), ("end", end(range.end))];
        Value(Val::obj(
            ends.into_iter().map(|(name, value)| (text(name).0, value)).collect(),
        ))
    }
}

impl FromIterator<Value> for Value {
    fn from_iter<Values: IntoIterator<Item = Value>>(values: Values) -> Value {
        list(values.into_iter().map(|value| value.0).collect())
    }
}

impl Add for Value {
    type Output = ValR<Value>;

    fn add(self, other: Value) -> ValR<Value> {
        self.calculate(other, "+", Val::add)
    }
}

impl Sub for Value {
    type Output = ValR<Value>;

    fn sub(self, other: Value) -> ValR<Value> {
        self.calculate(other, "-", Val::sub)
    }
}

impl Mul for Value {
    type Output = ValR<Value>;

    fn mul(self, other: Value) -> ValR<Value> {
        let repeated = self.repeat(&other).or_else(|| other.repeat(&self));
        repeated.unwrap_or_else(|| self.calculate(other, "*", Val::mul))
    }
}

impl Div for Value {
    type Output = ValR<Value>;

    fn div(self, other: Value) -> ValR<Value> {
        self.check_not_zero(&other)?;
        self.calculate(other, "/", Val::div)
    }
}

impl Rem for Value {
    type Output = ValR<Value>;

    /// jq cuts off the digits behind the point first.
    fn rem(self, other: Value) -> ValR<Value> {
        let whole = |value: Value| match value.as_number() {
            Some(number) if !jaq_std::ValT::is_int(&value) => Value::from(number.trunc()),
            _ => value,
        };
        let (left, right) = (whole(self), whole(other));
        left.check_not_zero(&right)?;
        left.calculate(right, "%", Val::rem)
    }
}

impl Neg for Value {
    type Output = ValR<Value>;

    fn neg(self) -> ValR<Value> {
        let message = format!(
            "cannot calculate -{self}, because that does not work with {}",
            self.kind()
        );
        (-self.0).map(tidy).map_err(|_| wrong(message))
    }
}

/// The first result of a change, `None` if the value goes.
pub(super) fn first<'a>(mut results: impl Iterator<Item = ValX<'a, Value>>) -> ValX<'a, Option<Val>, Value> {
    Ok(results.next().transpose()?.map(|value| value.0))
}

impl ValT for Value {
    fn from_num(digits: &str) -> ValR<Value> {
        Val::from_num(digits)
            .map(Value)
            .map_err(|problem| wrong(problem.to_string()))
    }

    fn from_map<Entries: IntoIterator<Item = (Value, Value)>>(entries: Entries) -> ValR<Value> {
        let entry = |(key, value): (Value, Value)| match key.0 {
            Val::TStr(_) => Ok((key.0, value.0)),
            _ => Err(wrong(format!("the key of a map is a text, and {key} is none"))),
        };
        let map: Map = entries.into_iter().map(entry).collect::<Result<_, _>>()?;
        Ok(Value(Val::obj(map)))
    }

    fn key_values(self) -> Box<dyn Iterator<Item = ValR<(Value, Value), Value>>> {
        match self.0 {
            Val::Arr(items) => {
                let items = Rc::unwrap_or_clone(items).into_iter().enumerate();
                Box::new(items.map(|(number, item)| Ok((Value::from(number), Value(item)))))
            }
            Val::Obj(map) => {
                let entries = Rc::unwrap_or_clone(map).into_iter();
                Box::new(entries.map(|(key, value)| Ok((Value(key), Value(value)))))
            }
            _ => Box::new(std::iter::once(Err(no_entries(&self)))),
        }
    }

    fn values(self) -> Box<dyn Iterator<Item = ValR<Value>>> {
        Box::new(self.key_values().map(|entry| Ok(entry?.1)))
    }

    fn index(self, key: &Value) -> ValR<Value> {
        if Value::is_slice(key) && !matches!(self.0, Val::Obj(_)) {
            let [start, end] = Value::ends(key);
            return self.range(start.as_ref()..end.as_ref());
        }
        let found = match (&self.0, &key.0) {
            (Val::Null, Val::Null | Val::TStr(_) | Val::Num(_)) => None,
            (Val::Obj(map), Val::TStr(_)) => map.get(&key.0),
            (Val::Arr(items), Val::Num(_)) => key.position(items.len())?.and_then(|at| items.get(at)),
            (Val::Arr(_), Val::Arr(_)) => return super::functions::indices(&self, key),
            _ => return Err(self.no_key(key)),
        };
        Ok(found.cloned().map_or_else(null, Value))
    }

    fn range(self, range: Range<&Value>) -> ValR<Value> {
        match &self.0 {
            Val::Null => Ok(self),
            Val::Arr(items) => {
                let (start, end) = Value::cut(&range, items.len())?;
                Ok(list(items.get(start..end).unwrap_or_default().to_vec()))
            }
            Val::TStr(_) | Val::BStr(_) => {
                let words = self.needs_text()?;
                let (start, end) = Value::cut(&range, words.chars().count())?;
                Ok(text(words.chars().skip(start).take(end - start).collect::<String>()))
            }
            _ => Err(wrong(format!("{self} has no parts, so [:] does not work with it"))),
        }
    }

    fn map_values<'a, Results: Iterator<Item = ValX<'a, Value>>>(
        self,
        optional: Opt,
        change: impl Fn(Value) -> Results,
    ) -> ValX<'a, Value> {
        match self.0 {
            Val::Arr(items) => {
                let items = Rc::unwrap_or_clone(items).into_iter();
                let changed = items.filter_map(|item| first(change(Value(item))).transpose());
                Ok(list(changed.collect::<Result<_, _>>()?))
            }
            Val::Obj(map) => {
                let entries = Rc::unwrap_or_clone(map).into_iter();
                let changed = entries.filter_map(|(key, value)| {
                    let value = first(change(Value(value))).transpose()?;
                    Some(value.map(|value| (key, value)))
                });
                Ok(Value(Val::obj(changed.collect::<Result<_, _>>()?)))
            }
            _ => optional.fail(self, |value| Exn::from(no_entries(&value))),
        }
    }

    fn map_index<'a, Results: Iterator<Item = ValX<'a, Value>>>(
        self,
        key: &Value,
        optional: Opt,
        change: impl Fn(Value) -> Results,
    ) -> ValX<'a, Value> {
        if Value::is_slice(key) && !matches!(self.0, Val::Obj(_)) {
            let [start, end] = Value::ends(key);
            return self.map_range(start.as_ref()..end.as_ref(), optional, change);
        }
        // a value that is not there yet gets the map or the list around it
        let around = match (self.0, &key.0) {
            (Val::Null, Val::TStr(_)) => Val::obj(Map::default()),
            (Val::Null, Val::Num(_)) => Val::Arr(Rc::default()),
            (around, _) => around,
        };
        match (around, &key.0) {
            (Val::Obj(mut map), Val::TStr(_)) => {
                let entries = Rc::make_mut(&mut map);
                let old = entries.get_mut(&key.0).map(std::mem::take);
                match first(change(Value(old.unwrap_or_default())))? {
                    Some(new) => drop(entries.insert(key.0.clone(), new)),
                    None => drop(entries.shift_remove(&key.0)),
                }
                Ok(Value(Val::Obj(map)))
            }
            (Val::Arr(mut items), Val::Num(_)) => {
                let Some(at) = key.position(items.len())? else {
                    let message = format!("the list has no item {key}, only {}", plural(items.len(), "item"));
                    return optional.fail(Value(Val::Arr(items)), |_| Exn::from(wrong(message)));
                };
                if at > LONGEST_LIST.max(items.len()) {
                    return Err(Exn::from(wrong(format!("a list with an item {key} would be too long"))));
                }
                let new = first(change(items.get(at).cloned().map_or_else(null, Value)))?;
                let entries = Rc::make_mut(&mut items);
                match new {
                    Some(new) => {
                        if entries.len() <= at {
                            entries.resize(at + 1, Val::Null);
                        }
                        if let Some(place) = entries.get_mut(at) {
                            *place = new;
                        }
                    }
                    None if at < entries.len() => drop(entries.remove(at)),
                    None => {}
                }
                Ok(Value(Val::Arr(items)))
            }
            (around, _) => optional.fail(Value(around), |value| Exn::from(value.no_key(key))),
        }
    }

    fn map_range<'a, Results: Iterator<Item = ValX<'a, Value>>>(
        self,
        range: Range<&Value>,
        optional: Opt,
        change: impl Fn(Value) -> Results,
    ) -> ValX<'a, Value> {
        let mut items = match self.0 {
            Val::Null => Rc::default(),
            Val::Arr(items) => items,
            _ => {
                let message = format!("only a part of a list can change, and {self} is none");
                return optional.fail(self, |_| Exn::from(wrong(message)));
            }
        };
        let (start, end) = Value::cut(&range, items.len())?;
        let part = list(items.get(start..end).unwrap_or_default().to_vec());
        let new = match first(change(part))? {
            None => Rc::default(),
            Some(Val::Arr(new)) => new,
            Some(other) => {
                let message = format!(
                    "a part of a list needs a list in its place, and {} is none",
                    Value(other)
                );
                return Err(Exn::from(wrong(message)));
            }
        };
        Rc::make_mut(&mut items).splice(start..end, new.iter().cloned());
        Ok(Value(Val::Arr(items)))
    }

    fn as_bool(&self) -> bool {
        self.0.as_bool()
    }

    fn into_string(self) -> Value {
        match self.0 {
            Val::TStr(_) => self,
            _ => text(self.to_json()),
        }
    }
}

fn no_entries(value: &Value) -> Error<Value> {
    wrong(format!("{value} has no entries, and .[] needs a map or a list"))
}

impl jaq_std::ValT for Value {
    fn into_seq<Values: FromIterator<Value>>(self) -> Result<Values, Value> {
        match self.0 {
            Val::Arr(items) => Ok(Rc::unwrap_or_clone(items).into_iter().map(Value).collect()),
            _ => Err(self),
        }
    }

    fn is_int(&self) -> bool {
        jaq_std::ValT::is_int(&self.0)
    }

    fn as_isize(&self) -> Option<isize> {
        jaq_std::ValT::as_isize(&self.0)
    }

    fn as_f64(&self) -> Option<f64> {
        jaq_std::ValT::as_f64(&self.0)
    }

    fn is_utf8_str(&self) -> bool {
        jaq_std::ValT::is_utf8_str(&self.0)
    }

    fn as_bytes(&self) -> Option<&[u8]> {
        jaq_std::ValT::as_bytes(&self.0)
    }

    fn as_sub_str(&self, part: &[u8]) -> Value {
        Value(jaq_std::ValT::as_sub_str(&self.0, part))
    }

    fn from_utf8_bytes(bytes: impl AsRef<[u8]> + Send + 'static) -> Value {
        Value(<Val as jaq_std::ValT>::from_utf8_bytes(bytes))
    }
}

/// Runs a function that gives one value.
pub(super) fn once<'a>(result: ValR<Value>) -> Items<'a> {
    Box::new(std::iter::once(result.map_err(Exn::from)))
}
