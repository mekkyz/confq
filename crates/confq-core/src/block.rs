//! A part of a file that is in another language: TOML or JSON at the top of a Markdown file, and the `# /// script` block of a
//! Python file (PEP 723). The YAML between two lines of `---` is in [`crate::markdown`].

use crate::language::Language;
use crate::lines::{first_break, lines, slice, text_start, without_break};
use crate::names::{is_markdown_name, is_python_name};
use crate::parser::Json;
use crate::tree::Kind;

/// What a file has in it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Found {
    /// The part that is read.
    Block(Block),
    /// The line or the bracket that ends it is missing.
    NoEnd(&'static str),
    /// There are two blocks, and only one is allowed.
    Several,
    /// Nothing of this kind.
    Nothing,
}

/// The part of a file in another language.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Block {
    /// What is read. In front of it are as many empty lines as the file has there, so the numbers of the lines are right.
    pub text: String,
    /// The language of the text.
    pub language: Language,
    form: Form,
    /// The place in the file, without the lines that mark it.
    start: usize,
    end: usize,
    /// The empty lines at the start of the text.
    above: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Form {
    /// Between two lines of `+++`.
    Toml,
    /// From the first `{` to its `}`.
    Json,
    /// Behind a `#` on each line.
    Script,
}

/// Looks for a block, which only Markdown and Python files can have.
pub fn find_block(name: &str, text: &str) -> Found {
    if is_python_name(name) {
        return find_script(text);
    }
    if !is_markdown_name(name) {
        return Found::Nothing;
    }
    let start = text_start(text);
    let whole = slice(text, start, text.len());
    let first = lines(whole).next().unwrap_or_default();
    if first.trim_end() == "+++" {
        return find_toml(text, start + first.len());
    }
    let inside = whole.strip_prefix('{').map(str::trim_start);
    if inside.is_some_and(|inside| inside.starts_with('"')) {
        return find_json(text, start);
    }
    Found::Nothing
}

fn find_toml(text: &str, start: usize) -> Found {
    let mut end = start;
    for line in lines(slice(text, start, text.len())) {
        if line.trim_end() == "+++" {
            let inside = slice(text, start, end);
            return Found::Block(Block {
                text: format!("{}{inside}", first_break(text)),
                language: Language::Toml,
                form: Form::Toml,
                start,
                end,
                above: first_break(text).len(),
            });
        }
        end += line.len();
    }
    Found::NoEnd("the TOML at the top has no end, a second line +++ is missing")
}

fn find_json(text: &str, start: usize) -> Found {
    const NO_END: Found = Found::NoEnd("the JSON at the top has no end, a } is missing or something follows behind it");
    let (mut depth, mut is_text, mut is_escaped) = (0_usize, false, false);
    for (at, letter) in slice(text, start, text.len()).char_indices() {
        match letter {
            _ if is_escaped => is_escaped = false,
            '\\' if is_text => is_escaped = true,
            '"' => is_text = !is_text,
            '{' | '[' if !is_text => depth += 1,
            '}' | ']' if !is_text => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 {
            let end = start + at + 1;
            let behind = lines(slice(text, end, text.len())).next().unwrap_or_default();
            if !behind.trim().is_empty() {
                return NO_END;
            }
            return Found::Block(Block {
                text: slice(text, start, end).to_string(),
                language: Language::Yaml(Json::Expected),
                form: Form::Json,
                start,
                end,
                above: 0,
            });
        }
    }
    NO_END
}

/// The words of a line without its `#`, as the reference of PEP 723 reads it.
fn in_comment(line: &str) -> Option<&str> {
    let line = without_break(line).strip_prefix('#')?;
    if line.is_empty() {
        Some(line)
    } else {
        line.strip_prefix(' ')
    }
}

fn find_script(text: &str) -> Found {
    let mut at = text_start(text);
    let rows: Vec<(usize, &str)> = lines(slice(text, at, text.len()))
        .map(|line| {
            let start = at;
            at += line.len();
            (start, line)
        })
        .collect();
    let mut found = Found::Nothing;
    let mut number = 0;
    while let Some((_, line)) = rows.get(number) {
        number += 1;
        let Some(kind) = in_comment(line).and_then(|line| line.strip_prefix("/// ")) else {
            continue;
        };
        if kind.is_empty() || !kind.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
            continue;
        }
        let inside = rows.iter().skip(number);
        let inside: Vec<_> = inside.take_while(|(_, line)| in_comment(line).is_some()).collect();
        // the last one counts, because the text can have such a line too
        let Some(count) = inside.iter().rposition(|(_, line)| in_comment(line) == Some("///")) else {
            if kind == "script" && found == Found::Nothing {
                found = Found::NoEnd("the block # /// script has no end, a line # /// is missing");
            }
            continue;
        };
        if kind == "script" {
            if matches!(found, Found::Block(_)) {
                return Found::Several;
            }
            let start = inside.first().map_or(0, |(start, _)| *start);
            let end = inside.get(count).map_or(start, |(start, _)| *start);
            let newline = first_break(text);
            let above = newline.repeat(number);
            let content = inside.iter().take(count).map(|(_, line)| {
                let words = in_comment(line).unwrap_or_default();
                format!("{words}{}", slice(line, without_break(line).len(), line.len()))
            });
            found = Found::Block(Block {
                text: above.clone() + &content.collect::<String>(),
                language: Language::Toml,
                form: Form::Script,
                start,
                end,
                above: above.len(),
            });
        }
        number += count + 1;
    }
    found
}

