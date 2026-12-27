//! Brings two changed versions of a file together, by the entries and not by the lines.
//!
//! ```
//! use confq_core::three_way::merge;
//!
//! let merged = merge("a: 1\nb: 1\n", "a: 2\nb: 1\n", "a: 1\nb: 2\n")?;
//! assert_eq!(merged.text, "a: 2\nb: 2\n");
//! assert!(merge("a: 1\n", "a: 2\n", "a: 3\n").is_err());
//! # Ok::<(), confq_core::Problem>(())
//! ```

mod edits;
mod items;
mod json;
mod layout;
mod lines;
mod marks;
mod open;
mod order;
mod same;

use crate::address::Address;
use crate::compare::{Data, compare};
use crate::language::Language;
use crate::parser::{Json, parse, parse_as, template::has_marks};
use crate::problem::{Problem, Result};
use crate::tree::{Kind, NodeId, Tree};
use crate::witness::{self, Doubt};
pub use crate::witness::{Change, Finding, Side};
use edits::{Version, join, refuse};
use json::{Block, with_lines};
pub use marks::{Marks, Style};
use open::Open;
pub use open::OpenPlace;
use std::borrow::Cow;

/// How messages call the three versions.
const NAMES: [&str; 3] = ["the base", "ours", "theirs"];

/// Longer texts are left to git.
const LONGEST: usize = 5_000_000;

/// A proved merge.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Merged {
    /// Every line of it comes from one of the two sides.
    pub text: String,
    /// What the two sides changed, in the order of the text.
    pub changes: Vec<Change>,
}

/// Merges by entries. It refuses, with a reason, whatever it cannot prove.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Result<Merged> {
    let texts = [base, ours, theirs];
    check_length(texts)?;
    merge_blocks(texts, false).or_else(|problem| merge_layout(texts, Json::Never).ok_or(problem))
}

/// How a text becomes a block of YAML and back.
#[derive(Clone, Copy, Debug)]
enum Form {
    Json(Json),
    /// TOML, `.env` or INI.
    Lines(Language),
}

impl Form {
    /// `None` for YAML, which needs no other form.
    fn of(texts: [&str; 3], language: Language) -> Option<Form> {
        match language {
            Language::Yaml(json) => are_json(texts, json).then_some(Form::Json(json)),
            Language::Hcl(_) => None,
            Language::Toml | Language::Settings(_) => {
                // a text that is only valid as YAML is read as that
                let is_own = |text: &str| {
                    let tree = language.parse(text);
                    tree.is_toml() || tree.is_settings()
                };
                texts.into_iter().any(is_own).then_some(Form::Lines(language))
            }
        }
    }

    fn block_of(self, text: &str, name: &str) -> Result<Block> {
        let language = match self {
            Form::Json(json) => return block_of(text, name, json),
            Form::Lines(language) => language,
        };
        let tree = language.parse(text);
        // the message of the problem can show a password
        if let Some(problem) = tree.problems().first() {
            let line = problem.place.map(|place| format!(" in line {}", place.line));
            return Err(refuse(format!("{name} has a mistake{}", line.unwrap_or_default())));
        }
        if !tree.is_toml() && !tree.is_settings() {
            return Err(refuse(format!("{name} is in another language")));
        }
        lines::read(text, language).map_err(|line| {
            refuse(format!(
                "line {} of {name} is written in a way that merge does not know",
                line + 1
            ))
        })
    }

    /// The text for a block, if it is read as the same block again.
    fn write(self, block: &str, base: &Block) -> Option<String> {
        match self {
            Form::Json(json) => {
                let (text, _) = json::write(block, &base.indentation)?;
                is_same_as_block(&text, block, json).then_some(text)
            }
            Form::Lines(language) => {
                let text = lines::write(block)?;
                let is_valid = language.parse(&text).problems().is_empty();
                let is_same = lines::read(&text, language).is_ok_and(|read| read.text == block);
                (is_valid && is_same).then_some(text)
            }
        }
    }

