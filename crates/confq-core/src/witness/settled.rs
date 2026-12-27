//! Proves a merge in which something was settled before: what both sides did in the same way is in the base already, and where they
//! changed other parts of a line, both have the same line.

use super::data::Data;
use super::layout::is_merged;
use super::pairs::pair;
use super::proof::{changes, check_moves, count_lines, is_same_order, orders, prove_with};
use super::tables::{Names, Place, Tables, Text, Value};
use super::{Change, Doubt, count_each, each};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// Proves the result after both steps, which [`check_lines`] and [`check_base`] have proved. `given` and `settled` are the base, ours
/// and theirs before and after them.
pub(crate) fn prove_settled(
    [given, settled]: [[&str; 3]; 2],
    result: &str,
    is_json: bool,
) -> Result<Vec<Change>, Doubt> {
    let [base, ours, theirs] = settled;
    let found = prove_with([base, ours, theirs, result], is_json, true)?;
    // a line that one side took out can be a comment of an entry that both took out
    let texts = each([given[0], ours, theirs, result].map(Text::read))?;
    count_lines(texts.each_ref())?;
    // what both sides did is no change of the new base
    let is_new = given[0] != base;
    Ok(if is_new {
        all_changes(given, result).unwrap_or(found)
    } else {
        found
    })
}

fn all_changes([base, ours, theirs]: [&str; 3], result: &str) -> Result<Vec<Change>, Doubt> {
    let mut texts = each([base, ours, theirs, result].map(Text::read))?;
    pair(texts.each_mut().map(|text| &mut text.documents));
    let mut names = Names::default();
    let tables = each(texts.each_ref().map(|text| Tables::of(text, false, true, &mut names)))?;
    let [b, o, t, r] = tables.each_ref();
    Ok(changes(b, o, t, r, &names))
}

/// Compares each place of ours and of theirs before and after a step. `is_right` gets the tables of the base, of both sides and of the
/// new text, and the ones of the old text, for each one that is another one now.
fn check_changed(
    [base, ours, theirs]: [&str; 3],
    new: [&str; 2],
    is_right: impl Fn([&Tables; 4], &Tables, Place) -> bool,
) -> Result<(), Doubt> {
    for (old, new) in [ours, theirs].into_iter().zip(new) {
        let read = |last| -> Result<[Text<'_>; 4], Doubt> {
            let mut texts = each([base, ours, theirs, last].map(Text::with_data))?;
            pair(texts.each_mut().map(|text| &mut text.documents));
            Ok(texts)
        };
        let (before, after) = (read(old)?, read(new)?);
        let mut names = Names::default();
        let mut tables = |text| Tables::of(text, false, true, &mut names);
        let [_, _, _, old] = &before;
        let [base, ours, theirs, new] = &after;
        let [b, o, t, n] = [tables(base)?, tables(ours)?, tables(theirs)?, tables(new)?];
        let old = tables(old)?;
        for place in names.all() {
            let is_same = old.values.get(&place) == n.values.get(&place)
                && old.lines.get(&place) == n.lines.get(&place)
                && old.above.get(&place) == n.above.get(&place);
            // an entry in brackets is a part of the lines around it
            let mut with_lines = place;
            while let Some(around) = names.parent(with_lines).filter(|_| !n.lines.contains_key(&with_lines)) {
                with_lines = around;
            }
            if !is_same && !is_right([&b, &o, &t, &n], &old, with_lines) {
                return Err(Doubt::new(format!("both sides changed {}", names.show(place))));
            }
        }
    }
    Ok(())
}

/// `new` is ours and theirs with the changes of both in some of their lines.
pub(crate) fn check_lines(texts: [&str; 3], new: [&str; 2]) -> Result<(), Doubt> {
    check_changed(texts, new, |tables, _, place| {
        let lines = tables.map(|tables| tables.lines.get(&place).copied());
        let [Some(base), Some(ours), Some(theirs), Some(new)] = lines else {
            return false;
        };
        let [base, ours, theirs, new] = [base, ours, theirs, new].map(|lines| lines.join("\n") + "\n");
        is_merged([&base, &ours, &theirs, &new])
    })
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
pub(crate) fn check_added(texts: [&str; 3], new: [&str; 2]) -> Result<(), Doubt> {
    check_changed(texts, new, has_added)
}

/// True if the last text has the items of all three at this place.
fn has_added(tables: [&Tables; 4], old: &Tables, place: Place) -> bool {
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
    // a comment above it can be another one, and stays on its side
    let has_own_head = parts(old, place).is_some_and(|(head, _)| head == new_head);
    is_list
        && head.last() == other_head.last()
        && has_own_head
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
    // with another indentation, the same item has other lines
    let [old, own, more] =
        [old, own, more].map(|items| items.iter().map(|item| without_indentation(item)).collect::<Vec<_>>());
    // a new text has no old one that says what is missing in it
    let is_text = matches!(side.values.get(&place), Some(Value::Whole(Data::Text { .. })));
    if is_text && !base.values.contains_key(&place) {
        return false;
    }
    let data = [base, side, other].map(|tables| items_of(tables, place).collect::<Vec<_>>());
    let [old_data, own_data, more_data] = &data;
    head == other_head && has_every([&old, &own, &more]) && has_every([old_data, own_data, more_data])
}

fn without_indentation(item: &str) -> String {
    let blanks = item.len() - item.trim_start_matches(' ').len();
    let line = |line: &str| {
        line.get(blanks.min(line.len() - line.trim_start_matches(' ').len())..)
            .map(String::from)
    };
    item.split('\n').filter_map(line).collect::<Vec<_>>().join("\n")
}

fn has_every<T: Hash + Eq>([old, own, more]: [&[T]; 3]) -> bool {
    let counts = count_each([old.iter(), own.iter(), more.iter()]);
    // which of several equal ones it was is not clear
    let is_kept = |[old, own, more]: &[usize; 3]| own == old || own == more && *old <= 1 && *own <= 1;
    let has_order = |items: &[T], others: &[T], places: [usize; 2]| {
        let is_shared = |item: &&T| {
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
    counts.values().all(is_kept) && has_order(own, more, [1, 2]) && has_order(old, own, [0, 1])
}

/// What both sides took out can only stay out if nothing new on one side could be it with another name or at another place.
pub(super) fn check_removed(tables: [&Tables; 3], names: &Names) -> Result<(), Doubt> {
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
