//! Writes the data that an expression has made of a document. [`Editor::assign`] writes maps and lists. This file knows which places get
//! new data, and what an expression cannot see and must not lose.

use super::changes::Deleted;
use super::differences::{Difference, What, as_known, differences};
use super::documents::{in_document, json_of, own_tag, tagged_data};
use super::library::{as_written, written};
use crate::expression::Data;
use crate::failure::{Failure, Result};
use crate::places::Wanted;
use confq_core::program::PROGRAM;
use confq_core::reader::Meaning;
use confq_core::{Changed, Editor, Kind, NodeId, Path, ReadAs, SetOptions, Step, Tree, is_toml_value};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const FEW: usize = 20;

/// A document with other data.
pub(super) struct NewData {
    pub(super) document: usize,
    pub(super) old: Data,
    pub(super) new: Data,
}

/// The new text of a file in which these documents have their new data. Everything else stays as it is, and a tag, an anchor, an alias or a
/// merge key that cannot stay is an error.
pub(super) fn write_new_data(tree: &Tree, documents: &[NewData]) -> Result<Changed> {
    let mut editor = Editor::new(tree)?;
    let mut deleted = Vec::new();
    for one in documents {
        let steps = differences(&one.old, &one.new);
        let in_document = |failure| in_document(failure, tree, one.document);
        check_kept(tree, one.document, &one.old, &steps).map_err(in_document)?;
        // an alias has the new value already if its anchor gets it too, so it comes last
        let direct: Vec<_> = steps
            .into_iter()
            .filter(|step| is_direct(tree, one.document, step))
            .collect();
        write(tree, &mut editor, one.document, &direct, &mut deleted).map_err(in_document)?;
    }
    delete(tree, &mut editor, &deleted)?;
    let text = editor.text().to_string();
    let now = tree.read_again(&text);
    let mut deleted = Vec::new();
    for one in documents {
        let rest = still_different(&now, one)?;
        let written = write(&now, &mut editor, one.document, &rest, &mut deleted);
        written.map_err(|failure| in_document(failure, tree, one.document))?;
    }
    delete(&now, &mut editor, &deleted)?;
    let changed = editor.finish()?;
    let after = tree.read_again(&changed.text);
    for one in documents {
        check_other_order(tree, &after, one).map_err(|failure| in_document(failure, tree, one.document))?;
        let rest = still_different(&after, one)?;
        if let Some(first) = rest.first() {
            let message = format!("{} would not be as the expression says", name_of(&first.place));
            let failure = Failure::new(message).tip(format!("change it with '{PROGRAM} set'"));
            return Err(in_document(failure, tree, one.document));
        }
    }
    Ok(changed)
}

/// What the text does not have yet. The other places of an anchor follow it, if the expression has not touched them.
fn still_different(now: &Tree, wanted: &NewData) -> Result<Vec<Difference>> {
    let data = data_of(now, wanted.document)?;
    let follows = |step: &Difference| {
        let place = if step.is_new() {
            around(&step.place)
        } else {
            step.place.clone()
        };
        let is_shared = now.find(wanted.document, &place).is_ok_and(|found| {
            let is_alias = now.node(found.value).kind == Kind::Alias;
            is_alias
                || found.alias.is_some()
                || step.is_new() && now.entries(found.value).any(|(key, _)| now.is_merge_key(key))
        });
        let [old, new] = [&wanted.old, &wanted.new].map(|data| value_at(data, &step.place));
        is_shared
            && match (old, new) {
                (Some(old), Some(new)) => old.is_same(new),
                (None, None) => true,
                _ => false,
            }
    };
    let is_open = |step: &Difference| {
        let is_same = |new| value_at(&data, &step.place).is_some_and(|now| now.is_same(new));
        !step.data().is_some_and(is_same) && !follows(step)
    };
    Ok(differences(&data, &wanted.new).into_iter().filter(is_open).collect())
}

