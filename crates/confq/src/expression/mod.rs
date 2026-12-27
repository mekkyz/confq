//! Expressions with the syntax of jq. Another run of this program evaluates them, see [`worker`].

mod assign;
mod data;
mod functions;
mod json;
mod program;
mod shape;
mod value;
pub(crate) mod worker;

pub(crate) use data::Data;

use crate::command_line::Call;
use crate::failure::{Failure, Result};
use crate::mcp::own_file;
use confq_core::json::string;
use confq_core::{Address, Path, Step};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// An expression that is ready for the documents.
pub(crate) struct Expression {
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
    /// True for a change that would lose the rest of the document.
    pub(crate) is_part: bool,
    /// The right form of it.
    pub(crate) right: Option<String>,
    /// True if each step is a change, so that whatever goes was meant.
    pub(crate) keeps_rest: bool,
}

impl Expression {
    pub(crate) fn read(call: &Call, code: &str, has_clock: bool) -> Result<Expression> {
        let variables = variables(call)?;
        let mut child = start().map_err(|error| Failure::new(format!("the expression cannot be started: {error}")))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(Failure::new("the expression cannot be started"));
        };
        let mut expression = Expression {
            child,
            input: BufWriter::new(input),
            output: BufReader::new(output),
            is_part: false,
            right: None,
            keeps_rest: false,
        };
        let variables: Vec<String> = variables
            .iter()
            .map(|(name, value)| format!("{}: {}", string(name), string(value)))
            .collect();
        expression.send(&[format!(
            "{{\"expression\": {}, \"has_clock\": {has_clock}, \"hides_values\": {}, \"environment\": {{{}}}}}",
            string(code),
            call.hides_values(),
            variables.join(", ")
        )]);
        let (sign, answer) = expression.next().ok_or_else(ended)?;
        let answer = Data::read(&answer).ok_or_else(ended)?;
        if sign != '+' {
            return Err(explained(call, code, &answer));
        }
        expression.right = answer.get("right").and_then(Data::as_text).map(str::to_string);
        let is_set = |name| answer.get(name) == Some(&Data::Boolean(true));
        expression.is_part = is_set("is_part");
        expression.keeps_rest = is_set("keeps_rest");
        Ok(expression)
    }

    /// The results for one document, each as JSON on one line.
    pub(crate) fn run(&mut self, file: &str, json: &str) -> Result<Vec<String>> {
        self.send(&[string(file), json.to_string()]);
        let mut results = Vec::new();
        loop {
            match self.next().ok_or_else(ended)? {
                ('=', result) => results.push(result),
                ('.', _) => return Ok(results),
                (_, answer) => {
                    let answer = Data::read(&answer).ok_or_else(ended)?;
                    let message = answer.get("message").and_then(Data::as_text).unwrap_or_default();
                    return Err(Failure::new(message));
                }
            }
        }
    }

    /// A failure is noticed when the answer is missing.
    fn send(&mut self, lines: &[String]) {
        for line in lines {
            let _ = writeln!(self.input, "{line}");
        }
        let _ = self.input.flush();
    }

    /// The sign at the start of a line and the rest, `None` if the other program has ended.
    fn next(&mut self) -> Option<(char, String)> {
        let mut line = String::new();
        self.output.read_line(&mut line).ok()?;
        let mut letters = line.strip_suffix('\n')?.chars();
        Some((letters.next()?, letters.as_str().to_string()))
    }
}

impl Drop for Expression {
    fn drop(&mut self) {
        // it has written nothing
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start() -> std::io::Result<Child> {
    Command::new(own_file()?)
        .arg("--evaluate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

fn ended() -> Failure {
    Failure::new("the expression needs too much memory, so it was stopped")
        .tip("a function that calls itself without an end does that, or a list that always grows")
}

/// The variables that the flag `--env` names.
fn variables(call: &Call) -> Result<Vec<(String, String)>> {
    let value = |name: String| match std::env::var(&name) {
        Ok(value) => Ok((name, value)),
        Err(std::env::VarError::NotPresent) => {
            let failure = Failure::new(format!("there is no variable {name} in the environment"));
            Err(failure.tip(format!("in bash, export {name}=... sets it")))
        }
        Err(_) => Err(Failure::new(format!("the variable {name} is not UTF-8 text"))),
    };
    call.values("env").into_iter().map(value).collect()
}

fn explained(call: &Call, code: &str, answer: &Data) -> Failure {
    let word = |name| answer.get(name).and_then(Data::as_text).unwrap_or_default();
    if word("place").is_empty() {
        return Failure::new(word("message"));
    }
    if call.hides_values() {
        // a word without quotes can be a password
        let failure = Failure::wrong_use(format!("the expression has a mistake {}", word("place")));
        return failure.tip("a key has a . in front of it, and a text stands in \"");
    }
    let failure = Failure::wrong_use(word("message"));
    let right = of_path(code).or_else(|| answer.get("right").and_then(Data::as_text).map(str::to_string));
    match right {
        Some(right) => failure.tip(call.did_you_mean(code, &right)).tip(word("tip")),
        None => failure.tip(word("tip")),
    }
}

/// The same place as an expression, for a path of confq such as `services[*].image`.
fn of_path(typed: &str) -> Option<String> {
    typed.parse::<Address>().ok().filter(|address| !address.is_empty())?;
    let is_more = typed.contains([' ', '|', '(', ';', '\n']);
    if is_more || typed.contains("[**]") || typed.starts_with(['/', '$']) {
        return None;
    }
    let mut expression = String::new();
    for (number, part) in typed.split("[*]").enumerate() {
        expression.push_str(if number > 0 { "[]" } else { "" });
        let part = part.strip_prefix('.').unwrap_or(part);
        expression.push_str(&of_steps(part)?);
    }
    Some(if expression.starts_with('.') {
        expression
    } else {
        format!(".{expression}")
    })
}

/// `None` for a condition such as `[name=web]`, which needs `select`.
fn of_steps(part: &str) -> Option<String> {
    let path: Path = part.parse().ok()?;
    as_expression(&path)
}

/// A path such as `.services."my-app".ports[0]`, `None` for a new item.
pub(crate) fn as_expression(path: &Path) -> Option<String> {
    let step = |step: &Step| match step {
        Step::Key(key) | Step::Pointer(key) if is_name(key) => Some(format!(".{key}")),
        Step::Key(key) | Step::Pointer(key) => Some(format!(".{}", string(key))),
        Step::Index(index) => Some(format!("[{index}]")),
        Step::NewItem => None,
    };
    path.steps().iter().map(step).collect()
}

fn is_name(key: &str) -> bool {
    let is_letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_';
    key.chars().all(is_letter) && !key.starts_with(|letter: char| letter.is_ascii_digit()) && !key.is_empty()
}

/// The tip for a text in a calculation.
pub(crate) fn with_tip(failure: Failure, is_all_text: bool) -> Failure {
    let is_about_text = failure
        .messages
        .first()
        .is_some_and(|message| worker::needs_number(&message.text));
    match (is_about_text, is_all_text) {
        (false, _) => failure,
        (true, true) => {
            failure.tip("every value of this file is a text, and (.PORT | tonumber) + 1 calculates with it")
        }
        (true, false) => failure.tip("tonumber makes a number of a text, as in (.port | tonumber) + 1"),
    }
}
