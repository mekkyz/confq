//! `--where` and `--without`: conditions for whole documents, or for the entries of a `[*]`.

use crate::command_line::{Call, HIDDEN_VALUE, for_tools, shell_word};
use crate::failure::{Failure, Result};
use crate::input::STANDARD_INPUT;
use crate::places::{Named, with_quotes_for};
use crate::secrets::Secrets;
use crate::spelling::read_path;
use clap::{Arg, ArgAction, Command};
use confq_core::program::PROGRAM;
use confq_core::suggest::{closest, deeper_below_entries};
use confq_core::{Address, Comparison, Kind, Match, NodeId, Path, Tree, parse};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Condition {
    pub(crate) typed: String,
    pub(crate) address: Address,
    /// `None` if any value counts.
    value: Option<String>,
    sign: Comparison,
    flag: Flag,
    /// True if the value has to be missing, so for `--without`, for `--where` with `!=`, but not for both.
    pub(crate) is_without: bool,
    /// The same text as it was read before there were signs: `c>=3` is the value 3 behind the key `c>`. It counts where this key is.
    before_signs: Option<Box<Condition>>,
}

/// The flag in front of a condition.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Flag {
    Where,
    /// Another way to fulfil the condition before it.
    Or,
    Without,
}

impl Flag {
    const ALL: [Flag; 3] = [Flag::Where, Flag::Or, Flag::Without];

    fn name(self) -> &'static str {
        match self {
            Flag::Where => "where",
            Flag::Or => "or",
            Flag::Without => "without",
        }
    }

    fn typed(self) -> &'static str {
        match self {
            Flag::Where => "--where",
            Flag::Or => "--or",
            Flag::Without => "--without",
        }
    }
}

/// What is wrong with the sign between a path and a value.
pub(crate) enum WrongSign {
    /// `==`, with the same condition as confq writes it.
    Double(String),
    /// `<` or `>` in front of something that is no number.
    NoNumber(&'static str),
    /// A value in quotes, with the same condition without them.
    Quotes(String),
}

/// Each `--or` stands behind the condition that it belongs to.
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub(crate) struct Conditions(Vec<Condition>);

/// Whether a document or an entry is meant.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Fit {
    No,
    /// Only `--without` leaves it out.
    LeftOut,
    Yes,
}

/// How much of a condition is true for at least one entry of the path.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug)]
pub(crate) enum AtEntries {
    #[default]
    NoEntry,
    Nothing,
    /// With another value.
    Key,
    Value,
}

/// A file, the number of a document and the path of an entry. The path is empty for the whole document.
type Place = (String, usize, Path);

/// What each `--without` leaves out although there is only `null` or nothing behind its key, and if these are entries.
#[derive(Default)]
pub(crate) struct EmptyKeys(BTreeMap<(String, bool), HashSet<Place>>);

/// What a file has in place of the value of a condition.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum OtherValue {
    /// The condition with the value that was probably meant.
    Meant(String),
    /// Values that no message names, because one could be a password.
    Hidden { path: Address, has_several_documents: bool },
}

impl OtherValue {
    pub(crate) fn tip(&self, call: &Call, typed: &str) -> Option<String> {
        let (path, has_several_documents) = match self {
            OtherValue::Meant(right) => return Some(call.did_you_mean_everywhere(typed, right)),
            OtherValue::Hidden {
                path,
                has_several_documents,
            } => (path, *has_several_documents),
        };
        let file = Named::read(&call.value("file")?).file;
        if file == STANDARD_INPUT {
            return None;
        }
        // a path in one file is about one document, but not with a condition
        let needs_condition = path.count_stars() == 0 && has_several_documents && std::path::Path::new(&file).is_file();
        let path = shell_word(&path.to_string());
        let condition = if needs_condition {
            format!(" --where {path}")
        } else {
            String::new()
        };
        let command = for_tools(format!("{PROGRAM} get {} {path}{condition}", shell_word(&file)));
        Some(format!("{command} shows the values"))
    }
}

