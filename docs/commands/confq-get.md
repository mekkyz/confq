# confq get

Print values.

```text
confq get FILE PATH... [OPTIONS]
confq get FILE:LINE[:COLUMN] [OPTIONS]
```

A single value is printed without its quotes, a map or a list as it is in the file, but with the values of its aliases. `''` is the whole file without the comments around it. Merge keys (`<<`) are followed. TOML, `.env` and INI work too.

Keys are separated by dots, and items of a list are counted from `[0]`: `ports[0]` or `ports.0`, `[-1]` is the last one, and `containers[name=web]` the one with this name. Keys with dots need double quotes. Several paths print one line each, all or none. A path that starts with `/` is a JSON Pointer.

`[*]` is every entry of a map or a list, and `[**]` is any depth. Then, and for a folder or a pattern in quotes as `FILE`, each value is one line. Maps and lists between them are left out with a note, only `--format` data prints them too, as JSON on one line. If a star finds nothing, the exit code is 0. It is 2 if the keys in front of it are missing or a key is most likely a typo.

`--where` and `--without` choose documents, with `=` `!=` `<` `>` `<=` `>=`, or `~=` for a text with a `*` in it. If they start with the same `[*]` as `PATH`, they choose entries.

`FILE:LINE` is the value on this line, and `--path` prints the path that leads there. If several documents (`---`) have the path, `--document` chooses one. In a template with lines such as `{{- if }}`, no value with an action is printed.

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
    restart: always
```

```console
$ confq get compose.yml services.web.image
nginx:1.27
$ confq get compose.yml services.web
image: nginx:1.27   # the page
ports: ["80:80"]
environment: {DEBUG: no}
$ confq get compose.yml 'services.web.ports[0]'
80:80
$ confq get --path compose.yml:7
services.db.image
```

Several paths print one line each, all of them or none. `--default` is for a value that is missing or `null`:

```console
$ confq get compose.yml services.web.image 'services.web.ports[-1]'
nginx:1.27
80:80
$ confq get compose.yml services.web.tty --default false
false
```

In a file with several documents, a number or a name chooses one:

<!-- file: k8s.yml -->
```yaml
apiVersion: apps/v1
kind: Deployment
metadata: {name: web, namespace: shop}
spec:
  replicas: 1 # enough for now
---
apiVersion: v1
kind: Service
metadata: {name: web, namespace: shop}
spec:
  ports: [{port: 80}]
```

```console
$ confq get k8s.yml metadata.name --document 2
web
$ confq get k8s.yml spec --document Service/web
ports: [{port: 80}]
```

`[*]` is every entry, here every service. Each value is one line, and `--path` prints where the values are. `--without` leaves only the
services without this key:

```console
$ confq get compose.yml 'services[*].image'
nginx:1.27
postgres:17
$ confq get --path compose.yml 'services[*]' --without 'services[*].restart'
services.web
```

`[**]` finds a key however deep it is, and `FILE` can be a folder:

<!-- file: k8s/shop.yml -->
```yaml
kind: Deployment
metadata: {name: web}
spec:
  template:
    spec:
      initContainers:
        - {name: wait, image: busybox:1.36}
      containers:
        - {name: web, image: nginx:1.27}
```

<!-- file: k8s/backup.yml -->
```yaml
kind: CronJob
metadata: {name: backup}
spec:
  jobTemplate:
    spec:
      template:
        spec:
          containers:
            - {name: backup, image: nginx:1.27}
```

```console
$ confq get k8s '[**].image'
nginx:1.27
busybox:1.36
nginx:1.27
$ confq get --path k8s '[**].image'
k8s/backup.yml:9:30	spec.jobTemplate.spec.template.spec.containers[0].image
k8s/shop.yml:7:24	spec.template.spec.initContainers[0].image
k8s/shop.yml:9:23	spec.template.spec.containers[0].image
$ confq get k8s metadata.name --where '[**].image=busybox:1.36'
web
```

A key with a dot needs double quotes, and single quotes around them for the shell:

<!-- file: config.yml -->
```yaml
database.yml:
  port: 5432
```

```console
$ confq get config.yml '"database.yml".port'
5432
```

`--format json` is for scripts. [Each field](../programs.md#json) has the same meaning in every 1.x:

```console
$ confq get compose.yml 'services[*].image' --format json
[
  {"file": "compose.yml", "document": null, "path": "services.web.image", "line": 3, "type": "str", "value": "nginx:1.27", "comments": [{"line": 3, "text": "# the page"}], "data": "nginx:1.27"},
  {"file": "compose.yml", "document": null, "path": "services.db.image", "line": 7, "type": "str", "value": "postgres:17", "data": "postgres:17"}
]
```

`--format data` prints only the value, on one line:

```console
$ confq get compose.yml services.web --format data
{"image": "nginx:1.27", "ports": ["80:80"], "environment": {"DEBUG": "no"}}
```

In a Markdown file, the YAML between the two lines `---` at the top is read:

<!-- file: post.md -->
```markdown
---
title: Our first post
draft: true   # until Monday
---

# Hello

**Welcome!** You can read our news here: twice a week.
```

```console
$ confq get post.md title
Our first post
```

`-` reads what another program prints:

<!-- not run: needs a cluster -->
```sh
kubectl get service web -o yaml | confq get - spec.clusterIP
```

All forms of a path are in [How to write a path](../path-syntax.md).

## Flags

### `--default`

`--default <VALUE>`

Print this if nothing is there, or null.

### `--path`

Print the path and not the value.

### `--comments`

Print the comments at a value too, in front of it.

### `--format`

`--format <text|json|data>`

How to show the values.

### `--language`

`--language <NAME>`

What standard input is, such as toml or env.

### `--files-from`

`--files-from <LIST>`

Read the names of the files here, `-` is a pipe.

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
