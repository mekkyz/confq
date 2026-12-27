//! Every case of the core through the program and the real git.

use super::Place;
use super::merges::{self, Answer, Case};
use std::fs;

struct Joined {
    /// Before 2.44, git merge-file knows only another algorithm than git merge.
    is_old: bool,
    code: i32,
    content: Vec<u8>,
}

/// What git alone makes of the files in the folder.
fn git(place: &Place, names: [&str; 3]) -> Joined {
    let [base, ours, theirs] = names;
    let run = |options: &[&str]| {
        let mut arguments = vec!["merge-file", "-p"];
        arguments.extend(options);
        arguments.extend(["-L", ours, "-L", base, "-L", theirs, ours, base, theirs]);
        place.0.command_of("git", &arguments).output().unwrap()
    };
    let mut output = run(&["--diff-algorithm=histogram"]);
    let is_old = output.status.code() == Some(129);
    if is_old {
        output = run(&[]);
    }
    Joined {
        is_old,
        code: output.status.code().unwrap(),
        content: output.stdout,
    }
}

/// One side at all marks is the same as this side with a flag.
fn check_marks(place: &Place, names: [&str; 3], marked: &[u8], title: &str) {
    let marked = std::str::from_utf8(marked).unwrap();
    for (flag, side) in [("--ours", 0), ("--theirs", 1)] {
        let mut taken = String::new();
        let mut part = None;
        for line in marked.split_inclusive('\n') {
            match line.get(..7) {
                Some("<<<<<<<") => part = Some(0),
                Some("=======") => part = Some(1),
                Some(">>>>>>>") => part = None,
                _ if part.is_none_or(|part| part == side) => taken.push_str(line),
                _ => {}
            }
        }
        let arguments = [&["merge"], &names[..], &[flag, ""]].concat();
        place.0.run(&arguments).expect(0, &taken, &["solved with your choice"]);
        assert!(marked.contains("<<<<<<<") && !taken.is_empty(), "{title}");
    }
}

/// How many cases were solved, how many have marks, how many stopped, and how many have fewer lines between marks than git leaves.
fn check(cases: &[Case]) -> [usize; 4] {
    let place = Place::new(&[]);
    let mut counts = [0; 4];
    for case in cases {
        for (name, text) in [
            ("base.yml", &case.base),
            ("ours.yml", &case.ours),
            ("theirs.yml", &case.theirs),
        ] {
            place.0.write(name, text);
        }
        for is_swapped in [false, true] {
            let (ours, theirs) = if is_swapped {
                ("theirs.yml", "ours.yml")
            } else {
                ("ours.yml", "theirs.yml")
            };
            let alone = git(&place, ["base.yml", ours, theirs]);
            let output = place.0.command(&["merge", "base.yml", ours, theirs]).output().unwrap();
            let messages = String::from_utf8_lossy(&output.stderr).into_owned();
            let title = &case.title;
            let (code, content) = match &case.answer {
                // another version of git can have no conflict in the same lines
                Answer::Merged(one, two) if alone.code != 0 => {
                    counts[0] += 1;
                    (0, if is_swapped { two } else { one }.clone().into_bytes())
                }
                Answer::Joined(..) if alone.is_old && !messages.contains("git joined the lines") => continue,
                Answer::Joined(text, said) if alone.code == 0 && alone.content == text.as_bytes() => {
                    let has_mistake = said.starts_with("stop: ");
                    counts[2] += usize::from(has_mistake);
                    for (start, told) in [
                        ("stop: ", "git joined the lines, but "),
                        ("look: ", "git joined the lines, have a look: "),
                        ("nobody can say: ", "confq could not check them: "),
                        ("not all checked: ", "confq could not check all of them: "),
                    ] {
                        assert_eq!(messages.contains(told), said.starts_with(start), "{title}: {messages}");
                    }
                    (i32::from(has_mistake), alone.content)
                }
                Answer::Joined(..) if alone.code > 0 => continue,
                _ if alone.code > 127 => (1, fs::read(place.0.path(ours)).unwrap()),
                _ if alone.code > 0 => {
                    counts[1] += 1;
                    let is_joined = output.stdout != alone.content;
                    if is_joined {
                        counts[3] += 1;
                        check_marks(&place, ["base.yml", ours, theirs], &output.stdout, title);
                    }
                    (
                        1,
                        if is_joined {
                            output.stdout.clone()
                        } else {
                            alone.content
                        },
                    )
                }
                _ => continue,
            };
            assert_eq!(output.status.code(), Some(code), "{title}: {messages}");
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&content),
                "{title}"
            );
        }
    }
    counts
}

#[test]
fn each_case_ends_as_it_should_from_both_sides() {
    const PARTS: usize = 4;
    let cases = merges::read(include_str!("../../../confq-core/tests/merges.txt"));
    let counts: Vec<_> = std::thread::scope(|scope| {
        let parts = cases.chunks(cases.len().div_ceil(PARTS));
        let parts: Vec<_> = parts.map(|part| scope.spawn(|| check(part))).collect();
        parts.into_iter().map(|part| part.join().unwrap()).collect()
    });
    let [solved, with_marks, stopped, joined] =
        [0, 1, 2, 3].map(|kind| counts.iter().map(|part| part[kind]).sum::<usize>());
    assert!(
        solved > 100 && with_marks > 150 && stopped > 50 && joined > 8,
        "{counts:?}"
    );
}
