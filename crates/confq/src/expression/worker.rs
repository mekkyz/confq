//! `confq --evaluate`: runs one expression for one document after the other. It is a program of its own, because an expression can have no
//! end or fill the memory. It is no command and can change with every version.

use super::data::Data;
use super::json::{DEEPEST, Depth, NotWritten, write};
use super::program::Program;
use super::value::{TEXT_IS_NO_NUMBER, Value, hide_values};
use crate::failure::{Answer, Failure, Result};
use crate::server::hide_the_words_of_panics;
use confq_core::json::string;
use jaq_json::{Val, read};
use std::io::{BufRead, StdinLock, Write as _};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

/// For one document. An expression without an end stops here.
const LONGEST: Duration = Duration::from_secs(10);
const MOST_RESULTS: usize = 1_000_000;
const LARGEST_RESULT: usize = 200 << 20;
/// Expressions and data are read with functions that call themselves.
const STACK: usize = 256 << 20;

#[derive(PartialEq, Eq)]
enum State {
    Working,
    Waiting,
}

pub(crate) fn answer(words: &[String]) -> Result<Answer> {
    if !words.is_empty() {
        return Err(Failure::new("--evaluate is only for confq itself, which starts it"));
    }
    hide_the_words_of_panics();
    limit_memory();
    let (sender, states) = channel();
    let work = move || {
        let mut input = std::io::stdin().lock();
        // the other side has nothing more to ask
        let _ = work(&mut input, &sender);
    };
    let thread = thread::Builder::new().stack_size(STACK).spawn(work);
    let _thread = thread.map_err(|error| Failure::new(format!("the expression cannot be started: {error}")))?;
    while let Ok(state) = states.recv() {
        if matches!(state, State::Working) && states.recv_timeout(LONGEST) == Err(RecvTimeoutError::Timeout) {
            let seconds = LONGEST.as_secs();
            say(&mistake(&format!(
                "the expression has no result after {seconds} seconds, so it was stopped"
            )));
            // the other thread never ends
            std::process::exit(0);
        }
    }
    Ok(Answer::Fine)
}

/// Then the expression ends, and not another program of the user.
#[cfg(unix)]
fn limit_memory() {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let most = Some(4 << 30);
    // without the limit, there is still the one for the time
    let _ = setrlimit(
        Resource::As,
        Rlimit {
            current: most,
            maximum: most,
        },
    );
}

#[cfg(not(unix))]
fn limit_memory() {}

fn say(text: &str) {
    let mut output = std::io::stdout().lock();
    // nobody listens any more
    let _ = output.write_all(text.as_bytes()).and_then(|()| output.flush());
}

/// `None` at the end of the input.
fn next_line(input: &mut StdinLock) -> Option<String> {
    let mut line = String::new();
    let count = input.read_line(&mut line).ok()?;
    (count > 0).then_some(line)
}

fn work(input: &mut StdinLock, states: &Sender<State>) -> Option<()> {
    let request = Data::read(&next_line(input)?)?;
    states.send(State::Working).ok()?;
    let is_set = |name: &str| request.get(name) == Some(&Data::Boolean(true));
    if is_set("hides_values") {
        hide_values();
    }
    let environment = request.get("environment")?;
    let names: Vec<&str> = match environment {
        Data::Map(entries) => entries.iter().map(|(name, _)| name.as_str()).collect(),
        _ => Vec::new(),
    };
    let program = Program::read(request.get("expression")?.as_text()?, is_set("has_clock"), &names);
    states.send(State::Waiting).ok()?;
    let program = match program {
        Ok(program) => program,
        Err(mistake) => {
            let right = mistake.right.map_or("null".into(), |right| string(&right));
            let [message, place, tip] = [mistake.message, mistake.place, mistake.tip].map(|text| string(&text));
            say(&format!(
                "!{{\"message\": {message}, \"place\": {place}, \"tip\": {tip}, \"right\": {right}}}\n"
            ));
            return None;
        }
    };
    let right = program.shape.right.as_deref().map_or("null".into(), string);
    say(&format!(
        "+{{\"is_part\": {}, \"right\": {right}, \"keeps_rest\": {}}}\n",
        program.shape.is_part, program.shape.keeps_rest
    ));
    let environment = value(&environment.to_json())?;
    loop {
        let (file, data) = (next_line(input)?, next_line(input)?);
        states.send(State::Working).ok()?;
        let answer = results(&program, value(&data)?, environment.clone(), value(&file)?);
        states.send(State::Waiting).ok()?;
        say(&answer.unwrap_or_else(|message| mistake(&message)));
    }
}

fn value(json: &str) -> Option<Value> {
    read::parse_single(json.as_bytes()).ok().map(Value)
}

fn mistake(message: &str) -> String {
    format!("!{{\"message\": {}}}\n", string(message))
}

/// One line for each result, and a last one.
fn results(program: &Program, data: Value, environment: Value, file: Value) -> Result<String, String> {
    let mut lines = String::new();
    for (count, result) in program.run(data, environment, file).enumerate() {
        let result = match result.map_err(jaq_core::Exn::get_err) {
            Ok(result) => result,
            Err(Ok(problem)) => return Err(in_words(&problem.into_val())),
            Err(Err(_)) => return Err("the expression leaves something that it is not in, such as a break".into()),
        };
        if count >= MOST_RESULTS || lines.len() > LARGEST_RESULT {
            return Err(format!(
                "the expression gives more than {MOST_RESULTS} results or {} MiB, so it was stopped",
                LARGEST_RESULT >> 20
            ));
        }
        lines.push('=');
        write(&result.0, &mut lines, Depth::Left(DEEPEST)).map_err(|problem| match problem {
            NotWritten::TooDeep => format!("a result has more than {DEEPEST} levels"),
            NotWritten::NoNumber => "a number in a result is infinite or no number, which no file can hold".into(),
        })?;
        lines.push('\n');
    }
    lines.push_str(".\n");
    Ok(lines)
}

/// The messages of jaq itself say string and array.
fn in_words(problem: &Value) -> String {
    let Some(message) = problem.as_text() else {
        return match problem.0 {
            Val::Null => "the expression stops with error(null)".into(),
            _ => format!("the expression stops with {}", problem.to_json()),
        };
    };
    if message.starts_with("invalid path expression with input ") {
        return "the left side of a change has to be a path such as .a[0].b, and a calculated value or a function such as \
                first(...) is none"
            .into();
    }
    let used = message
        .strip_prefix("cannot use ")
        .and_then(|rest| rest.rsplit_once(" as "));
    match used {
        Some((what, "string")) => format!("this needs a text, and {what} is none"),
        Some((what, "number" | "integer")) => format!("this needs a number, and {what} is none"),
        Some((what, "array")) => format!("this needs a list, and {what} is none"),
        _ => message.to_string(),
    }
}

/// True for a mistake that `tonumber` repairs.
pub(super) fn needs_number(message: &str) -> bool {
    message.ends_with(TEXT_IS_NO_NUMBER)
}
