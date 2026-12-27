# yq recipes in confq

The most usual things people do with yq, each with its command in confq, and where yq is the better choice.

This is about [yq by Mike Farah](https://github.com/mikefarah/yq), tried with version 4.55.1. A test runs both commands of each recipe and
compares what comes out. The big difference is the rest of the file: `yq -i` writes the whole file again and
[loses blank lines](yq-blank-lines.md), and confq leaves every other line as it is.

The recipes use these files, and each one goes on with what the one before it left:

<!-- file: shop.yml -->
```yaml
# The shop
services:
  web:
    image: nginx:1.27   # the page
    restart: always
    ports:
    - "80:80"
    - "443:443"

  # the nightly backup needs this name
  db:
    image: postgres:17
    environment:
      POSTGRES_DB: shop

  cache:
    image: redis:7
    restart: "no"
```

<!-- file: k8s/web.yml -->
```yaml
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  replicas: 2
  containers:
  - name: web
    image: shop/web:1.0
  - name: log
    image: fluent-bit:3.1
---
apiVersion: v1
kind: Service
metadata:
  name: web
spec:
  port: 80
```

<!-- file: page.md -->
```markdown
---
title: Hello
draft: true
---

# Hello
```

## Read

### One value

<!-- not run: needs yq -->
```sh
yq '.services.web.image' shop.yml
```

```console
$ confq get shop.yml services.web.image
nginx:1.27
```

If nothing is there, yq prints `null` and ends with 0, unless you add `-e`. confq says what is there and ends with 2.

### A default if nothing is there

<!-- not run: needs yq -->
```sh
yq '.services.web.tty // "false"' shop.yml
```

```console
$ confq get shop.yml services.web.tty --default false
false
```

With `//`, a value `false` counts as nothing too. confq only takes the default for a missing value and for null.

### An item of a list

<!-- not run: needs yq -->
```sh
yq '.services.web.ports[-1]' shop.yml
```

```console
$ confq get shop.yml 'services.web.ports[-1]'
443:443
```

### The same key in every entry

<!-- not run: needs yq -->
```sh
yq '.services[].image' shop.yml
```

```console
$ confq get shop.yml 'services[*].image'
nginx:1.27
postgres:17
redis:7
```

### A key at any depth

<!-- not run: needs yq -->
```sh
yq '.. | select(has("image")) | .image' shop.yml
```

```console
$ confq get shop.yml '[**].image'
nginx:1.27
postgres:17
redis:7
```

### The names of the keys

<!-- not run: needs yq -->
```sh
yq '.services | keys | .[]' shop.yml
```

```console
$ confq get --path shop.yml 'services[*]' | sed 's/^services\.//'
web
db
cache
```

yq is the better choice here, because confq prints whole paths and needs `sed`.

### Entries for which something is true

<!-- not run: needs yq -->
```sh
yq '.services[] | select(.restart == "always") | .image' shop.yml
```

```console
$ confq get shop.yml 'services[*].image' --where 'services[*].restart=always'
nginx:1.27
```

[All conditions](path-syntax.md#conditions) of confq compare with a value. For `and`, `or` and regular expressions in one expression, take yq.

### An item with a certain name

<!-- not run: needs yq -->
```sh
yq '.spec.containers[] | select(.name == "log") | .image' k8s/web.yml
```

```console
$ confq get k8s/web.yml 'spec.containers[name=log].image'
fluent-bit:3.1
```

### A part of the file as JSON

<!-- not run: needs yq -->
```sh
yq -o json -I 0 '.services.web' shop.yml
```

```console
$ confq get shop.yml services.web --format data
{"image": "nginx:1.27", "restart": "always", "ports": ["80:80", "443:443"]}
```

## Change

### One value

<!-- not run: needs yq -->
```sh
yq -i '.services.web.image = "nginx:1.29"' shop.yml
```

```console
$ confq set shop.yml services.web.image nginx:1.29
changed shop.yml (1 line changed, 17 stay exactly as they are)
```

If the path has a typo, yq adds a new key and says nothing. confq stops and names the path that you probably mean.

### A value from the environment

<!-- not run: needs yq -->
```sh
TAG=postgres:18 yq -i '.services.db.image = strenv(TAG)' shop.yml
```

```console
$ TAG=postgres:18; confq set --text shop.yml services.db.image "$TAG"
changed shop.yml (1 line changed, 17 stay exactly as they are)
```

confq takes the new value as a word of its own and not as a part of an expression, so nothing in it can be read as code.

### A key in every entry

<!-- not run: needs yq -->
```sh
yq -i '.services[].restart = "unless-stopped"' shop.yml
```

```console
$ confq set shop.yml 'services[*].restart' unless-stopped
shop.yml:5   services.web.restart    changed
shop.yml:15  services.db.restart     new
shop.yml:19  services.cache.restart  changed
changed shop.yml (2 lines changed, 1 added, 16 stay exactly as they are)
```

### Only where something is true

<!-- not run: needs yq -->
```sh
yq -i '(.services[] | select(.image == "redis:7") | .restart) = "always"' shop.yml
```

```console
$ confq set shop.yml 'services[*].restart' always --where 'services[*].image=redis:7'
shop.yml:19  services.cache.restart  changed
changed shop.yml (1 line changed, 18 stay exactly as they are)
```

### An item with a certain name

<!-- not run: needs yq -->
```sh
yq -i '(select(.kind == "Deployment") | .spec.containers[] | select(.name == "log") | .image) = "fluent-bit:3.2"' k8s/web.yml
```

```console
$ confq set k8s/web.yml 'spec.containers[name=log].image' fluent-bit:3.2
changed k8s/web.yml (1 line changed, 17 stay exactly as they are)
```

Without the first `select`, yq also adds an empty `containers` to the Service, because it goes through all documents. confq only changes
what is there.

### Text from a pipe

<!-- not run: needs yq -->
```sh
cat page.md | sed 1d | head -n 2 | yq '.title = "Welcome"'
```

```console
$ cat page.md | sed 1d | head -n 2 | confq set - title Welcome
title: Welcome
draft: true
```

## Add

### A key

<!-- not run: needs yq -->
```sh
yq -i '.services.web.tty = true' shop.yml
```

```console
$ confq set shop.yml services.web.tty true
note: shop.yml: services.web.tty is a new key
changed shop.yml (1 line added, 19 stay exactly as they are)
```

### A key with everything above it

<!-- not run: needs yq -->
```sh
yq -i '.services.web.deploy.replicas = 2' shop.yml
```

```console
$ confq set shop.yml services.web.deploy.replicas 2 --create
note: shop.yml: services.web.deploy is a new key
changed shop.yml (2 lines added, 20 stay exactly as they are)
```

### A whole map

<!-- not run: needs yq -->
```sh
yq -i '.services.mail = {"image": "mailpit", "ports": ["8025:8025"]}' shop.yml
```

```console
$ confq set shop.yml services.mail '{image: mailpit, ports: ["8025:8025"]}'
note: shop.yml: services.mail is a new key
changed shop.yml (2 lines added, 22 stay exactly as they are)
```

### Only if it is not there yet

<!-- not run: needs yq -->
```sh
yq -i 'with(.services[] | select(has("tty") | not); .tty = false)' shop.yml
```

```console
$ confq set shop.yml 'services[*].tty' false --without 'services[*].tty'
shop.yml:19  services.db.tty     new
shop.yml:24  services.cache.tty  new
shop.yml:26  services.mail.tty   new
changed shop.yml (1 line changed, 2 added, 23 stay exactly as they are)
```

### An item at the end of a list

<!-- not run: needs yq -->
```sh
yq -i '.services.web.ports += ["8443:443"]' shop.yml
```

```console
$ confq set shop.yml 'services.web.ports[+]' 8443:443
changed shop.yml (1 line added, 26 stay exactly as they are)
```

With `--if-missing`, confq only adds it if no equal item is there.

### An item in front

<!-- not run: needs yq -->
```sh
yq -i '.services.web.ports = ["8080:80"] + .services.web.ports' shop.yml
```

```console
$ confq set shop.yml 'services.web.ports[+]' 8080:80 --first
changed shop.yml (1 line added, 27 stay exactly as they are)
```

## Delete, rename and sort

### A key

<!-- not run: needs yq -->
```sh
yq -i 'del(.services.web.tty)' shop.yml
```

```console
$ confq delete shop.yml services.web.tty
changed shop.yml (1 line removed, 27 stay exactly as they are)
```

### Every entry for which something is true

<!-- not run: needs yq -->
```sh
yq -i 'del(.services[] | select(.image == "mailpit"))' shop.yml
```

```console
$ confq delete shop.yml 'services[*]' --where 'services[*].image=mailpit'
shop.yml:27  services.mail  removed
changed shop.yml (2 lines removed, 25 stay exactly as they are)
```

### A new name for a key

<!-- not run: needs yq -->
```sh
yq -i '(.services.cache | key) = "redis"' shop.yml
```

```console
$ confq rename shop.yml services.cache redis
changed shop.yml (1 line changed, 24 stay exactly as they are)
```

### Keys in order

<!-- not run: needs yq -->
```sh
yq -i '.services.web |= sort_keys(.)' shop.yml
```

```console
$ confq sort shop.yml services.web
changed shop.yml (3 lines added, 3 removed, 22 stay exactly as they are)
```

confq sorts by a key too, with `--by name`. To sort by something that has to be calculated, take yq.

## Several documents and files

### All documents

<!-- not run: needs yq -->
```sh
yq --no-doc '.metadata.name' k8s/web.yml
```

```console
$ confq get k8s '[**].metadata.name'
web
web
```

### One document of several

<!-- not run: needs yq -->
```sh
yq -i '(select(.kind == "Service") | .spec.port) = 8080' k8s/web.yml
```

```console
$ confq set k8s/web.yml spec.port 8080 --where kind=Service
k8s/web.yml:18  spec.port  changed
changed k8s/web.yml (1 line changed, 17 stay exactly as they are)
```

### A folder

`yq -i` with several files writes all of them into the first one, so it gets one call for each file:

<!-- not run: needs yq -->
```sh
find k8s -name '*.yml' -exec yq -i '(select(.kind == "Deployment") | .spec.replicas) = 3' {} \;
```

```console
$ confq set k8s spec.replicas 3 --where kind=Deployment
k8s/web.yml:6  spec.replicas  changed
1 value in 1 file changed
```

If one of the files is broken, confq changes none of them.

### One file for each document

<!-- not run: needs yq -->
```sh
yq --no-doc -s '.kind' k8s/web.yml
```

```console
$ confq split k8s/web.yml -o parts
created parts/deployment-web.yml
created parts/service-web.yml
the way back: confq combine parts --into k8s/web.yml
```

`confq combine` [puts them back](documents.md). With yq, you choose the names of the files with any expression.

### The YAML at the top of a Markdown file

<!-- not run: needs yq -->
```sh
yq -i --front-matter=process '.draft = false' page.md
```

```console
$ confq set page.md draft false
changed page.md (1 line changed, 5 stay exactly as they are)
```

## Where yq is the better choice

confq changes what is there and finds it with a path. yq has a whole language. Take yq for all of this:

<!-- not run: needs yq -->
```sh
yq '.services | length' shop.yml                            # count
yq '.services[] | select(.image | test("^nginx:"))' shop.yml  # regular expressions
yq '[.services[].image] | unique | sort' shop.yml           # collect, sort and leave out what is there twice
yq '.. | select(tag == "!!int")' k8s/web.yml                # ask for the kind of a value
```

If a file should also keep its blank lines, [yq-keep](https://github.com/Jwrede/yq-keep) and
[the ways with sed or patch](yq-blank-lines.md) do that with the expressions of yq. [The comparison](comparison.md) has the numbers.

---

Next: [change a value and keep the comments](changing-values.md)
