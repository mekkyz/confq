//! What GitHub and Compose refuse although the file fits the schema.
#![allow(clippy::unwrap_used, reason = "a text of a test that cannot be read has to stop it")]

use confq_core::parse;
use confq_core::schema::{Program, other_mistakes, unknown_names};
use std::fmt::Write;
use std::time::{Duration, Instant};

fn found(text: &str, program: Program) -> String {
    let tree = parse(text);
    assert!(tree.problems().is_empty(), "{text}");
    let findings = other_mistakes(&tree, program, true);
    let lines = findings
        .iter()
        .map(|finding| format!("{} {} {}\n", finding.place.line, finding.rule, finding.message));
    lines.collect()
}

fn workflow(on: &str) -> String {
    found(&format!("on: {on}\njobs: {{a: {{runs-on: x}}}}\n"), Program::Workflow)
}

#[test]
fn jobs_cannot_wait_for_themselves() {
    let jobs = |jobs: &str| found(&format!("jobs:\n{jobs}"), Program::Workflow);
    assert_eq!(jobs("  a: {}\n  b: {needs: a}\n  c: {needs: [a, b]}\n"), "");
    assert_eq!(jobs("  a: {needs: a}\n"), "2 circle jobs.a.needs leads back to a.\n");
    assert_eq!(
        jobs("  a: {needs: [c]}\n  b: {needs: A}\n  c: {needs: b}\n  d: {needs: a}\n"),
        "3 circle jobs.b.needs leads back to a.\n"
    );
    // another finding names the job that is not there
    assert_eq!(jobs("  a: {needs: x}\n"), "");
}

#[test]
fn a_long_row_of_jobs_needs_no_stack() {
    let mut text = "jobs:\n  j0: {needs: j20000}\n".to_string();
    for number in 1..=20_000 {
        writeln!(text, "  j{number}: {{needs: j{}}}", number - 1).unwrap();
    }
    let start = Instant::now();
    assert_eq!(found(&text, Program::Workflow).lines().count(), 1);
    assert!(start.elapsed() < Duration::from_secs(20), "{:?}", start.elapsed());
}

#[test]
fn a_step_needs_an_id_of_its_own() {
    let steps = |steps: &str| {
        found(
            &format!("jobs:\n  a:\n    steps: [{steps}]\n  b: {{steps: [{{id: x}}]}}\n"),
            Program::Workflow,
        )
    };
    assert_eq!(steps("{id: x}, {run: y}, {id: y}"), "");
    assert_eq!(
        steps("{id: x}, {run: y}, {id: X}"),
        "3 same-item jobs.a.steps[2].id is also the id of steps[0].\n"
    );
    assert_eq!(steps("{id: '${{ x }}'}, {id: '${{ x }}'}"), "");
}

#[test]
fn a_time_of_cron_has_five_parts_in_their_ranges() {
    for time in [
        "30 5 * * 1-5",
        "*/15 0-23/2 1,15 JAN-DEC MON",
        "0 0 L * 5#3",
        "0 0 ? * 7",
        "0  0 * * *",
        "${{ x }}",
        "5-3 * * * *",
    ] {
        assert_eq!(workflow(&format!("{{schedule: [{{cron: '{time}'}}]}}")), "", "{time}");
    }
    for time in [
        "60 * * * *",
        "0 24 * * *",
        "0 0 0 * *",
        "0 0 32 * *",
        "0 0 * 13 *",
        "0 0 * * 8",
        "0 1-24 * * *",
        "0,99 * * * *",
        "*/0 * * * *",
        "* * * *",
        "0 0 0 * * *",
        "@daily",
    ] {
        assert_eq!(
            workflow(&format!("{{schedule: [{{cron: '{time}'}}]}}")),
            "1 wrong-form on.schedule[0].cron is no time that GitHub can read.\n",
            "{time}"
        );
    }
}

