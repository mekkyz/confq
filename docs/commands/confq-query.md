# confq query

Ask with an expression that has the syntax of jq, and change nothing.

```text
confq query FILE EXPR [OPTIONS]
```

`EXPR` is written as for jq: `.services.web.image` is a value, `.services[]` is every entry, `|` passes on what is found, and select, map, `sort_by`, test, length and many others work with it. All formats can be asked, not only JSON.

Each result is one line. A text is printed without its quotes, a map or a list as JSON. If there is only one result, a text can have several lines. With `--format` json, each result is a JSON value, texts have their quotes, and there is nothing around it.

A file with several documents (`---`) is asked document by document, and so is each file of a folder or of a pattern in quotes. `--document`, `--where` and `--without` choose documents. In `.env` and INI files, every value is a text, so calculating needs tonumber.

If nothing is found, nothing is printed, a note says so, and the exit code is 0. It is 2 for a mistake in `EXPR`, for a file that cannot be read, and for an expression without an end, which stops after 10 seconds. Tags such as !Ref are not in the data. `$ENV` knows only variables that `--env` names.

## Examples

<!-- file: compose.yml -->
```yaml
services:
  web:
    image: nginx:1.27   # the page
    ports: ["80:80"]
  db:
    image: postgres:17
```

```console
$ confq query compose.yml '.services | keys[]'
db
web
$ confq query compose.yml '.services[] | select(.ports) | .image'
nginx:1.27
$ confq query compose.yml '.services[].image' --format json
"nginx:1.27"
"postgres:17"
```

A file with several documents is asked document by document, and so is a folder:

<!-- file: k8s/shop.yml -->
```yaml
kind: Deployment
metadata: {name: web}
spec: {replicas: 2}
---
kind: Service
metadata: {name: web}
```

```console
$ confq query k8s '"\(input_filename): \(.spec.replicas)"' --where kind=Deployment
k8s/shop.yml: 2
$ confq query k8s '.kind'
Deployment
Service
```

TOML, HCL, `.env` and INI files work too:

<!-- file: Cargo.toml -->
```toml
[package]
name = "shop"

[dependencies]
log = "0.4"
serde = { version = "1", features = ["derive"] }
```

```console
$ confq query Cargo.toml '.dependencies | length'
2
$ confq query Cargo.toml '.dependencies[] | .version? // .'
0.4
1
```

If nothing is found, a note says so, and the exit code is 0. A mistake is shown with its place:

```console
$ confq query compose.yml '.services[] | select(.restart)'
note: compose.yml: the expression finds nothing, 1 document looked at
$ confq query compose.yml 'services.web.image'
error: there is no function services (at character 1 of the expression)

  tip: did you mean confq query compose.yml .services.web.image
  tip: a key has a . in front of it here, and a text stands in ": .services or "services"

See 'confq query --help' for examples.
$ confq query compose.yml '.services | lenght'
error: there is no function lenght (at character 13 of the expression)

  tip: did you mean confq query compose.yml '.services | length'

See 'confq query --help' for examples.
```

In a pipe, `-` is the file:

<!-- not run: needs a cluster -->
```sh
kubectl get deployments -o yaml | confq query - '.items[].metadata.name'
```

[The page about expressions](../expressions.md) has more recipes, and what is different from jq and yq.

## Flags

### `--env`

`--env <NAME>`

A variable that `EXPR` reads as `$ENV.NAME`.

### `--format`

`--format <text|json>`

How to show the results.

### `--language`

`--language <NAME>`

What standard input is, such as toml or env.

### `--document`

`--document <NUMBER|NAME>`

One of several documents, 2 or `Deployment/web`.

### `--where`

`--where <PATH[=VALUE]>`

Only where this is, such as `kind=Deployment`.

### `--or`

`--or <PATH[=VALUE]>`

Or where this is, for the `--where` before it.

### `--without`

`--without <PATH[=VALUE]>`

Only where it is not. A key with null is there.