fn name_of(place: &Path) -> String {
    if place.is_empty() {
        "the document".into()
    } else {
        place.to_string()
    }
}

pub(super) fn data_of(tree: &Tree, document: usize) -> Result<Data> {
    let json = json_of(tree, document)?;
    Data::read(&json).ok_or_else(|| Failure::new(format!("this is a mistake in {PROGRAM}: the data is no JSON")))
}

fn around(path: &Path) -> Path {
    path.split_last().map(|(around, _)| around).unwrap_or_default()
}

/// False for a place that an anchor could change too.
fn is_direct(tree: &Tree, document: usize, step: &Difference) -> bool {
    let place = if step.is_new() {
        around(&step.place)
    } else {
        step.place.clone()
    };
    let Ok(found) = tree.find(document, &place) else {
        return true;
    };
    let brings_more = || tree.entries(found.value).any(|(key, _)| tree.is_merge_key(key));
    found.alias.is_none() && tree.node(found.value).kind != Kind::Alias && !(step.is_new() && brings_more())
}

/// Writes everything but the deletions, because the places belong to the text before them.
fn write(
    tree: &Tree,
    editor: &mut Editor,
    document: usize,
    steps: &[Difference],
    deleted: &mut Vec<(usize, Path)>,
) -> Result<()> {
    let gone = steps.iter().filter(|step| step.data().is_none());
    deleted.extend(gone.map(|step| (document, step.place.clone())));
    let (new, changed): (Vec<_>, Vec<_>) = steps.iter().partition(|step| step.is_new());
    let words = plain_words(tree, document);
    let read = |steps: Vec<&Difference>| -> Result<Vec<NewValue>> {
        let value = |step: &Difference| {
            let value = step
                .data()
                .map(|data| value_for(tree, (document, &step.place), data, &words));
            Some(value?.map(|(value, read_as)| (((document, step.place.clone()), value), read_as)))
        };
        steps.into_iter().filter_map(value).collect()
    };
    let (changed, mut new) = (read(changed)?, read(new)?);
    let (texts, others): (Vec<_>, Vec<_>) = changed.into_iter().partition(|(_, read_as)| *read_as == ReadAs::Text);
    set(editor, texts)?;
    set(editor, others)?;
    // new keys keep their order, so only neighbours go in one step
    let count = new.chunk_by(|one, two| one.1 == two.1).count();
    if count > FEW {
        for ((place, value), read_as) in &mut new {
            if *read_as == ReadAs::Text {
                *value = written(tree, &name_of(&place.1), &Data::Text(value.clone()).to_json())?;
                *read_as = ReadAs::Yaml;
            }
        }
    }
    for neighbours in new.chunk_by(|one, two| one.1 == two.1) {
        set(editor, neighbours.to_vec())?;
    }
    Ok(())
}

/// A place, its new text and how it is read.
type NewValue = (((usize, Path), String), ReadAs);

/// Writes values that are read in the same way.
fn set(editor: &mut Editor, values: Vec<NewValue>) -> Result<()> {
    let Some((_, read_as)) = values.first() else {
        return Ok(());
    };
    let options = SetOptions {
        read_as: *read_as,
        creates_path: true,
    };
    let values = values.into_iter().map(|(value, _)| value).collect();
    editor
        .set_each_in_documents(values, options)
        .map_err(|(_, problem)| problem)?;
    Ok(())
}

fn delete(tree: &Tree, editor: &mut Editor, places: &[(usize, Path)]) -> Result<()> {
    let mut deleted = Deleted::default();
    for (document, path) in places {
        let wanted = Wanted::Path {
            typed: path.to_string(),
            address: path.clone().into(),
        };
        deleted.add(tree, *document, path.clone(), &wanted)?;
    }
    if !places.is_empty() {
        // one by one, thousands of them would take minutes
        deleted.delete(editor, tree, places.len() > FEW)?;
    }
    Ok(())
}

