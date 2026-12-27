# confq comment

Show and change comments, the data stays exactly the same.

```text
confq comment FILE PATH [TEXT] [OPTIONS]
confq comment FILE:LINE [TEXT] [OPTIONS]
```

Without `TEXT`, the comments above and beside the value are printed. What could be an old value or a password is left out, and a note says so.

`TEXT` is written beside the value, or with `--above` on lines of its own. It comes without the sign, because the file decides if that is #, `//` or ;. A comment that is there gets the new text and keeps its column. One above stays if it looks like a switched-off entry, a frame or a text about the whole file. `--add` puts `TEXT` below it. Beside a value in `.env` and INI, in the middle of a line and in a `.json` file without comments, no comment fits, and confq stops.

`--off` turns the entry with everything in it into comment lines. `--on` turns them back into the same bytes. If several comments have the entry, `FILE:LINE` is one.

`[*]`, `--where`, `--without`, a folder as `FILE` and `-` work as in `confq set`.

## Examples

<!-- file: compose.yml -->
```yaml
services:
  web:
    image: nginx:1.27   # the page
  db:
    image: postgres:17
name: shop
```

```console
$ confq comment compose.yml services.web.image
# the page
$ confq comment compose.yml services.web.image 'not newer than 1.29'
changed compose.yml (1 line changed, 5 stay exactly as they are)
$ confq comment compose.yml services.db 'The data of the shop' --above
changed compose.yml (1 line added, 6 stay exactly as they are)
$ confq comment compose.yml services.db --off --dry-run
--- compose.yml
+++ compose.yml (changed)
@@ -2,6 +2,6 @@
   web:
     image: nginx:1.27   # not newer than 1.29
   # The data of the shop
-  db:
-    image: postgres:17
+  # db:
+  #   image: postgres:17
 name: shop
dry run, nothing was written (2 lines changed, 5 stay exactly as they are)
$ confq comment compose.yml services.db --off
changed compose.yml (2 lines changed, 5 stay exactly as they are)
$ confq comment compose.yml services.db --on
changed compose.yml (2 lines changed, 5 stay exactly as they are)
$ confq comment compose.yml services.web.image --delete
changed compose.yml (1 line changed, 6 stay exactly as they are)
$ cat compose.yml
services:
  web:
    image: nginx:1.27
  # The data of the shop
  db:
    image: postgres:17
name: shop
```

The same comment in all files of a folder:

<!-- file: k8s/web.yml -->
```yaml
kind: Deployment
spec:
  replicas: 3
```

```console
$ confq comment k8s spec.replicas 'never less than 3' --where kind=Deployment
k8s/web.yml:3  spec.replicas  new comment
1 comment in 1 file changed
$ cat k8s/web.yml
kind: Deployment
spec:
  replicas: 3 # never less than 3
```

What stands beside a value, what stays above an entry, and which files take no comment is in [the guide](../comments.md).

## Flags

### `--beside`

On the line of the value, as without a flag.

### `--above`

On lines of its own above the entry.

### `--add`

Above, below the lines that are there.

### `--delete`

Remove the comment.

### `--off`

Turn the entry into comment lines.

### `--on`

Turn comment lines back into the entry.

### `--dry-run`

`-n`, `--dry-run`

Show the changed lines, write nothing.

### `--check`

Write nothing, exit code 1 for a change.

### `--files-from`

`--files-from <LIST>`

Read the names of the files here, `-` is a pipe.

### `--format`

`--format <text|json>`

How to show the answer.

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
