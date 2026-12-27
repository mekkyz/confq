# confq validate

Compare files with the schemas of the programs that read them.

```text
confq validate FILE... [--schema FILE] [OPTIONS]
```

Names the line of each key or value that does not fit, and says what was probably meant. No message shows a value of your files, because it could be a password.

confq has these schemas inside and never goes online:

```text
Kubernetes 1.31 to 1.38   each object, by its apiVersion and kind
Compose                   files such as compose.yml
GitHub                    .github/workflows, action.yml, .github/dependabot.yml
GitLab                    .gitlab-ci.yml, *.gitlab-ci.yml and .gitlab/ci
Helm                      Chart.yaml
Kustomize 5.8             kustomization.yaml
Cargo                     Cargo.toml
Python                    pyproject.toml, with the tables of ruff, uv and others
```

`--schema` also takes the name of one of them, for a file with another name and for standard input: kubernetes, compose, github-workflow, github-action, github-dependabot, gitlab-ci, helm-chart, kustomization, cargo or pyproject.

A key of Kubernetes is only unknown if none of these versions has it, and a kind under a version that it never had or no longer has comes with the right one. The others get new keys at any time, so there a key that looks like no known one is only a note.

For other files, `--schema` names a JSON Schema, in JSON or YAML and in the drafts 4 to 2020-12. The files can be YAML, JSON, TOML, HCL, `.env` or INI. A file can also name its schema in a comment at its top:

```text
# yaml-language-server: $schema=schema.json
#:schema schema.json
```

For your own kinds of Kubernetes, the CustomResourceDefinitions among the files count by themselves. Nothing is called missing then, because the cluster can add it. With `--schema`, which names one or a folder with some, what they require has to be there.

Next to a `values.yaml`, `values.schema.json` is the schema, as in Helm. Nothing is called missing there, because `--set` can bring it. Notes name what has no schema and what could not be compared.

It also finds a name that is nowhere in the file, where the program refuses that: a job in needs, a stage of GitLab, a volume of a pod, or a network of Compose. If a Compose file can belong to other files, a note says so in place of findings, and a pipeline of GitLab with an include is left out.

In a workflow of GitHub and in a Compose file, it finds what waits for itself, and values that the program cannot read, such as a time of cron, a port, a size or a duration.

An object of Kubernetes without a name is found too. Only a Pod or a Job that is alone in its file can have none, because many programs start one from a file. Nothing is missing in patches of Kustomize, in tests of kuttl and Chainsaw, and where ytt adds something.

A comment such as `# confq: ignore unknown-key` allows a finding, as for lint, and in JSON `// confq: ignore unknown-key`.

If you name a folder, all `.yml` and `.yaml` files, `Cargo.toml` and `pyproject.toml` in it and below it are compared. A pattern such as `**/*.json` finds others. The exit code is 1 if something does not fit, so a build server can stop there. With `--strict`, it is also 1 if an object, a file or a part of a schema was not compared.

`--fix` repairs unknown keys and wrong values if only one thing can be meant. After each repair, the file is compared again, and a repair that brings another finding is not made. Look at it with `--fix` `--dry-run` first.

In a template (Helm, Jinja), only the keys and values that stand there are compared. What an action writes is not known, so nothing is called missing. A variable such as `${PORT}` and a placeholder such as `YOUR_KEY` or `<key>` can be any value. confq does not look at `format` in a schema, and not at the rules in the language CEL.

## Examples

For objects of Kubernetes, you only name the file or the folder:

<!-- file: k8s/web.yml -->
```yaml
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  replcias: 2
  selector:
    matchLabels: {app: web}
  template:
    metadata:
      labels: {app: web}
    spec:
      containers:
        - name: web
          image: nginx:1.29
          ports:
            - containerPort: "80"
---
apiVersion: example.com/v1
kind: Shop
```

```console
$ confq validate k8s
note: 1 object without a schema, not compared: example.com/v1 Shop
k8s/web.yml:6:3: replcias is no key of spec in a Deployment. Did you mean replicas? (unknown-key)
k8s/web.yml:17:30: spec.template.spec.containers[0].ports[0].containerPort is a text, but it has to be a whole number. Remove the quotes. (wrong-type)
2 findings in 1 file, compared with Kubernetes 1.31 to 1.38
```

