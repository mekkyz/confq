# Change the comments in a YAML, JSON or TOML file

A comment says why a value is as it is, and it gets old faster than the value. `confq comment` shows, writes and removes comments from a
script, in one file or in a whole folder, and it can switch an entry off and on. The data stays exactly the same.

<!-- file: compose.yml -->
```yaml
# the shop
services:
  web:
    image: nginx:1.27   # the page
    ports: ["8080:80"]
  db:
    image: postgres:17
```

## Show, write and remove

Without a text, the command prints what is there. A text is written beside the value:

```console
$ confq comment compose.yml services.web.image
# the page
$ confq comment compose.yml services.web.image 'not newer than 1.29'
changed compose.yml (1 line changed, 6 stay exactly as they are)
$ confq comment compose.yml services.db 'The data of the shop,
bash: -c: line 2: unexpected EOF while looking for matching `''
$ confq comment compose.yml services.web.ports 'only for tests'
changed compose.yml (1 line changed, 6 stay exactly as they are)
$ cat compose.yml
# the shop
services:
  web:
    image: nginx:1.27   # not newer than 1.29
    ports: ["8080:80"]  # only for tests
  db:
    image: postgres:17
$ confq comment compose.yml services.web.ports --delete
changed compose.yml (1 line changed, 6 stay exactly as they are)
```

- The text comes without its sign. confq writes `#`, `//` or `;` as the file needs it.
- A comment that is there keeps its column, its sign and the blanks around the sign.
- A new comment has one blank in front of it, or two if the first comment beside a value in this file has more than one.
- Beside a map, a list or a text with `|`, it stands on the line of the key.
- `--above` replaces the lines directly above the entry, and `--above --delete` removes them. A comment with an empty line below it is not
  one of them.

A comment above stays if it is hardly about this entry alone: the one at the top of the file, a switched-off entry, and the frame of a
heading such as `# -----`. Then confq stops, and `--add` puts the new lines below the old ones:

```console
$ confq comment compose.yml services 'one map for each container' --above
error: compose.yml: the comment above would be lost, and it stands at the top and can be about the whole file

  tip: confq comment compose.yml services 'one map for each container' --above --add keeps it and puts the new one below
  tip: --above --delete removes it first
```

## What is not shown

A comment can have an old password in it, and the output of a command often ends in a log. So `confq comment` and `--comments` leave out:

- a line that looks like a part of a file, such as `# password: hunter2` or `# - DEBUG=1`
- a single word beside a value, because it can be the old value. Versions such as `v4` and words such as `pinned` are shown
- a text that tells an old value, such as `# was 5`
- every comment at a key such as `password` or `apiKey`, and everything in a `Secret` of Kubernetes
- single words in a sentence that look like random letters, with `...` in their place

A note names the line. The lists of changes follow the same rule, but `--dry-run` for one file shows the changed lines as they are.

## An action with its version

In a workflow, the hash of an action is safe and its version is readable, so both stand on one line. `set --comment` writes both at once:

<!-- file: .github/workflows/test.yml -->
```yaml
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4 # v4
```

```console
$ confq set .github/workflows/test.yml 'jobs.test.steps[0].uses' actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683 --comment v4.2.2
changed .github/workflows/test.yml (1 line changed, 5 stay exactly as they are)
$ confq get .github/workflows/test.yml 'jobs.test.steps[0].uses' --comments
# v4.2.2
actions/checkout@11bd71901bbe5b1630ceea73d27597364c9af683
```

## Switch an entry off and on

`--off` turns an entry with everything in it into comment lines, and `--on` turns them back. Then the file has the same bytes as before:

```console
$ confq comment compose.yml services.db --off
changed compose.yml (2 lines changed, 5 stay exactly as they are)
$ cat compose.yml
# the shop
services:
  web:
    image: nginx:1.27   # not newer than 1.29
    ports: ["8080:80"]
  # db:
  #   image: postgres:17
$ confq comment compose.yml services.db --on
changed compose.yml (2 lines changed, 5 stay exactly as they are)
```

`--on` also takes comments that somebody else has written, as `# db:` or `#db:`. It takes the lines that are one entry together, and stops if
they are not:

- If two comments have the entry, name the line of the right one: `confq comment compose.yml:8 --on`.
- If the entry is there too, switch that one off first.
- If the file could not be read then, or if other data would change, nothing is written.

If a map of YAML loses its last entry, it becomes `{}`, because without it the map would be `null`. `--on` takes the `{}` away again. The only
entry of a whole YAML document cannot be switched off. In Terraform, one of several blocks with the same name cannot either, because the
others would get another path.

## Many comments at once

Paths, conditions and folders work [as in `set`](changing-values.md). All comments change, or none:

<!-- file: k8s/web.yml -->
```yaml
kind: Deployment
spec:
  replicas: 3
```

```console
$ confq comment k8s spec.replicas 'never less than 3' --where kind=Deployment --dry-run
k8s/web.yml:3  spec.replicas  new comment: # never less than 3
1 comment in 1 file would change. Nothing was written.
$ confq comment compose.yml 'services[*].image'
services.web.image	# not newer than 1.29
```

## What works in which file

| File | Beside a value | Above | Off and on |
|---|---|---|---|
| YAML, TOML, HCL | yes | yes | yes |
| `.jsonc`, `.json5`, `tsconfig.json` and [others that allow comments](json.md#which-files-are-json) | yes | yes | yes |
| any other `.json` file | only if it has a comment already | the same | the same |
| `.env`, INI | only in place of one that is there | yes | yes |

- Most programs refuse a `.json` file with a comment, so confq does not write the first one.
- Docker, `configparser` of Python and others take a comment beside a value of `.env` and INI files as a part of the value, so confq stops and
  shows the call with `--above`:

<!-- file: .env -->
```ini
PORT=8080
```

```console
$ confq comment .env PORT 'the one of the proxy'
error: .env: many programs take a comment beside a value of a .env file as a part of the value

  tip: confq comment .env PORT 'the one of the proxy' --above puts it on a line above
$ confq comment .env PORT 'the one of the proxy' --above
.env:2  PORT  new comment
changed .env (1 line added, 1 stays exactly as it is)
```

A comment also needs the rest of its line. So `ports[0]` in `ports: [80, 443]` can have none, and neither can the end of a text with `<<EOT` in
Terraform.

All flags are on the page of [`confq comment`](commands/confq-comment.md).
