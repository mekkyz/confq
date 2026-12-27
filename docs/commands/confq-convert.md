# confq convert

Write a file in another language, with the same data.

```text
confq convert FILE --to yaml|json|toml [OPTIONS]
```

`FILE` can be YAML, JSON, TOML, `.env`, INI or `.properties`, and it stays as it is. The new text goes to standard output, or with `-o` to a file that is not there yet. It is read again, and its data has to be the one of `FILE`.

Numbers keep their digits, also `1.10` and very long ones. In YAML, a text such as no or 22:22 gets quotes, because programs with YAML `1.1` read something else. Every value of `.env`, INI and `.properties` is a text.

Comments stay where the new language has a place for them. A note names all that is lost: comments, anchors, tags, dates in JSON, and a null in TOML, whose key is left out. With `--strict`, confq stops then and writes nothing.

A file with several documents, a template and HCL cannot be converted.

## Examples

<!-- file: settings.yml -->
```yaml
# the shop
name: shop
server:
  port: 8080       # the same as in the image
  version: 1.10
  country: "no"
  started: 2024-01-01
```

```console
$ confq convert settings.yml --to toml
# the shop
name = "shop"

[server]
port = 8080 # the same as in the image
version = 1.10
country = "no"
started = 2024-01-01
$ confq convert settings.yml --to json
note: settings.yml: lost: the type of the date server.started (line 7), which is a text now
note: settings.yml: lost: 2 comments, because JSON has none
{
  "name": "shop",
  "server": {
    "port": 8080,
    "version": 1.10,
    "country": "no",
    "started": "2024-01-01"
  }
}
$ confq convert settings.yml --to json --strict
error: settings.yml: JSON cannot hold all of it, so nothing is written

  tip: lost: the type of the date server.started (line 7), which is a text now
  tip: lost: 2 comments, because JSON has none
```

<!-- file: config.json -->
```json
{"on": "yes", "time": "22:22", "hosts": [{"name": "a"}]}
```

```console
$ confq convert config.json --to yaml
"on": "yes"
time: "22:22"
hosts:
  - name: a
$ confq convert config.json --to yaml -o config.yml
created config.yml
$ confq convert config.json --to yaml -o config.yml
error: config.yml is there already, and confq convert overwrites nothing

  tip: choose another name, or delete it first
```

<!-- file: Cargo.toml -->
```toml
[package]
name = "shop"
```

<!-- file: app.ini -->
```ini
[server]
port = 8080
```

```console
$ confq convert Cargo.toml --to json -o Cargo.json
created Cargo.json
$ confq convert app.ini --to yaml
server:
  port: "8080"
```

<!-- not run: writes with the shell -->
```sh
confq convert settings.yml --to toml --strict > settings.toml
```

What you print from a `.env` file has [all of its values](../env.md#what-is-never-shown) in it, also the passwords.

- A map in TOML has its single values first, because all lines below a header belong to it. So the order of keys can change.
- A number that is larger than 64 bits stops for TOML, and so does a null in a list. JSON has no infinite number.
- YAML in the output is read in the same way by programs with YAML 1.1 and 1.2.


## Flags

### `--to`

`--to <LANGUAGE>`

The new language: yaml, json or toml.

### `--output`

`-o`, `--output <NEW-FILE>`

The file to write, which may not be there yet.

### `--strict`

Stop if something would be lost.

### `--language`

`--language <NAME>`

What standard input is, such as toml or env.