/// The text for the file. A text stays a text and keeps its quotes, and a date stays a date.
fn value_for(
    tree: &Tree,
    (document, place): (usize, &Path),
    data: &Data,
    plain_words: &HashSet<Cow<str>>,
) -> Result<(String, ReadAs)> {
    if let Some(settings) = tree.settings() {
        let Data::Text(text) = data else {
            let what = if *data == Data::Null { "null" } else { "a list or a map" };
            let message = format!(
                "{} would be {what}, and {} holds only texts",
                name_of(place),
                settings.language()
            );
            return Err(Failure::new(message));
        };
        return Ok((text.clone(), ReadAs::Text));
    }
    let Data::Text(text) = data else {
        // the digits of a single number count, so 1.10 becomes 1.1 if an expression says so
        let read_as = if data.is_single() { ReadAs::Yaml } else { ReadAs::Data };
        return Ok((written(tree, &name_of(place), &data.to_json())?, read_as));
    };
    // an expression sees a date and .inf as a text, and they stay what they are, also as a copy
    let meaning = confq_core::reader::read(text).yaml11;
    let is_time = || text.contains([':', '-']) && is_toml_value(text);
    let is_date = meaning == Meaning::Date || tree.is_toml() && is_time();
    let old = tree.find(document, place).and_then(|found| tree.resolve(found.value));
    let was_date = old.is_ok_and(|old| kind_of(tree, old) == Some(Meaning::Date));
    if was_date && is_date || plain_words.contains(text.as_str()) {
        return Ok((text.clone(), ReadAs::Yaml));
    }
    Ok(as_written(tree, text)?)
}

/// Of a date, and of a number that JSON does not have.
fn kind_of(tree: &Tree, value: NodeId) -> Option<Meaning> {
    if !tree.node(value).is_plain() || tree.node(value).kind != Kind::Scalar {
        return None;
    }
    let meaning = tree.meaning_in_toml(value).unwrap_or(tree.reading(value).yaml11);
    match meaning {
        Meaning::Date => Some(meaning),
        Meaning::Float(number) if !number.is_finite() => Some(meaning),
        _ => None,
    }
}

/// The dates and the infinite numbers of a document, which are texts for an expression.
fn plain_words<'tree>(tree: &'tree Tree, document: usize) -> HashSet<Cow<'tree, str>> {
    let root = tree.documents().get(document).and_then(|document| document.root);
    let all = root
        .into_iter()
        .flat_map(|root| [root].into_iter().chain(tree.below(root)));
    all.filter(|value| kind_of(tree, *value).is_some())
        .map(|value| tree.value(value))
        .collect()
}

/// Stops at a change that would lose what an expression does not see.
fn check_kept(tree: &Tree, document: usize, old: &Data, steps: &[Difference]) -> Result<()> {
    for step in steps.iter().filter(|step| step.data().is_some() && !step.is_new()) {
        let place = name_of(&step.place);
        let Ok(value) = tree.find(document, &step.place).map(|found| found.value) else {
            continue;
        };
        let is_list_in_order = matches!(step.what, What::NewOrder(_)) && can_move_items(tree);
        // a new text can have the tag of the old one, and a list keeps its own
        let keeps_tag = is_list_in_order || matches!(step.what, What::Set(Data::Text(_)));
        if let Some(tag) = own_tag(tree, value).filter(|_| !keeps_tag) {
            let message = format!("{place} has the tag {tag}, which an expression does not see, and it would be lost");
            return Err(Failure::new(message).tip(format!("'{PROGRAM} set' with --yaml writes a value with its tag")));
        }
        let gone = if is_list_in_order {
            Items::of(tree, document, old, step).other_items
        } else {
            vec![value]
        };
        let inside = || {
            let below = gone.iter().flat_map(|top| tree.below(*top));
            below.filter(|id| *id != value)
        };
        if let Some(tag) = inside().find_map(|id| own_tag(tree, id)) {
            let message =
                format!("{place} has the tag {tag} in it, which an expression does not see, and it would be lost");
            return Err(Failure::new(message).tip("change the single values in it"));
        }
        if inside().any(|id| tree.anchor(id).is_some() || tree.node(id).kind == Kind::Alias) {
            let message = format!("{place} has an anchor or an alias in it, and the new value would have none");
            return Err(Failure::new(message).tip("change the single values in it"));
        }
        if matches!(step.what, What::NewOrder(_)) && !is_list_in_order && has_comment(tree, document, &step.place) {
            return Err(other_order(&step.place));
        }
    }
    check_moved(tree, document, old, steps)?;
    check_copied(tree, document, old, steps)
}

