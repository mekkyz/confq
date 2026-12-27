//! Gives a place new data and writes only what is different, so that comments, quotes and numbers such as `1.10` stay.
//!
//! The new data comes as a tree of its own. [`meaning`] numbers the data of both sides, [`difference`] and [`pairs`] find out which
//! entries are other ones, new or gone, [`form`] writes the new values like their neighbours, and [`steps`] makes all changes at
//! once with one proof. Then the new text is compared again, until nothing is different.

mod difference;
mod editor;
mod form;
mod meaning;
mod pairs;
mod steps;
#[cfg(test)]
mod tests;

pub(crate) use form::{Beside, JsonForm, Looks, Neighbours, NewText, is_unclear, quotes_beside, text_of};
pub(crate) use meaning::GivenAs;
pub(crate) use steps::{Task, all_at_once};

use crate::editor::{FOLLOWS_ANCHOR, notes_at_aliases, read_again};
use crate::entries::Places;
use crate::expected::Checked;
use crate::problem::{Note, Result};
use crate::put::no_way;
use crate::suggest::path_of;
use crate::text::{Place, shown_name};
use crate::tree::{Comment, Kind, NodeId, Tree};
use crate::write::is_json;
use difference::{Comparison, Difference, Differences};
use meaning::{Meanings, Meant, Rules};
use std::collections::HashMap;
use steps::{Stopped, make, replace_whole};

/// Most values need one round, and a round more shows that nothing is different any more.
const MOST_ROUNDS: usize = 100;

pub(crate) struct Assigned {
    pub(crate) text: String,
    pub(crate) checked: Checked,
    pub(crate) notes: Vec<Note>,
}

/// Changes an old value into new data. A problem means that the whole value has to be replaced.
pub(crate) fn assign(places: &Places, old: NodeId, (new, root): (&Tree, NodeId), given: GivenAs) -> Result<Assigned> {
    let is_filled = |tree: &Tree, id| tree.node(id).first.is_some() && !tree.node(id).has_action;
    let is_same_kind = places.node(old).kind == new.node(root).kind;
    if !is_same_kind || !is_filled(places.tree, old) || !is_filled(new, root) || !has_same_comments(places, old, new) {
        return Err(no_way());
    }
    // what somebody types as YAML has no tag if it shows none
    if given == GivenAs::Yaml && places.tree.explicit_tag(old) != new.explicit_tag(root) {
        return Err(no_way());
    }
    let actions = |tree: &Tree, id: NodeId| tree.below(id).any(|id| tree.node(id).has_action);
    if actions(places.tree, old) || actions(new, root) {
        return Err(no_way());
    }
    let mut assigning = Assigning {
        new: (new, root),
        given,
        rules: Rules::of(new, root, given),
        meanings: Meanings::default(),
        new_meant: Meant::default(),
        can_move: true,
        way: way_to(places.tree, old),
    };
    assigning.new_meant = assigning
        .meanings
        .read(new, root, &assigning.rules)
        .ok_or_else(no_way)?;
    let (mut text, mut checked) = (places.text.to_string(), Checked::default());
    let document = places.node(old).document as usize;
    let mut notes = Vec::new();
    for round in 0..MOST_ROUNDS {
        let read;
        let now = if round == 0 {
            places.clone()
        } else {
            let mut again = read_again(&text, places.tree.syntax);
            again.json = places.tree.json;
            read = again;
            let mut now = Places::new(&read);
            // the changed text can show another form than the one of the file
            now.keep_indent_step(document, places.indent_step(document));
            now.keep_is_like_json(is_json(places));
            now.keep_json_form(document, &places.json_form(document));
            now.newline = places.newline;
            now.true_path = places.true_path.clone();
            now
        };
        let here = assigning.find(now.tree, document).ok_or_else(no_way)?;
        let Some((differences, is_same)) = assigning.compare(&now, here) else {
            return Err(no_way());
        };
        if differences.list.is_empty() {
            let is_right = is_same && now.tree.problems().is_empty() && has_comments_at_same_places(&now, here, new);
            return if is_right {
                Ok(Assigned { text, checked, notes })
            } else {
                Err(no_way())
            };
        }
        let first = differences.before_aliases(now.tree);
        let done = first.and_then(|first| Some((make(&now, &first, new, given).ok()?, first)));
        let (after, more) = if let Some((done, first)) = done {
            add_notes(&mut notes, (places, &now), &first, new);
            done
        } else {
            add_notes(&mut notes, (places, &now), &differences, new);
            assigning.step(&now, here, &differences)?
        };
        text = after;
        checked += more;
    }
    Err(no_way())
}

struct Assigning<'n> {
    new: (&'n Tree<'n>, NodeId),
    given: GivenAs,
    rules: Rules,
    meanings: Meanings,
    new_meant: Meant,
    can_move: bool,
    /// Which child to take on each level, because the numbers of the nodes change.
    way: Vec<usize>,
}