impl EmptyKeys {
    /// One for each condition, such as `2 entries have null or nothing behind services[*].restart, so ...`.
    pub(crate) fn notes(&self) -> impl Iterator<Item = String> {
        self.0.iter().map(|((typed, is_entry), places)| {
            let (one, several) = if *is_entry {
                ("entry", "entries")
            } else {
                ("document", "documents")
            };
            match places.len() {
                1 => format!("1 {one} has null or nothing behind {typed}, so --without leaves it out"),
                count => format!("{count} {several} have null or nothing behind {typed}, so --without leaves them out"),
            }
        })
    }
}

impl Conditions {
    pub(crate) fn flags(command: Command) -> Command {
        let flag = |name: &'static str, value: &'static str, help: &'static str| {
            Arg::new(name)
                .long(name)
                .value_name(value)
                .action(ArgAction::Append)
                .allow_hyphen_values(true)
                .help(help)
        };
        command
            .arg(flag(
                "where",
                "PATH[=VALUE]",
                "Only where this is, such as kind=Deployment",
            ))
            .arg(flag(
                "or",
                "PATH[=VALUE]",
                "Or where this is, for the --where before it",
            ))
            .arg(flag(
                "without",
                "PATH[=VALUE]",
                "Only where it is not. A key with null is there",
            ))
    }

    pub(crate) fn of(call: &Call) -> Result<Conditions> {
        let file = call.file().unwrap_or_default();
        let read = |flag: Flag, typed: String| -> Result<Condition> {
            let typed = with_quotes_for(&file, &typed);
            let mut condition = Condition::read(&typed, flag, |path, end| read_path(call, path, end))?;
            if let Some(value) = condition.value.as_ref().filter(|_| call.hides_values()) {
                let path = typed.strip_suffix(value.as_str()).unwrap_or_default();
                condition.typed = format!("{path}{HIDDEN_VALUE}");
            }
            Ok(condition)
        };
        let (mut with, mut without, mut before) = (Vec::new(), Vec::new(), None);
        for (name, typed) in call.values_in_order(&Flag::ALL.map(Flag::name)) {
            let Some(flag) = Flag::ALL.into_iter().find(|flag| flag.name() == name) else {
                continue;
            };
            match (flag, before) {
                (Flag::Without, _) => without.push(read(flag, typed)?),
                (Flag::Where, _) | (Flag::Or, Some(Flag::Where | Flag::Or)) => with.push(read(flag, typed)?),
                (Flag::Or, None) => return Err(Failure::wrong_use("--or needs a --where in front of it")),
                (Flag::Or, Some(Flag::Without)) => {
                    let failure = Failure::wrong_use("--or belongs to a --where, and there is a --without before it");
                    return Err(failure.tip("a second --without leaves out more, so take that one"));
                }
            }
            before = Some(flag);
        }
        with.append(&mut without);
        Ok(Conditions(with))
    }

    /// Each condition with its `--or`.
    fn groups(&self) -> impl Iterator<Item = &[Condition]> {
        self.0.chunk_by(|_, next| next.flag == Flag::Or)
    }

    /// The flag that leaves something out although nothing is wrong with it, for a message.
    pub(crate) fn leaving_flag(&self) -> &'static str {
        let mut flags = self.0.iter().filter(|one| one.is_without).map(Condition::flag);
        flags.next().unwrap_or("--without")
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Condition> {
        self.0.iter()
    }

    /// Such as `with kind=Deployment and without spec.replicas`.
    pub(crate) fn in_words(&self) -> String {
        let without = self.0.iter().filter(|one| one.is_without);
        let without: Vec<_> = without.map(Condition::without_opposite).collect();
        let parts = [("with", self.wanted()), ("without", without.join(" or "))];
        let parts = parts.iter().filter(|(_, conditions)| !conditions.is_empty());
        parts
            .map(|(word, conditions)| format!("{word} {conditions}"))
            .collect::<Vec<_>>()
            .join(" and ")
    }

    pub(crate) fn no_document_has(&self, path: &str) -> String {
        let who = if self.wanted().is_empty() {
            "none of the documents"
        } else {
            "no document"
        };
        format!("{who} {} has {path}", self.in_words())
    }

    fn list<'conditions>(conditions: impl Iterator<Item = &'conditions Condition>) -> String {
        conditions.fold(String::new(), |text, condition| {
            let word = match condition.flag {
                _ if text.is_empty() => "",
                Flag::Or => " or ",
                Flag::Where | Flag::Without => " and ",
            };
            text + word + &condition.without_opposite()
        })
    }

    /// Only the ones with `--where`.
    pub(crate) fn wanted(&self) -> String {
        Conditions::list(self.0.iter().filter(|one| !one.is_without))
    }

    /// The ones with `--where` about whole documents, empty if there are none.
    pub(crate) fn wanted_of_documents(&self, path: &Address) -> String {
        Conditions::list(
            self.0
                .iter()
                .filter(|one| !one.is_without && !one.is_about_entries(path)),
        )
    }

    /// The ones with `--where` about the entries of a path, empty if there are none.
    pub(crate) fn wanted_of_entries(&self, path: &Address) -> String {
        Conditions::list(
            self.0
                .iter()
                .filter(|one| !one.is_without && one.is_about_entries(path)),
        )
    }

    pub(crate) fn has_without(&self) -> bool {
        self.0.iter().any(|condition| condition.is_without)
    }

    /// True for `--without` with the same path, which asks for the places where it is missing.
    pub(crate) fn wants_missing(&self, path: &Address) -> bool {
        let mut without = self.0.iter().filter(|condition| condition.is_without);
        without.any(|condition| condition.value.is_none() && condition.address == *path)
    }

    /// Refuses conditions that could be read in two ways.
    pub(crate) fn check(&self, paths: &[&Address]) -> Result<()> {
        for condition in self.0.iter().filter(|condition| condition.address.count_stars() > 0) {
            let shares = |path: &&&Address| path.count_shared_stars(&condition.address) > 0;
            let Some(other) = paths.iter().find(|path| !shares(path)) else {
                continue;
            };
            if let Some(path) = paths.iter().find(shares) {
                let message = format!("{} fits the path {path}, but not {other}", condition.with_flag());
                return Err(Failure::wrong_use(message).tip(format!("change {other} in a call of its own")));
            }
            if let Some(path) = paths.iter().find(|path| path.count_stars() > 0) {
                let message = format!(
                    "{} and the path {path} do not start with the same [*]",
                    condition.with_flag()
                );
                return Err(Failure::wrong_use(message).tip(condition.at_entries_of(path)));
            }
        }
        Ok(())
    }

    /// The documents that fit in this way. Conditions about the entries of the path do not count here.
    pub(crate) fn documents(&self, tree: &Tree, path: &Address, wanted: Fit) -> confq_core::Result<Vec<usize>> {
        let mut found = Vec::new();
        for number in 0..tree.documents().len() {
            if self.fit_document(tree, number, path)? == wanted {
                found.push(number);
            }
        }
        Ok(found)
    }

    pub(crate) fn fit_document(&self, tree: &Tree, number: usize, path: &Address) -> confq_core::Result<Fit> {
        let is_about_document = |group: &&[Condition]| !group.iter().any(|condition| condition.is_about_entries(path));
        fit(self.groups().filter(is_about_document), |condition| {
            condition.is_true_for(tree, |address| values_in(tree, number, address))
        })
    }

    /// `before` is the text without the changes that were already made, because the conditions are about that one.
    pub(crate) fn fit_entry(
        &self,
        (tree, before): (&Tree, Option<&Tree>),
        path: &Address,
        (document, place): (usize, &Match),
    ) -> confq_core::Result<Fit> {
        let is_about_entries = |group: &&[Condition]| group.iter().any(|condition| condition.is_about_entries(path));
        fit(self.groups().filter(is_about_entries), |condition| {
            let star = path.count_shared_stars(&condition.address);
            if star == 0 {
                let tree = before.unwrap_or(tree);
                return condition.is_true_for(tree, |address| values_in(tree, document, address));
            }
            let (Some(entry), Some(path)) = (place.entry(star), place.entry_path(star)) else {
                return Ok(true);
            };
            let rest = |address: &Address| address.split_at_star(star).1;
            let Some(before) = before else {
                return condition.is_true_for(tree, |address| tree.values_below(entry, &rest(address)));
            };
            let found = before.find(document, &path);
            condition.is_true_for(before, |address| match &found {
                Ok(found) => before.values_below(found.value, &rest(address)),
                Err(_) => Ok(Vec::new()),
            })
        })
    }

    /// Remembers a place, or a whole document, that `--without` leaves out only because of keys with `null` or nothing.
    pub(crate) fn add_empty(
        &self,
        empty: &mut EmptyKeys,
        (file, tree): (&str, &Tree),
        path: &Address,
        (document, place): (usize, Option<&Match>),
    ) {
        let is_null = |value: &NodeId| tree.resolve(*value).is_ok_and(|value| tree.is_tagged(value, "null"));
        let values_of = |condition: &Condition| {
            let star = path.count_shared_stars(&condition.address);
            let entry = place.and_then(|place| Some((place.entry(star)?, place.entry_path(star)?)));
            let (values, entry) = match entry {
                None if star > 0 => return None,
                None => (values_in(tree, document, &condition.address), Path::default()),
                Some((node, entry)) => (tree.values_below(node, &condition.address.split_at_star(star).1), entry),
            };
            Some((values.unwrap_or_default(), entry, star > 0))
        };
        let mut reason = None;
        for group in self.groups() {
            let is_right = |condition: &Condition| {
                values_of(condition).is_none_or(|(values, ..)| condition.is_true(tree, &values))
            };
            if group.iter().any(is_right) {
                continue;
            }
            let [condition] = group else { return };
            let Some((values, entry, is_entry)) = values_of(condition) else {
                continue;
            };
            if !condition.is_without || condition.has_value() || !values.iter().all(is_null) {
                return;
            }
            reason.get_or_insert(((condition.typed.clone(), is_entry), entry));
        }
        if let Some((key, entry)) = reason {
            empty
                .0
                .entry(key)
                .or_default()
                .insert((file.to_string(), document, entry));
        }
    }

    /// True if a document has the keys of all `--where`. If nothing fits then, one of the values is another one.
    /// A document of another kind or with another name does not count, unless nothing else is asked for.
    pub(crate) fn has_other_value(&self, tree: &Tree) -> bool {
        let wanted: Vec<&Condition> = self.0.iter().filter(|condition| !condition.is_without).collect();
        let is_name = |condition: &Condition| condition.address.has_open_values();
        let has_value = |is_open| move |condition: &&Condition| condition.has_value() && is_name(condition) == is_open;
        let has_other = wanted.iter().any(has_value(false));
        let is_near = |number, condition: &Condition| {
            let values = values_in(tree, number, &condition.address).unwrap_or_default();
            !values.is_empty() && (!has_other || !is_name(condition) || condition.is_true(tree, &values))
        };
        let is_near_one = |number, group: &[Condition]| {
            group
                .iter()
                .any(|condition| condition.is_without || is_near(number, condition))
        };
        let has_all = |number| self.groups().all(|group| is_near_one(number, group));
        (has_other || wanted.iter().any(has_value(true))) && (0..tree.documents().len()).any(has_all)
    }

    /// Such as `spec.replicas has another value than 3`, if it is clear which value is meant.
    pub(crate) fn other_value_in_words(&self, tree: &Tree) -> Option<String> {
        let ([condition], [_]) = (self.0.as_slice(), tree.documents()) else {
            return None;
        };
        let is_other = condition.sign == Comparison::Same && self.has_other_value(tree);
        condition.value.as_ref().filter(|_| is_other)?;
        let value = condition.end().split_off(1);
        let address = &condition.address;
        (address.count_stars() == 0).then(|| format!("{address} has another value than {value}"))
    }

    /// The tip for a `--where` with a value that the file does not have.
    pub(crate) fn other_value(&self, call: &Call, tree: &Tree) -> Option<String> {
        let mut wanted = self.0.iter().filter(|condition| !condition.is_without);
        wanted.find_map(|condition| condition.other_value(tree)?.tip(call, &condition.typed))
    }
}

