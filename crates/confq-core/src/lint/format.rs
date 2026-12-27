//! Output formats for findings.

use super::line_hash::line_hashes;
use super::{AnyRule, Finding, Rule};
use crate::gitlab::{self, Violation, line_key};
use crate::json;
use crate::lines::lines;
use crate::problem::{Problem, Result};
use crate::text::{excerpt, on_one_line, visible};
use std::fmt::Write as _;
use std::str::FromStr;

/// The findings of one file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Checked<AnyRule = Rule> {
    /// The file name, with `/` between folders.
    pub name: String,
    /// What was found in it.
    pub findings: Vec<Finding<AnyRule>>,
    /// What is probably a mistake in a template, for a note.
    pub likely: Option<Finding>,
    /// Values in a template that programs read differently, for notes.
    pub values: Vec<Finding>,
    /// More fields for each finding in JSON, such as `"path": "services.web"`. Can be empty.
    pub details: Vec<Vec<String>>,
}

/// An output format.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Format {
    /// One line per finding.
    #[default]
    Text,
    /// A list of objects.
    Json,
    /// Workflow commands that annotate a pull request on GitHub.
    GitHub,
    /// SARIF 2.1.0, for GitHub code scanning and editors.
    Sarif,
    /// The Code Quality report of GitLab.
    GitLab,
    /// The report of a test run, which most build servers show.
    JUnit,
}

impl Format {
    /// All formats.
    pub const ALL: [Format; 6] = [
        Format::Text,
        Format::Json,
        Format::GitHub,
        Format::GitLab,
        Format::Sarif,
        Format::JUnit,
    ];

    /// The name on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Format::Text => "text",
            Format::Json => "json",
            Format::GitHub => "github",
            Format::GitLab => "gitlab",
            Format::Sarif => "sarif",
            Format::JUnit => "junit",
        }
    }

    /// Adds what the format prints so that a finding is known again after lines were added above it. `text` is the one of the file.
    pub fn mark_lines<Rule>(self, text: &str, findings: &mut [Finding<Rule>]) {
        match self {
            _ if findings.is_empty() => {}
            Format::Text | Format::Json | Format::GitHub | Format::JUnit => {}
            Format::GitLab => {
                let lines: Vec<&str> = lines(text).collect();
                for finding in findings {
                    let line = lines.get(finding.place.line - 1);
                    finding.line_key = line_key(line.copied().unwrap_or_default());
                }
            }
            Format::Sarif => {
                let hashes = line_hashes(text);
                for finding in findings {
                    let hash = hashes.get(finding.place.line - 1);
                    finding.line_hash = hash.cloned().unwrap_or_default();
                }
            }
        }
    }

    /// Formats the findings of all files.
    pub fn write<Rule: AnyRule>(self, files: &[Checked<Rule>]) -> String {
        match self {
            Format::Text => for_each_finding(files, "", text_line),
            Format::GitHub => for_each_finding(files, "", github_line),
            Format::Json if files.iter().all(|file| file.findings.is_empty()) => "[]\n".into(),
            Format::Json => json_list(files),
            Format::GitLab => gitlab::report(&violations(files)),
            Format::Sarif => sarif(files),
            Format::JUnit => junit(files),
        }
    }
}

impl FromStr for Format {
    type Err = Problem;

    fn from_str(text: &str) -> Result<Format> {
        Format::ALL
            .into_iter()
            .find(|format| format.name() == text)
            .ok_or_else(|| {
                let message = format!(
                    "the format is text, json, github, gitlab, sarif or junit, not {}",
                    excerpt(text)
                );
                Problem::new("no-such-format", message, "")
            })
    }
}

fn for_each_finding<Rule>(files: &[Checked<Rule>], between: &str, write: fn(&str, &Finding<Rule>) -> String) -> String {
    let in_file = |file: &Checked<Rule>| {
        let lines = file.findings.iter().map(|finding| write(&file.name, finding));
        lines.collect::<Vec<_>>()
    };
    files.iter().flat_map(in_file).collect::<Vec<_>>().join(between)
}

fn text_line<Rule: AnyRule>(name: &str, finding: &Finding<Rule>) -> String {
    let (line, column) = (finding.place.line, finding.place.column);
    on_one_line(&visible(&format!("{name}:{line}:{column}: {}", sentences(finding)))).into_owned() + "\n"
}

/// What happens, what to do, and the rule.
fn sentences<Rule: AnyRule>(finding: &Finding<Rule>) -> String {
    format!("{} {} ({})", finding.message, finding.fix, finding.rule)
}

