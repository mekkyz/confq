//! Makes many changes at once and proves the text once. If that fails, it looks for the ones that need a step of their own.

use super::difference::{Difference, Differences};
use super::form::{Beside, text_of};
use super::meaning::GivenAs;
use crate::change::Edit;
use crate::delete::{Going, delete_value};
use crate::editor::{
    NewEntry, Replacement, entry_edits, expect_entries, expect_items, in_form_of_file, insert, insert_before,
    item_edits, trees_of,
};
use crate::entries::Places;
use crate::expected::{Checked, Expected, Item};
use crate::problem::Result;
use crate::put::{first_possible, no_way};
use crate::sort::in_order;
use crate::suggest::path_of;
use crate::text::Span;
use crate::tree::{NodeId, Tree};
use crate::write::parse_value;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// A proof takes a moment in a large file, so the search for a change that is not possible ends some time.
const MOST_PROOFS: usize = 60;

/// One change with the text that it writes.
pub(crate) enum Task {
    Replace(Replacement),
    Add(NodeId, Vec<NewEntry>),
    Insert(NodeId, usize, Vec<NewEntry>),
    Delete(NodeId),
    Order(NodeId, Vec<usize>),
}

/// A step that is not possible.
pub(super) enum Stopped {
    /// The items of a list cannot change their places.
    Order,
    /// This map or this list needs new contents as a whole.
    Inside(NodeId),
}

impl Task {
    /// Of two new texts at one place, the one of the inner map or list comes first.
    fn node(&self) -> NodeId {
        match self {
            Task::Replace(Replacement { old, .. }) => *old,
            Task::Add(node, _) | Task::Insert(node, ..) | Task::Delete(node) | Task::Order(node, _) => *node,
        }
    }

    fn of(places: &Places, one: &Difference, new: &Tree, given: GivenAs) -> Result<Task> {
        let entry = |around: NodeId, key: Option<NodeId>, value: NodeId| {
            let key = key.map(|key| {
                let is_text = new.is_tagged(key, "str") && new.node(key).anchor.is_none();
                is_text.then(|| new.value(key).into_owned()).ok_or_else(no_way)
            });
            NewEntry::beside(places, around, key.transpose()?, (new, value), given)
        };
        Ok(match one {
            Difference::Replace(old, value) => Task::Replace(replacement(places, *old, (new, *value), given)?),
            Difference::Add(collection, entries) => {
                let entries = entries.iter().map(|(key, value)| entry(*collection, *key, *value));
                Task::Add(*collection, entries.collect::<Result<_>>()?)
            }
            Difference::Insert(list, index, items) => {
                let items = items.iter().map(|value| entry(*list, None, *value));
                Task::Insert(*list, *index, items.collect::<Result<_>>()?)
            }
            Difference::Order(list, order) => Task::Order(*list, order.clone()),
            Difference::Delete(value) => Task::Delete(*value),
        })
    }

    /// Alone, with all ways that there are.
    fn prove(&self, places: &Places) -> Result<(String, Checked)> {
        match self {
            Task::Replace(replacement) => replacement.prove(places),
            Task::Add(collection, entries) => insert(places, *collection, entries, false),
            Task::Insert(list, index, items) => insert_before(places, *list, *index, items),
            Task::Delete(value) => {
                let done = delete_value(places, *value, &path_of(places.tree, *value))?;
                Ok((done.text, done.checked))
            }
            Task::Order(list, order) => in_order(places, *list, order),
        }
    }

    /// The map or the list that needs new contents if this step is not possible.
    fn stopped(&self, places: &Places) -> Stopped {
        let around = |node: NodeId| places.tree.parent(node).unwrap_or(node);
        match self {
            Task::Order(..) => Stopped::Order,
            Task::Add(node, _) | Task::Insert(node, ..) => Stopped::Inside(*node),
            Task::Replace(Replacement { old: node, .. }) | Task::Delete(node) => Stopped::Inside(around(*node)),
        }
    }
}

