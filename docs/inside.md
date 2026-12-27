# How confq works inside

Read this before you repair something in confq or add a feature. It shows the way of one change through the code and where to start.

How to build and test, and the rules for a change, are in
[CONTRIBUTING.md](https://github.com/mekkyz/confq/blob/main/CONTRIBUTING.md).

## Two crates

| Crate | What it does | What it never does |
|---|---|---|
| `confq-core` | reads a text, plans a change, proves it | open a file, print, or connect to anything |
| `confq` | the commands, files, git, the terminal | change YAML by itself |

So the same library also runs in the [playground](https://confq.dev/playground/), and it can be used
[in other Rust programs](https://docs.rs/confq-core).

## The way of one change

This is what `confq set compose.yml services.web.image nginx:1.29` does:

| Step | Where |
|---|---|
| Read the flags, find the command | `confq/src/command_line`, `confq/src/commands/set.rs` |
| Parse the text into a tree. Each node knows its place in the text | `confq-core/src/parser`, `tree.rs` |
| Find the value by its path | `path.rs`, `find.rs` |
| Choose the characters that go and the ones that come | `editor`, `put.rs`, `write.rs` |
| Work out the data that the new text must have | `expected.rs` |
| Parse the new text and compare it, with a second parser too | `proof.rs`, `second_opinion.rs` |
| Write the file, or none of them | `confq/src/writing.rs`, `confq/src/files` |

There is no step that writes a tree as YAML. That is on purpose: what is not touched cannot get lost.

A changed text can only leave the library with a `Proof`, and only a comparison that went well creates one. If a command says "this is a
mistake in confq", the proof has stopped something. Nothing was written then, but the step before it needs a repair.

## New data for a whole map or list

`Editor::assign` in `confq-core/src/assign` takes data in JSON or YAML for a place and writes only the differences. `set` with a map or a
list, `replace` and `add` in a patch, `confq mcp` and the modules for Python and JavaScript all go through it, and it works in every
language. Whoever has data and wants it in a file, such as a merge or a calculation, starts here too.

| Step | Where |
|---|---|
| Give equal data the same number, so that two values are compared at once however large they are | `meaning.rs` |
| Find the items of an old list again in the new one, by their data, a name or their place | `pairs.rs` |
| List what is another value, new, gone or at another place | `difference.rs` |
| Write a new value like the entries beside it: lines or brackets, and which quotes | `form.rs` |
| Make all changes at once with one proof. If that fails, find the one that needs a step of its own | `steps.rs` |
| Compare the new text with the data again, until nothing is different | `mod.rs` |

- A change that cannot be proven alone makes the smallest map or list around it a new one, as if somebody had replaced it as a whole.
- `ReadAs` says how much the form of the new data counts. `Data` is for programs: `1.1` leaves a `1.10` alone. `Yaml` is for people who
  type `1.10` and mean it.
- `confq edit` does not go through it. It compares lines, because there every character that somebody typed counts.
- TOML, HCL, `.env` and INI have their own code for the same steps, in `toml/replace.rs`, `toml/hcl_replace.rs` and `assign/editor.rs`.
- Many places at once are fast: `Editor::assign_each`, `Editor::set_each_in_documents` and `Editor::patch` prove the whole text once
  for thousands of them. One call for each place reads the whole text each time.

## Other parts

| What | Where |
|---|---|
| Split and put back | `split.rs`, `cut`, `put_back`, `merge.rs` |
| The same with `.json` parts | `cut/json.rs`, `put_back/json.rs` |
| Which comments and blank lines belong to an entry | `entries.rs` |
| Which comments a script sees at a value, and what of them could be a password | `own_comments.rs`, `comment_words.rs` |
| How programs read a word such as `no` or `3.10` | `reader.rs`, one table for lint, `why`, quotes and the proof |
| Traps, and repairs for broken files | `lint`, `repair` |
| TOML: a reader and an editor of its own, for the same tree and paths | `toml` |
| HCL, the language of Terraform: a reader for the same tree, and what is new when a name or a block is added | `hcl.rs`, `hcl_add.rs` and `hcl_replace.rs` in `toml` |
| `.env` and INI: what the usual programs agree on | `settings` |
| Many operations of a patch at once | `patch_group.rs` |
| JSON with comments: they become blanks for both parsers, and which files are JSON | `parser/json.rs` |
| The expressions of `query` and `update`: read, evaluated in a second run of the program, and their values | `confq/src/expression` |
| What is different after an expression, and how it is written | `differences.rs` and `write_data.rs` in `confq/src/commands` |
| Templates of Helm and Jinja | `template.rs`, `parser/template.rs`, `parser/ways.rs`, and `likely.rs` and `values.rs` in `lint` |
| Where the YAML at the top of a Markdown file ends | `markdown.rs`. `read_one` and `read_one_of_many` in `confq/src/input.rs` take only this part |
| The interactive view | `confq/src/view` |
| The server for editors | `confq/src/server` |
| The history of a value | `confq/src/history` |
| Merge two versions of a file, and prove it with other code | `three_way`, `witness`, `confq/src/merging` |
| The modules for Python and JavaScript | `packaging/python` and `packaging/npm`, and `confq/src/commands/library.rs` for their questions to the program |

## Where to add something

- **A command:** a file in `confq/src/commands` and its line in `commands/mod.rs`. Its page in `docs/commands` is made from the help.
- **A lint rule:** `Rule` in `lint/mod.rs`, a case in `confq-core/tests/lint.rs`, and its part in [the page about lint](lint.md).
- **A message:** all messages about broken YAML files are in `confq-core/tests/mistakes.txt`, so a changed word shows up there. The ones of
  `lint` about templates are in `confq-core/tests/lint.rs`.
- **A page:** a Markdown file in `docs` and a line in [the overview](README.md).

## How the promise is tested

[How confq is tested](testing.md) is the short version for everybody. This is where each test is:

- `confq-core/tests/promises.rs` changes difficult texts. It works out the expected data itself and does not ask the library.
- `confq-core/tests/held/assigned.rs` gives random data to random files. The file has to have the new data then, every entry that is the
  same has to keep its bytes and its comment, and the same data again may change nothing.
- The folders `tests/found` in `confq-core` and `confq` have every text that once broke something. A new one belongs there first, and then
  comes the repair.
- Random tests change everyday YAML, JSON with comments and pages of Markdown. They compare the text around the change, and a second
  parser reads the result. They use the same files in every run, and `CONFQ_SEED=1 cargo test` takes others.
- `official_suite.rs`, `toml_suite.rs`, `schema_suite.rs` and `json_patch_suite.rs` in `confq-core/tests` run the tests that other people wrote
  for every program that reads YAML, TOML, JSON Schema and JSON Patch. On your computer, they only run if a variable names the folder with
  these tests, as in `TOML_TESTS=~/toml-test cargo test`. [test.yml](../.github/workflows/test.yml) brings all four.
- `confq/tests/documentation.rs` runs the commands of these pages and compares the output.
- `comparison/random_changes.py` changes random files with the finished program and lets PyYAML, ruamel.yaml, `tomllib`, bash and others read
  them. It takes a minute.
- The fuzz tests in `confq-core/fuzz` and `confq/fuzz` make their own texts and also compare with libyaml. Each night,
  [random-tests.yml](../.github/workflows/random-tests.yml) runs all of them for about 20 minutes, and the random tests above with other
  files. On your computer, they need [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz):

<!-- not run: needs cargo-fuzz and takes minutes -->
```sh
crates/fuzz.sh 60                                                         # all of them, a minute for each
cargo fuzz run --sanitizer none --fuzz-dir crates/confq-core/fuzz set     # one, until it is stopped
```

Not sure where something belongs? [Ask](https://github.com/mekkyz/confq/discussions) before you write much code.