#[test]
fn a_choice_needs_options_and_a_filter_stands_alone() {
    let input = |input: &str| workflow(&format!("{{workflow_dispatch: {{inputs: {{a: {{{input}}}}}}}}}"));
    let line = "1 missing-key on.workflow_dispatch.inputs.a is a choice, so it also needs options.\n";
    assert_eq!(input("type: choice"), line);
    for right in [
        "type: choice, options: [a]",
        "type: string",
        "type: choice, option: [a]",
    ] {
        assert_eq!(input(right), "", "{right}");
    }
    let line = "1 forbidden on.push.branches-ignore cannot stand beside branches.\n";
    assert_eq!(workflow("{push: {branches: [a], branches-ignore: [b]}}"), line);
    let line = "1 forbidden on.pull_request.paths-ignore cannot stand beside paths.\n";
    assert_eq!(workflow("{pull_request: {paths-ignore: b, paths: a}}"), line);
    for right in [
        "{push: {branches: [a], paths-ignore: [b]}}",
        "{push: {branches: [a], branches-ignore: }}",
        "{push: {branches: [], branches-ignore: [a]}}",
        "{other: {branches: [a], branches-ignore: [a]}}",
    ] {
        assert_eq!(workflow(right), "", "{right}");
    }
}

fn service(keys: &str) -> String {
    found(
        &format!("services:\n  a:\n    image: x\n    {keys}\n  b: {{image: x}}\n"),
        Program::Compose,
    )
}

#[test]
fn ports_sizes_and_durations_have_a_form() {
    for right in [
        "ports: [80, '80', '80:80', '8000-8010:80-90', '8000-8010:80', '127.0.0.1:80:80/udp', '[::1]:80:80', '::1:80:80']",
        "ports: ['127.0.0.1::80', '80/TCP', '$PORT:80', '${PORT}:80', {target: 80}, ':80', '0:80', '65535:80']",
        "mem_limit: 512m",
        "mem_limit: 1.5 GB",
        "mem_limit: 1000000",
        "memswap_limit: -1",
        "shm_size: 64KiB",
        "shm_size: 2e3",
        "shm_size: 2e3k",
        "mem_limit: ${LIMIT}",
        "mem_limit:",
        "stop_grace_period: 1m30s",
        "stop_grace_period: 1.5h",
        "stop_grace_period: 0",
        "stop_grace_period: '0'",
        "stop_grace_period: 2d",
        "healthcheck: {interval: 500ms, timeout: 10us, start_period: 1w}",
    ] {
        assert_eq!(service(right), "", "{right}");
    }
    let wrong = |keys: &str, path: &str, what: &str| {
        let line = format!("4 wrong-form services.a.{path} is no {what} that Compose can read.\n");
        assert_eq!(service(keys), line, "{keys}");
    };
    for port in [
        "80000:80",
        "80:65536",
        "a:80",
        "80:",
        "90-80:1-2",
        "1-3:1-2",
        "80/http",
        "-1:80",
        "80:80:80:x",
    ] {
        wrong(&format!("ports: ['{port}']"), "ports[0]", "port");
    }
    for size in ["5xb", "m", "1 000", "512 mbit", "1,5g", "-5m"] {
        wrong(&format!("mem_limit: '{size}'"), "mem_limit", "size");
    }
    wrong(
        "deploy: {resources: {limits: {memory: 5q}}}",
        "deploy.resources.limits.memory",
        "size",
    );
    wrong(
        "volumes: [{type: tmpfs, target: /a, tmpfs: {size: 5q}}]",
        "volumes[0].tmpfs.size",
        "size",
    );
    for duration in ["10 seconds", "30", "1m 30s", "5x", "s", "1.2.3s"] {
        wrong(
            &format!("stop_grace_period: '{duration}'"),
            "stop_grace_period",
            "duration",
        );
    }
    wrong(
        "deploy: {restart_policy: {window: 5x}}",
        "deploy.restart_policy.window",
        "duration",
    );
}

