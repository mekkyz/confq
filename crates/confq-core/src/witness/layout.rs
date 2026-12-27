//! Proves a merge in which one side can have another layout, from the data, the comments and the words of the texts.

use super::data::{Data, Key};
use super::pairs::are_same_items;
use super::proof::check_new_places;
use super::read::{Content, LineKind, Shape};
use super::settled::check_removed;
use super::tables::{Names, Tables, Text};
use super::{Change, Doubt, Side, each, rule};
use crate::address::Address;
use crate::path::{Step, Typed};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Proves that the result has the data of both sides, and returns their changes. Either everything is in brackets without any comments,
/// or one side only changed the layout. Otherwise nobody can say what a comment or a neighbour means for a change of the other side.
pub(crate) fn prove_layout(base: &str, ours: &str, theirs: &str, result: &str) -> Result<Vec<Change>, Doubt> {
    let texts = each([base, ours, theirs, result].map(Text::with_data))?;
    let [b, sides @ .., _] = texts.each_ref();
    let is_in_brackets = |text: &Text| {
        let root = text.source.roots.first().and_then(|root| text.source.node(root.node));
        let is_open =
            root.is_some_and(|root| matches!(root.content, Content::Map(_) | Content::List(_)) && !root.is_block);
        is_open && comments(text).is_empty()
    };
    // JSON with comments would be read as something else here
    let has_other_comments = |text: &Text| {
        text.source.nodes.iter().any(|node| match &node.content {
            Content::Text { value, is_plain } => *is_plain && ["//", "/*"].iter().any(|sign| value.contains(sign)),
            _ => false,
        })
    };
    if texts.iter().all(is_in_brackets) && texts.iter().any(has_other_comments) {
        return Err(Doubt::new("it has comments that YAML does not know"));
    }
    let has_old_data =
        |side: &&Text| side.documents == b.documents && comments(side) == comments(b) && keys(side) == keys(b);
    if !texts.iter().all(is_in_brackets) && !sides.iter().any(has_old_data) {
        return Err(Doubt::new("both sides changed more than the layout"));
    }
    // an entry that goes can have a new name or a new place
    let mut names = Names::default();
    let [b, o, t, _] = texts.each_ref();
    let mut tables = |text| Tables::of(text, false, true, &mut names);
    let [b, o, t] = [tables(b)?, tables(o)?, tables(t)?];
    check_removed([&b, &o, &t], &names)?;
    for sides in [[&b, &o, &t], [&b, &t, &o]] {
        check_new_places(sides, &names, false)?;
    }
    prove(texts.each_ref())
}

/// The comments and the order of the keys in the result are the ones of the side that changed them.
fn prove(texts: [&Text<'_>; 4]) -> Result<Vec<Change>, Doubt> {
    let refused = |what: &str| Err(Doubt::new(format!("both sides changed {what}")));
    if texts.iter().any(|text| text.double().is_some()) {
        return Err(Doubt::new("it has a key that is there twice"));
    }
    let [b, o, t, r] = texts;
    let [Some(old), Some(one), Some(two), Some(new)] = [b, o, t, r].map(|text| match text.documents.as_slice() {
        [document] => Some(document),
        _ => None,
    }) else {
        return Err(Doubt::new("it has several documents"));
    };
    if Shape::merged([b, o, t].map(|text| text.source.shape)) != r.source.shape {
        return refused("the line breaks");
    }
    let has_aliases = texts.iter().any(|text| text.source.has_aliases());
    let versions = [b, o, t, r].map(|text| text.source.versions());
    if has_aliases || versions.iter().any(|version| *version != versions[0]) {
        return Err(Doubt::new("it has aliases or another version"));
    }
    let [b_comments, o_comments, t_comments, r_comments] = [b, o, t, r].map(comments);
    if rule(b_comments, o_comments, t_comments).as_ref() != Some(&r_comments) {
        return refused("the comments");
    }
    let orders = [b, o, t, r].map(keys);
    let known = orders.each_ref().map(|keys| keys.iter().collect::<HashSet<_>>());
    let in_all = |key: &&Vec<&str>| known.iter().all(|known| known.contains(*key));
    let [b_keys, o_keys, t_keys, r_keys] = orders
        .each_ref()
        .map(|keys| keys.iter().filter(in_all).collect::<Vec<_>>());
    if rule(&b_keys, &o_keys, &t_keys) != Some(&r_keys) {
        return refused("the order of the keys");
    }
    let words = |text: &Text| words(text).into_iter().map(String::from).collect::<HashSet<_>>();
    let (ours, theirs) = (words(o), words(t));
    if words(r)
        .iter()
        .any(|word| !ours.contains(word) && !theirs.contains(word))
    {
        return Err(Doubt::new("the result has a word that neither side has"));
    }
    let mut changes = Vec::new();
    walk(
        [Some(old), Some(one), Some(two), Some(new)],
        &mut Vec::new(),
        &mut changes,
    )?;
    Ok(changes)
}

/// The same for the lines of one entry.
pub(super) fn is_merged([base, ours, theirs, result]: [&str; 4]) -> bool {
    let texts = each([base, ours, theirs, result].map(Text::with_data));
    texts.is_ok_and(|texts| prove(texts.each_ref()).is_ok())
}

/// All comments in their order, without the blanks in front of them.
fn comments<'text>(text: &Text<'text>) -> Vec<&'text str> {
    let source = &text.source;
    let numbered = source.lines.iter().zip(&source.kinds).enumerate();
    let found = numbered.filter_map(|(number, (line, kind))| match kind {
        LineKind::Comment => Some(line.trim()),
        _ => Some(line.get(*source.comments.get(&number)?..)?.trim()),
    });
    found.collect()
}

