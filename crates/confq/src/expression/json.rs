//! Writes the values of an expression as JSON on one line.

use confq_core::json::string;
use jaq_json::{Num, Val};
use std::fmt::Write as _;

/// Deeper values are a mistake of the expression, and every reader has its limit.
pub(super) const DEEPEST: usize = 200;
const LARGEST: &str = "1.7976931348623157e+308";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Depth {
    Any,
    /// How many levels are left.
    Left(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NotWritten {
    TooDeep,
    /// Infinite, or the result of something such as `nan`.
    NoNumber,
}

/// With a limit for the depth, a value that is no JSON is an error too. Otherwise it is written as jq does.
pub(super) fn write(value: &Val, to: &mut String, depth: Depth) -> Result<(), NotWritten> {
    let below = match depth {
        Depth::Any => Depth::Any,
        Depth::Left(left) => Depth::Left(left.checked_sub(1).ok_or(NotWritten::TooDeep)?),
    };
    match value {
        Val::Null => to.push_str("null"),
        Val::Bool(value) => to.push_str(if *value { "true" } else { "false" }),
        Val::Num(Num::Float(number)) if !number.is_finite() => {
            if depth != Depth::Any {
                return Err(NotWritten::NoNumber);
            }
            match number {
                number if number.is_nan() => to.push_str("null"),
                number if *number < 0.0 => to.extend(["-", LARGEST]),
                _ => to.push_str(LARGEST),
            }
        }
        // writing to a String cannot fail
        Val::Num(Num::Float(number)) => drop(write!(to, "{number:?}")),
        Val::Num(number) => drop(write!(to, "{number}")),
        Val::BStr(bytes) | Val::TStr(bytes) => to.push_str(&string(&String::from_utf8_lossy(bytes))),
        Val::Arr(items) => {
            to.push('[');
            for (number, item) in items.iter().enumerate() {
                to.push_str(if number > 0 { "," } else { "" });
                write(item, to, below)?;
            }
            to.push(']');
        }
        Val::Obj(map) => {
            to.push('{');
            for (number, (key, value)) in map.iter().enumerate() {
                to.push_str(if number > 0 { "," } else { "" });
                match key {
                    Val::TStr(_) | Val::BStr(_) => write(key, to, Depth::Any)?,
                    // only fromjson can read such a key
                    _ => to.push_str(&string(&key.to_string())),
                }
                to.push(':');
                write(value, to, below)?;
            }
            to.push('}');
        }
    }
    Ok(())
}
