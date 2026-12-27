//! Proves a merge in which something was settled before: what both sides did in the same way is in the base already, and a comment
//! that only one side changed behind a value is in all three texts.

use super::data::Data;
use super::pairs::pair;
use super::proof::{changes, check_moves, count_lines, is_same_order, orders, prove_with};
use super::tables::{Names, Place, Tables, Text, Value};
use super::{Change, Doubt, count_each, each, rule};
use std::collections::{HashMap, HashSet};

/// Proves the result after both steps, which [`check_comments`] and [`check_base`] have proved. `given` and `comments` are the base,
/// ours and theirs before and after the first step, and `base` is the one after the second.
pub(crate) fn prove_settled(
    [given, comments]: [[&str; 3]; 2],
    base: &str,
    result: &str,
    is_json: bool,
) -> Result<Vec<Change>, Doubt> {
    let [_, ours, theirs] = comments;
    let found = prove_with([base, ours, theirs, result], is_json, true)?;
    // a line that one side took out can be a comment of an entry that both took out
    let texts = each([comments[0], ours, theirs, result].map(Text::read))?;
    count_lines(texts.each_ref())?;
    if given[0] == base {
        return Ok(found);
    }
    // what both sides did is no change of the new base
    Ok(all_changes(given, result).unwrap_or(found))
}

fn all_changes([base, ours, theirs]: [&str; 3], result: &str) -> Result<Vec<Change>, Doubt> {
    let mut texts = each([base, ours, theirs, result].map(Text::read))?;
    pair(texts.each_mut().map(|text| &mut text.documents));
    let mut names = Names::default();
    let tables = each(texts.each_ref().map(|text| Tables::of(text, false, true, &mut names)))?;
    let [b, o, t, r] = tables.each_ref();
    Ok(changes(b, o, t, r, &names))
}

/// The words of a line, and the comment behind them with the blanks in front of it.
fn halves<'text>(text: &Text<'text>, number: usize) -> (&'text str, &'text str) {
    let line = text.source.line(number);
    let end = text.source.comments.get(&number).copied();
    let words = line.get(..end.unwrap_or(line.len())).unwrap_or(line);
    let words = words.trim_end_matches([' ', '\t']);
    line.split_at_checked(words.len()).unwrap_or((line, ""))
}

fn read_all(texts: [&str; 3]) -> Result<[Text<'_>; 3], Doubt> {
    let [base, ours, theirs] = texts.map(Text::with_data);
    Ok([base?, ours?, theirs?])
}