    /// An address of the block as it is in the file.
    fn address(self, address: Address) -> Address {
        match self {
            Form::Json(_) => address,
            Form::Lines(language) => lines::address(&address, language == Language::Toml),
        }
    }

    fn message(self, message: &str) -> String {
        match self {
            Form::Json(_) => message.into(),
            Form::Lines(language) => lines::message(message, language == Language::Toml),
        }
    }

    /// True if the order of the keys means nothing to people.
    fn is_json(self) -> bool {
        matches!(self, Form::Json(_))
    }
}

/// For a file in which one side has another layout, or everything on one line.
fn merge_layout([base, ours, theirs]: [&str; 3], json: Json) -> Option<Merged> {
    let has_comments = |text: &str| {
        let tree = parse_as(text, json);
        tree.is_json() && tree.comments().next().is_some()
    };
    if [base, ours, theirs].into_iter().any(has_comments) {
        return None;
    }
    let prove = |ours: &str, theirs: &str| -> Option<Merged> {
        let versions = Version::all([base, ours, theirs], false).ok()?;
        let text = layout::merge_whole(versions.each_ref())?;
        let changes = witness::prove_layout(base, ours, theirs, &text).ok()?;
        let is_valid = parse_as(&text, json).problems().is_empty();
        is_valid.then_some(Merged { text, changes })
    };
    // the answer may not depend on which side is called ours
    let merged = prove(ours, theirs)?;
    prove(theirs, ours).map(|_| merged)
}

/// Merges by entries, and then also by the items of lists without names and without what both sides did in the same way.
fn merge_blocks(texts: [&str; 3], is_json: bool) -> Result<Merged> {
    let first = match merge_by_names(texts, is_json) {
        Ok(merged) => return Ok(merged),
        Err(problem) => problem,
    };
    // the first reason is about the texts that somebody has seen
    let is_new = texts[0].trim().is_empty() && texts.iter().skip(1).all(|text| !text.trim().is_empty());
    let mut reason = if is_new {
        refuse("both sides added the file with different entries")
    } else {
        first
    };
    for settled in Settled::all(texts) {
        match merge_settled(texts, &settled, is_json) {
            Ok(merged) => return Ok(merged),
            Err(problem) if settled.texts() == texts && problem.message.contains(" (line") => reason = problem,
            Err(_) => {}
        }
    }
    Err(reason)
}

fn merge_by_names([base, ours, theirs]: [&str; 3], is_json: bool) -> Result<Merged> {
    let prove = |ours: &str, theirs: &str, result: &str| {
        witness::prove(base, ours, theirs, result, is_json).map_err(|Doubt(reason)| refuse(reason))
    };
    let [text, swapped] = join([base, ours, theirs], false)?;
    let changes = prove(ours, theirs, &text).map_err(explain)?;
    // the answer may not depend on which side is called ours
    if swapped != text {
        prove(theirs, ours, &swapped).map_err(explain)?;
    }
    Ok(Merged { text, changes })
}

fn merge_settled(given: [&str; 3], settled: &Settled, is_json: bool) -> Result<Merged> {
    let texts = settled.texts();
    let prove = |is_swapped: bool, result: &str| {
        let steps = [given, texts].map(|[base, ours, theirs]| {
            if is_swapped {
                [base, theirs, ours]
            } else {
                [base, ours, theirs]
            }
        });
        let proved = witness::prove_settled(steps, result, is_json);
        proved.map_err(|Doubt(reason)| refuse(reason))
    };
    let [text, swapped] = join(texts, true)?;
    let changes = prove(false, &text).map_err(explain)?;
    if swapped != text {
        prove(true, &swapped).map_err(explain)?;
    }
    Ok(Merged { text, changes })
}