/// The items of a list take their comments along in YAML and JSON.
fn can_move_items(tree: &Tree) -> bool {
    !tree.is_toml() && !tree.is_hcl() && !tree.is_settings()
}

/// The items of a list that gets another order.
struct Items {
    /// The ones that are there afterwards, each with its data.
    same_items: Vec<(NodeId, String)>,
    /// The ones that go or change.
    other_items: Vec<NodeId>,
}

impl Items {
    fn of(tree: &Tree, document: usize, old: &Data, step: &Difference) -> Items {
        let list = tree
            .find(document, &step.place)
            .and_then(|found| tree.resolve(found.value));
        let nodes = list.into_iter().flat_map(|list| tree.children(list));
        let data = items_of(value_at(old, &step.place));
        let (before, after) = (counts(&data), counts(&items_of(step.data())));
        let (mut same_items, mut other_items) = (Vec::new(), Vec::new());
        for (node, data) in nodes.zip(data) {
            let data = as_known(data);
            match before.get(&data) == after.get(&data) {
                true => same_items.push((node, data)),
                false => other_items.push(node),
            }
        }
        Items {
            same_items,
            other_items,
        }
    }
}

fn items_of(list: Option<&Data>) -> Vec<&Data> {
    list.into_iter().flat_map(Data::inside).collect()
}

/// How often each item is there.
fn counts(items: &[&Data]) -> HashMap<String, usize> {
    let mut found = HashMap::new();
    items
        .iter()
        .for_each(|item| *found.entry(as_known(item)).or_default() += 1);
    found
}

/// Stops if an item at another place has lost its comments, its tag, an anchor or a date on the way.
fn check_other_order(before: &Tree, after: &Tree, data: &NewData) -> Result<()> {
    let steps = differences(&data.old, &data.new);
    let is_other_order = |step: &&Difference| matches!(step.what, What::NewOrder(_));
    let texts = |tree: &Tree| {
        let mut texts: HashMap<String, usize> = HashMap::new();
        let all = tree
            .comments()
            .map(|comment| tree.raw(comment.span).trim_end().to_string());
        all.for_each(|text| *texts.entry(text).or_default() += 1);
        texts
    };
    let mut comments = None;
    for step in steps.iter().filter(is_other_order) {
        let items = Items::of(before, data.document, &data.old, step);
        let place = step.after.as_ref().unwrap_or(&step.place);
        let list = |tree: &Tree, place| tree.find(data.document, place).ok().map(|found| found.value);
        let (old, new) = (list(before, &step.place), list(after, place));
        let is_kept = |old, new| own_tag(before, old) == own_tag(after, new) && before.anchor(old) == after.anchor(new);
        if !old.zip(new).is_some_and(|(old, new)| is_kept(old, new)) {
            let message = format!("the tag or the anchor of {} would be lost", name_of(place));
            return Err(Failure::new(message).tip("change the single values in it"));
        }
        let now = new.and_then(|list| after.resolve(list).ok());
        let now = now.into_iter().flat_map(|list| after.children(list));
        let mut shapes: HashMap<String, usize> = HashMap::new();
        now.for_each(|item| *shapes.entry(shape(after, item)).or_default() += 1);
        for (item, _) in &items.same_items {
            let shape = shape(before, *item);
            let Some(count) = shapes.get_mut(&shape).filter(|count| **count > 0) else {
                let message = format!(
                    "the tag, the anchor or the date of an item in {} would be lost",
                    name_of(place)
                );
                return Err(Failure::new(message).tip("change the single values in it"));
            };
            *count -= 1;
        }
        let (old, new) = comments.get_or_insert_with(|| (texts(before), texts(after)));
        let mut own: HashMap<String, usize> = HashMap::new();
        for text in comments_of(before, data.document, &step.place, &items) {
            *own.entry(text).or_default() += 1;
        }
        let is_lost = |(text, own): (&String, &usize)| {
            let [old, new] = [&*old, &*new].map(|texts| texts.get(text).copied().unwrap_or_default());
            // the comment of another item can have the same words
            old.saturating_sub(new) > old.saturating_sub(*own)
        };
        if own.iter().any(is_lost) {
            return Err(other_order(&step.place));
        }
    }
    Ok(())
}

