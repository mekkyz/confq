# How confq is tested

What checks that a change of confq is right, which of these checks come from other people, and what is not checked.

A tool that changes your files needs more than examples that work. So most tests of confq do not compare with an output that we wrote down.
They ask somebody else: an official collection of tests, a parser from another project, or both.

## Before each change is written

This is no test but a part of the program. confq reads the new text again, and so does a second parser that other people wrote. If one of them
finds more than your change, nothing is written. [How confq keeps your file as it is](how-it-works.md#what-happens-before-a-file-is-written)
tells which parser it is for each format, and where there is only one.

## Official collections of tests

Other people wrote these for every program that reads the language. Each change of confq runs all of them on Linux, macOS and Windows:

| Collection | For | What confq does differently |
|---|---|---|
| [yaml-test-suite](https://github.com/yaml/yaml-test-suite) | YAML 1.2 | accepts 8 wrong files that common programs read too |
| [toml-test](https://github.com/toml-lang/toml-test) | TOML | reads 7 wrong files as YAML, because their content is YAML |
| [JSON-Schema-Test-Suite](https://github.com/json-schema-org/JSON-Schema-Test-Suite) | `validate --schema` | leaves out some rare parts, such as `$dynamicRef` and checks of `format` |
| [json-patch-tests](https://github.com/json-patch/json-patch-tests) | `confq patch` | nothing |

The exceptions stand by name in the [tests](https://github.com/mekkyz/confq/tree/main/crates/confq-core/tests), and a new one makes them fail.
We know no such collection for Terraform, `.env` and INI, so there is none for these.

## Random texts

Fuzzing makes a great many odd texts and keeps the ones that reach new places in the code. No text may make confq crash, and a change may
never touch something else. For YAML, the result is compared with [libyaml](https://github.com/yaml/libyaml), which PyYAML uses, and with
granit-parser. This runs each night for five minutes per target. A text that broke something once stays in the tests for good.

## Random changes, read by other parsers

This script makes everyday files with comments, blank lines and all kinds of quotes, changes them with the finished program, and lets other
parsers read the result:

| File | Read by |
|---|---|
| YAML | PyYAML with the rules of YAML 1.1 and 1.2, ruamel.yaml |
| JSON, TOML and INI | the readers in Python: `json`, `tomllib` and `configparser` |
| `.env` | python-dotenv, and bash with `. ./.env` |

It sets, adds, deletes and renames keys, and adds items to lists. The new values are the ones that go wrong easily, such as `no`, `1.10`,
`a: b`, `it's` and an empty text. Each result has to have the data of the same change made in Python. In YAML, `.env` and INI files,
the lines around the change have to be the same too.

<!-- not run: takes a minute and needs a release build -->
```sh
cargo build --release
python3.12 comparison/random_changes.py                              # about a minute, tens of thousands of changes
python3.12 comparison/random_changes.py --seconds 3600 --seed 7      # an hour with other files
```

It needs Linux on x86_64 and Python 3.12. Each night it runs for a quarter of an hour, with other files each time.

## Real files

[The comparison](comparison.md) changes files of well-known projects with confq and with other tools, and judges all of them in the same way.
Its script and the list of files are in the project, so you can run it again.

## These pages

Every command in a `console` block of these pages runs in a test, and its output has to be the one on the page. The
[recipes for yq](yq-recipes.md) run with yq too, and both programs have to reach the same data.

## What these tests do not show

- That the value you wrote is the one that you wanted. `confq set --dry-run` shows it first.
- That your program accepts the file. [`confq validate`](commands/confq-validate.md) knows some of them.
- That there is no mistake left. If you find one, [tell us](https://github.com/mekkyz/confq/issues). The text that broke becomes a test
  before the repair.

---

Next: [how confq works inside](inside.md)