fn violations<Rule: AnyRule>(files: &[Checked<Rule>]) -> Vec<Violation> {
    let in_file = |file: &Checked<Rule>| {
        let violation = |finding: &Finding<Rule>| Violation {
            file: file.name.clone(),
            line: finding.place.line,
            line_key: finding.line_key,
            check: finding.rule.to_string(),
            is_error: finding.rule.is_error(),
            message: on_one_line(&visible(&sentences(finding))).into_owned(),
        };
        file.findings.iter().map(violation).collect::<Vec<_>>()
    };
    files.iter().flat_map(in_file).collect()
}

fn github_line<Rule: AnyRule>(name: &str, finding: &Finding<Rule>) -> String {
    let level = if finding.rule.is_error() { "error" } else { "warning" };
    github_command(level, name, finding, &format!("{} {}", finding.message, finding.fix)) + "\n"
}

fn github_command<Rule: AnyRule>(level: &str, name: &str, finding: &Finding<Rule>, message: &str) -> String {
    let in_text = |text: &str| {
        on_one_line(&visible(
            &text.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A"),
        ))
        .into_owned()
    };
    let in_property = |text: &str| in_text(text).replace(':', "%3A").replace(',', "%2C");
    format!(
        "::{level} file={},line={},col={},title={}::{}",
        in_property(name),
        finding.place.line,
        finding.place.column,
        finding.rule,
        in_text(message)
    )
}

/// The first notes about a template for standard error, where GitHub reads such lines too.
pub fn github_notices(file: &Checked, most: usize) -> Vec<String> {
    let notes = notes_about(file);
    notes
        .take(most)
        .map(|(note, text)| github_command("notice", &file.name, note, &text))
        .collect()
}

/// All notes about a template with their texts.
pub fn notes_about(file: &Checked) -> impl Iterator<Item = (&Finding, String)> {
    let likely = file.likely.iter().map(|likely| (likely, likely_text(likely)));
    likely.chain(file.values.iter().map(|value| (value, value_text(value))))
}

/// The message about what is probably a mistake in a template.
pub fn likely_text(likely: &Finding) -> String {
    format!(
        "probably a mistake: {}. {} This is a template, so only its result can tell for sure.",
        likely.message, likely.fix
    )
}

/// The message about a value in a template.
pub fn value_text(value: &Finding) -> String {
    format!("{}. {} ({})", value.message, value.fix, value.rule)
}

fn json_list<Rule: AnyRule>(files: &[Checked<Rule>]) -> String {
    let in_file = |file: &Checked<Rule>| {
        let findings = file.findings.iter().enumerate();
        let objects = findings.map(|(number, finding)| {
            let details = file.details.get(number).map(Vec::as_slice).unwrap_or_default();
            json_object(&file.name, finding, details)
        });
        objects.collect::<Vec<_>>()
    };
    let objects: Vec<String> = files.iter().flat_map(in_file).collect();
    format!("[\n{}\n]\n", objects.join(",\n"))
}

fn json_object<Rule: AnyRule>(name: &str, finding: &Finding<Rule>, details: &[String]) -> String {
    let mut fields = vec![
        format!("\"file\": {}", json::string(name)),
        format!("\"line\": {}", finding.place.line),
        format!("\"column\": {}", finding.place.column),
        format!("\"rule\": \"{}\"", finding.rule),
        format!("\"message\": {}", json::string(&finding.message)),
        format!("\"fix\": {}", json::string(&finding.fix)),
    ];
    fields.extend_from_slice(details);
    format!("  {{\n    {}\n  }}", fields.join(",\n    "))
}

/// Each file is a group of tests, and each finding a test that failed. A file without findings is one test that went well.
fn junit<Rule: AnyRule>(files: &[Checked<Rule>]) -> String {
    let in_file = |file: &Checked<Rule>| {
        let name = in_xml(&file.name);
        let failures = file.findings.len();
        let test = |finding: &Finding<Rule>| {
            let (rule, line) = (finding.rule, finding.place.line);
            let message = in_xml(&format!("{} {}", finding.message, finding.fix));
            let text = in_xml(text_line(&file.name, finding).trim_end());
            format!(
                "    <testcase name=\"{rule} on line {line}, column {}\" classname=\"{name}\" file=\"{name}\" line=\"{line}\">\n      \
                 <failure type=\"{rule}\" message=\"{message}\">{text}</failure>\n    </testcase>\n",
                finding.place.column
            )
        };
        let mut tests: Vec<String> = file.findings.iter().map(test).collect();
        if tests.is_empty() {
            tests.push(format!(
                "    <testcase name=\"no findings\" classname=\"{name}\" file=\"{name}\"/>\n"
            ));
        }
        format!(
            "  <testsuite name=\"{name}\" tests=\"{}\" failures=\"{failures}\" errors=\"0\">\n{}  </testsuite>\n",
            tests.len(),
            tests.concat()
        )
    };
    let failures: usize = files.iter().map(|file| file.findings.len()).sum();
    let tests: usize = files.iter().map(|file| file.findings.len().max(1)).sum();
    let suites: String = files.iter().map(in_file).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"confq\" tests=\"{tests}\" failures=\"{failures}\" \
         errors=\"0\">\n{suites}</testsuites>\n"
    )
}