The CustomResourceDefinition of such a kind counts by itself if it is among the files, and the last line names its file:

<!-- file: k8s/crds/shop.yml -->
```yaml
apiVersion: apiextensions.k8s.io/v1
kind: CustomResourceDefinition
metadata:
  name: shops.example.com
spec:
  group: example.com
  scope: Namespaced
  names: {kind: Shop, plural: shops}
  versions:
    - name: v1
      served: true
      storage: true
      schema:
        openAPIV3Schema:
          type: object
          properties:
            spec:
              type: object
              properties: {size: {type: integer}}
```

<!-- file: k8s/shop.yml -->
```yaml
apiVersion: example.com/v1
kind: Shop
metadata:
  name: books
spec:
  sizes: 3
---
apiVersion: v1
kind: Service
metadata:
  name: books
spec:
  type: Loadbalancer
  ports:
    - port: 80
---
apiVersion: extensions/v1beta1
kind: Ingress
metadata:
  name: books
```

```console
$ confq validate k8s
k8s/shop.yml:6:3: sizes is no key of spec in a Shop. Did you mean size? (unknown-key)
k8s/shop.yml:13:9: spec.type has a value that is not allowed. Did you mean LoadBalancer? (wrong-value)
k8s/shop.yml:17:13: There is no Ingress in extensions/v1beta1. The right apiVersion is networking.k8s.io/v1. (wrong-value)
k8s/web.yml:6:3: replcias is no key of spec in a Deployment. Did you mean replicas? (unknown-key)
k8s/web.yml:17:30: spec.template.spec.containers[0].ports[0].containerPort is a text, but it has to be a whole number. Remove the quotes. (wrong-type)
5 findings in 2 of 3 files, compared with Kubernetes 1.31 to 1.38 and k8s/crds/shop.yml
```

If the definitions are in another folder, `--schema` takes one as it is, or a folder with many. This fetches them all from a cluster:

<!-- not run: needs a cluster -->
```sh
kubectl get crds -o yaml > crds.yaml
confq validate k8s --schema crds.yaml
helm template . | confq validate -
```

### Repair typing mistakes

`--fix` writes the right word if only one thing can be meant, and `--fix --dry-run` shows it before. All else in the files stays as it is:

```console
$ confq validate k8s --fix --dry-run
--- k8s/shop.yml
+++ k8s/shop.yml (changed)
@@ -3,18 +3,18 @@
 metadata:
   name: books
 spec:
-  sizes: 3
+  size: 3
 ---
 apiVersion: v1
 kind: Service
 metadata:
   name: books
 spec:
-  type: Loadbalancer
+  type: LoadBalancer
   ports:
     - port: 80
 ---
-apiVersion: extensions/v1beta1
+apiVersion: networking.k8s.io/v1
 kind: Ingress
 metadata:
   name: books
--- k8s/web.yml
+++ k8s/web.yml (changed)
@@ -3,7 +3,7 @@
 metadata:
   name: web
 spec:
-  replcias: 2
+  replicas: 2
   selector:
     matchLabels: {app: web}
   template:
--fix would repair 4 findings in 2 files, nothing was written
k8s/shop.yml:6:3: sizes is no key of spec in a Shop. Did you mean size? (unknown-key)
k8s/shop.yml:13:9: spec.type has a value that is not allowed. Did you mean LoadBalancer? (wrong-value)
k8s/shop.yml:17:13: There is no Ingress in extensions/v1beta1. The right apiVersion is networking.k8s.io/v1. (wrong-value)
k8s/web.yml:6:3: replcias is no key of spec in a Deployment. Did you mean replicas? (unknown-key)
k8s/web.yml:17:30: spec.template.spec.containers[0].ports[0].containerPort is a text, but it has to be a whole number. Remove the quotes. (wrong-type)
5 findings in 2 of 3 files, compared with Kubernetes 1.31 to 1.38 and k8s/crds/shop.yml
$ confq validate k8s --fix
changed k8s/shop.yml (3 lines changed, 17 stay exactly as they are)
changed k8s/web.yml (1 line changed, 19 stay exactly as they are)
repaired 4 findings in 2 files
k8s/web.yml:17:30: spec.template.spec.containers[0].ports[0].containerPort is a text, but it has to be a whole number. Remove the quotes. (wrong-type)
1 finding in 1 of 3 files, compared with Kubernetes 1.31 to 1.38 and k8s/crds/shop.yml
```