/// Each key with the ones that lead to it, in the order of the text. Items of lists count as one.
fn keys<'text>(text: &'text Text<'_>) -> Vec<Vec<&'text str>> {
    fn walk<'text>(text: &'text Text<'_>, node: usize, around: &[&'text str], found: &mut Vec<Vec<&'text str>>) {
        match text.source.node(node).map(|node| &node.content) {
            Some(Content::List(items)) => items.iter().for_each(|item| walk(text, *item, around, found)),
            Some(Content::Map(children)) => {
                for [key, value] in children.as_chunks::<2>().0 {
                    if let Some(Content::Text { value: name, .. }) = text.source.node(*key).map(|key| &key.content) {
                        let place = [around, &[name.as_str()]].concat();
                        found.push(place.clone());
                        walk(text, *value, &place, found);
                    }
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    text.source
        .roots
        .iter()
        .for_each(|root| walk(text, root.node, &[], &mut found));
    found
}

/// The parts of the text between brackets, commas and blanks.
fn words<'text>(text: &Text<'text>) -> Vec<&'text str> {
    let is_sign = |letter: char| "[]{},".contains(letter) || letter.is_whitespace();
    let words = text.source.lines.iter().flat_map(|line| line.split(is_sign));
    words.filter(|word| !word.is_empty()).collect()
}

fn walk(data: [Option<&Data>; 4], path: &mut Vec<Typed>, changes: &mut Vec<Change>) -> Result<(), Doubt> {
    let [old, one, two, new] = data;
    let place = |path: &[Typed]| {
        let place = Address::from_steps(path.to_vec()).to_string();
        if place.is_empty() { "the file".into() } else { place }
    };
    let entries = data.map(|data| data.filter(|data| data.tag().is_none()).and_then(Data::entries));
    if let [Some(old), Some(one), Some(two), Some(new)] = entries {
        let keys: BTreeSet<&Key> = [old, one, two, new]
            .into_iter()
            .flat_map(|entries| entries.keys())
            .collect();
        for key in keys {
            path.push(Typed::Step(Step::Key(key.text.clone())));
            walk([old, one, two, new].map(|entries| entries.get(key)), path, changes)?;
            path.pop();
        }
        return Ok(());
    }
    let items = data.map(|data| data.filter(|data| data.tag().is_none()).map_or(&[][..], Data::items));
    let [old_items, our_items, their_items, _] = items;
    let has_places = !old_items.is_empty() && items.iter().all(|items| items.len() == old_items.len());
    // the same new item at two places would be there twice
    let is_there_twice = || {
        let known: HashSet<_> = old_items.iter().collect();
        let mut places: HashMap<&Data, [Vec<usize>; 2]> = HashMap::new();
        for (side, items) in [our_items, their_items].into_iter().enumerate() {
            for (place, item) in items.iter().enumerate().filter(|(_, item)| !known.contains(item)) {
                let own = places.entry(item).or_default().get_mut(side);
                own.into_iter().for_each(|own| own.push(place));
            }
        }
        places
            .values()
            .any(|[ours, theirs]| !ours.is_empty() && !theirs.is_empty() && ours != theirs)
    };
    // what both sides changed has to be the same item still
    let groups = old_items.iter().zip(our_items).zip(their_items);
    let both = groups.filter(|((old, one), two)| one != old && two != old && one != two);
    let both: Vec<_> = both.map(|((old, one), two)| [old, one, two]).collect();
    let are_same_items = are_same_items(&both);
    if has_places
        && are_same_items
        && has_same_places(old_items, our_items)
        && has_same_places(old_items, their_items)
        && !is_there_twice()
    {
        for number in 0..old_items.len() {
            path.push(Typed::Step(Step::Index(number)));
            walk(items.map(|items| items.get(number)), path, changes)?;
            path.pop();
        }
        return Ok(());
    }
    if rule(old, one, two) != Some(new) {
        return Err(Doubt::new(format!("both sides changed {}", place(path))));
    }
    let by = match (one != old, two != old) {
        (true, true) => Side::Both,
        (true, false) => Side::Ours,
        (false, true) => Side::Theirs,
        (false, false) => return Ok(()),
    };
    changes.push(Change { place: place(path), by });
    Ok(())
}

/// True if no changed item is one that the base has at another place.
fn has_same_places(base: &[Data], side: &[Data]) -> bool {
    // more changed items than this are not compared
    const MOST: usize = 100;
    let pairs: Vec<_> = base.iter().zip(side).filter(|(old, new)| old != new).collect();
    pairs.len() <= MOST
        && pairs.into_iter().all(|(old, new)| {
            let is_about = |one: &Data, two: &Data| are_same_items(&[[one, two]]);
            let is_single = base.iter().filter(|other| is_about(old, other)).count() == 1;
            let is_new = !base.iter().any(|other| other == new || is_about(other, new)) && !side.contains(old);
            is_about(old, new) && is_single || is_new
        })
}