impl Assigning<'_> {
    fn find(&self, tree: &Tree, document: usize) -> Option<NodeId> {
        let mut here = tree.documents().get(document)?.root?;
        for number in &self.way {
            here = tree.children(here).nth(*number)?;
        }
        Some(here)
    }

    /// What is different now, and whether the data is the same when it is compared value by value.
    fn compare(&mut self, places: &Places, here: NodeId) -> Option<(Differences, bool)> {
        let (new, root) = self.new;
        let comparison = Comparison::new(
            (places.tree, here),
            (new, &self.new_meant),
            (&mut self.meanings, &self.rules),
            self.can_move,
        )?;
        let differences = comparison.differences(here, root)?;
        let is_same = differences.list.is_empty() && comparison.is_same(here, root);
        Some((differences, is_same))
    }

    /// Makes at least one of the changes. What is not possible alone becomes a new map or a new list around it.
    fn step(&mut self, places: &Places, here: NodeId, differences: &Differences) -> Result<(String, Checked)> {
        let new = self.new.0;
        let mut stopped = match make(places, differences, new, self.given) {
            Ok(done) => return Ok(done),
            Err(Stopped::Order) => {
                self.can_move = false;
                return Ok((places.text.to_string(), Checked::default()));
            }
            Err(Stopped::Inside(node)) => node,
        };
        while stopped != here {
            let partner = differences.partners.get(&stopped);
            let done = partner.map(|partner| replace_whole(places, stopped, (new, *partner), self.given));
            if let Some(Ok(done)) = done {
                return Ok(done);
            }
            stopped = places.tree.parent(stopped).ok_or_else(no_way)?;
        }
        Err(no_way())
    }
}

/// The number of the child on each level.
fn way_to(tree: &Tree, id: NodeId) -> Vec<usize> {
    let mut way = Vec::new();
    let mut here = id;
    while let Some(around) = tree.parent(here) {
        way.push(
            tree.children(around)
                .position(|child| child == here)
                .unwrap_or_default(),
        );
        here = around;
    }
    way.reverse();
    way
}

/// The comments in a value and on its last line.
fn comments_of<'p>(places: &'p Places, id: NodeId) -> &'p [Comment] {
    let end = places.end(id);
    let end = crate::lines::line_end(places.text, end).max(end);
    places.comments_between(places.start(id), end)
}

/// New data without comments keeps the ones of the file, and otherwise it has to bring all of them.
fn has_same_comments(places: &Places, old: NodeId, new: &Tree) -> bool {
    if new.comments().next().is_none() {
        return true;
    }
    let count = |texts: &mut dyn Iterator<Item = String>| {
        let mut found: HashMap<String, usize> = HashMap::new();
        texts.for_each(|text| *found.entry(text).or_default() += 1);
        found
    };
    let mut old = comments_of(places, old)
        .iter()
        .map(|comment| places.comment_text(comment).to_string());
    count(&mut old) == count(&mut new.comment_texts().map(String::from))
}

/// Comments that come with the new data have to stand at the same entries.
fn has_comments_at_same_places(places: &Places, id: NodeId, new: &Tree) -> bool {
    if new.comments().next().is_none() {
        return true;
    }
    let values = |tree: &Tree, top: NodeId| {
        let single = tree.below(top).filter(|id| !tree.node(*id).is_collection());
        let mut starts: Vec<u32> = single.map(|id| tree.node(id).span.start).collect();
        starts.sort_unstable();
        starts
    };
    let (starts, new_starts) = (values(places.tree, id), new.first_root().map(|root| values(new, root)));
    let inside = comments_of(places, id).iter().map(|comment| {
        let before = starts.partition_point(|start| *start < comment.span.start);
        (before, places.comment_text(comment))
    });
    let wanted = new.comments().map(|comment| {
        let before = |starts: &Vec<u32>| starts.partition_point(|start| *start < comment.span.start);
        (new_starts.as_ref().map_or(0, before), new.raw(comment.span).trim_end())
    });
    inside.eq(wanted)
}

/// Adds what is new about this round. The lines are the ones of the first text.
fn add_notes(notes: &mut Vec<Note>, (first, now): (&Places, &Places), differences: &Differences, new: &Tree) {
    let more = notes_about((first, now), differences, new);
    let is_known = |note: &Note| {
        let is_same =
            |other: &Note| other.message == note.message && (other.place == note.place || note.place.is_none());
        notes.iter().any(is_same)
    };
    let more: Vec<Note> = more.into_iter().filter(|note| !is_known(note)).collect();
    notes.extend(more);
}

/// The place of an alias in the first text. `None` if it is another one there.
fn first_place(first: &Places, now: &Tree, alias: NodeId) -> Option<Place> {
    let document = now.node(alias).document as usize;
    let old = first.tree.find(document, &path_of(now, alias)).ok()?.value;
    let is_same = first.tree.node(old).kind == Kind::Alias && first.tree.alias(old) == now.alias(alias);
    is_same.then(|| first.tree.place_of(old))
}

/// What happens to aliases, and to values that get another meaning through one.
fn notes_about((first, places): (&Places, &Places), differences: &Differences, new: &Tree) -> Vec<Note> {
    let tree = places.tree;
    let mut changed = Vec::new();
    let mut notes = Vec::new();
    for one in &differences.list {
        match one {
            Difference::Replace(old, value) => {
                changed.push((*old, None));
                let is_alias = tree.node(*old).kind == Kind::Alias && new.node(*value).kind != Kind::Alias;
                if is_alias {
                    let name = shown_name(tree.alias(*old));
                    let message = format!("the alias *{name} goes, because the new value here is another one");
                    let mut note = Note::new(message);
                    note.place = first_place(first, tree, *old);
                    notes.push(note);
                }
            }
            Difference::Delete(old) => changed.push((*old, None)),
            Difference::Add(collection, entries) => {
                let name = |key: Option<NodeId>| key.map(|key| new.value(key).into_owned());
                changed.extend(entries.iter().map(|(key, _)| (*collection, name(*key))));
            }
            Difference::Insert(list, ..) | Difference::Order(list, _) => changed.push((*list, None)),
        }
    }
    let mut following = notes_at_aliases(places, &changed, FOLLOWS_ANCHOR);
    if !std::ptr::eq(first.text, places.text) {
        following.iter_mut().for_each(|note| note.place = None);
    }
    following.extend(notes);
    following
}