/// Nobody has seen the result.
fn explain(problem: Problem) -> Problem {
    if problem.message.contains("the result") {
        refuse("the changes of both sides do not fit together")
    } else {
        problem
    }
}

/// The three texts without what needs no merge, because both sides did the same or changed other parts of a line.
struct Settled {
    /// Ours and theirs. Where they changed other parts of a line, both have the line with all of it.
    sides: [String; 2],
    /// The base with everything that both sides did in the same way.
    base: String,
}

impl Settled {
    /// What both sides added can stand where ours has it, or where theirs has it. The second one is only made if it is needed.
    fn all(texts: [&str; 3]) -> impl Iterator<Item = Settled> {
        let [base, ours, theirs] = texts;
        let first = Settled::of(texts).ok();
        let first_base = first
            .as_ref()
            .filter(|settled| settled.base != base)
            .map(|settled| settled.base.clone());
        let second = std::iter::once_with(move || {
            let settled = Settled::of([base, theirs, ours]).ok()?;
            let [theirs, ours] = settled.sides;
            let is_other = settled.base != first_base?;
            is_other.then_some(Settled {
                sides: [ours, theirs],
                base: settled.base,
            })
        });
        first.into_iter().chain(second.flatten())
    }

    fn of(texts: [&str; 3]) -> Result<Settled> {
        let has_base = !texts[0].trim().is_empty();
        let mut versions = Version::all(texts, true)?;
        let places = open::find(versions.each_ref()).filter(|_| has_base).unwrap_or_default();
        // a step that is not proved is left out, and then its places stay open
        let lines = layout::merge_places(versions.each_ref(), &places);
        let lines = lines.filter(|new| witness::check_lines(texts, new.each_ref().map(String::as_str)).is_ok());
        let [_, ours, theirs] = texts;
        let sides = lines.unwrap_or_else(|| [ours.into(), theirs.into()]);
        let texts = [texts[0], &sides[0], &sides[1]];
        if texts != [texts[0], ours, theirs] {
            versions = Version::all(texts, true)?;
        }
        let base = same::base_with_same(versions.each_ref());
        let base = base.filter(|base| witness::check_base(texts, base).is_ok());
        let base = base.unwrap_or_else(|| texts[0].into());
        Ok(Settled { sides, base })
    }

    fn texts(&self) -> [&str; 3] {
        let [ours, theirs] = &self.sides;
        [&self.base, ours, theirs]
    }
}

/// Like [`merge`], for a file that is read in this way.
///
/// ```
/// use confq_core::{Json, Language, three_way::merge_as};
///
/// let base = "{\n  \"a\": 1\n}\n";
/// let ours = "{\n  \"a\": 1,\n  \"b\": 1\n}\n";
/// let theirs = "{\n  \"a\": 1,\n  \"c\": 1\n}\n";
/// let merged = merge_as(base, ours, theirs, Json::Expected)?;
/// assert_eq!(merged.text, "{\n  \"a\": 1,\n  \"b\": 1,\n  \"c\": 1\n}\n");
/// let merged = merge_as("a = 1\nb = 1\n", "a = 2\nb = 1\n", "a = 1\nb = 2\n", Language::Toml)?;
/// assert_eq!(merged.text, "a = 2\nb = 2\n");
/// # Ok::<(), confq_core::Problem>(())
/// ```
pub fn merge_as(base: &str, ours: &str, theirs: &str, language: impl Into<Language>) -> Result<Merged> {
    let texts = [base, ours, theirs];
    let language = language.into();
    let Some(form) = Form::of(texts, language) else {
        return merge(base, ours, theirs);
    };
    check_length(texts)?;
    let merged = blocks(texts, form).and_then(|[base, ours, theirs]| {
        let merged = merge_blocks([&base.text, &ours.text, &theirs.text], form.is_json());
        let merged = merged.map_err(|problem| {
            let message = with_lines(&problem.message, [&base, &ours, &theirs, &base]);
            refuse(form.message(&message))
        })?;
        from_block(merged, &base, form)
    });
    merged.or_else(|problem| match form {
        Form::Json(json) => merge_layout(texts, json).ok_or(problem),
        Form::Lines(_) => Err(problem),
    })
}

