# confq update

Change values with an expression that has the syntax of jq.

```text
confq update FILE EXPR [OPTIONS]
```

`EXPR` gets the data of the document and gives all of it back with the changes: `.a.b` `=` 1 sets a value, `|=` makes a new one from the old one, `+=` adds, and `del(.a`) deletes. confq writes only what is different then, so every other line and its comments stay. All changes are made or none. All formats work.

The part in front of `=` needs brackets if a `|` is in it, as in (`.users[]` `|` `select(.name` `==` "bob") `|` `.age`) `=` 18. Without them, only bob would be left. An expression that gives no result, several results or only a part of the document stops, and nothing is written.

A key that is missing is added, with the maps around it. One that looks like a typo needs `--create`, and so does every new key in several files. A file with several documents needs `--document`, `--where` or `--all-documents` if more than one of them changes. `FILE` can be a folder or a pattern in quotes.

Tags, anchors and aliases stay, or confq stops with a message. In `.env` and INI files, every value is a text, so calculating needs tonumber. `$ENV` knows only variables that `--env` names. With `-` as `FILE`, the changed text is printed.

## Examples

<!-- file: compose.yml -->
```yaml
services:
  web:
    image: 'docker.io/nginx:v' # TAG comes from the build
    ports: ["80:80"]
    deploy:
      replicas: 1   # one is enough

  db:
    image: docker.io/postgres:17
```

```console
$ confq update compose.yml '.services.web.deploy.replicas += 1'
compose.yml:6  services.web.deploy.replicas  changed
changed compose.yml (1 line changed, 8 stay exactly as they are)
$ confq update compose.yml '.services[].image |= sub("^docker.io/"; "")' --dry-run
--- compose.yml
+++ compose.yml (changed)
@@ -1,9 +1,9 @@
 services:
   web:
-    image: 'docker.io/nginx:v' # TAG comes from the build
+    image: 'nginx:v' # TAG comes from the build
     ports: ["80:80"]
     deploy:
       replicas: 2   # one is enough
 
   db:
-    image: docker.io/postgres:17
+    image: postgres:17
dry run, nothing was written (2 lines changed, 7 stay exactly as they are)
$ confq update compose.yml '(.services[] | select(.ports) | .restart) = "always"'
compose.yml:7  services.web.restart  new
changed compose.yml (1 line added, 9 stay exactly as they are)
$ TAG=2.1 confq update compose.yml '.services.web.image |= . + $ENV.TAG' --env TAG
compose.yml:3  services.web.image  changed
changed compose.yml (1 line changed, 9 stay exactly as they are)
$ cat compose.yml
services:
  web:
    image: 'docker.io/nginx:v2.1' # TAG comes from the build
    ports: ["80:80"]
    deploy:
      replicas: 2   # one is enough
    restart: 'always'

  db:
    image: docker.io/postgres:17
```

If the expression gives only a part of the document, nothing is written, and a tip shows the right form:

```console
$ confq update compose.yml '.services.db | .image = "postgres:18"'
error: the expression gives only a part of the document, so the rest would be lost

  tip: did you mean confq update compose.yml '(.services.db | .image) = "postgres:18"'
$ confq update compose.yml '.servces.db.image = "postgres:18"'
error: compose.yml: there is no key servces, and it looks like a typo of services

  tip: did you mean confq update compose.yml '.services.db.image = "postgres:18"'
  tip: --create adds it as a new key
```

In a folder, all files change or none:

<!-- file: k8s/shop.yml -->
```yaml
kind: Deployment
metadata: {name: web}
spec:
  replicas: 2 # two are enough
---
kind: Service
metadata: {name: web}
```

```console
$ confq update k8s '.spec.replicas *= 2' --where kind=Deployment
k8s/shop.yml:4  spec.replicas  changed
1 value in 1 file changed
```

In a `.env` file, every value is a text, and the output names no value:

<!-- file: .env -->
```dotenv
PORT=8080
PASSWORD=secret
```

```console
$ confq update .env '.PORT |= (tonumber + 1)'
.env:1  PORT  changed
changed .env (1 line changed, 1 stays exactly as it is)
```

[The page about expressions](../expressions.md) has more recipes, and what is different from jq and yq.

## Flags

### `--env`

`--env <NAME>`

A variable that `EXPR` reads as `$ENV.NAME`.

### `--dry-run`

`-n`, `--dry-run`

Show the changed lines, write nothing.

### `--create`

Add new keys in several files, or ones like a typo.

### `--format`

`--format <text|json>`

How to show what changed.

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

### `--all-documents`

Every document that has the path.