fn replacement(places: &Places, old: NodeId, (new, value): (&Tree, NodeId), given: GivenAs) -> Result<Replacement> {
    let beside = Beside::of(places, old);
    let text = text_of(places, beside, (new, value), given).ok_or_else(no_way)?;
    Replacement::new(places, old, &text)
}

/// Gives a map or a list new contents as a whole.
pub(super) fn replace_whole(
    places: &Places,
    old: NodeId,
    new: (&Tree, NodeId),
    given: GivenAs,
) -> Result<(String, Checked)> {
    replacement(places, old, new, given)?.prove(places)
}

/// Makes as many of these changes as possible at once. The others are still different afterwards.
pub(super) fn make(
    places: &Places,
    differences: &Differences,
    new: &Tree,
    given: GivenAs,
) -> std::result::Result<(String, Checked), Stopped> {
    let mut steps = Vec::new();
    for one in &differences.list {
        let step = Task::of(places, one, new, given).map_err(|_| match one {
            Difference::Add(node, _) | Difference::Insert(node, ..) | Difference::Order(node, _) => {
                Stopped::Inside(*node)
            }
            Difference::Replace(node, _) | Difference::Delete(node) => {
                Stopped::Inside(places.tree.parent(*node).unwrap_or(*node))
            }
        })?;
        steps.push(step);
    }
    // the order of a list needs a step of its own
    let is_order = |step: &Task| matches!(step, Task::Order(..));
    let (orders, mut steps): (Vec<_>, Vec<_>) = steps.into_iter().partition(is_order);
    if steps.is_empty()
        && let Some(order) = orders.first()
    {
        return order.prove(places).map_err(|_| Stopped::Order);
    }
    steps.sort_by_key(|step| Reverse(step.node()));
    let mut proofs = 0;
    let (going, others): (Vec<_>, Vec<_>) = steps.iter().partition(|step| matches!(step, Task::Delete(_)));
    let all: Vec<&Task> = steps.iter().collect();
    if !going.is_empty() && !others.is_empty() {
        proofs += 1;
        if let Ok(done) = at_once(places, &all) {
            return Ok(done);
        }
        // new entries come before the old ones go, so that no map gets empty in between
        return some(places, &others, &mut proofs).map_err(|step| step.stopped(places));
    }
    some(places, &all, &mut proofs).map_err(|step| step.stopped(places))
}

/// All of the steps, or else a part of them. Returns the step that is not possible.
fn some<'s>(
    places: &Places,
    steps: &[&'s Task],
    proofs: &mut usize,
) -> std::result::Result<(String, Checked), &'s Task> {
    let mut open = vec![steps];
    let mut stopped = None;
    while let Some(steps) = open.pop() {
        let [step] = steps else {
            *proofs += 1;
            match at_once(places, steps) {
                Ok(done) => return Ok(done),
                Err(_) if *proofs > MOST_PROOFS => {}
                Err(_) => {
                    let (first, second) = steps.split_at(steps.len() / 2);
                    open.extend([second, first].into_iter().filter(|half| !half.is_empty()));
                }
            }
            continue;
        };
        *proofs += 1;
        match step.prove(places) {
            Ok(done) => return Ok(done),
            Err(_) => stopped = stopped.or(Some(*step)),
        }
        if *proofs > MOST_PROOFS {
            break;
        }
    }
    let first = steps.first().copied();
    stopped.or(first).map_or_else(|| Ok(unchanged(places)), Err)
}

fn unchanged(places: &Places) -> (String, Checked) {
    (places.text.to_string(), Checked::default())
}

/// A step with the texts that it writes.
struct Prepared<'s, 'p> {
    step: &'s Task,
    entries: Vec<NewEntry>,
    going: Option<Going<'p>>,
    gone: Vec<Span>,
    edits: Vec<Edit>,
}

/// All of these steps with one proof, or none of them. The edits are in the order of the text.
pub(crate) fn all_at_once(places: &Places, tasks: &mut [Task]) -> Result<(Vec<Edit>, String, Checked)> {
    tasks.sort_by_key(|task| Reverse(task.node()));
    let steps: Vec<&Task> = tasks.iter().collect();
    let (mut edits, text, checked) = prove(places, &steps, true)?;
    edits.sort_by_key(|edit| edit.span);
    Ok((edits, text, checked))
}