/// Makes the text of the file out of a merged block.
fn from_block(merged: Merged, base: &Block, form: Form) -> Result<Merged> {
    let text = form.write(&merged.text, base);
    let changes = merged.changes.into_iter().map(|change| Change {
        place: form.message(&change.place),
        by: change.by,
    });
    Ok(Merged {
        text: text.ok_or_else(|| refuse("the changes of both sides do not fit together"))?,
        changes: changes.collect(),
    })
}

/// The places that both sides changed in different ways, in the order of the texts. An error says why nobody can choose a side
/// for each of them.
pub fn open_places(base: &str, ours: &str, theirs: &str, language: impl Into<Language>) -> Result<Vec<OpenPlace>> {
    let texts = [base, ours, theirs];
    check_length(texts)?;
    let Some(form) = Form::of(texts, language.into()) else {
        return find_places(texts);
    };
    let places = find_places(blocks(texts, form)?.each_ref().map(|block| block.text.as_str()))?;
    let in_file = |open: OpenPlace| OpenPlace {
        place: form.address(open.place),
        places: open.places.map(|place| form.address(place)),
        ..open
    };
    Ok(places.into_iter().map(in_file).collect())
}

fn find_places(texts: [&str; 3]) -> Result<Vec<OpenPlace>> {
    let settled = Settled::of(texts)?;
    let versions = Version::all(settled.texts(), true)?;
    let mut found: Vec<OpenPlace> = Vec::new();
    for open in find_open(versions.each_ref())? {
        let can_take_both = open::settle_both(versions.each_ref(), &[&open])
            .is_some_and(|new| witness::check_added(settled.texts(), new.each_ref().map(String::as_str)).is_ok());
        let Open {
            place,
            is_comment,
            places,
            ..
        } = open;
        match found.iter_mut().find(|known| known.place == place) {
            Some(known) => {
                known.is_comment &= is_comment;
                known.can_take_both = false;
            }
            None => found.push(OpenPlace {
                place,
                is_comment,
                can_take_both,
                places,
            }),
        }
    }
    Ok(found)
}

fn find_open(versions: [&Version; 3]) -> Result<Vec<Open>> {
    let refused = || refuse("a side can only be chosen in a file with one map, or with one list of named items");
    open::find(versions).ok_or_else(refused)
}

/// Like [`merge_as`], with a side for each of the [`open_places`]. There, the merge is as if the other side had changed nothing.
///
/// ```
/// use confq_core::{Json, three_way::{Side, merge_with, open_places}};
///
/// let (base, ours, theirs) = ("tag: 1\nport: 80\n", "tag: 2\nport: 80\n", "tag: 3\nport: 81\n");
/// let places = open_places(base, ours, theirs, Json::Never)?;
/// assert_eq!(places[0].place, "tag".parse()?);
/// let merged = merge_with(base, ours, theirs, Json::Never, |_| Side::Ours)?;
/// assert_eq!(merged.text, "tag: 2\nport: 81\n");
/// # Ok::<(), confq_core::Problem>(())
/// ```
pub fn merge_with(
    base: &str,
    ours: &str,
    theirs: &str,
    language: impl Into<Language>,
    side_of: impl Fn(&Address) -> Side,
) -> Result<Merged> {
    let texts = [base, ours, theirs];
    check_length(texts)?;
    let merged = match Form::of(texts, language.into()) {
        Some(form) => {
            let [base, ours, theirs] = blocks(texts, form)?;
            let side_of = |place: &Address| side_of(&form.address(place.clone()));
            let merged = merge_chosen([&base.text, &ours.text, &theirs.text], form.is_json(), &side_of);
            let merged = merged.map_err(|problem| refuse(form.message(&problem.message)));
            merged.and_then(|merged| from_block(merged, &base, form))
        }
        None => merge_chosen(texts, false, &side_of),
    };
    // the lines are the ones of texts that nobody has seen
    merged.map_err(|problem| refuse(problem.message.split(" (line").next().unwrap_or_default()))
}