impl Condition {
    /// `read` gets the path and what stands behind it.
    fn read(typed: &str, flag: Flag, read: impl Fn(&str, &str) -> Result<Address>) -> Result<Condition> {
        let (path, sign, value) = match Address::split_condition(typed) {
            Some((path, sign, value)) => (path, sign, Some(value.to_string())),
            None => (typed, Comparison::Same, None),
        };
        if path.is_empty() {
            let flag = flag.typed();
            let message = format!("{flag} needs a path, such as kind=Deployment or spec.replicas, not \"{typed}\"");
            return Err(Failure::wrong_use(message));
        }
        let is_old = |value: Option<&str>| {
            // such as the key "c>" or "a<3"
            let end = value.map_or(typed.len(), |value| typed.len() - value.len() - 1);
            let address = typed.get(..end)?.parse().ok()?;
            Some(Box::new(Condition {
                typed: typed.to_string(),
                address,
                value: value.map(str::to_string),
                sign: Comparison::Same,
                flag,
                is_without: flag == Flag::Without,
                before_signs: None,
            }))
        };
        let before_signs = match sign {
            Comparison::Same => None,
            Comparison::Less | Comparison::More => is_old(None),
            _ => Address::split_value(typed).and_then(|(_, value)| is_old(Some(value))),
        };
        Ok(Condition {
            before_signs,
            typed: typed.to_string(),
            address: read(path, typed.get(path.len()..).unwrap_or_default())?,
            value,
            sign,
            flag,
            is_without: (flag == Flag::Without) != (sign == Comparison::Other),
        })
    }

