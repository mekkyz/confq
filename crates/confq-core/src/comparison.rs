//! How a condition compares a value with the wanted one, as in `replicas>=3` or `image~=nginx:*`.

use crate::path::split_value;
use crate::reader::{Meaning, read};
use std::cmp::Ordering;

/// What stands between a path and a value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Comparison {
    /// `=`, the same text.
    Same,
    /// `!=`, another text or nothing.
    Other,
    /// `~=`, a text in which `*` stands for any letters.
    Like,
    /// `<`, a smaller number.
    Less,
    /// `<=`
    AtMost,
    /// `>`, a larger number.
    More,
    /// `>=`
    AtLeast,
}

impl Comparison {
    /// The longer signs come first, because each one can start like a shorter one.
    const ALL: [Comparison; 7] = [
        Comparison::Other,
        Comparison::Like,
        Comparison::AtMost,
        Comparison::AtLeast,
        Comparison::Same,
        Comparison::Less,
        Comparison::More,
    ];

    /// The sign, such as `>=`.
    pub fn sign(self) -> &'static str {
        match self {
            Comparison::Same => "=",
            Comparison::Other => "!=",
            Comparison::Like => "~=",
            Comparison::Less => "<",
            Comparison::AtMost => "<=",
            Comparison::More => ">",
            Comparison::AtLeast => ">=",
        }
    }

    fn is_about_numbers(self) -> bool {
        !matches!(self, Comparison::Same | Comparison::Other | Comparison::Like)
    }

    /// False for a comparison of numbers with something else.
    pub(crate) fn takes(self, wanted: &str) -> bool {
        !self.is_about_numbers() || number(wanted.trim()).is_some()
    }

    /// Reads the sign at the start of a text, and returns what is behind it.
    pub(crate) fn sign_at_start(text: &str) -> Option<(Comparison, &str)> {
        let read = |one: Comparison| Some((one, text.strip_prefix(one.sign())?));
        Comparison::ALL.into_iter().find_map(read)
    }

    /// Takes the start of a longer sign off a path that ends in front of a `=`.
    pub(crate) fn before_equals<'path>(path: &'path str, wanted: &str) -> (&'path str, Comparison) {
        for one in [
            Comparison::Other,
            Comparison::Like,
            Comparison::AtMost,
            Comparison::AtLeast,
        ] {
            let start = one.sign().trim_end_matches('=');
            if let Some(path) = path.strip_suffix(start).filter(|_| one.takes(wanted))
                && !path.is_empty()
                // the key << brings a map
                && !path.ends_with(['<', '>'])
            {
                return (path, one);
            }
        }
        (path, Comparison::Same)
    }

    /// Splits `replicas<3`, in which no `=` stands behind the path.
    pub(crate) fn split_number(text: &str) -> Option<(&str, Comparison, &str)> {
        let at = text.rfind(['<', '>'])?;
        let (path, rest) = text.split_at_checked(at)?;
        let (found, wanted) = Comparison::sign_at_start(rest)?;
        (found.takes(wanted) && !path.is_empty() && !path.ends_with(['<', '>'])).then_some((path, found, wanted))
    }

    /// True if a value fits. Numbers are compared by what they are worth, also in quotes.
    pub fn fits(self, value: &str, wanted: &str) -> bool {
        let order = || compare(number(value)?, number(wanted.trim())?);
        match self {
            Comparison::Same => value == wanted,
            Comparison::Other => value != wanted,
            Comparison::Like => is_like(value, wanted),
            Comparison::Less => order() == Some(Ordering::Less),
            Comparison::More => order() == Some(Ordering::Greater),
            Comparison::AtMost => order().is_some_and(Ordering::is_le),
            Comparison::AtLeast => order().is_some_and(Ordering::is_ge),
        }
    }
}

/// Splits a condition into its path, its comparison and its value. `None` if there is only a path.
pub(crate) fn split_condition(text: &str) -> Option<(&str, Comparison, &str)> {
    let Some((path, wanted)) = split_value(text) else {
        let (path, found, wanted) = Comparison::split_number(text)?;
        return Some((path.trim_end(), found, wanted.trim()));
    };
    match Comparison::before_equals(path, wanted) {
        (_, Comparison::Same) => Some((path, Comparison::Same, wanted)),
        (path, found) => Some((path.trim_end(), found, wanted.trim())),
    }
}

fn number(text: &str) -> Option<Meaning> {
    // TOML and YAML 1.1 write 1_000
    let is_grouped = text.contains('_')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"_.+-".contains(&byte));
    let plain = if is_grouped {
        text.replace('_', "")
    } else {
        text.to_string()
    };
    match read(&plain).yaml12 {
        Meaning::Integer(None) => plain.parse().ok().map(Meaning::Float),
        found @ (Meaning::Integer(_) | Meaning::Float(_)) => Some(found),
        _ => None,
    }
}