fn merge_chosen(texts: [&str; 3], is_json: bool, side_of: &dyn Fn(&Address) -> Side) -> Result<Merged> {
    let mut reason = None;
    for settled in Settled::all(texts) {
        let versions = Version::all(settled.texts(), true)?;
        let places = find_open(versions.each_ref())?;
        match merge_places(versions.each_ref(), &places, is_json, side_of) {
            Ok(merged) => return Ok(merged),
            Err(problem) => reason = reason.or(Some(problem)),
        }
    }
    Err(reason.unwrap_or_else(|| refuse("the three versions cannot be read")))
}

fn merge_places(
    versions: [&Version; 3],
    places: &[Open],
    is_json: bool,
    side_of: &dyn Fn(&Address) -> Side,
) -> Result<Merged> {
    let sides: Vec<_> = places.iter().map(|open| side_of(&open.place)).collect();
    let both = places.iter().zip(&sides).filter(|(_, side)| **side == Side::Both);
    let both: Vec<_> = both.map(|(open, _)| open).collect();
    if let Some(first) = both.first() {
        return merge_items(versions, &both, is_json, side_of).ok_or_else(|| {
            let is_other = |open: &&&Open| open::settle_both(versions, &[*open]).is_none();
            let place = &both.iter().find(is_other).unwrap_or(first).place;
            refuse(format!(
                "both sides can only be taken for a list where each one only added items, and {place} is not like that"
            ))
        })?;
    }
    let texts = open::settle(versions, places, &sides);
    let texts = texts.ok_or_else(|| refuse("the first key of an item cannot be taken from one side"))?;
    merge_blocks(texts.each_ref().map(String::as_str), is_json)
}

/// Puts the new items of both sides into these lists, and merges the rest. `None` if one of them is another change.
fn merge_items(
    versions: [&Version; 3],
    places: &[&Open],
    is_json: bool,
    side_of: &dyn Fn(&Address) -> Side,
) -> Option<Result<Merged>> {
    let [base, ours, theirs] = versions.map(|version| version.text);
    let new = open::settle_both(versions, places)?;
    witness::check_added([base, ours, theirs], new.each_ref().map(String::as_str)).ok()?;
    let [ours, theirs] = &new;
    let side_of = |place: &Address| match side_of(place) {
        // the list is the same on both sides now
        Side::Both if places.iter().any(|open| open.place == *place) => Side::Ours,
        side => side,
    };
    Some(merge_chosen([base, ours, theirs], is_json, &side_of))
}

/// A text with all changes that can be joined, and with marks around the places that `side_of` gives no side.
///
/// ```
/// use confq_core::{Json, three_way::{Marks, Style, merge_with_marks}};
///
/// let (base, ours, theirs) = ("tag: 1\nport: 80\n", "tag: 2\nport: 80\n", "tag: 3\nport: 81\n");
/// let marks = Marks { size: 7, labels: ["base", "ours", "theirs"], style: Style::Merge };
/// let text = merge_with_marks(base, ours, theirs, Json::Never, |_| None, &marks)?;
/// assert_eq!(text, "<<<<<<< ours\ntag: 2\n=======\ntag: 3\n>>>>>>> theirs\nport: 81\n");
/// # Ok::<(), confq_core::Problem>(())
/// ```
pub fn merge_with_marks(
    base: &str,
    ours: &str,
    theirs: &str,
    language: impl Into<Language>,
    side_of: impl Fn(&Address) -> Option<Side>,
    marks: &Marks,
) -> Result<String> {
    let texts = [base, ours, theirs];
    check_length(texts)?;
    let Some(form) = Form::of(texts, language.into()) else {
        return mark(texts, None, side_of, marks);
    };
    let [base, ours, theirs] = blocks(texts, form)?;
    let side_of = |place: &Address| side_of(&form.address(place.clone()));
    let texts = [&base.text, &ours.text, &theirs.text].map(String::as_str);
    mark(texts, Some((&base, form)), side_of, marks)
}