    /// True if a document has this key or value somewhere.
    pub(crate) fn is_somewhere(&self, tree: &Tree) -> bool {
        let is_in = |number| {
            let values = values_in(tree, number, &self.address);
            values.map_or(true, |values| self.has(tree, &values))
        };
        let before_signs = || self.before_signs.as_ref().is_some_and(|one| one.is_somewhere(tree));
        (0..tree.documents().len()).any(is_in) || before_signs()
    }

    /// What the entries of the path have, for a condition about the map in which `[**]` finds the path.
    pub(crate) fn at_entries(&self, tree: &Tree, path: &Address) -> AtEntries {
        let star = path.count_shared_stars(&self.address);
        if star == 0 || !path.split_at_star(star).0.is_only_for_existing() {
            return AtEntries::Value;
        }
        let (_, rest) = self.address.split_at_star(star);
        let of_entry = |entry| match tree.values_below(entry, &rest) {
            Ok(values) if values.is_empty() => AtEntries::Nothing,
            Ok(values) if !self.has(tree, &values) => AtEntries::Key,
            _ => AtEntries::Value,
        };
        let places = (0..tree.documents().len()).filter_map(|number| tree.matches(number, path).ok());
        let entries = places.flatten().filter_map(|place| place.entry(star));
        entries.map(of_entry).max().unwrap_or_default()
    }

