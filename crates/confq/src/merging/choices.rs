//! A side for each place that both sides changed.

use super::{Change, Merged, Outcome, Reading, USUAL_SIZE, Version, merge_versions, read_texts, style_of_marks};
use confq_core::program::PROGRAM;
use confq_core::three_way::{Marks, OpenPlace, Side, merge_with, merge_with_marks, open_places};
use confq_core::{Address, Problem, Result};

/// What somebody chose, such as ours for `services.web`. It counts for all open places in it.
#[derive(Default)]
pub(crate) struct Choices(Vec<(Address, Side)>);

pub(crate) struct Solved {
    pub(crate) merged: Merged,
    /// The places that still need a side.
    pub(crate) open: Vec<OpenPlace>,
    /// The other open places with their side.
    pub(crate) chosen: Vec<(OpenPlace, Side)>,
    /// The choices that nobody needed, because the changes of both sides are in the text.
    pub(crate) not_needed: Vec<String>,
    /// Why a side for each of them is not enough.
    pub(crate) rest: Option<String>,
    /// True if fewer lines are between marks than git alone leaves there, and all other changes are in the text.
    pub(crate) is_joined: bool,
}

impl Choices {
    pub(crate) fn add(&mut self, path: &str, side: Side) -> Result<()> {
        let address: Address = path.parse()?;
        if self.0.iter().any(|(known, by)| *known == address && *by != side) {
            let message = format!("{path} is there with two flags, so it is not clear which one counts");
            return Err(Problem::new(
                "wrong-use",
                message,
                "take one of --ours, --theirs and --both out",
            ));
        }
        self.0.push((address, side));
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The one that is nearest to the place counts.
    fn side_of(&self, place: &Address) -> Option<Side> {
        let around = self.0.iter().filter(|(address, _)| place.is_in(address));
        let nearest = around.reduce(|best, other| if other.0.is_in(&best.0) { other } else { best });
        nearest.map(|(_, side)| *side)
    }

    /// The choices for places that were joined. An error for one without any changes of both sides. `changes` are only asked for if
    /// a choice has no open place.
    fn check(
        &self,
        places: &[OpenPlace],
        outcome: &Outcome,
        changes: impl Fn() -> Option<Vec<Change>>,
    ) -> Result<Vec<String>> {
        if let (Outcome::Conflict(reason) | Outcome::Mistake(reason), [], false) = (outcome, places, self.is_empty()) {
            return Err(Problem::new(
                "nothing-open",
                format!("{PROGRAM} cannot name the open places of this file, so there is nothing to choose: {reason}"),
                "repair it by hand, or take the whole file of one side with git checkout --ours or --theirs",
            ));
        }
        let is_used = |address: &Address| places.iter().any(|open| open.place.is_in(address));
        let unused: Vec<_> = self.0.iter().filter(|(address, _)| !is_used(address)).collect();
        let changes = if unused.is_empty() { None } else { changes() }.unwrap_or_default();
        let is_joined = |address: &Address| {
            let is_changed = |side: Side| {
                changes.iter().any(|change| {
                    let is_there = change.place.parse().is_ok_and(|place: Address| place.is_in(address));
                    is_there && (change.by == side || change.by == Side::Both)
                })
            };
            !address.is_empty() && is_changed(Side::Ours) && is_changed(Side::Theirs)
        };
        match unused.iter().find(|(address, _)| !is_joined(address)) {
            Some((address, _)) => {
                let place = if address.is_empty() {
                    String::new()
                } else {
                    format!(" at {address}")
                };
                let message = format!(
                    "there is nothing to choose{place}, because both sides did not change it in different ways"
                );
                let tip = format!("without --ours and --theirs, {PROGRAM} merge names the open places");
                Err(Problem::new("nothing-open", message, tip))
            }
            None => Ok(unused.iter().map(|(address, _)| address.to_string()).collect()),
        }
    }
}

/// Like [`merge_versions`]. With a side for each open place, no conflict is left there.
pub(crate) fn merge_with_choices(
    versions: &[Version; 3],
    size: Option<usize>,
    reading: Reading,
    choices: &Choices,
) -> Result<Solved> {
    let mut merged = merge_versions(versions, size, reading)?;
    let [base, ours, theirs] = versions.each_ref().map(|version| &version.content);
    let texts = match (&merged.outcome, reading) {
        (Outcome::Conflict(_), Reading::As(language)) => {
            read_texts([base, ours, theirs, ours]).ok().zip(Some(language))
        }
        _ => None,
    };
    let Some(([base, ours, theirs, _], language)) = texts else {
        let not_needed = choices.check(&[], &merged.outcome, || match &merged.outcome {
            Outcome::Entries(changes) => Some(changes.clone()),
            _ => None,
        })?;
        return Ok(Solved {
            merged,
            open: Vec::new(),
            chosen: Vec::new(),
            not_needed,
            rest: None,
            is_joined: false,
        });
    };
    let places = open_places(base, ours, theirs, language).unwrap_or_default();
    let not_needed = choices.check(&places, &merged.outcome, || {
        let merged = merge_with(base, ours, theirs, language, |place| {
            choices.side_of(place).unwrap_or(Side::Ours)
        });
        merged.ok().map(|merged| merged.changes)
    })?;
    let open: Vec<_> = places
        .iter()
        .filter(|open| choices.side_of(&open.place).is_none())
        .cloned()
        .collect();
    let merge = |missing| {
        let side_of = |place: &Address| choices.side_of(place).unwrap_or(missing);
        merge_with(base, ours, theirs, language, side_of).map_err(|problem| problem.message)
    };
    let mut rest = None;
    let marks = Marks {
        size: size.unwrap_or(USUAL_SIZE),
        labels: versions.each_ref().map(|version| version.label.as_str()),
        style: style_of_marks()?,
    };
    let is_open = !open.is_empty();
    let joined =
        is_open.then(|| merge_with_marks(base, ours, theirs, language, |place| choices.side_of(place), &marks).ok());
    let joined = joined.flatten();
    let mut is_joined = false;
    if let Some(text) = joined {
        is_joined = text.as_bytes() != merged.content;
        merged.content = text.into_bytes();
    } else if is_open {
        // sometimes only one of the two sides fits
        rest = merge(Side::Ours).err().filter(|_| merge(Side::Theirs).is_err());
    } else if !places.is_empty() {
        match merge(Side::Ours) {
            Ok(done) => merged = chosen(done, &places, choices),
            Err(reason) => merged.outcome = Outcome::Conflict(reason),
        }
    }
    let chosen = places.into_iter().filter_map(|open| {
        let side = choices.side_of(&open.place)?;
        Some((open, side))
    });
    Ok(Solved {
        merged,
        open,
        chosen: chosen.collect(),
        not_needed,
        rest,
        is_joined,
    })
}

fn chosen(done: confq_core::three_way::Merged, places: &[OpenPlace], choices: &Choices) -> Merged {
    let chosen = places.iter().filter_map(|open| {
        let place = shown_place(open);
        choices.side_of(&open.place).map(|by| Change { place, by })
    });
    // the comment of an entry is a part of it, so the side of the comment is there already
    let is_known = |change: &Change| {
        places.iter().any(|open| {
            let is_same = change.place == open.place.to_string();
            is_same && (!open.is_comment || Some(change.by) == choices.side_of(&open.place))
        })
    };
    Merged {
        outcome: Outcome::Chosen {
            chosen: chosen.collect(),
            others: done
                .changes
                .iter()
                .filter(|change| !is_known(change))
                .cloned()
                .collect(),
        },
        content: done.text.into_bytes(),
    }
}

pub(crate) fn shown_place(open: &OpenPlace) -> String {
    if open.is_comment {
        format!("the comment of {}", open.place)
    } else {
        open.place.to_string()
    }
}