/// `file` is the block of the base, if the texts are blocks of another language.
fn mark(
    texts: [&str; 3],
    file: Option<(&Block, Form)>,
    side_of: impl Fn(&Address) -> Option<Side>,
    marks: &Marks,
) -> Result<String> {
    let refused = || refuse("the marks around the open places would not be clear");
    let is_json = file.is_some_and(|(_, form)| form.is_json());
    let mut reason = None;
    for settled in Settled::all(texts) {
        let versions = Version::all(settled.texts(), true)?;
        let places = find_open(versions.each_ref())?;
        if places.iter().all(|open| side_of(&open.place).is_some()) {
            return Err(refused());
        }
        let with = |missing: Side| {
            let side_of = |place: &Address| side_of(place).unwrap_or(missing);
            merge_places(versions.each_ref(), &places, is_json, &side_of).map(|merged| merged.text)
        };
        let [ours, theirs] = match [with(Side::Ours), with(Side::Theirs)] {
            [Ok(ours), Ok(theirs)] => [ours, theirs],
            [Err(problem), Err(_)] => {
                reason = reason.or(Some(problem));
                continue;
            }
            // the choice of the other side would come out at another place
            _ => return Err(refused()),
        };
        let blocks = Version::all([&settled.base, &ours, &theirs], true)?;
        let places = open::find_differences(blocks.each_ref()).ok_or_else(refused)?;
        let Some((base, form)) = file else {
            return marks::write(&settled.base, [&ours, &theirs], &places, None, marks).ok_or_else(refused);
        };
        let written = |text: &str| -> Result<(Block, String)> {
            let written = form.write(text, base).ok_or_else(refused)?;
            Ok((form.block_of(&written, NAMES[0])?, written))
        };
        let (base, ours, theirs) = (written(&settled.base)?, written(&ours)?, written(&theirs)?);
        let blocks = Some([&base.0, &ours.0, &theirs.0]);
        return marks::write(&base.1, [&ours.1, &theirs.1], &places, blocks, marks).ok_or_else(refused);
    }
    Err(reason.unwrap_or_else(refused))
}

/// Proves that `result` is `base` with exactly the changes of both sides, each one at its place.
pub fn prove(base: &str, ours: &str, theirs: &str, result: &str) -> Result<Vec<Change>> {
    witness::prove(base, ours, theirs, result, false).map_err(|Doubt(reason)| refuse(reason))
}

/// Looks at a text that git joined from the lines of both sides. An error means that not everything in it can be judged.
pub fn judge(base: &str, ours: &str, theirs: &str, joined: &str) -> Result<Option<Finding>> {
    let texts = [base, ours, theirs];
    check_length(texts)?;
    let is_template = |(text, _): &(&str, &str)| has_marks(text) && parse(text).is_template();
    if let Some((_, name)) = texts.into_iter().zip(NAMES).find(is_template) {
        return Err(refuse(format!("{name} is a template")));
    }
    witness::judge(base, ours, theirs, joined).map_err(|Doubt(reason)| refuse(reason))
}