/// The data stays as it is, and in a changed line each half follows the first law.
pub(crate) fn check_comments(given: [&str; 3], comments: [&str; 3]) -> Result<(), Doubt> {
    let refused = || Doubt::new("a comment behind a value is not clear");
    let (old, new) = (read_all(given)?, read_all(comments)?);
    if old.iter().zip(&new).any(|(old, new)| {
        old.documents != new.documents
            || old.source.shape != new.source.shape
            || old.source.lines.len() != new.source.lines.len()
    }) {
        return Err(refused());
    }
    // the lines that are not as before have to be the same entry in all three texts
    let mut old = old;
    let mut nothing = old[0].documents.clone();
    let [base, ours, theirs] = &mut old;
    pair([
        &mut base.documents,
        &mut ours.documents,
        &mut theirs.documents,
        &mut nothing,
    ]);
    let mut names = Names::default();
    let [Ok(b), Ok(o), Ok(t)] = old.each_ref().map(|text| Tables::of(text, false, true, &mut names)) else {
        return Err(refused());
    };
    // the lines of a table are parts of its text
    let numbers = old.each_ref().map(|text| {
        let starts = text.source.lines.iter().enumerate();
        starts
            .map(|(number, line)| (line.as_ptr(), number))
            .collect::<HashMap<_, _>>()
    });
    let mut known = 0;
    for place in names.all() {
        let lines = [&b, &o, &t].map(|tables| tables.lines.get(&place)?.last().copied());
        let [Some(b), Some(o), Some(t)] = lines else { continue };
        let [b_numbers, o_numbers, t_numbers] = &numbers;
        let found = [(b_numbers, b), (o_numbers, o), (t_numbers, t)].map(|(numbers, line)| numbers.get(&line.as_ptr()));
        let [Some(b_number), Some(o_number), Some(t_number)] = found else {
            return Err(refused());
        };
        let [b_new, o_new, t_new] = &new;
        let written = [
            b_new.source.line(*b_number),
            o_new.source.line(*o_number),
            t_new.source.line(*t_number),
        ];
        let count = [b, o, t].iter().zip(&written).filter(|(old, new)| old != new).count();
        if count == 0 {
            continue;
        }
        known += count;
        let [b_old, o_old, t_old] = &old;
        let (b, o, t) = (
            halves(b_old, *b_number),
            halves(o_old, *o_number),
            halves(t_old, *t_number),
        );
        let wanted = rule(b.0, o.0, t.0).zip(rule(b.1, o.1, t.1));
        let wanted = wanted.map(|(words, comment)| format!("{words}{comment}"));
        let [b, o, t] = written;
        if wanted.is_none() || rule(b, o, t) != wanted.as_deref() {
            return Err(refused());
        }
    }
    let count = |(old, new): (&Text, &Text)| {
        let lines = old.source.lines.iter().zip(&new.source.lines);
        lines.filter(|(old, new)| old != new).count()
    };
    let changed: usize = old.iter().zip(&new).map(count).sum();
    (changed == known).then_some(()).ok_or_else(refused)
}

/// Each place of the new base is as in the old one, or as on both sides. Of a list or a text, it can be what one side made of it, if
/// the other side has all of that.
pub(crate) fn check_base([base, ours, theirs]: [&str; 3], new: &str) -> Result<(), Doubt> {
    let refused = |place: String| Doubt::new(format!("both sides changed {place}"));
    let mut texts = each([
        Text::read(base),
        Text::with_data(ours),
        Text::with_data(theirs),
        Text::with_data(new),
    ])?;
    if texts.iter().any(|text| text.documents.len() > 1) {
        return Err(Doubt::new("it has several documents"));
    }
    pair(texts.each_mut().map(|text| &mut text.documents));
    let mut names = Names::default();
    let tables = each(texts.each_ref().map(|text| Tables::of(text, false, true, &mut names)))?;
    let [b, o, t, n] = tables.each_ref();
    for place in names.all() {
        let [old, one, two, value] = [b, o, t, n].map(|tables| tables.values.get(&place));
        let [old_lines, our_lines, their_lines, lines] = [b, o, t, n].map(|tables| tables.lines.get(&place));
        let is_as_before = value == old && lines == old_lines;
        let is_nothing = |value: Option<&Value>| match value {
            None => true,
            Some(Value::Whole(data)) => data.is_nothing(),
            Some(_) => false,
        };
        // both sides filled it, so the new base has it without anything in it
        let is_filled = is_nothing(old)
            && is_nothing(value)
            && matches!(
                (one, two),
                (Some(Value::Map), Some(Value::Map)) | (Some(Value::List(_)), Some(Value::List(_)))
            );
        let is_value = value == old || value == one && one == two || is_filled;
        let is_line = lines == old_lines || lines == our_lines && our_lines == their_lines;
        let is_from = |(side, other): (&Tables, &Tables)| {
            value == side.values.get(&place) && lines == side.lines.get(&place) && has_all(b, side, other, place)
        };
        if !is_as_before && !(is_value && is_line) && ![(o, t), (t, o)].into_iter().any(is_from) {
            return Err(refused(names.show(place)));
        }
        let above = [b, o, t, n].map(|tables| tables.above.get(&place).copied());
        let [old, one, two, above] = above;
        let is_new = old.is_none() && above.is_some_and(<[&str]>::is_empty);
        if above != old && !(above == one && one == two) && !is_new {
            return Err(refused(names.show(place)));
        }
    }
    let [old, one, two, new] = [b, o, t, n].map(|tables| orders(tables, &names));
    for around in new.keys().copied() {
        let is_same = |side| is_same_order(around, [side, &new]);
        if !is_same(&old) && !(is_same(&one) && is_same(&two)) {
            return Err(Doubt::new("one side has another order"));
        }
    }
    check_removed([b, o, t], &names)
}