/// The data of an item with everything that an expression does not see.
fn shape(tree: &Tree, id: NodeId) -> String {
    let node = tree.node(id);
    let anchor = tree.anchor(id).map(|anchor| format!("&{anchor} ")).unwrap_or_default();
    let tag = own_tag(tree, id).unwrap_or_default();
    let what = match node.kind {
        Kind::Alias => format!("*{}", tree.alias(id)),
        Kind::Scalar => {
            let is_special = kind_of(tree, id).is_some();
            format!("{:?} {} {is_special}", tree.value(id), tree.type_name(id))
        }
        Kind::Map | Kind::List => {
            let inside: Vec<String> = tree.children(id).map(|id| shape(tree, id)).collect();
            format!("({})", inside.join(", "))
        }
    };
    format!("{anchor}{tag}{what}")
}

/// The comments in, beside and above the items that stay.
fn comments_of(tree: &Tree, document: usize, list: &Path, items: &Items) -> Vec<String> {
    let Ok(found) = tree.find(document, list) else {
        return Vec::new();
    };
    let staying: HashSet<NodeId> = items.same_items.iter().map(|(item, _)| *item).collect();
    let list = tree.resolve(found.value).unwrap_or(found.value);
    let spans: Vec<_> = tree
        .children(list)
        .map(|item| (item, tree.node(item).outer()))
        .collect();
    let (Some((_, first)), Some((_, last))) = (spans.first(), spans.last()) else {
        return Vec::new();
    };
    let around = tree.node(list).outer();
    let (start, end) = (around.start.min(first.start), tree.line(last.end));
    let is_kept = |at: u32| {
        // the first item that is not completely above the comment
        let next = spans.partition_point(|(_, span)| span.end <= at);
        let before = next.checked_sub(1).and_then(|before| spans.get(before));
        let beside = before.filter(|(_, span)| tree.line(span.end) == tree.line(at));
        let inside = spans.get(next).filter(|(_, span)| span.start <= at);
        let owner = inside.or(beside).or(spans.get(next));
        owner.is_some_and(|(item, _)| staying.contains(item))
    };
    let comments = tree.comments().map(|comment| comment.span);
    let near = comments.filter(|span| span.start >= start && tree.line(span.start) <= end);
    near.filter(|span| is_kept(span.start))
        .map(|span| tree.raw(span).trim_end().to_string())
        .collect()
}

fn other_order(list: &Path) -> Failure {
    let message = format!(
        "{} would have its items in another order, and the comments in it would stand at the wrong ones",
        name_of(list)
    );
    let failure = Failure::new(message).tip(format!("'{PROGRAM} sort' takes the comments along"));
    failure.tip(format!("'{PROGRAM} patch' puts a new item in front of another one"))
}

fn has_comment(tree: &Tree, document: usize, place: &Path) -> bool {
    let Ok(found) = tree.find(document, place) else {
        return false;
    };
    let span = tree.node(found.value).outer();
    let line = |at: u32| tree.line(at);
    let lines = line(span.start)..=line(span.end);
    tree.comments().any(|comment| lines.contains(&line(comment.span.start)))
}