#[test]
fn services_cannot_wait_for_themselves() {
    for (first, second) in [
        ("depends_on: [b]", "depends_on: {a: {condition: x}}"),
        ("links: ['b:x']", "volumes_from: ['a:ro']"),
        ("network_mode: service:b", "pid: service:a"),
    ] {
        let text = format!("services:\n  a: {{image: x, {first}}}\n  b: {{image: x, {second}}}\n");
        let found = found(&text, Program::Compose);
        assert!(
            found.starts_with("3 circle services.b.") && found.ends_with(" leads back to a.\n"),
            "{found}"
        );
    }
    let extends = "services:\n  a: {extends: b}\n  b: {extends: {service: a}}\n";
    assert_eq!(
        found(extends, Program::Compose),
        "3 circle services.b.extends.service leads back to a.\n"
    );
    // an own name of another file is no circle
    let other = "services:\n  a: {extends: {service: a, file: x.yml}, depends_on: [a]}\n";
    assert_eq!(found(other, Program::Compose), "");
    assert_eq!(service("volumes_from: ['container:a']"), "");
}

#[test]
fn a_service_needs_an_image() {
    let line = "2 missing-key services.a needs the key image or build.\n";
    let one = |service: &str| {
        found(
            &format!("services:\n  a: {service}\n  b: {{build: .}}\n  c: {{ports: [80], profiles: [x]}}\n"),
            Program::Compose,
        )
    };
    assert_eq!(one("{}"), line);
    assert_eq!(one("{ports: [80]}"), line);
    for right in [
        "{image: x}",
        "{build: .}",
        "{provider: {type: x}}",
        "{extends: b}",
        "{extends: {service: b}}",
        "{extends: {file: x.yml, service: b}}",
        "{extends: gone}",
        // the wrong key is a finding already
        "{imagee: x}",
        "{<<: {image: x}}",
        "!reset {}",
        "",
    ] {
        assert_eq!(one(right), "", "{right}");
    }
    for more in ["include: [x.yml]\n", "---\nservices: {a: {image: x}}\n"] {
        assert_eq!(
            found(&format!("services:\n  a: {{}}\n{more}"), Program::Compose),
            "",
            "{more}"
        );
    }
    let part = parse("services:\n  a: {depends_on: [a], mem_limit: 5q}\n");
    assert_eq!(other_mistakes(&part, Program::Compose, false).len(), 1);
}

#[test]
fn names_of_services_are_looked_for_everywhere() {
    let names = |keys: &str| {
        let text = format!("services:\n  web:\n    image: x\n    {keys}\n  data: {{image: x}}\n");
        let tree = parse(&text);
        let findings = unknown_names(&tree, Program::Compose, true);
        let texts = findings.iter().map(|finding| {
            let text = finding.meant().map(|meant| meant.text.as_str()).unwrap_or_default();
            format!("{} {text}", finding.message)
        });
        texts.collect::<Vec<_>>().join("\n")
    };
    for right in [
        "links: [data, 'data:db']",
        "volumes_from: [data, 'data:ro', 'container:other']",
        "network_mode: service:data",
        "network_mode: host",
        "extends: data",
        "extends: {service: other, file: other.yml}",
        "links: ['$NAME']",
    ] {
        assert_eq!(names(right), "", "{right}");
    }
    for (wrong, path, text) in [
        ("links: ['dta:db']", "links[0]", "data:db"),
        ("volumes_from: ['dta:ro']", "volumes_from[0]", "data:ro"),
        ("network_mode: service:dta", "network_mode", "service:data"),
        ("ipc: service:dta", "ipc", "service:data"),
        ("extends: dta", "extends", "data"),
        ("extends: {service: dta}", "extends.service", "data"),
    ] {
        let expected = format!("services.web.{path} is no service of this file. {text}");
        assert_eq!(names(wrong), expected, "{wrong}");
    }
}

#[test]
fn a_template_is_left_out() {
    let text = "jobs: {a: {needs: a}}\nx: {{ y }} z\n";
    assert_eq!(found(text, Program::Workflow), "");
    assert_eq!(
        found("services: {a: {ports: ['x']}}\nx: {{ y }} z\n", Program::Compose),
        ""
    );
}