impl Block {
    /// How many letters stand in front of the text on each line of the file.
    pub fn margin(&self) -> usize {
        if self.form == Form::Script { 2 } else { 0 }
    }

    /// Where the block is, for a message.
    pub fn words(&self) -> &'static str {
        match self.form {
            Form::Toml => "the TOML at the top",
            Form::Json => "the JSON at the top",
            Form::Script => "the block # /// script",
        }
    }

    /// The rest of the file, which is not read.
    pub fn around<'text>(&self, whole: &'text str) -> (&'text str, &'text str) {
        (slice(whole, 0, self.start), slice(whole, self.end, whole.len()))
    }

    /// The whole file with a new text in this block. `None` if the block would start or end at another place then.
    pub fn put_back(&self, whole: &str, new: &str) -> Option<String> {
        let above = slice(&self.text, 0, self.above);
        // an editor takes empty lines at the start of a file away
        let new = new
            .strip_prefix(above)
            .unwrap_or_else(|| new.trim_start_matches(['\n', '\r']));
        let mut new = new.to_string();
        if self.form != Form::Json && !new.is_empty() && !new.ends_with(['\n', '\r']) {
            new.push_str(first_break(whole));
        }
        let (before, after) = self.around(whole);
        let written = match self.form {
            Form::Script => with_marks(slice(whole, self.start, self.end), &new),
            Form::Toml | Form::Json => new.clone(),
        };
        let written = format!("{before}{written}{after}");
        let name = if self.form == Form::Script { "a.py" } else { "a.md" };
        match find_block(name, &written) {
            Found::Block(block)
                if block.text == format!("{above}{new}") && block.around(&written) == (before, after) =>
            {
                Some(written)
            }
            _ => None,
        }
    }

    /// True if the text is a map, so it can hold keys.
    pub fn is_map(&self) -> bool {
        let tree = self.language.parse(&self.text);
        tree.first_root().is_some_and(|root| tree.node(root).kind == Kind::Map)
    }
}