/// Like [`judge`], for a file that is read in this way.
pub fn judge_as(
    base: &str,
    ours: &str,
    theirs: &str,
    joined: &str,
    language: impl Into<Language>,
) -> Result<Option<Finding>> {
    let texts = [base, ours, theirs];
    let json = match Form::of(texts, language.into()) {
        Some(Form::Json(json)) => json,
        Some(form) => return judge_lines(texts, joined, form),
        None => return judge(base, ours, theirs, joined),
    };
    check_length(texts)?;
    let tree = parse_as(joined, json);
    let first_mistake = |tree: &Tree| Some(tree.problems().first()?.place.map_or(1, |place| place.line));
    if let Some(line) = first_mistake(&tree) {
        for (text, name) in [(ours, NAMES[1]), (theirs, NAMES[2])] {
            if let Some(line) = first_mistake(&parse_as(text, json)) {
                return Err(refuse(format!("in {name}, line {line} cannot be read")));
            }
        }
        let mistake = format!("the result cannot be used: line {line} cannot be read");
        return Ok(Some(Finding::Mistake(mistake)));
    }
    let blocks = blocks(texts, Form::Json(json));
    let has_no_last_commas = |text: &&str| parse_as(text, json).last_commas().is_empty();
    if let Some(comma) = tree
        .last_commas()
        .first()
        .filter(|_| texts.iter().all(has_no_last_commas))
    {
        let line = tree.place(comma.start).line;
        let mistake = format!("in line {line} there is a comma behind the last entry");
        return Ok(Some(Finding::Mistake(mistake)));
    }
    let blocks = blocks.and_then(|blocks| Ok((blocks, block_of(joined, "the result", json)?)));
    let ([base_block, ours_block, theirs_block], result) = match blocks {
        Ok(blocks) => blocks,
        Err(reason) => {
            // YAML would take the comments for a part of the keys
            let texts = [base, ours, theirs, joined].map(|text| without_comments(text, json));
            let [base, ours, theirs, joined] = texts.each_ref().map(|text| &**text);
            let has_comments = texts.iter().any(|text| matches!(text, Cow::Owned(_)));
            let left_out = has_comments.then_some(Finding::NotAll(reason.message));
            return Ok(judge(base, ours, theirs, joined)?.or(left_out));
        }
    };
    let blocks = [&base_block, &ours_block, &theirs_block, &result];
    let [base, ours, theirs, joined] = blocks.map(|block| block.text.as_str());
    let shown = |message: String| with_lines(&message, blocks);
    let found = judge(base, ours, theirs, joined).map_err(|problem| refuse(shown(problem.message)))?;
    Ok(found.map(|finding| match finding {
        Finding::Mistake(message) => Finding::Mistake(shown(message)),
        Finding::Look(message) => Finding::Look(shown(message)),
        Finding::NotAll(message) => Finding::NotAll(shown(message)),
    }))
}

fn judge_lines(texts: [&str; 3], joined: &str, form: Form) -> Result<Option<Finding>> {
    check_length(texts)?;
    let [base, ours, theirs] = blocks(texts, form)?;
    let result = match form.block_of(joined, "the result") {
        Ok(result) => result,
        Err(problem) if problem.message.contains("has a mistake") => {
            let line = problem
                .message
                .strip_prefix("the result has a mistake")
                .unwrap_or_default();
            return Ok(Some(Finding::Mistake(format!("the result cannot be read{line}"))));
        }
        Err(problem) => return Err(problem),
    };
    let blocks = [&base, &ours, &theirs, &result];
    let shown = |message: String| form.message(&with_lines(&message, blocks));
    let [base, ours, theirs, joined] = blocks.map(|block| block.text.as_str());
    let found = judge(base, ours, theirs, joined).map_err(|problem| refuse(shown(problem.message)))?;
    Ok(found.map(|finding| match finding {
        Finding::Mistake(message) => Finding::Mistake(shown(message)),
        Finding::Look(message) => Finding::Look(shown(message)),
        Finding::NotAll(message) => Finding::NotAll(shown(message)),
    }))
}

/// A `.json` file can have YAML in it, and a file with another name can have JSON.
fn are_json(texts: [&str; 3], json: Json) -> bool {
    let is_json = |text: &&str| {
        let tree = parse_as(text, json);
        tree.is_json() && (json.is_named() || tree.problems().is_empty())
    };
    !matches!(json, Json::Never | Json::Lines) && texts.iter().all(is_json)
}