/// `new` is ours and theirs after both got the items of the other one. Only one list may be another one, with all old items and with
/// each new one once, in the order of its side.
pub(crate) fn check_added([base, ours, theirs]: [&str; 3], new: [&str; 2]) -> Result<(), Doubt> {
    for (old, new) in [ours, theirs].into_iter().zip(new) {
        let mut texts = each([base, ours, theirs, new].map(Text::with_data))?;
        pair(texts.each_mut().map(|text| &mut text.documents));
        let mut old = Text::with_data(old)?;
        let mut again = [base, ours, theirs].map(Text::with_data).into_iter().flatten();
        if let (Some(mut base), Some(mut ours), Some(mut theirs)) = (again.next(), again.next(), again.next()) {
            pair([
                &mut base.documents,
                &mut ours.documents,
                &mut theirs.documents,
                &mut old.documents,
            ]);
        }
        let mut names = Names::default();
        let [base, ours, theirs, new] = texts.each_ref();
        let mut tables = |text| Tables::of(text, false, true, &mut names);
        let [b, o, t, n, old] = [
            tables(base)?,
            tables(ours)?,
            tables(theirs)?,
            tables(new)?,
            tables(&old)?,
        ];
        for place in names.all() {
            let is_same = old.values.get(&place) == n.values.get(&place)
                && old.lines.get(&place) == n.lines.get(&place)
                && old.above.get(&place) == n.above.get(&place);
            if !is_same && !has_added([&b, &o, &t, &n], place) {
                return Err(Doubt::new(format!(
                    "both sides can only be taken for a list where each one only added items, and {} is not like that",
                    names.show(place)
                )));
            }
        }
    }
    Ok(())
}

/// True if the last text has the items of all three at this place.
fn has_added(tables: [&Tables; 4], place: Place) -> bool {
    let [
        Some((_, base)),
        Some((head, ours)),
        Some((other_head, theirs)),
        Some((new_head, new)),
    ] = tables.map(|tables| parts(tables, place))
    else {
        return false;
    };
    let is_inside = |items: &[String]| {
        let mut all = new.iter();
        items.iter().all(|item| all.any(|other| other == item))
    };
    let is_list = tables.iter().skip(1).all(|tables| {
        let value = tables.values.get(&place);
        matches!(value, Some(Value::Whole(Data::List { .. })))
    });
    let counts = count_each([base.iter(), ours.iter(), theirs.iter(), new.iter()]);
    let is_right = |[base, ours, theirs, new]: &[usize; 4]| base <= ours && base <= theirs && new == ours.max(theirs);
    is_list
        && head == other_head
        && head == new_head
        && counts.values().all(is_right)
        && [&base, &ours, &theirs].into_iter().all(|items| is_inside(items))
        && !has_same_name(tables, place)
}

/// True if both sides added an item with the same name, and these are not the same.
fn has_same_name([base, ours, theirs, _]: [&Tables; 4], place: Place) -> bool {
    let new = |tables: &Tables| -> HashMap<(String, String), Data> {
        let old: HashSet<_> = items_of(base, place).collect();
        let new = items_of(tables, place).filter(|item| !old.contains(item));
        let named = new.filter_map(|item| {
            let (key, name) = item.about(&["name", "id"])?;
            ["name", "id"]
                .contains(&key)
                .then(|| ((key.into(), name.into()), item.clone()))
        });
        named.collect()
    };
    let (ours, theirs) = (new(ours), new(theirs));
    ours.iter()
        .any(|(name, item)| theirs.get(name).is_some_and(|other| other != item))
}

