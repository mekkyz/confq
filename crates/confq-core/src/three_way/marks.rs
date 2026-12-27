//! A text with every change that can be joined, and marks only around the places that still need a side.
//!
//! It comes from two proved merges, one with ours and one with theirs at each open place. Everything outside of the marks has to be
//! the same in both.

use super::json::Block;
use super::open::Open;
use std::ops::Range;

/// How the marks around a conflict look, as in `git merge-file`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Marks<'a> {
    /// How often each sign is there, 7 in most files.
    pub size: usize,
    /// The names of the base, of ours and of theirs.
    pub labels: [&'a str; 3],
    /// What else is shown.
    pub style: Style,
}

/// The setting `merge.conflictStyle` of git.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    /// Only both sides.
    Merge,
    /// The base too, and each side with all of its lines.
    Diff3,
    /// The base too, but no line that both sides have at the start or at the end.
    Zdiff3,
}

/// The lines of ours and of theirs that stand between marks.
type Hunk = [Range<usize>; 2];

/// The lines of an open place in a text. A block of JSON has other lines than the text.
fn range(open: &Open, version: usize, block: Option<&Block>, lines: &[&str]) -> Option<Range<usize>> {
    let range = open.lines.get(version)?.clone().filter(|range| !range.is_empty())?;
    let Some(block) = block else {
        return Some(range);
    };
    let first = *block.lines.get(range.start)?;
    let mut end = block.lines.get(range.end - 1)? + 1;
    if !open.is_comment {
        // the brackets at the end of an entry have no line in the block
        let start = lines.get(first).copied().unwrap_or_default();
        let is_own = |line: &&&str| {
            line.trim_start_matches([' ', '\t']).starts_with(['}', ']']) && indentation(line) >= indentation(start)
        };
        end += lines.iter().skip(end).take_while(is_own).count();
    }
    Some(first..end)
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// Walks through both texts together. `None` if they differ outside of the open places.
fn hunks(texts: [&[&str]; 2], ranges: &[Vec<Range<usize>>; 2], is_json: bool) -> Option<Vec<Hunk>> {
    let mut found: Vec<Hunk> = Vec::new();
    let mut at = [0; 2];
    let mut open = ranges.each_ref().map(|ranges| ranges.iter().peekable());
    loop {
        let mut next = at;
        for (line, ranges) in next.iter_mut().zip(&mut open) {
            while let Some(range) = ranges.next_if(|range| range.start <= *line) {
                *line = range.end.max(*line);
            }
        }
        if next == at {
            let [ours, theirs] = texts;
            let [our_line, their_line] = at;
            match (ours.get(our_line), theirs.get(their_line)) {
                (None, None) => return Some(found),
                (Some(one), Some(two)) if one == two => {
                    at = at.map(|line| line + 1);
                    continue;
                }
                // a line gets a comma if something new comes behind it
                (Some(one), Some(two)) if is_json && content(one) == content(two) => next = at.map(|line| line + 1),
                _ => return None,
            }
        }
        let ([our_start, their_start], [our_end, their_end]) = (at, next);
        match found.last_mut() {
            Some([one, two]) if one.end == our_start && two.end == their_start => {
                (one.end, two.end) = (our_end, their_end);
            }
            _ => found.push([our_start..our_end, their_start..their_end]),
        }
        at = next;
    }
}

/// A line of JSON without its comma and its line break.
fn content(line: &str) -> &str {
    let line = line.trim_end();
    line.strip_suffix(',').unwrap_or(line)
}

/// Writes marks around the open places. `texts` are the merges with ours and with theirs at these places, and `places` says where
/// these stand in the base and in both texts. `None` if the texts are the same or differ somewhere else, or if a mark is not clear.
pub(super) fn write(
    base: &str,
    texts: [&str; 2],
    places: &[Open],
    blocks: Option<[&Block; 3]>,
    marks: &Marks,
) -> Option<String> {
    let [old, ours, theirs] = [base, texts[0], texts[1]].map(|text| text.split_inclusive('\n').collect::<Vec<_>>());
    let block = |version: usize| blocks.and_then(|blocks| blocks.get(version).copied());
    let in_text = |version: usize, lines: &[&str]| -> Vec<_> {
        let ranges = places.iter().map(|open| range(open, version, block(version), lines));
        ranges.collect()
    };
    let (in_base, in_ours, in_theirs) = (in_text(0, &old), in_text(1, &ours), in_text(2, &theirs));
    let sorted = [&in_ours, &in_theirs].map(|ranges| {
        let mut ranges: Vec<_> = ranges.iter().flatten().cloned().collect();
        ranges.sort_by_key(|range| (range.start, range.end));
        ranges
    });
    let hunks = hunks([&ours, &theirs], &sorted, blocks.is_some())?;
    let signs = ["<", "|", "=", ">"].map(|sign| sign.repeat(marks.size));
    let is_mark = |line: &&str| signs.iter().any(|sign| line.starts_with(sign.as_str()));
    if marks.size == 0 || old.iter().chain(&ours).chain(&theirs).any(is_mark) {
        return None;
    }
    let [start, middle, change, end] = &signs;
    let [base_name, ours_name, theirs_name] = marks.labels;
    let line_break = if texts[0].contains("\r\n") { "\r\n" } else { "\n" };
    let mark = |sign: &str, name: &str| {
        let blank = if name.is_empty() { "" } else { " " };
        format!("{sign}{blank}{name}{line_break}")
    };
    // a mark needs a line of its own, and nothing stands in front of a byte order mark
    let can_have_marks = |line: &&str| line.ends_with('\n') && !line.starts_with('\u{FEFF}');
    let mut text = String::new();
    let mut has_marks = false;
    let mut at = 0;
    for [mut one, mut two] in hunks {
        // the lines of the base at the places in this part
        let is_inside = |outer: &Range<usize>, inner: &Option<Range<usize>>| {
            inner
                .as_ref()
                .is_some_and(|inner| outer.start <= inner.start && inner.end <= outer.end)
        };
        let here = in_base.iter().zip(in_ours.iter().zip(&in_theirs));
        let here = here.filter(|(_, (ours, theirs))| is_inside(&one, ours) || is_inside(&two, theirs));
        let mut of_base: Vec<_> = here.filter_map(|(range, _)| range.clone()).collect();
        of_base.sort_by_key(|range| range.start);
        let of_base: Vec<&str> = of_base
            .into_iter()
            .flat_map(|range| old.get(range))
            .flatten()
            .copied()
            .collect();
        if marks.style != Style::Diff3 {
            while !one.is_empty() && !two.is_empty() && ours.get(one.start) == theirs.get(two.start) {
                (one.start, two.start) = (one.start + 1, two.start + 1);
            }
            while !one.is_empty() && !two.is_empty() && ours.get(one.end - 1) == theirs.get(two.end - 1) {
                (one.end, two.end) = (one.end - 1, two.end - 1);
            }
        }
        if one.is_empty() && two.is_empty() {
            continue;
        }
        text.extend(ours.get(at..one.start)?.iter().copied());
        at = one.end;
        let (one, two) = (ours.get(one)?, theirs.get(two)?);
        if !one.iter().chain(two).chain(&of_base).all(can_have_marks) || !text.is_empty() && !text.ends_with('\n') {
            return None;
        }
        has_marks = true;
        text += &mark(start, ours_name);
        text.extend(one.iter().copied());
        if marks.style != Style::Merge {
            text += &mark(middle, base_name);
            text.extend(of_base);
        }
        text += &mark(change, "");
        text.extend(two.iter().copied());
        text += &mark(end, theirs_name);
    }
    text.extend(ours.get(at..)?.iter().copied());
    let is_right = |side: usize, wanted: &str| with_side(&text, &signs, side).as_deref() == Some(wanted);
    (has_marks && is_right(0, texts[0]) && is_right(2, texts[1])).then_some(text)
}

/// Takes one side everywhere, as somebody does who sees only the marks. 0 is ours and 2 is theirs.
fn with_side(text: &str, signs: &[String; 4], side: usize) -> Option<String> {
    let mut taken = String::with_capacity(text.len());
    let mut part = None;
    for line in text.split_inclusive('\n') {
        part = match (signs.iter().position(|sign| line.starts_with(sign.as_str())), part) {
            (None, _) => {
                if part.is_none_or(|part| part == side) {
                    taken.push_str(line);
                }
                continue;
            }
            (Some(0), None) => Some(0),
            (Some(1), Some(0)) => Some(1),
            (Some(2), Some(0 | 1)) => Some(2),
            (Some(3), Some(2)) => None,
            _ => return None,
        };
    }
    part.is_none().then_some(taken)
}