fn blocks(texts: [&str; 3], form: Form) -> Result<[Block; 3]> {
    let [base, ours, theirs] = NAMES;
    let block = |text, name| form.block_of(text, name);
    let blocks = [block(texts[0], base)?, block(texts[1], ours)?, block(texts[2], theirs)?];
    let [base, sides @ ..] = &blocks;
    if sides.iter().any(|side| side.indentation != base.indentation) {
        return Err(refuse("one side changed the indentation"));
    }
    Ok(blocks)
}

fn block_of(text: &str, name: &str, json: Json) -> Result<Block> {
    // the message of the problem can show a password
    let tree = parse_as(text, json).valid().map_err(|problem| {
        let line = problem.place.map(|place| format!(" in line {}", place.line));
        refuse(format!("{name} has a mistake{}", line.unwrap_or_default()))
    })?;
    json::read(text).map_err(|line| {
        refuse(match tree.first_root() {
            Some(root) if tree.children(root).next().is_none() => format!("{name} has no entries"),
            Some(root) if has_shared_line(&tree, root) => {
                format!("{name} does not have a line of its own for each entry")
            }
            _ => format!(
                "line {} of {name} has a comment, a blank or a line break at an unusual place",
                line + 1
            ),
        })
    })
}

/// True if two entries of a map or a list in several lines share a line, or an entry and a bracket.
fn has_shared_line(tree: &Tree, root: NodeId) -> bool {
    let mut open = vec![root];
    while let Some(id) = open.pop() {
        let node = tree.node(id);
        let first = tree.line(node.span.start);
        let last = tree.line(node.span.end.saturating_sub(1));
        if !node.is_collection() || first == last && id != root || tree.children(id).next().is_none() {
            continue;
        }
        let entries: Vec<_> = if node.kind == Kind::Map {
            tree.entries(id).collect()
        } else {
            tree.children(id).map(|item| (item, item)).collect()
        };
        let mut above = first;
        for (start, end) in entries {
            if tree.line(tree.node(start).span.start) == above {
                return true;
            }
            above = tree.line(tree.node(end).span.end.saturating_sub(1));
            open.push(end);
        }
        if above == last {
            return true;
        }
    }
    false
}

/// The same text with blanks in the place of each comment, so that all lines have their numbers.
fn without_comments(text: &str, json: Json) -> Cow<'_, str> {
    let tree = parse_as(text, json);
    let mut written = String::new();
    let mut at = 0;
    for comment in tree.comments() {
        let range = comment.span.range();
        written.push_str(text.get(at..range.start).unwrap_or_default());
        let comment = text.get(range.clone()).unwrap_or_default().chars();
        written.extend(comment.map(|letter| if matches!(letter, '\r' | '\n') { letter } else { ' ' }));
        at = range.end;
    }
    if at == 0 {
        return text.into();
    }
    written.push_str(text.get(at..).unwrap_or_default());
    written.into()
}

/// Compares the two texts once more, by the block that the JSON gives and by the data in it.
fn is_same_as_block(text: &str, block: &str, json: Json) -> bool {
    let (tree, block_tree) = (parse_as(text, json), parse(block));
    let (Ok(data), Ok(block_data)) = (Data::read(&tree), Data::read(&block_tree)) else {
        return false;
    };
    tree.is_json()
        && json::read(text).is_ok_and(|read| read.text == block)
        && compare(&data, &block_data).differences.is_empty()
}

fn check_length(texts: [&str; 3]) -> Result<()> {
    match texts.into_iter().zip(NAMES).find(|(text, _)| text.len() > LONGEST) {
        Some((_, name)) => Err(refuse(format!("{name} is longer than 5 MB"))),
        None => Ok(()),
    }
}
