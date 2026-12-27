//! The documents that an expression of `query` and `update` is for.

use super::many::is_several;
use crate::command_line::Call;
use crate::expression::{Data, Expression, with_tip};
use crate::failure::{Failure, Result};
use crate::input::{Source, shown_name};
use crate::places::{Choice, document_names};
use crate::spelling::Spelling;
use clap::{Arg, ArgAction, Command};
use confq_core::program::PROGRAM;
use confq_core::{Address, JsonWriter, NodeId, Path, Tree};

pub(super) fn arguments(command: Command) -> Command {
    let expression = Arg::new("expression")
        .value_name("EXPR")
        .help("The expression, in ' so that the shell leaves it alone");
    let variable = Arg::new("env")
        .long("env")
        .value_name("NAME")
        .action(ArgAction::Append)
        .help("A variable that EXPR reads as $ENV.NAME");
    command.arg(super::yaml_files()).arg(expression).arg(variable)
}

/// The file and the expression.
pub(super) fn words(call: &Call) -> Result<(String, String)> {
    let word = call.needed("file", "FILE")?;
    let Some(expression) = call.value("expression") else {
        let failure = Failure::wrong_use("EXPR is missing");
        return Err(if call.hides_values() || exists(&word) {
            failure
        } else {
            failure.tip(format!("the file comes first: {PROGRAM} {} FILE '.name'", call.name()))
        });
    };
    if !exists(&word) && std::path::Path::new(&expression).exists() {
        // jq and yq have them in this order
        let right = call.corrected_from_the_end(&[(&word, &expression), (&expression, &word)]);
        return Err(
            Failure::wrong_use("the file comes first, and then the expression").tip(format!("did you mean {right}"))
        );
    }
    Ok((word, expression))
}

fn exists(word: &str) -> bool {
    is_several(word) || word == "-" || std::path::Path::new(word).exists()
}

pub(super) struct Documents<'call> {
    call: &'call Call,
    word: &'call str,
    pub(super) choice: Choice,
    conditions: Vec<Spelling>,
    pub(super) is_folder: bool,
    /// How many documents there are, and how many of them are meant.
    pub(super) looked_at: usize,
    pub(super) meant: usize,
}

impl<'call> Documents<'call> {
    pub(super) fn new(call: &'call Call, word: &'call str, choice: Choice) -> Result<Documents<'call>> {
        let (whole, is_folder) = (Address::default(), is_several(word));
        if is_folder && choice.has_document() {
            return Err(choice.no_document_of_several(call));
        }
        choice.conditions().check(&[&whole])?;
        let conditions = choice.conditions().iter();
        Ok(Documents {
            call,
            word,
            conditions: conditions
                .map(|condition| Spelling::of_condition(condition, &whole))
                .collect(),
            choice,
            is_folder,
            looked_at: 0,
            meant: 0,
        })
    }

    /// The documents of one file. A file without any is one with nothing in it.
    pub(super) fn of(&mut self, source: &Source, tree: &Tree) -> Result<Vec<usize>> {
        let in_file = |problem| Failure::from(problem).in_file(source.shown_name());
        if tree.is_template() {
            let message = "this is a template, and only the program that fills it knows its data";
            return Err(Failure::new(message).in_file(source.shown_name()));
        }
        self.conditions.iter_mut().for_each(|condition| condition.look(tree));
        if !self.is_folder {
            self.check()?;
        }
        let numbers = match self.choice.document() {
            Some(name) => vec![tree.choose_document(&Path::default(), Some(name)).map_err(in_file)?],
            None if self.choice.has_conditions() => {
                let conditions = self.choice.conditions();
                let fitting = conditions.documents(tree, &Address::default(), crate::conditions::Fit::Yes);
                fitting.map_err(in_file)?
            }
            None => (0..tree.documents().len().max(1)).collect(),
        };
        self.looked_at += tree.documents().len().max(1);
        self.meant += numbers.len();
        Ok(numbers)
    }

    /// Stops if a key of a condition is most likely a mistake.
    pub(super) fn check(&self) -> Result<()> {
        let words: Vec<_> = self.conditions.iter().map(Spelling::word).collect();
        let mut mistakes = self.conditions.iter();
        let mistake = mistakes.find_map(|spelling| spelling.mistake(self.call, &words, &[&Address::default()]));
        match mistake {
            Some(mistake) => Err(mistake.in_file(shown_name(self.word))),
            None => Ok(()),
        }
    }

    /// The command with a condition that fits, if a value or a key is only a little wrong.
    pub(super) fn similar(&self) -> String {
        let words: Vec<_> = self.conditions.iter().map(Spelling::word).collect();
        let mut conditions = self.conditions.iter();
        let similar = conditions.find_map(|one| {
            one.close_where(self.call, &words)
                .or_else(|| one.meant_value(self.call))
        });
        similar.unwrap_or_default()
    }
}

/// `document 2: ` in a file with several.
pub(super) fn in_document(failure: Failure, tree: &Tree, document: usize) -> Failure {
    let names = document_names(tree);
    match names.get(document).filter(|_| names.len() > 1) {
        Some(name) => failure.in_file(&format!("document {name}")),
        None => failure,
    }
}

/// The data of one document as JSON on one line.
pub(super) fn json_of(tree: &Tree, document: usize) -> confq_core::Result<String> {
    match tree.documents().get(document).and_then(|document| document.root) {
        Some(root) => JsonWriter::new(tree).write(root, &Path::default()),
        None => Ok("null".into()),
    }
}

/// The tag of a value such as `!Ref`, which only the program that reads the file understands.
pub(super) fn own_tag(tree: &Tree, value: NodeId) -> Option<String> {
    let tag = tree.explicit_tag(value);
    tag.filter(|tag| tag != "!" && !tag.starts_with("tag:yaml.org,2002:"))
}

/// The data behind each of these tags, without the values that are everywhere, such as null.
pub(super) fn tagged_data(tree: &Tree, document: usize) -> Vec<(Data, String)> {
    let root = tree.documents().get(document).and_then(|document| document.root);
    let all = root
        .into_iter()
        .flat_map(|root| [root].into_iter().chain(tree.below(root)));
    let mut writer = JsonWriter::new(tree);
    let tagged = all.filter_map(|value| {
        let tag = own_tag(tree, value)?;
        Some((Data::read(&writer.write(value, &Path::default()).ok()?)?, tag))
    });
    let is_common = |data: &Data| matches!(data, Data::Null | Data::Boolean(_)) || *data == Data::Text(String::new());
    tagged.filter(|(data, _)| !is_common(data)).collect()
}

/// Runs the expression for one document of a file.
pub(super) fn results(
    expression: &mut Expression,
    source: &Source,
    tree: &Tree,
    (document, json): (usize, &str),
) -> Result<Vec<String>> {
    let results = expression.run(source.shown_name(), json);
    results.map_err(|failure| {
        let failure = with_tip(failure, tree.is_settings());
        in_document(failure, tree, document).in_file(source.shown_name())
    })
}
