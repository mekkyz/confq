# Expressions: calculate, choose and combine values

`confq query` asks a file with an expression, and `confq update` changes a file with one. An expression has the syntax of
[jq](https://jqlang.org/manual/), and it works in YAML, JSON, TOML, HCL, `.env` and INI files.

For one value with a known path, [`confq set`](commands/confq-set.md) is shorter. Take an expression if the new value comes from the old
one, or if you want to compare, count or sort.

<!-- file: compose.yml -->
```yaml
# the shop
services:
  web:
    image: 'docker.io/shop/web:1.9' # the page
    ports: ["80:80", "443:443"]
    scale: 2
  worker:
    image: docker.io/shop/worker:1.9
    scale: 1 # one is enough
    mem_limit: 512m
  db:
    image: postgres:17

users:
  - name: bob # left in May
    age: 17
  - name: ann
    age: 30
```

## Ask

`.` is the whole document, `.services.web` a value in it and `.services[]` every entry. `|` passes on what is found:

```console
$ confq query compose.yml '.services.web.image'
docker.io/shop/web:1.9
$ confq query compose.yml '.services | keys[]'
db
web
worker
$ confq query compose.yml '.services[] | select(.scale) | .image'
docker.io/shop/web:1.9
docker.io/shop/worker:1.9
$ confq query compose.yml '[.services[].scale] | add'
3
$ confq query compose.yml '.users | sort_by(.age) | reverse | .[0].name'
ann
$ confq query compose.yml '.services | to_entries[] | "\(.key): \(.value.scale // "no number")"'
web: 2
worker: 1
db: no number
```

Each result is one line. For a script, `--format json` prints each one as a JSON value, with nothing around it:

```console
$ confq query compose.yml '.services[] | {image, ports}' --format json
{"image":"docker.io/shop/web:1.9","ports":["80:80","443:443"]}
{"image":"docker.io/shop/worker:1.9","ports":null}
{"image":"postgres:17","ports":null}
```

## Change

`confq update` gives the document to the expression and gets it back with the changes. Then it writes only what is different, so comments,
quotes, blank lines and all other lines stay. `--dry-run` shows the change first:

```console
$ confq update compose.yml '.services.web.scale += 1' --dry-run
--- compose.yml
+++ compose.yml (changed)
@@ -3,7 +3,7 @@
   web:
     image: 'docker.io/shop/web:1.9' # the page
     ports: ["80:80", "443:443"]
-    scale: 2
+    scale: 3
   worker:
     image: docker.io/shop/worker:1.9
     scale: 1 # one is enough
dry run, nothing was written (1 line changed, 17 stay exactly as they are)
```

| You want | Expression |
|---|---|
| a certain value | `.services.web.scale = 3` |
| one more, or the double | `.services.web.scale += 1`, `.services.web.scale *= 2` |
| a new value made from the old one | `.services.web.image \|= sub(":.*"; ":2.0")` |
| the same at every entry | `.services[].restart = "always"` |
| only at some entries | `(.services[] \| select(.ports) \| .restart) = "always"` |
| a value only where there is none | `.services[].scale //= 1` |
| one more item, or without some | `.services.web.ports += ["8080:80"]`, `.users \|= map(select(.age >= 18))` |
| several entries at once | `.services.web += {restart: "always", tty: true}` |
| delete an entry | `del(.services.web)` |
| several changes | `.services.web.scale = 3 \| del(.users)` |

Replace a part of a text, everywhere:

```console
$ confq update compose.yml '.services[].image |= sub("^docker.io/"; "ghcr.io/")'
compose.yml:4  services.web.image     changed
compose.yml:8  services.worker.image  changed
changed compose.yml (2 lines changed, 16 stay exactly as they are)
$ confq query compose.yml '.services[].image'
ghcr.io/shop/web:1.9
ghcr.io/shop/worker:1.9
postgres:17
```

Calculate with a number that has a unit:

```console
$ confq update compose.yml '.services.worker.mem_limit |= "\((rtrimstr("m") | tonumber) * 2)m"'
compose.yml:10  services.worker.mem_limit  changed
changed compose.yml (1 line changed, 17 stay exactly as they are)
$ confq update compose.yml '(.services[] | select(.image | test("shop/")) | .mem_limit) //= "256m"'
compose.yml:7  services.web.mem_limit  new
changed compose.yml (1 line added, 18 stay exactly as they are)
```

Take a value from the environment. An expression reads only variables that a flag names, because others can be passwords:

```console
$ TAG=2.0 confq update compose.yml '.services.web.image |= sub(":.*"; ":" + $ENV.TAG)' --env TAG
compose.yml:4  services.web.image  changed
changed compose.yml (1 line changed, 18 stay exactly as they are)
$ grep -A 5 web: compose.yml
  web:
    image: 'ghcr.io/shop/web:2.0' # the page
    ports: ["80:80", "443:443"]
    scale: 2
    mem_limit: 256m
  worker:
    image: ghcr.io/shop/worker:1.9
```

## The brackets that a change needs

Whatever stands in front of `=` leads to the values that change. If there is a `|` in it, it needs brackets. Without them, the expression
means only the entry that it has found, and the rest of the file would be lost. confq notices it and writes nothing:

```console
$ confq update compose.yml '.users[] | select(.name == "bob") | .age = 18'
error: the expression gives only a part of the document, so the rest would be lost

  tip: did you mean confq update compose.yml '(.users[] | select(.name == "bob") | .age) = 18'
$ confq update compose.yml '(.users[] | select(.name == "bob") | .age) = 18'
compose.yml:17  users[0].age  changed
changed compose.yml (1 line changed, 18 stay exactly as they are)
```

It also stops if there is no result or more than one, if a map would become a list, and if more than half of the values would go. A `del`
or a change such as `.users |= map(...)` says itself what goes, so there is no question then.

## Several documents and files

An expression sees one document at a time. In a file with several (`---`), and in a folder, it runs for each of them:

<!-- file: k8s/shop.yml -->
```yaml
kind: Deployment
metadata: {name: web}
spec:
  replicas: 2 # two are enough
---
kind: Service
metadata: {name: web}
---
kind: Deployment
metadata: {name: worker}
spec:
  replicas: 1
```

```console
$ confq query k8s '"\(input_filename): \(.kind) \(.metadata.name)"'
k8s/shop.yml: Deployment web
k8s/shop.yml: Service web
k8s/shop.yml: Deployment worker
$ confq update k8s '.spec.replicas *= 2' --where kind=Deployment --dry-run
k8s/shop.yml:4   spec.replicas  2 -> 4
k8s/shop.yml:12  spec.replicas  1 -> 2
2 values in 1 file would change. Nothing was written.
```

`--document`, `--where` and `--without` choose documents. `update` stops if several documents of a file would change and none of these flags
is there, and `--all-documents` changes all of them. A document for which the expression gives nothing, as after `select`, stays as it is.
In a folder, all files change or none, and a new key needs `--create`, so that not every file gets it.

## What stays, and where confq stops

- **Numbers** that the expression does not touch keep their digits: `1.10` stays `1.10`. Whole numbers are calculated exactly, however large
  they are. Decimals are rounded as in other programs, so `1.10 + 1` is `2.1`.
- **A text stays a text** and keeps its quotes. A date stays a date, also as a copy such as `.end = .start`. In a copy of a whole map, it
  would become a text, so confq stops.
- **Aliases** follow their anchor, and a note says so. An expression that changes the value only at an alias or behind a merge key (`<<`)
  stops, because the anchor has it.
- **Tags** such as `!Ref` are not in the data. The tag stays in front of a new text. Where it would get lost, as for a number or in a copy,
  confq stops.
- **Comments** stay at their entries. If a list in YAML or JSON gets another order, each item takes its comments, its tag and its anchor
  along. Where comments would be lost, as for an entry with another name or for such a list in TOML, confq stops and names
  [`sort`](commands/confq-sort.md), [`rename`](commands/confq-rename.md) or [`move`](commands/confq-move.md).
- **A new key that looks like a typing mistake** needs `--create`, as for `set`.
- **Templates** with `{{ }}` cannot be asked, because only the program that fills them knows their data. In a folder, they are left out.

In [`.env`](env.md) and [INI](ini.md) files, every value is a text. So calculating needs `tonumber`, and no message shows a value:

<!-- file: .env -->
```dotenv
PORT=8080
PASSWORD=secret
```

```console
$ confq update .env '.PORT += 1'
error: .env: cannot calculate a text + a number, because a text is no number

  tip: every value of this file is a text, and (.PORT | tonumber) + 1 calculates with it
$ confq update .env '.PORT |= (tonumber + 1)'
.env:1  PORT  changed
changed .env (1 line changed, 1 stays exactly as it is)
```

## Paths of confq and of an expression

The other commands have [paths](path-syntax.md) without a dot at the start. If you mix them up, a tip shows the right form:

| Path | Expression |
|---|---|
| `services.web.ports[0]` | `.services.web.ports[0]` |
| `services[*].image` | `.services[].image` |
| `containers[name=web].image` | `.containers[] \| select(.name == "web") \| .image` |
| `[**].image` | `.. \| .image? // empty` |
| `labels.my-app` | `.labels."my-app"`, because `-` calculates |

## What is different from jq

The expression runs with [jaq](https://github.com/01mf02/jaq), and confq adds what a file needs. The usual functions give the same results
as in jq 1.7. This is different:

- `confq query FILE EXPR` has the file first, and texts are printed without quotes, as with `jq -r`.
- `input`, `inputs`, `debug`, `halt`, `import` and `include` are missing. An expression reads no other file and prints nothing on the way.
- `$ENV` and `env` know only the variables that `--env NAME` names. There is no `--arg`: put the value into a variable.
- `now` works only in `query`. For dates, there are `todate` and `fromdate`, and no `strftime`, `strptime` or `localtime`.
- Whole numbers are exact beyond 17 digits. `1e3` stays as it is until something calculates with it.
- A result that is infinite or no number is an error, and jq prints null or a very large number.
- Patterns for `test`, `match` and `sub` cannot look around, as with `(?=x)`, or repeat a group, as with `\1`. `\w`, `\d` and `\b` know only
  English letters and digits. The flag `l` is missing.
- `?//`, `$__loc__` and `@base32` are missing too, and so are rare functions for numbers such as `gamma` and `frexp`.
- An expression stops after 10 seconds for one document, after 1000000 results, and if a result has more than 200 levels.

## What is different from yq

[yq](https://github.com/mikefarah/yq) of Mike Farah has a language of its own that looks similar:

- yq has the expression first and writes the file with `-i`. `confq update` always writes, unless there is a `--dry-run`.
- yq writes the whole file again, and [blank lines and spaces can change](yq-blank-lines.md). `confq update` changes only the lines with new
  values.
- Without the brackets, `yq -i '.users[] | select(.name == "bob") | .age = 18'` leaves only bob in the file. confq stops.
- Words such as `strenv`, `load`, `explode`, `style`, `tag`, `line_comment` and `splitDoc` exist only in yq, and `*+` and `*d` too. For
  other files, comments and XML, yq is the better tool.
