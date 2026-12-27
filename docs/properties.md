# Change a value in a .properties file

confq reads and changes the `.properties` files of Java, Spring and Gradle by the same rules as Java itself. A key such as `server.port` is
typed as it is in the file, without quotes.

<!-- file: shop.properties -->
```properties
# the shop
server.port = 8080
server.host: shop.example

! where the files are
files.path=D:\\shop\\new
greeting=Hello \
    you
servers[0].name=web
```

```console
$ confq get shop.properties server.port
8080
$ confq set shop.properties server.port 9090
changed shop.properties (1 line changed, 8 stay exactly as they are)
$ confq set shop.properties files.path 'D:\new\tab'
changed shop.properties (1 line changed, 8 stay exactly as they are)
$ confq get shop.properties:6
D:\new\tab
$ confq get shop.properties greeting
Hello you
```

You type the value as the program gets it, and confq writes it as Java needs it. The path above is `D:\\new\\tab` in the file now. With
`D:\new\tab`, Java would read a line break and a tab.

## One key is one name

For Java, the dots and brackets in a key mean nothing. So `server.port` is one key, and there is no map `server`. In what confq prints, such a
key has quotes, as in [INI files](ini.md#names-with-a-dot), and both forms work everywhere:

```console
$ confq paths shop.properties
"server.port"	9090
"server.host"	shop.example
"files.path"	D:\new\tab
greeting	Hello you
"servers[0].name"	web
$ confq set shop.properties 'servers[1].name' mail
note: shop.properties: servers[1].name is a new key
changed shop.properties (1 line added, 9 stay exactly as they are)
$ confq rename shop.properties server.host server.name
changed shop.properties (1 line changed, 9 stay exactly as they are)
```

`rename` takes the whole new key, with its dots. Only a key with a `"`, a `[` that has no number behind it, two dots in a row, a dot at its
start or end, or a `/` at its start needs quotes when you type it.

A new key stands below the last one and is written like it. `delete` takes a comment directly above the key with it, and all lines of the
value.

## The rules of Java

| In the file | What Java reads |
|---|---|
| `a=b`, `a: b`, `a b` | the key `a` with the value `b` |
| `a` | the key `a` with an empty value |
| `# a=b`, `! a=b` | a comment, but only at the start of a line |
| `a=b # c` | the value `b # c` |
| `a="b"` | the value `"b"`, with the quotes |
| `a=b\` and `  c` below it | the value `bc` |
| `a=\t\u00e4\q` | a tab, `ä` and `q` |
| `a\ b\:c=d` | the key `a b:c` |
| `a=b` and `a=c` below it | the value `c` |

Tests compare confq with `java.util.Properties` on thousands of random files, before and after each change.

confq writes `\\` for a `\`, `\n`, `\r`, `\t` and `\f`, and a `\` in front of a blank, `=` or `:` where Java would take it for something
else. All other characters that are not ASCII become `\u00E4`, because some programs read the file as ISO-8859-1 and others as UTF-8. If such
a character is already in a value, `get` says so in a note.

If a key is there twice, Java takes the last one. `get` and `set` do the same, `delete` takes all of them, because the one above would count
again, and `lint` finds them. `delete shop.properties:12` deletes only the one on line 12.

`\u` without four digits behind it is a mistake for Java, and it does not read the file at all. confq stops there too and names the line.

## Files with passwords

Many of these files have a password in them. The name decides if confq shows the values. They are hidden [as in `.env`
files](env.md#what-is-never-shown) if one of the words in the name is `application`, `bootstrap`, `gradle`, `local`, `secret`, `credential`,
`password`, `keystore`, `key`, `signing`, `database`, `datasource`, `db`, `jdbc` or `private`, some of them also with an `s` at the end. So
they are hidden in `application-prod.properties`, `gradle.properties` and `db.properties`, and shown in `messages.properties` and
`gradle-wrapper.properties`:

<!-- file: application.properties -->
```properties
spring.datasource.username=shop
spring.datasource.password=s3cret
```

```console
$ confq paths application.properties
note: only names are listed, because the values can be passwords, 'confq get FILE NAME' shows one
"spring.datasource.username"
"spring.datasource.password"
$ confq set application.properties spring.datasource.password other --dry-run
application.properties:2  "spring.datasource.password"  changed
dry run, nothing was written
```

From a pipe with `--language properties`, they are hidden too, because it has no name. With `--stdin`, a password is [not in your
command](env.md#a-password-that-is-not-in-your-command).

## What does not work

- Only `get`, `paths`, `set`, `delete`, `rename`, `sort`, `convert`, `lint`, `diff` and `log` know `.properties`. All other commands say so and change nothing,
  but `combine` takes the whole file as a text, and `merge` with three files joins its lines as git does.
- The file has to be UTF-8 or ASCII. A file in ISO-8859-1 with an `ä` in it is not read.
- A file with a map or a list of YAML below a key is read as YAML, as before version 1.8.
- Every value is a text, also `8080` and `true`. `${server.port}` stays as it is in the file.

---

Next: [change values in TOML](toml.md)