    /// The way to the same key or value from the entries of the path on, if it is deeper there.
    pub(crate) fn deeper(&self, tree: &Tree, path: &Address) -> Option<Address> {
        deeper_below_entries(tree, path, &self.address, |value| self.has(tree, &[value]))
    }

    /// The sign of another language, or one that stands in front of a value that it cannot compare.
    pub(crate) fn wrong_sign(&self) -> Option<WrongSign> {
        let Some(value) = &self.value else {
            let sign = ["<", ">"].into_iter().find(|one| self.typed.contains(one))?;
            return Some(WrongSign::NoNumber(sign));
        };
        // other languages have quotes around a text
        let bare = |value: &str| {
            let inside = |quote| value.strip_prefix(quote)?.strip_suffix(quote).map(str::to_string);
            inside('"')
                .or_else(|| inside('\''))
                .unwrap_or_else(|| value.to_string())
        };
        if self.sign != Comparison::Same {
            let is_quoted = bare(value) != *value;
            let right = || format!("{}{}{}", self.address, self.sign.sign(), bare(value));
            return is_quoted.then(|| WrongSign::Quotes(right()));
        }
        let path = self.typed.strip_suffix(value.as_str())?.strip_suffix('=')?.trim_end();
        if let Some(value) = value.trim_start().strip_prefix('=') {
            return Some(WrongSign::Double(format!("{path}={}", bare(value.trim()))));
        }
        let signs = [('<', "<="), ('>', ">=")];
        let (_, sign) = signs.into_iter().find(|(end, _)| path.ends_with(*end))?;
        Some(WrongSign::NoNumber(sign))
    }

