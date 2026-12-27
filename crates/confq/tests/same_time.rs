//! Several commands that change the same files at the same time.
#![expect(clippy::unwrap_used, reason = "a test that cannot go on has to stop")]

#[cfg(test)]
mod workplace;

use std::sync::Barrier;
use workplace::{Ran, Workplace};

/// Starts all of them together. Each one has its standard input and its words.
fn at_once(place: &Workplace, calls: &[(String, Vec<String>)]) -> Vec<Ran> {
    let start = Barrier::new(calls.len());
    let run = |(input, words): &(String, Vec<String>)| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        start.wait();
        place.run_with(input, &words)
    };
    let run = &run;
    std::thread::scope(|scope| {
        let threads: Vec<_> = calls.iter().map(|call| scope.spawn(move || run(call))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).collect()
    })
}

fn words(line: &str) -> Vec<String> {
    line.split(' ').map(str::to_string).collect()
}

#[test]
fn all_changes_of_one_file_arrive() {
    let line = |number: usize| format!("k{number}: 0 # keep {number}\n");
    let old: Vec<String> = (0..40).map(line).collect();
    let place = Workplace::new(&[("f.yml", &format!("{}list:\n  - first\n", old.concat()))]);
    let call = |number: usize| {
        let patch = format!("[{{op: replace, path: /k{number}, value: 7}}]");
        match number % 5 {
            // as confq mcp calls it for an agent
            0 if number.is_multiple_of(2) => (
                format!(r#"{{"file": "f.yml", "changes": [{{"op": "set", "path": "k{number}", "value": 7}}]}}"#),
                words("--tool change"),
            ),
            0 => (String::new(), words(&format!("set f.yml k{number} 7"))),
            1 => (patch, words("patch f.yml -")),
            2 => (format!("text {number}"), words(&format!("set f.yml k{number} --stdin"))),
            3 => (String::new(), words(&format!("rename f.yml k{number} new{number}"))),
            _ => (String::new(), words(&format!("set f.yml list[+] item{number}"))),
        }
    };
    let calls: Vec<_> = (0..40).map(call).collect();
    for ran in at_once(&place, &calls) {
        assert_eq!(ran.code, 0, "{}", ran.messages);
        // what a first try said is not said again
        let said = ran.messages.matches("changed f.yml").count();
        assert_eq!(said, 1, "{}", ran.messages);
        assert!(!ran.messages.contains("meantime"), "{}", ran.messages);
    }
    let text = place.read("f.yml");
    let new = |number: usize| match number % 5 {
        0 | 1 => format!("k{number}: 7 # keep {number}\n"),
        2 => format!("k{number}: text {number} # keep {number}\n"),
        3 => format!("new{number}: 0 # keep {number}\n"),
        _ => format!("k{number}: 0 # keep {number}\n"),
    };
    let expected: String = (0..40).map(new).collect();
    assert!(text.starts_with(&format!("{expected}list:\n  - first\n")), "{text}");
    for number in (4..40).step_by(5) {
        assert_eq!(text.matches(&format!("  - item{number}\n")).count(), 1, "{text}");
    }
    assert_eq!(place.names(), ["f.yml"]);
}

#[test]
fn all_changes_of_the_same_folder_arrive() {
    let text = "a: 0\nb: 0\nc: 0\nd: 0\ne: 0\nf: 0\ng: 0\nh: 0\nown: 0\n";
    // more files than one message names
    let names: Vec<String> = (0..25).map(|number| format!("k8s/f{number:02}.yml")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), text)).collect();
    let place = Workplace::new(&files);
    let mut calls: Vec<_> = ["a", "b", "c", "d", "e", "f", "g", "h"]
        .map(|key| (String::new(), words(&format!("set k8s {key} 7 --format json"))))
        .into();
    calls.extend(
        names
            .iter()
            .take(8)
            .map(|name| (String::new(), words(&format!("set {name} own 1")))),
    );
    for ran in at_once(&place, &calls) {
        assert_eq!(ran.code, 0, "{}", ran.messages);
        assert!(!ran.messages.contains("meantime"), "{}", ran.messages);
        assert!(ran.output.matches("\"written\": true").count() <= 1, "{}", ran.output);
    }
    for (number, name) in names.iter().enumerate() {
        let own = if number < 8 { "own: 1" } else { "own: 0" };
        let expected = text.replace(": 0", ": 7").replace("own: 7", own);
        assert_eq!(place.read(name), expected, "{name}");
    }
}

#[test]
fn a_condition_counts_for_the_content_that_is_there_then() {
    let place = Workplace::new(&[("f.yml", "owner: nobody\n")]);
    let call = |number: usize| {
        (
            String::new(),
            words(&format!("set f.yml owner job{number} --where owner=nobody")),
        )
    };
    let calls: Vec<_> = (0..12).map(call).collect();
    let all = at_once(&place, &calls);
    let winners: Vec<usize> = (0..12).filter(|number| all[*number].code == 0).collect();
    let [winner] = winners.as_slice() else {
        panic!("{winners:?} have it");
    };
    assert_eq!(place.read("f.yml"), format!("owner: job{winner}\n"));
    for ran in all.iter().filter(|ran| ran.code != 0) {
        ran.says(2, &["f.yml: owner has another value than nobody"]);
    }
}
