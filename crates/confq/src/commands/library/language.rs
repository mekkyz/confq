//! The language of the script that asks.

use super::request::parse_json;
use confq_core::ReadAs;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Language {
    Python,
    JavaScript,
}

impl Language {
    pub(super) fn read(name: &str) -> Option<Language> {
        match name {
            "python" => Some(Language::Python),
            "javascript" => Some(Language::JavaScript),
            _ => None,
        }
    }

    /// How a new value in JSON is read. The keys of a dict have an order, but an object in JavaScript puts keys such as `80` first.
    pub(super) fn reads(self, json: &str) -> ReadAs {
        let tree = parse_json(json);
        let maps = tree.documents().first().and_then(|document| document.root);
        let keys = maps
            .into_iter()
            .flat_map(|root| tree.below(root))
            .flat_map(|map| tree.entries(map));
        let is_number = |key| tree.value(key).parse::<u32>().is_ok();
        if self == Language::JavaScript && keys.into_iter().any(|(key, _)| is_number(key)) {
            ReadAs::Data
        } else {
            ReadAs::OrderedData
        }
    }

    /// An argument as its user writes it.
    pub(super) fn argument(self, name: &str, value: &str) -> String {
        match self {
            Language::Python => format!("{name}={value}"),
            Language::JavaScript => format!("{{ {name}: {value} }}"),
        }
    }

    pub(super) fn true_or_false(self) -> &'static str {
        match self {
            Language::Python => "True or False",
            Language::JavaScript => "true or false",
        }
    }

    /// Allows a value of another type.
    pub(super) fn change_type(self) -> String {
        self.switch(match self {
            Language::Python => "change_type",
            Language::JavaScript => "changeType",
        })
    }

    pub(super) fn switch(self, name: &str) -> String {
        let on = match self {
            Language::Python => "True",
            Language::JavaScript => "true",
        };
        self.argument(name, on)
    }
}
