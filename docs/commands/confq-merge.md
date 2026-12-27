# confq merge

Merge two changed versions of a file.

```text
confq merge [--dry-run]
confq merge FILE [--ours PATH]... [--theirs PATH]... [--both PATH]...
confq merge BASE OURS THEIRS [-o FILE]
confq merge --install [--json] [--toml] | --uninstall [--global]
```

In the middle of a git conflict, give it only the file. confq looks at the entries and takes the changes of both sides, if it can prove that they do not touch each other. Otherwise it names the places where both sides changed the same, and writes nothing until `--ours` `PATH` or `--theirs` `PATH` says what to take for each of them. `--both` `PATH` is for a list to which both sides only added items. In a rebase, theirs is your own commit.

Without a file, it does this for every file with a conflict that it can read, and lists what is open in each of them.

With three files, `BASE` is the version that `OURS` and `THEIRS` come from. The result goes to standard output, with the marks of git (`<<<<<<<`) if a conflict is left. confq also names a place that neither side wrote, such as a key that is there twice. The exit code is 1 then, and if a conflict is left.

It reads YAML, JSON, TOML, `.env` and INI, and the comments stay. For a file that a program writes, such as `Cargo.lock`, it names the command that does it again.

`--install` lets git merge `*.yml` and `*.yaml` with confq in this repository, with `--json` also `*.json` and `*.jsonc`, with `--toml` also `*.toml`, with `--global` in all of yours. Your own rules in `.gitattributes` still count. Every line that changes is shown, and `--uninstall` takes the settings back.

## Examples

<!-- file: base.yml -->
```yaml
web:
  image: nginx:1.27
  replicas: 1
```

One side changes the number, and the other one the image in the line above it:

<!-- file: ours.yml -->
```yaml
web:
  image: nginx:1.27
  replicas: 3   # for the sale
```

<!-- file: theirs.yml -->
```yaml
web:
  image: nginx:1.29
  replicas: 1
```

```console
$ confq merge base.yml ours.yml theirs.yml
ours.yml: solved a conflict of git, all changes are in the file: web.image (theirs), web.replicas (ours)
web:
  image: nginx:1.29
  replicas: 3   # for the sale
```

The result can go into your file, the common version of two branches can come from git, and git can do all of this by itself:

<!-- not run: changes your files and the settings of git -->
```sh
confq merge base.yml ours.yml theirs.yml -o ours.yml
git show $(git merge-base main cache):a.yml | confq merge - my.yml new.yml
confq merge --install --global --dry-run
```

In the middle of a conflict, git knows the three versions already. The first call solves all files where nothing is open. The second one
names the places in one file that need a side, and the third one writes this file:

<!-- not run: needs a repository with a conflict -->
```sh
confq merge
confq merge compose.yml
confq merge compose.yml --theirs services.web.image --ours services.db
```

An example with its output, and when confq stops, is in [Solve a git conflict in a YAML, JSON or TOML file](../merge.md).

## Flags

### `--output`

`-o`, `--output <FILE>`

Write the result into a new file, or into `OURS`.

### `--ours`

`--ours <PATH>`

Take ours where both sides changed `PATH`.

### `--theirs`

`--theirs <PATH>`

Take theirs there.

### `--both`

`--both <PATH>`

Take the new items of both for a list.

### `--format`

`--format <text|json>`

How to show the open places.

### `--language`

`--language <NAME>`

What standard input is, such as toml or env.

### `--install`

Let git merge YAML files with confq.

### `--uninstall`

Let git merge them alone again.

### `--json`

With `--install`, JSON files too.

### `--toml`

With `--install`, TOML files too.

### `--global`

In all repositories of yours.

### `--dry-run`

`-n`, `--dry-run`

Write nothing, only show what is open or would change.
