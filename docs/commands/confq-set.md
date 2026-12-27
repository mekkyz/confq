# confq set

Change or add values, every other line stays the same.

```text
confq set FILE PATH VALUE [PATH VALUE]... [OPTIONS]
confq set FILE:LINE VALUE [OPTIONS]
```

All changes are made or none. TOML and HCL work too. In `.env` and INI, all is text. A text stays a text and keeps its quotes: `"3.9"` becomes `"3.10"` and not the number `3.1`. In place of anything else, and for a new key, `VALUE` is read as YAML: 8080 is a number, `[a, b]` is a list. `--text` and `--yaml` choose for all values.

If only the last key of `PATH` is missing, it is added at the end of its map. A new key that looks like a typo needs `--create`. `[+]` adds an item at the end of a list, `[-1]` is the last one, `[name=web]` the item with this name, which `--create` adds, and `[*]` every entry of all documents. `--first`, `--before` and `--after` are for something new, and `--if-missing` adds an item only if no equal one is there.

`FILE` can be a folder or a pattern in quotes. Then all values at `PATH` are changed in all files, or none, and a list shows them. A new key needs `--create` then, with `--where` or a `[*]`. Templates such as `{{- if }}` are left out and named.

`--where` and `--without` choose documents, or entries if they start with the same `[*]` as `PATH`. `=80` finds 80 and "80", not 8080. `!=` `<` `>` `<=` `>=` and `~=TEXT*` work too. With `-` as `FILE`, the changed text is printed. `FILE:LINE` is the value there.

## Examples

<!-- file: compose.yml -->
```yaml
services:
  web:
    image: nginx:1.27   # the page
    ports: ["80:80"]
    environment: {DEBUG: no}
  db:
    image: postgres:17
```

```console
$ confq set compose.yml services.web.image nginx:1.29
changed compose.yml (1 line changed, 6 stay exactly as they are)
$ confq set compose.yml services.web.image nginx:1.29 services.db.restart always
note: compose.yml: services.db.restart is a new key
changed compose.yml (1 line added, 7 stay exactly as they are)
$ confq set compose.yml:7 postgres:18
compose.yml:7  services.db.image  changed
changed compose.yml (1 line changed, 7 stay exactly as they are)
$ confq set compose.yml 'services.web.ports[+]' 8443:443 --if-missing --dry-run
--- compose.yml
+++ compose.yml (changed)
@@ -1,7 +1,7 @@
 services:
   web:
     image: nginx:1.29   # the page
-    ports: ["80:80"]
+    ports: ["80:80", 8443:443]
     environment: {DEBUG: no}
   db:
     image: postgres:18
dry run, nothing was written (1 line changed, 7 stay exactly as they are)
$ confq set compose.yml services.web.deploy.replicas 2 --create
note: compose.yml: services.web.deploy is a new key
changed compose.yml (2 lines added, 8 stay exactly as they are)
```