It leaves out what has two answers. A name of a job or a service can be wrong where it is used or where it is given, and another version of
an object can need other keys. A repair that brings a new finding is not made either.

### Nothing left out

An object or a file without a schema is only a note. With `--strict`, it is exit code 1, and so is a `$ref` of your schema that leads nowhere:

<!-- file: k8s/other.yml -->
```yaml
apiVersion: example.org/v1
kind: Other
```

```console
$ confq validate k8s --strict
note: 1 object without a schema, not compared: example.org/v1 Other
k8s/web.yml:17:30: spec.template.spec.containers[0].ports[0].containerPort is a text, but it has to be a whole number. Remove the quotes. (wrong-type)
1 finding in 1 of 3 files, compared with Kubernetes 1.31 to 1.38 and k8s/crds/shop.yml
--strict: 1 object not compared
```

### Compose, GitHub and others

The files of Compose, GitHub, GitLab, Helm, Kustomize, Cargo and Python are known by their names. In a pipeline of GitLab, the stages and jobs have to be there too:

<!-- file: .gitlab-ci.yml -->
```yaml
stages: [build, test]

build:
  stage: biuld
  script:
    - make
    - echo Done: make
unit:
  stage: test
  needs: [build]
  scirpt: make test
```

```console
$ confq validate .gitlab-ci.yml
.gitlab-ci.yml:4:10: build.stage is no stage of this file. Did you mean build? (unknown-name)
.gitlab-ci.yml:7:7: build.script[1] is a map, but it has to be a text or a list. If the colon belongs to the text, write the whole text in quotes. (wrong-type)
.gitlab-ci.yml:11:3: scirpt is no key of unit. Did you mean script? (unknown-key)
3 findings in 1 file, compared with the schema for GitLab CI/CD
```

A Compose file and a workflow of GitHub can have more mistakes than a wrong key, such as services that wait for each other:

<!-- file: shop/compose.yml -->
```yaml
services:
  web:
    image: nginx:1.29
    ports: ["80800:80"]
    depends_on: [api]
  api:
    build: .
    network_mode: service:web
    stop_grace_period: 1 minute
  cache: {}
```

<!-- file: .github/workflows/test.yml -->
```yaml
on:
  push:
    branches: [main]
    branches-ignore: [old]
  schedule:
    - cron: "0 24 * * *"
jobs:
  test:
    runs-on: ubuntu-latest
    needs: lint
    steps:
      - {id: check, run: make}
      - {id: check, run: make test}
```

```console
$ confq validate shop/compose.yml .github/workflows
.github/workflows/test.yml:4:5: on.push.branches-ignore cannot stand beside branches. Write what is left out into branches, with a ! in front. (forbidden)
.github/workflows/test.yml:6:13: on.schedule[0].cron is no time that GitHub can read. The hour is a number from 0 to 23. (wrong-form)
.github/workflows/test.yml:10:12: jobs.test.needs is no job of this workflow. jobs has test. (unknown-name)
.github/workflows/test.yml:13:14: jobs.test.steps[1].id is also the id of steps[0]. Each step of a job needs an id of its own. (same-item)
shop/compose.yml:4:13: services.web.ports[0] is no port that Compose can read. A port is a number up to 65535 or a range such as 8000-8010, as in 8080:80 or 53:53/udp. (wrong-form)
shop/compose.yml:8:19: services.api.network_mode leads back to web. None of these can be the first one: web, api. Take a name out. (circle)
shop/compose.yml:9:24: services.api.stop_grace_period is no duration that Compose can read. A duration is a number with a unit such as s, m or h, as in 90s or 1m30s. (wrong-form)
shop/compose.yml:10:3: services.cache needs the key image or build. Add one of them. (missing-key)
8 findings in 2 files, compared with the Compose Specification and the schema for GitHub workflows
```