fn items_of<'a>(tables: &Tables<'a>, place: Place) -> impl Iterator<Item = &'a Data> {
    let items = match tables.values.get(&place) {
        Some(Value::Whole(data)) => data.items(),
        _ => &[],
    };
    items.iter()
}

/// The lines in front of the items of a list or of a text over several lines, and the ones of each item. Nothing if it is not there.
fn parts(tables: &Tables<'_>, place: Place) -> Option<(Vec<String>, Vec<String>)> {
    let Some(lines) = tables.lines.get(&place) else {
        return Some(Default::default());
    };
    let Value::Whole(data) = tables.values.get(&place)? else {
        return None;
    };
    let items = tables.items.iter().filter(|((around, _), _)| *around == place);
    let items: Vec<String> = match data {
        Data::List { .. } => items.map(|(_, lines)| lines.join("\n")).collect(),
        Data::Text { value, .. } if value.contains('\n') => {
            let count = lines
                .len()
                .checked_sub(value.trim_end_matches('\n').split('\n').count())?;
            lines.iter().skip(count).map(ToString::to_string).collect()
        }
        _ => return None,
    };
    let count: usize = items.iter().map(|item| item.split('\n').count()).sum();
    let head = lines.get(..lines.len().checked_sub(count)?)?;
    Some((head.iter().map(ToString::to_string).collect(), items))
}

/// True if the other side has every item or line that this one added, none that it took out, and the same order.
fn has_all(base: &Tables, side: &Tables, other: &Tables, place: Place) -> bool {
    let [Some((_, old)), Some((head, own)), Some((other_head, more))] =
        [base, side, other].map(|tables| parts(tables, place))
    else {
        return false;
    };
    let counts = count_each([old.iter(), own.iter(), more.iter()]);
    // which of several equal ones it was is not clear
    let is_kept = |[old, own, more]: &[usize; 3]| own == old || own == more && *old <= 1 && *own <= 1;
    let has_order = |items: &[String], others: &[String], places: [usize; 2]| {
        let is_shared = |item: &&String| {
            let counts = counts.get(item);
            counts.is_some_and(|counts| {
                places
                    .iter()
                    .all(|place| counts.get(*place).is_some_and(|count| *count > 0))
            })
        };
        items.iter().filter(is_shared).eq(others.iter().filter(is_shared))
    };
    // another order of the old items would be lost without a word
    head == other_head
        && counts.values().all(is_kept)
        && has_order(&own, &more, [1, 2])
        && has_order(&old, &own, [0, 1])
}

/// What both sides took out can only stay out if nothing new on one side could be it with another name or at another place.
fn check_removed(tables: [&Tables; 3], names: &Names) -> Result<(), Doubt> {
    let [b, o, t] = tables;
    let new = [o, t].map(|side| {
        let mut found: HashMap<&Data, HashSet<Place>> = HashMap::new();
        for (place, data) in side.whole.iter().filter(|(place, _)| !b.values.contains_key(place)) {
            found.entry(data).or_default().insert(*place);
        }
        found
    });
    let is_gone = |place: &&Place| [o, t].iter().all(|side| !side.values.contains_key(place));
    for (place, data) in b
        .values
        .keys()
        .filter(is_gone)
        .filter_map(|place| Some((*place, b.whole.get(place)?)))
    {
        let places = new.each_ref().map(|new| {
            let places = new.get(data).into_iter().flatten().copied();
            // a single value says nothing in another block
            let is_near = |other: &Place| data.text().is_none() || names.parent(*other) == names.parent(place);
            places.filter(is_near).collect::<HashSet<_>>()
        });
        let [ours, theirs] = places;
        if ours != theirs {
            return Err(Doubt::new(format!(
                "both sides took {} out, and something new is beside it",
                names.show(place)
            )));
        }
    }
    check_moves(tables, names)
}