`--create` adds what is missing around the key, and also an item such as `containers[name=log]`. A new entry goes to the end, or
[to another place](../changing-values.md#put-it-somewhere-else):

```console
$ confq set compose.yml services.cache.image redis --create --before services.db
note: compose.yml: services.cache is a new key
changed compose.yml (2 lines added, 10 stay exactly as they are)
```

`--check` writes nothing and gives exit code 1 if something would change:

```console
$ confq set compose.yml services.cache.image redis --check
$ confq set compose.yml services.cache.image redis:7 --check || echo "exit code $?"
compose.yml would change
exit code 1
```

A value that comes [from a merge key](../changing-values.md#a-value-of-its-own-in-place-of-one-from-) `<<` stays as it is, and `--override`
gives the map a value of its own.

With `[*]`, every service gets the value, also the ones without this key. The list shows what changed:

```console
$ confq set compose.yml 'services[*].restart' always
compose.yml:8   services.web.restart    new
compose.yml:11  services.cache.restart  new
changed compose.yml (2 lines added, 12 stay exactly as they are)
```

`--without 'services[*].restart'` changes only the services that do not have the key yet.

With a folder, the same value is changed in all files that have it:

<!-- run
mkdir k8s
printf 'kind: Deployment\nmetadata: {name: web}\nspec:\n  replicas: 1 # enough for now\n' > k8s/web.yml
printf 'kind: Deployment\nmetadata: {name: cart}\nspec:\n  replicas: 1\n---\nkind: Service\nmetadata: {name: cart}\n' > k8s/cart.yml
-->
```console
$ confq set k8s spec.replicas 3 --where kind=Deployment
k8s/cart.yml:4  spec.replicas  changed
k8s/web.yml:4   spec.replicas  changed
2 values in 2 files changed
```

A `--where` with the same path changes a value wherever the old one stands, and it can also compare numbers:

<!-- run
printf 'kind: Pod\nspec:\n  containers:\n    - image: nginx:1.27\n    - image: fluent:1\n' > k8s/pod.yml
-->
```console
$ confq set k8s '[**].image' nginx:1.29 --where '[**].image=nginx:1.27'
k8s/pod.yml:4  spec.containers[0].image  changed
1 value in 1 file changed, 2 files have nothing to change
$ confq set k8s/web.yml spec.replicas 5 --where 'spec.replicas<5'
changed k8s/web.yml (1 line changed, 3 stay exactly as they are)
```

In one file, this also changes a value only if nobody else did so in the meantime. If it is another one, that is an error:

<!-- run
printf 'kind: Deployment\nmetadata: {name: web}\nspec: {replicas: 1}\n' > k8s.yml
-->
```console
$ confq set k8s.yml spec.replicas 3 --where 'spec.replicas<3'
changed k8s.yml (1 line changed, 2 stay exactly as they are)
$ confq set k8s.yml spec.replicas 5 --where spec.replicas=1
error: k8s.yml: spec.replicas has another value than 1

  tip: confq get k8s.yml spec.replicas shows the values
```

`--tag` gives many images the same new tag, and each keeps its name:

<!-- run
printf 'kind: Pod\nspec:\n  containers:\n    - image: ghcr.io/shop/web:2.0\n    - image: ghcr.io/shop/cart:2.0\n    - image: fluent:1\n' > k8s/pod.yml
-->
```console
$ confq set k8s '[**].image' 'ghcr.io/shop/*:2.1' --tag
k8s/pod.yml:4  spec.containers[0].image  changed
k8s/pod.yml:5  spec.containers[1].image  changed
2 values in 1 file changed, 2 files have no such value
```

With `-`, the changed text is printed and no file is written:

<!-- not run: needs a cluster -->
```sh
confq set - metadata.name test < service.yml | kubectl apply -f -
```

The guides say more about [quotes, new keys and many files](../changing-values.md) and about
[image versions in a script](../image-versions.md).

## Flags

### `--dry-run`

`-n`, `--dry-run`

Show the changed lines, write nothing.

### `--check`

Write nothing, exit code 1 for a change.

### `--files-from`

`--files-from <LIST>`

Read the names of the files here, `-` is a pipe.

### `--text`

Write every `VALUE` as a text, exactly as given.

### `--yaml`

Read every `VALUE` as YAML, TOML or HCL.

### `--tag`

A new tag for images, `VALUE` is such as `shop/*:2.1`.

### `--stdin`

Take the `VALUE` from standard input, as a text.

### `--create`

Add all that is missing, also a key like a typo.

### `--if-missing`

Only add what is not there yet.

### `--override`

Give a map its own value for a key from `<<`.

### `--first`

Put a new entry in front of all others.

### `--before`

`--before <PATH>`

Put it in front of this entry beside it.

### `--after`

`--after <PATH>`

Put it behind this entry.

### `--comment`

`--comment <TEXT>`

And this comment beside it, without the #.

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
