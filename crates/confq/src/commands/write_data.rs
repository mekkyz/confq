//! Writes the data that an expression has made of a document. Only [`write_new_data`] knows how, so another way needs a change only there.

use super::changes::Deleted;
use super::differences::{Difference, What, differences};
use super::documents::{in_document, json_of, own_tag, tagged_data};
use super::library::{as_written, written};
use crate::expression::Data;
use crate::failure::{Failure, Result};
use crate::places::Wanted;
use confq_core::program::PROGRAM;
use confq_core::reader::Meaning;
use confq_core::{Changed, Editor, Kind, NodeId, Path, ReadAs, SetOptions, Step, Tree, is_toml_value};
use std::borrow::Cow;
use std::collections::HashSet;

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
        return Ok((written(tree, &name_of(place), &data.to_json())?, ReadAs::Yaml));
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
        // a new text can have the tag of the old one
        if let Some(tag) = own_tag(tree, value).filter(|_| !matches!(step.what, What::Set(Data::Text(_)))) {
            let message = format!("{place} has the tag {tag}, which an expression does not see, and it would be lost");
            return Err(Failure::new(message).tip(format!("'{PROGRAM} set' with --yaml writes a value with its tag")));
        }
        let inside = || tree.below(value).filter(|id| *id != value);
        if let Some(tag) = inside().find_map(|id| own_tag(tree, id)) {
            let message =
                format!("{place} has the tag {tag} in it, which an expression does not see, and it would be lost");
            return Err(Failure::new(message).tip("change the single values in it"));
        }
        if inside().any(|id| tree.anchor(id).is_some() || tree.node(id).kind == Kind::Alias) {
            let message = format!("{place} has an anchor or an alias in it, and the new value would have none");
            return Err(Failure::new(message).tip("change the single values in it"));
        }
        if matches!(step.what, What::NewOrder(_)) && has_comment(tree, document, &step.place) {
            return Err(other_order(&step.place));
        }
    }
    check_moved(tree, document, old, steps)?;
    check_copied(tree, document, steps)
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
        let is_in_same_list = |new: &Difference| {
            new.place.steps().last() == Some(&Step::NewItem) && around(&gone.place) == around(&new.place)
        };
        let is_moved = |new: &&Difference| {
            // a single value that is there again can be another one
            let is_clear = data.inside().next().is_some() || is_in_same_list(new);
            new.is_new() && is_clear && new.data() == Some(data)
        };
        let new = steps.iter().find(is_moved);
        let Some(new) = new.filter(|_| has_comment(tree, document, &gone.place)) else {
            continue;
        };
        if is_in_same_list(new) {
            return Err(other_order(&around(&gone.place)));
        }
        let to = new.after.as_ref().map(ToString::to_string).unwrap_or_default();
        let message = format!("{} would become {to} and lose the comments in it", gone.place);
        let is_renamed = around(&gone.place) == around(&new.place);
        let command = if is_renamed { "rename" } else { "move" };
        return Err(Failure::new(message).tip(format!("'{PROGRAM} {command}' takes them along")));
    }
    Ok(())
}

/// `!Ref Name` would be copied as the text Name.
fn check_copied(tree: &Tree, document: usize, steps: &[Difference]) -> Result<()> {
    let words = plain_words(tree, document);
    for step in steps.iter().filter(|_| !words.is_empty()) {
        // a single value is written as the other one is
        let mut open: Vec<&Data> = step.data().into_iter().flat_map(Data::inside).collect();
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
        let Some(data) = step.data().filter(|_| step.is_new() || keeps_tag().is_none()) else {
            continue;
        };
        let mut open = vec![data];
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