    /// `None` if the file has nothing that could have been meant.
    pub(crate) fn other_value(&self, tree: &Tree) -> Option<OtherValue> {
        let wanted = self.value.as_deref()?;
        let ids = (0..tree.documents().len()).filter_map(|number| values_in(tree, number, &self.address).ok());
        let values: BTreeSet<_> = ids.flatten().filter_map(|id| text_of(tree, id)).collect();
        let has_stars = self.sign == Comparison::Same && wanted.contains('*');
        if has_stars && values.iter().any(|value| Comparison::Like.fits(value, wanted)) {
            let path = self.typed.strip_suffix(wanted)?.strip_suffix('=')?;
            return Some(OtherValue::Meant(format!("{path}~={wanted}")));
        }
        if self.address.has_open_values() && self.sign == Comparison::Same {
            let value = similar_value(wanted, &values).filter(|_| Secrets::of(tree).is_empty())?;
            return Some(OtherValue::Meant(format!(
                "{}{value}",
                self.typed.strip_suffix(wanted)?
            )));
        }
        (!values.is_empty()).then(|| OtherValue::Hidden {
            path: self.address.clone(),
            has_several_documents: tree.documents().len() > 1,
        })
    }

    pub(crate) fn is_about_entries(&self, path: &Address) -> bool {
        path.count_shared_stars(&self.address) > 0
    }