/// `None` for `.nan`, which is neither smaller nor larger.
fn compare(one: Meaning, two: Meaning) -> Option<Ordering> {
    #[expect(
        clippy::cast_precision_loss,
        reason = "only used to compare a whole number with a fraction"
    )]
    let fraction = |meaning| match meaning {
        Meaning::Integer(Some(value)) => Some(value as f64),
        Meaning::Float(value) => Some(value),
        _ => None,
    };
    match (one, two) {
        (Meaning::Integer(Some(one)), Meaning::Integer(Some(two))) => Some(one.cmp(&two)),
        _ => fraction(one)?.partial_cmp(&fraction(two)?),
    }
}

/// `*` stands for any letters, also none. The time does not grow with the number of stars.
fn is_like(text: &str, pattern: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or_default();
    let Some(mut rest) = text.strip_prefix(first) else {
        return false;
    };
    let Some(last) = parts.next_back() else {
        return rest.is_empty();
    };
    for part in parts {
        match rest.split_once(part) {
            Some((_, after)) => rest = after,
            None => return false,
        }
    }
    rest.ends_with(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_condition_has_a_path_a_sign_and_a_value() {
        use Comparison::{AtLeast, AtMost, Less, Like, More, Other, Same};
        for (text, expected) in [
            ("kind=Deployment", Some(("kind", Same, "Deployment"))),
            ("kind!=Deployment", Some(("kind", Other, "Deployment"))),
            ("a.image~=nginx:*", Some(("a.image", Like, "nginx:*"))),
            ("replicas>=3", Some(("replicas", AtLeast, "3"))),
            ("replicas <= -1.5", Some(("replicas", AtMost, "-1.5"))),
            ("replicas<3", Some(("replicas", Less, "3"))),
            ("a[*].cpu > 0.5", Some(("a[*].cpu", More, "0.5"))),
            ("list[port>80].name=x", Some(("list[port>80].name", Same, "x"))),
            ("a=b>3", Some(("a", Same, "b>3"))),
            ("a=b!=c", Some(("a", Same, "b!=c"))),
            // a key can end like a sign
            ("\"a>\"=3", Some(("\"a>\"", Same, "3"))),
            ("a>=x", Some(("a>", Same, "x"))),
            ("a.<<=3", Some(("a.<<", Same, "3"))),
            ("a==3", Some(("a", Same, "=3"))),
            ("a.<<", None),
            ("a>b", None),
            ("\"a>3\"", None),
            ("!=x", Some(("!", Same, "x"))),
            ("<3", None),
        ] {
            assert_eq!(split_condition(text), expected, "{text}");
        }
    }

    #[test]
    fn numbers_are_compared_by_what_they_are_worth() {
        for (value, sign, wanted, expected) in [
            ("10", Comparison::More, "9", true),
            ("9", Comparison::More, "9", false),
            ("9", Comparison::AtLeast, "9.0", true),
            ("0.5", Comparison::Less, "1", true),
            ("-2", Comparison::Less, "-1", true),
            ("1_000", Comparison::AtMost, "1000", true),
            ("0x10", Comparison::AtLeast, "16", true),
            ("9007199254740993", Comparison::More, "9007199254740992", true),
            ("x", Comparison::Less, "1", false),
            ("x", Comparison::More, "1", false),
            ("", Comparison::AtMost, "1", false),
            (".nan", Comparison::AtMost, "1", false),
            ("1.2.3", Comparison::AtLeast, "1", false),
        ] {
            assert_eq!(sign.fits(value, wanted), expected, "{value} {} {wanted}", sign.sign());
        }
    }

    #[test]
    fn a_star_stands_for_any_letters() {
        for (pattern, text, expected) in [
            ("nginx:*", "nginx:1.27", true),
            ("nginx:*", "nginx", false),
            ("*", "", true),
            ("*/shop/*:2", "ghcr.io/shop/web:2", true),
            ("*/shop/*:2", "ghcr.io/shop/web:3", false),
            ("a*a", "a", false),
            ("a*a", "aa", true),
            ("a*b*c", "abcbc", true),
            ("nginx", "nginx", true),
            ("nginx", "nginx:1", false),
        ] {
            assert_eq!(is_like(text, pattern), expected, "{pattern} {text}");
        }
        assert!(
            !is_like(&("a".repeat(50_000) + "b"), &"*a".repeat(20_000)),
            "this ends quickly"
        );
    }
}
