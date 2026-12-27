//! One side changed a value, and the other one the comment behind it on the same line.

use super::edits::Version;
use super::open::Open;
use std::collections::HashMap;
use std::ops::Range;

/// The comment that one side changed, in all three texts. Then only the value is left as a change.
pub(super) fn with_comments(versions: [&Version; 3], places: &[Open]) -> Option<[String; 3]> {
    let comments = versions.map(|version| {
        let comments = version.tree.comments().map(|comment| comment.span.start);
        let places = comments.map(|start| {
            let line = version.line_of(start);
            let text = version.tree.text().get(..start as usize).unwrap_or_default();
            (line, start as usize - text.rfind('\n').map_or(0, |at| at + 1))
        });
        places.collect::<HashMap<_, _>>()
    });
    let mut changes: [Vec<(Range<usize>, Vec<String>)>; 3] = Default::default();
    for open in places.iter().filter(|open| !open.is_comment) {
        let mut parts = [("", ""); 3];
        let mut numbers = [0; 3];
        let texts = versions.into_iter().zip(&comments).zip(&open.lines);
        let mut is_single = true;
        for (((version, comments), lines), (part, number)) in texts.zip(parts.iter_mut().zip(&mut numbers)) {
            let Some(lines) = lines.as_ref().filter(|lines| lines.len() == 1) else {
                is_single = false;
                break;
            };
            *number = lines.start;
            let line = version.lines.get(lines.start).copied().unwrap_or_default();
            let end = comments.get(&lines.start).copied().unwrap_or(line.len());
            let code = line.get(..end).unwrap_or(line).trim_end_matches([' ', '\t']);
            *part = line.split_at_checked(code.len()).unwrap_or((line, ""));
        }
        let [base, ours, theirs] = parts;
        if !is_single {
            continue;
        }
        // the side with the new comment, the one with the new value, and both changes
        let (value, comment, at) = if ours.0 == base.0 && theirs.1 == base.1 {
            (theirs.0, ours.1, 2)
        } else if theirs.0 == base.0 && ours.1 == base.1 {
            (ours.0, theirs.1, 1)
        } else {
            continue;
        };
        for (number, value) in [(0, base.0), (at, value)] {
            let (Some(changes), Some(line)) = (changes.get_mut(number), numbers.get(number)) else {
                continue;
            };
            changes.push((*line..line + 1, vec![format!("{value}{comment}")]));
        }
    }
    if changes.iter().all(Vec::is_empty) {
        return None;
    }
    let [base, ours, theirs] = versions;
    let [of_base, of_ours, of_theirs] = &changes;
    Some([
        base.with(borrowed(of_base))?,
        ours.with(borrowed(of_ours))?,
        theirs.with(borrowed(of_theirs))?,
    ])
}

fn borrowed(changes: &[(Range<usize>, Vec<String>)]) -> Vec<(Range<usize>, Vec<&str>)> {
    let changes = changes.iter();
    changes
        .map(|(lines, new)| (lines.clone(), new.iter().map(String::as_str).collect()))
        .collect()
}