    pub(crate) fn flag(&self) -> &'static str {
        self.flag.typed()
    }

    /// True for a value that has to be written like this. Of a number or a text with stars, there can always be none.
    pub(crate) fn has_exact_value(&self) -> bool {
        self.has_value() && matches!(self.sign, Comparison::Same | Comparison::Other)
    }

    /// True if a new value is the wanted one, or has it somewhere in it.
    pub(crate) fn has_value_in(&self, new: &str, is_whole: bool) -> bool {
        let Some(wanted) = self.value.as_ref().filter(|value| !value.is_empty()) else {
            return false;
        };
        let tree = parse(new);
        let root = tree.documents().first().and_then(|document| document.root);
        let is_same = || root.and_then(|root| text_of(&tree, root)).as_ref() == Some(wanted);
        new == wanted || is_same() || !is_whole && new.contains(wanted.as_str())
    }

    /// For words such as `without a=1`, also if `--where a!=1` was typed.
    pub(crate) fn without_opposite(&self) -> String {
        if self.sign == Comparison::Other {
            return format!("{}{}", self.address, self.end().replacen("!=", "=", 1));
        }
        self.typed.clone()
    }

    fn with_flag(&self) -> String {
        format!("{} {}", self.flag(), self.typed)
    }

    /// Ready to paste into a shell.
    pub(crate) fn as_words(&self) -> String {
        format!("{} {}", self.flag(), shell_word(&self.typed))
    }

    pub(crate) fn has_value(&self) -> bool {
        self.value.is_some()
    }

    /// The sign and the value.
    pub(crate) fn end(&self) -> String {
        let is_hidden = self.typed.ends_with(HIDDEN_VALUE);
        let shown = |value| if is_hidden { HIDDEN_VALUE } else { value };
        let value = self.value.as_deref().map(shown);
        value
            .map(|value| format!("{}{value}", self.sign.sign()))
            .unwrap_or_default()
    }

    /// The same condition for the entries of a path.
    fn at_entries_of(&self, path: &Address) -> String {
        let (_, key) = self.address.split_at_star(self.address.count_stars());
        let (entry, _) = path.split_at_star(path.count_stars());
        let address = entry.join(&key).to_string();
        // [**] needs its key
        if address.parse::<Address>().is_err() {
            return String::new();
        }
        format!("such as {} {}", self.flag(), shell_word(&(address + &self.end())))
    }

    /// `find` looks up an address at one place.
    fn is_true_for(
        &self,
        tree: &Tree,
        find: impl Fn(&Address) -> confq_core::Result<Vec<NodeId>>,
    ) -> confq_core::Result<bool> {
        if let Some(before) = &self.before_signs {
            let values = find(&before.address)?;
            if !values.is_empty() {
                return Ok(before.is_true(tree, &values));
            }
        }
        Ok(self.is_true(tree, &find(&self.address)?))
    }

    fn is_true(&self, tree: &Tree, values: &[NodeId]) -> bool {
        self.has(tree, values) != self.is_without
    }

    /// True if one of the values is the wanted one.
    fn has(&self, tree: &Tree, values: &[NodeId]) -> bool {
        match &self.value {
            Some(wanted) => {
                // is_without says that the other values are meant
                let sign = match self.sign {
                    Comparison::Other => Comparison::Same,
                    sign => sign,
                };
                let texts = values.iter().filter_map(|value| text_of(tree, *value));
                texts.into_iter().any(|text| sign.fits(&text, wanted))
            }
            None => !values.is_empty(),
        }
    }
}

fn values_in(tree: &Tree, number: usize, address: &Address) -> confq_core::Result<Vec<NodeId>> {
    match tree.matches(number, address) {
        Ok(places) => Ok(places.iter().filter_map(|place| Some(place.found?.value)).collect()),
        Err(problem) if problem.is_missing() => Ok(Vec::new()),
        Err(problem) => Err(problem),
    }
}

fn fit<'conditions>(
    groups: impl Iterator<Item = &'conditions [Condition]>,
    is_true: impl Fn(&Condition) -> confq_core::Result<bool>,
) -> confq_core::Result<Fit> {
    let mut fit = Fit::Yes;
    'groups: for group in groups {
        for condition in group {
            if is_true(condition)? {
                continue 'groups;
            }
        }
        if !group.iter().all(|condition| condition.is_without) {
            // the next condition can be about something that this document does not have
            return Ok(Fit::No);
        }
        fit = Fit::LeftOut;
    }
    Ok(fit)
}

/// The only value that starts with the wanted one, otherwise the closest one, but not `x:14` for `x:16`.
fn similar_value<'value>(wanted: &str, values: &'value BTreeSet<String>) -> Option<&'value str> {
    let digits = |text: &str| {
        let mut digits: Vec<char> = text.chars().filter(char::is_ascii_digit).collect();
        digits.sort_unstable();
        digits
    };
    let rest = |text: &str| text.replace(|letter: char| letter.is_ascii_digit(), "");
    let is_other_number = |value: &str| rest(value) == rest(wanted) && digits(value) != digits(wanted);
    let known = || {
        let values = values.iter().map(String::as_str);
        values.filter(|value| *value != wanted && !is_other_number(value))
    };
    let mut longer = known().filter(|value| !wanted.is_empty() && value.starts_with(wanted));
    match (longer.next(), longer.next()) {
        (Some(only), None) => Some(only),
        (Some(_), Some(_)) => None,
        (None, _) => closest(wanted, known()),
    }
}