/// XML has no form at all for some characters, not even as a number.
fn in_xml(text: &str) -> String {
    let mut written = String::with_capacity(text.len());
    for letter in on_one_line(&visible(text)).chars() {
        match letter {
            '&' => written.push_str("&amp;"),
            '<' => written.push_str("&lt;"),
            '>' => written.push_str("&gt;"),
            '"' => written.push_str("&quot;"),
            '\u{FFFE}' | '\u{FFFF}' => written.push(char::REPLACEMENT_CHARACTER),
            letter if letter.is_control() => written.push(char::REPLACEMENT_CHARACTER),
            letter => written.push(letter),
        }
    }
    written
}

fn sarif<Rule: AnyRule>(files: &[Checked<Rule>]) -> String {
    let rules = Rule::RULES.iter().copied().map(sarif_rule);
    let rules = rules.collect::<Vec<_>>().join(",\n");
    let results = for_each_finding(files, ",\n", sarif_result);
    let results = if results.is_empty() {
        "[]".to_string()
    } else {
        format!("[\n{results}\n      ]")
    };
    let category = Rule::CATEGORY.map(|id| format!("\"automationDetails\": {{\"id\": \"{id}\"}},\n      "));
    let category = category.unwrap_or_default();
    format!(
        r#"{{
  "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
  "version": "2.1.0",
  "runs": [
    {{
      "tool": {{
        "driver": {{
          "name": "confq",
          "semanticVersion": "{}",
          "informationUri": "https://github.com/mekkyz/confq",
          "rules": [
{rules}
          ]
        }}
      }},
      {category}"columnKind": "unicodeCodePoints",
      "results": {results}
    }}
  ]
}}
"#,
        env!("CARGO_PKG_VERSION")
    )
}

fn sarif_level<Rule: AnyRule>(rule: Rule) -> &'static str {
    if rule.is_error() { "error" } else { "warning" }
}

fn sarif_rule<Rule: AnyRule>(rule: Rule) -> String {
    format!(
        "            {{\"id\": \"{rule}\", \"shortDescription\": {{\"text\": {}}}, \"fullDescription\": {{\"text\": {}}}, \
         \"help\": {{\"text\": {}}}, \"defaultConfiguration\": {{\"level\": \"{}\"}}}}",
        json::string(&format!("{}.", rule.summary())),
        json::string(rule.explanation()),
        json::string(rule.explanation()),
        sarif_level(rule)
    )
}

fn sarif_result<Rule: AnyRule>(name: &str, finding: &Finding<Rule>) -> String {
    let rule = finding.rule;
    let index = Rule::RULES.iter().position(|one| *one == rule).unwrap_or_default();
    // brackets followed by parentheses would become a link
    let message = format!("{} {}", finding.message, finding.fix).replace("](", "] (");
    let (start, end) = (finding.place, finding.end);
    let fingerprint = match finding.line_hash.as_str() {
        "" => String::new(),
        hash => format!(
            ", \"partialFingerprints\": {{\"primaryLocationLineHash\": {}}}",
            json::string(hash)
        ),
    };
    format!(
        "        {{\"ruleId\": \"{rule}\", \"ruleIndex\": {index}, \"level\": \"{}\", \"message\": {{\"text\": {}}}, \
         \"locations\": [{{\"physicalLocation\": {{\"artifactLocation\": {{\"uri\": {}}}, \"region\": {{\"startLine\": {}, \
         \"startColumn\": {}, \"endLine\": {}, \"endColumn\": {}}}}}}}]{fingerprint}}}",
        sarif_level(rule),
        json::string(&message),
        json::string(&address(name)),
        start.line,
        start.column,
        end.line,
        end.column
    )
}

/// The file name as a relative or absolute URI.
fn address(name: &str) -> String {
    let mut address = String::new();
    let has_drive = name.get(1..3) == Some(":/") && name.starts_with(|letter: char| letter.is_ascii_alphabetic());
    let first_folder = name.split('/').next().unwrap_or_default();
    if name.starts_with('/') {
        address.push_str("file://");
    } else if has_drive {
        address.push_str("file:///");
    } else if first_folder.contains(':') || first_folder.is_empty() {
        // the text before a colon would be read as a protocol
        address.push_str("./");
    }
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:@!$&'()*+,;=".contains(&byte) {
            address.push(char::from(byte));
        } else {
            // writing to a String cannot fail
            let _ = write!(address, "%{byte:02X}");
        }
    }
    address
}