/// Puts a `#` in front of each line. The lines that were there keep the form that they had.
fn with_marks(old: &str, new: &str) -> String {
    let mark = |line: &str| match without_break(line) {
        "" => format!("#{line}"),
        _ => format!("# {line}"),
    };
    let (old, new): (Vec<&str>, Vec<&str>) = (lines(old).collect(), lines(new).collect());
    let is_same = |(old, new): &(&&str, &&str)| {
        in_comment(old) == Some(without_break(new)) && old.ends_with(slice(new, without_break(new).len(), new.len()))
    };
    let start = old.iter().zip(&new).take_while(is_same).count();
    let most = old.len().min(new.len()) - start;
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(most)
        .take_while(is_same)
        .count();
    // an empty line is # or # with a blank behind it
    let between = |lines: &[&str]| lines.len() - end;
    let empty = |line: &&&str| in_comment(line) == Some("");
    let mut empty_lines = old.iter().take(between(&old)).skip(start).filter(empty);
    let changed = new
        .iter()
        .take(between(&new))
        .skip(start)
        .map(|line| match without_break(line) {
            "" => empty_lines
                .next()
                .map_or_else(|| mark(line), |line| (*line).to_string()),
            _ => mark(line),
        });
    let kept = |part: &[&str]| part.concat();
    let first = old.get(..start).map(kept).unwrap_or_default();
    let last = old.get(between(&old)..).map(kept).unwrap_or_default();
    first + &changed.collect::<String>() + &last
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str, text: &str) -> Block {
        match find_block(name, text) {
            Found::Block(block) => block,
            other => panic!("{text:?}: {other:?}"),
        }
    }

    #[test]
    fn a_block_has_the_lines_of_the_file() {
        for (name, text, expected) in [
            ("a.md", "+++\na = 1\n+++\n# Hi\n", "\na = 1\n"),
            ("a.md", "\u{FEFF}+++ \r\na = 1\r\n+++\r\n", "\r\na = 1\r\n"),
            ("a.md", "+++\n+++", "\n"),
            ("a.md", "{\n  \"a\": \"}\\\"\"\n}\n\n# Hi\n", "{\n  \"a\": \"}\\\"\"\n}"),
            (
                "a.py",
                "#!/usr/bin/env python\n# /// script\n# a = 1\n#\n# \n#  b = 2\n# ///\nx\n",
                "\n\na = 1\n\n\n b = 2\n",
            ),
            // the last end counts, as in the reference
            (
                "a.py",
                "# /// script\n# a = '''\n# ///\n# '''\n# ///\n",
                "\na = '''\n///\n'''\n",
            ),
            (
                "a.py",
                "# /// other\n# x\n# ///\n\n# /// script\n# a = 1\n# ///\n",
                "\n\n\n\n\na = 1\n",
            ),
        ] {
            assert_eq!(block(name, text).text, expected, "{text:?}");
        }
    }

    #[test]
    fn a_file_without_a_whole_block_is_not_read() {
        for (name, text) in [
            ("a.md", ""),
            ("a.md", "---\na: 1\n---\n"),
            ("a.md", " +++\n+++\n"),
            ("a.md", "{/* a comment */}\n"),
            ("a.md", "{{< x >}}\n"),
            ("a.py", "x = '# /// script'\n"),
            ("a.py", "#/// script\n# ///\n"),
            ("a.yml", "+++\n+++\n"),
        ] {
            assert_eq!(find_block(name, text), Found::Nothing, "{text:?}");
        }
        for (name, text) in [
            ("a.md", "+++\na = 1\n"),
            ("a.md", "{\"a\": 1\n"),
            ("a.md", "{\"a\": 1} text\n"),
            ("a.py", "# /// script\n# a = 1\n\n# ///\n"),
        ] {
            assert!(matches!(find_block(name, text), Found::NoEnd(_)), "{text:?}");
        }
        let twice = "# /// script\n# ///\n\n# /// script\n# ///\n";
        assert_eq!(find_block("a.py", twice), Found::Several);
    }

    #[test]
    fn only_the_changed_lines_are_different() {
        let python = "# /// script\r\n# a = 1\r\n# \r\n#\r\n# b = [\r\n#   'x',\r\n# ]\r\n# ///\r\nx = 1\r\n";
        let own = block("a.py", python);
        for (from, to, old, new) in [
            ("", "", "", ""),
            ("a = 1", "a = 2", "# a = 1", "# a = 2"),
            (
                "  'x',\r\n",
                "  'x',\r\n  'y',\r\n",
                "#   'x',\r\n",
                "#   'x',\r\n#   'y',\r\n",
            ),
            (
                "a = 1",
                "a = 1\r\n\r\nc = 1",
                "a = 1\r\n# \r\n",
                "a = 1\r\n# \r\n# c = 1\r\n#\r\n",
            ),
        ] {
            let after = own.put_back(python, &own.text.replacen(from, to, 1)).unwrap();
            assert_eq!(after, python.replacen(old, new, 1), "{to:?}");
        }
        let page = "+++\na = 1\n+++\n+++\n";
        let own = block("a.md", page);
        assert_eq!(own.put_back(page, "\na = 2").as_deref(), Some("+++\na = 2\n+++\n+++\n"));
        assert_eq!(own.put_back(page, "a = 2\n").as_deref(), Some("+++\na = 2\n+++\n+++\n"));
        assert_eq!(own.put_back(page, "\na = '''\n+++\n'''\n"), None);
        let script = "# /// script\n# a = 1\n# ///\n";
        assert_eq!(
            block("a.py", script).put_back(script, "\na = 1\rb = 2\n"),
            Some("# /// script\n# a = 1\r# b = 2\n# ///\n".into())
        );
    }
}