/// Leaves out a step that changes the same characters as one before it.
fn at_once(places: &Places, steps: &[&Task]) -> Result<(String, Checked)> {
    prove(places, steps, false).map(|(_, text, checked)| (text, checked))
}

fn prove(places: &Places, steps: &[&Task], needs_all: bool) -> Result<(Vec<Edit>, String, Checked)> {
    let mut taken: BTreeMap<u32, u32> = BTreeMap::new();
    let mut prepared = Vec::new();
    for step in steps {
        let one = Prepared::new(places, step)?;
        let is_free = |edit: &Edit| {
            let (start, end) = (edit.span.start, edit.span.end);
            let before = taken.range(..start.max(end)).next_back();
            before.is_none_or(|(_, other)| *other <= start)
        };
        if one.edits.iter().all(is_free) {
            // an insertion takes no characters
            let changed = one.edits.iter().filter(|edit| !edit.span.is_empty());
            taken.extend(changed.map(|edit| (edit.span.start, edit.span.end)));
            prepared.push(one);
        } else if needs_all {
            return Err(no_way());
        }
    }
    let values = |one: &'_ Prepared| match one.step {
        Task::Replace(replacement) => vec![replacement.value.clone()],
        _ => Vec::new(),
    };
    let values: Vec<Vec<String>> = prepared.iter().map(values).collect();
    let trees: Vec<Vec<Tree>> = prepared
        .iter()
        .zip(&values)
        .map(|(one, values)| {
            let mut trees = trees_of(places, &one.entries);
            trees.extend(values.iter().map(|value| parse_value(value, places.tree.syntax)));
            trees
        })
        .collect();
    let mut expected = Expected::like(places);
    for (one, trees) in prepared.iter().zip(&trees) {
        match one.step {
            Task::Replace(Replacement { old, .. }) => {
                let tree = trees.first().ok_or_else(no_way)?;
                expected.replace(*old, Item::whole(tree));
                expected.drop_comments(places, one.gone.iter().copied());
                expected.comments.extend(tree.comment_texts());
            }
            Task::Add(collection, _) => expect_entries(&mut expected, *collection, &one.entries, trees),
            Task::Insert(list, index, _) => expect_items(&mut expected, places, (*list, *index), trees),
            Task::Delete(_) => one.going.iter().for_each(|going| going.expect(&mut expected, places)),
            Task::Order(..) => return Err(no_way()),
        }
    }
    let edits: Vec<Edit> = prepared.iter().flat_map(|one| one.edits.iter().cloned()).collect();
    let (text, checked) = expected.prove(places, &edits)?;
    Ok((edits, text, checked))
}

impl<'s, 'p> Prepared<'s, 'p> {
    fn new(places: &'p Places, step: &'s Task) -> Result<Prepared<'s, 'p>> {
        let mut prepared = Prepared {
            step,
            entries: Vec::new(),
            going: None,
            gone: Vec::new(),
            edits: Vec::new(),
        };
        match step {
            Task::Replace(replacement) => (prepared.edits, prepared.gone) = replacement.edits(places)?,
            Task::Add(collection, entries) => {
                prepared.entries = in_form_of_file(places, entries);
                prepared.edits = first_possible(|way| entry_edits(places, *collection, &prepared.entries, way, false))?;
            }
            Task::Insert(list, index, items) => {
                prepared.entries = in_form_of_file(places, items);
                prepared.edits = first_possible(|way| item_edits(places, *list, *index, &prepared.entries, way))?;
            }
            Task::Delete(value) => {
                let going = Going::new(places, *value).ok_or_else(no_way)?;
                prepared.edits.clone_from(&going.edits);
                prepared.going = Some(going);
            }
            Task::Order(..) => return Err(no_way()),
        }
        Ok(prepared)
    }
}