`--schema` names the schema of a file whose name says nothing, and of standard input:

<!-- not run: needs Docker -->
```sh
docker compose config | confq validate - --schema compose
```

### TOML and other formats

`Cargo.toml` and `pyproject.toml` have a schema too, and `confq validate .` finds them like the YAML files. You can also name one, or use a
pattern such as `'**/pyproject.toml'`:

<!-- file: pyproject.toml -->
```toml
[project]
name = "shop"
version = 1.4

[tool.ruff]
lin-length = 100

[tool.my-own-tool]
anything = true
```

```console
$ confq validate '**/pyproject.toml'
pyproject.toml:3:11: project.version is a number, but it has to be a text. Write it in quotes. (wrong-type)
pyproject.toml:6:1: lin-length is no key of tool.ruff. Did you mean line-length? (unknown-key)
2 findings in 1 file, compared with the schema for pyproject.toml
```

In `tool`, the tables of Black, coverage, Hatch, isort, maturin, mypy, PDM, Poetry, Pyright, pytest, Ruff, scikit-build, setuptools,
setuptools_scm and uv are compared, and all others are left alone.

### Your own schema

For your own files, you can write a JSON Schema. This one knows three keys:

<!-- file: schema.json -->
```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["image"],
  "properties": {
    "image": {"type": "string"},
    "ports": {"type": "array", "items": {"type": "string"}},
    "restart": {"enum": ["no", "always", "on-failure"]}
  }
}
```

<!-- file: web.yml -->
```yaml
image: nginx:1.29
port: ["80:80"]
restart: allways
```

```console
$ confq validate web.yml --schema schema.json
web.yml:2:1: port is no key of this file. Did you mean ports? (unknown-key)
web.yml:3:10: restart has a value that is not allowed. Did you mean always? (wrong-value)
2 findings in 1 file, compared with schema.json
```

The same works for TOML, HCL, `.env` and INI. In `.env` and INI files every value is a text, so `80` also fits where the schema wants a number.

`--ignore` leaves out rules, and `--format` writes JSON, SARIF or notes for a pull request on GitHub:

```console
$ confq validate web.yml --schema schema.json --ignore wrong-value --format github
::error file=web.yml,line=2,col=1,title=unknown-key::port is no key of this file. Did you mean ports?
1 finding in 1 file, compared with schema.json
```

A comment allows one finding, with the name of its rule. `# confq: ignore file unknown-key` counts for the whole file:

<!-- file: api.yml -->
```yaml
image: nginx:1.29
port: 80 # confq: ignore unknown-key # our own tool reads it
```

```console
$ confq validate api.yml --schema schema.json
no findings in 1 file, compared with schema.json
```

Many schemas are at [schemastore.org](https://www.schemastore.org). Download one and name it, or write a comment into the file:

<!-- not run: needs the internet -->
```sh
curl -fLO https://json.schemastore.org/pre-commit-config.json
confq validate .pre-commit-config.yaml --schema pre-commit-config.json
```

## Flags

### `--schema`

`--schema <FILE>`

A JSON Schema, CustomResourceDefinitions, or a name such as compose.

### `--format`

`--format <FORMAT>`

text, json, github, gitlab, sarif or junit.

### `--output`

`--output <FILE>`

Write the findings into this file.

### `--language`

`--language <NAME>`

What standard input is, such as toml or env.

### `--ignore`

`--ignore <RULE,...>`

Leave out the findings of these rules.

### `--exclude`

`--exclude <NAME,...>`

Leave out files and folders with these names, also patterns and paths such as `charts/*/templates`.

### `--strict`

Exit code 1 also if something was not compared.

### `--fix`

Repair typing mistakes that can only mean one thing.

### `--dry-run`

`-n`, `--dry-run`

With `--fix`: only show it, write nothing.