/// `None` for a map or a list.
pub(crate) fn text_of(tree: &Tree, value: NodeId) -> Option<String> {
    let value = tree.resolve(value).ok()?;
    (tree.node(value).kind == Kind::Scalar).then(|| tree.value(value).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn condition(typed: &str, is_without: bool) -> Result<Condition> {
        let flag = if is_without { Flag::Without } else { Flag::Where };
        Condition::read(typed, flag, |path, _| path.parse().map_err(Failure::from))
    }

    fn conditions(with: &[&str], without: &[&str]) -> Conditions {
        let read = |typed: &[&str], is_without| -> Vec<Condition> {
            typed
                .iter()
                .map(|typed| condition(typed, is_without).unwrap())
                .collect()
        };
        Conditions([read(with, false), read(without, true)].concat())
    }

    #[test]
    fn conditions_are_split_behind_their_path() {
        for (typed, path, value) in [
            ("kind=Deployment", "kind", "Deployment"),
            ("a.b=c=d", "a.b", "c=d"),
            ("list[name=web].on=x", "list[name=web].on", "x"),
            ("a=", "a", ""),
            ("a[*].b=1", "a[*].b", "1"),
        ] {
            let condition = condition(typed, false).unwrap();
            assert_eq!(
                (condition.address.to_string().as_str(), condition.value.as_deref()),
                (path, Some(value))
            );
        }
        for is_without in [false, true] {
            for (typed, value) in [("list[name=web].on", None), ("a=", Some("")), ("a", None)] {
                let found = condition(typed, is_without).unwrap();
                assert_eq!(found.value.as_deref(), value, "{typed}");
            }
            assert!(condition("", is_without).is_err() && condition("=x", is_without).is_err());
        }
    }

    #[test]
    fn a_condition_with_a_star_needs_the_star_of_the_path() {
        for (paths, with, without, expected) in [
            (vec!["a[*].b"], vec!["a[*].c=1", "kind=x"], vec!["a[*].b"], None),
            (vec!["a.b"], vec!["a[*].c=1"], vec![], None),
            (vec!["a[*].b", "a[*].d"], vec![], vec!["a[*].b"], None),
            (
                vec!["a[*].b"],
                vec![],
                vec!["[**].c"],
                Some((
                    "--without [**].c and the path a[*].b do not start with the same [*]",
                    "--without 'a[*].c'",
                )),
            ),
            (
                vec!["[**].b"],
                vec!["a[*].c=1"],
                vec![],
                Some((
                    "--where a[*].c=1 and the path [**].b do not start with the same [*]",
                    "--where '[**].c=1'",
                )),
            ),
            (
                vec!["a[*].b", "version"],
                vec![],
                vec!["a[*].b"],
                Some((
                    "--without a[*].b fits the path a[*].b, but not version",
                    "change version in a call of its own",
                )),
            ),
        ] {
            let paths: Vec<Address> = paths.iter().map(|path| path.parse().unwrap()).collect();
            let found = conditions(&with, &without).check(&paths.iter().collect::<Vec<_>>());
            let Some((message, tip)) = expected else {
                assert_eq!(found, Ok(()));
                continue;
            };
            let failure = found.unwrap_err();
            assert!(failure.is_wrong_use);
            assert_eq!(failure.messages[0].text, message);
            assert!(
                failure.messages[0].tips[0].contains(tip),
                "{:?}",
                failure.messages[0].tips
            );
        }
    }
}