fn value_at<'data>(data: &'data Data, path: &Path) -> Option<&'data Data> {
    path.steps().iter().try_fold(data, |data, step| match (data, step) {
        (Data::List(items), Step::Index(index)) => items.get(*index),
        (_, step) => data.get(step.as_key()?),
    })
}

/// A renamed or moved entry would lose its comments.
fn check_moved(tree: &Tree, document: usize, old: &Data, steps: &[Difference]) -> Result<()> {
    for gone in steps.iter().filter(|step| step.what == What::Delete) {
        let Some(data) = value_at(old, &gone.place) else {
            continue;
        };
        // a single value that is there again can be another one
        let is_clear = data.inside().next().is_some();
        let is_moved = |new: &&Difference| new.is_new() && is_clear && new.data() == Some(data);
        let new = steps.iter().find(is_moved);
        let Some(new) = new.filter(|_| has_comment(tree, document, &gone.place)) else {
            continue;
        };
        let to = new.after.as_ref().map(ToString::to_string).unwrap_or_default();
        let message = format!("{} would become {to} and lose the comments in it", gone.place);
        let is_renamed = around(&gone.place) == around(&new.place);
        let command = if is_renamed { "rename" } else { "move" };
        return Err(Failure::new(message).tip(format!("'{PROGRAM} {command}' takes them along")));
    }
    Ok(())
}

/// `!Ref Name` would be copied as the text Name.
fn check_copied(tree: &Tree, document: usize, old: &Data, steps: &[Difference]) -> Result<()> {
    let words = plain_words(tree, document);
    for step in steps.iter().filter(|_| !words.is_empty()) {
        // a single value is written as the other one is
        let mut open: Vec<&Data> = match step.what {
            What::NewOrder(_) => new_parts(tree, old, step),
            _ => step.data().into_iter().flat_map(Data::inside).collect(),
        };
        while let Some(data) = open.pop() {
            if let Some(word) = data.as_text().filter(|word| words.contains(*word)) {
                let place = step.after.as_ref().unwrap_or(&step.place);
                let message =
                    format!("{word} is a date or a number in this file, and in the new {place} it would be a text");
                return Err(Failure::new(message).tip("add it in a call of its own, as in .copy.day = .day"));
            }
            open.extend(data.inside());
        }
    }
    let tagged = tagged_data(tree, document);
    if tagged.is_empty() {
        return Ok(());
    }
    for step in steps {
        let keeps_tag = || own_tag(tree, tree.find(document, &step.place).ok()?.value);
        let mut open = match step.what {
            What::NewOrder(_) => new_parts(tree, old, step),
            _ if step.is_new() || keeps_tag().is_none() => step.data().into_iter().collect(),
            _ => Vec::new(),
        };
        while let Some(data) = open.pop() {
            if let Some((_, tag)) = tagged.iter().find(|(other, _)| other == data) {
                let place = step.after.as_ref().unwrap_or(&step.place);
                let message =
                    format!("{place} would get the value of another place that has the tag {tag}, but without the tag");
                return Err(
                    Failure::new(message).tip(format!("'{PROGRAM} set' with --yaml writes a value with its tag"))
                );
            }
            open.extend(data.inside());
        }
    }
    Ok(())
}

/// The items of a list in another order that were not there like that.
fn new_parts<'step>(tree: &Tree, old: &Data, step: &'step Difference) -> Vec<&'step Data> {
    let mut items = items_of(step.data());
    if !can_move_items(tree) {
        return items;
    }
    let (before, after) = (counts(&items_of(value_at(old, &step.place))), counts(&items));
    let is_new = |item: &&Data| {
        let item = as_known(item);
        before.get(&item) != after.get(&item)
    };
    items.retain(is_new);
    items
}
