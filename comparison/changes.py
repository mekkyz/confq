"""The tasks beside one changed value: delete, add, append, put in front and rename in real files, 1000 values, several files, a mistyped
path, .env, exact numbers, and what happens to the file itself. compare.py starts them and writes the numbers."""

import collections
import dataclasses
import functools
import json
import logging
import os
import pathlib
import re
import shlex
import statistics
import subprocess
import sys

import compare
from compare import yaml

FILE = compare.FILE
NEW_KEY, NEW_TEXT, NEW_ITEM = "new-key", "new-value", "new-item"
NAMES = {
    "delete": "Delete an entry with its comments",
    "add": "Add a key",
    "append": "Append to a list",
    "front": "Put an item in front",
    "rename": "Rename a key",
}


# ---- real files: the place of the change ----


@dataclasses.dataclass(frozen=True)
class Target:
    """What is changed. own: the lines that have to go or to change, spare: the blank lines beside them that may go too."""

    task: str
    path: tuple
    own: tuple = ()
    above: tuple = ()
    below: tuple = ()
    size: int = 0  # so many items has the list


def places(node, path, visits):
    """Every map and list in the block form that has one clear place."""
    if visits[id(node)] > 1:
        return
    if isinstance(node, yaml.MappingNode):
        if not node.flow_style:
            yield path, node
        names = collections.Counter(key.value for key, _ in node.value if isinstance(key, yaml.ScalarNode))
        for key, value in node.value:
            if key.tag == compare.TEXT and key.value != "<<" and names[key.value] == 1:
                yield from places(value, (*path, key.value), visits)
    elif isinstance(node, yaml.SequenceNode):
        if not node.flow_style:
            yield path, node
        for index, value in enumerate(node.value):
            yield from places(value, (*path, index), visits)


def has_alias(node, visits):
    return visits[id(node)] > 1 or any(has_alias(child, visits) for child in compare.children(node))


def last_line(node, data):
    """The end mark of a map or a list in the block form is only where the next entry starts."""
    if isinstance(node, yaml.ScalarNode):
        return max(compare.lines_of(node, data), default=node.start_mark.line)
    if node.flow_style or not node.value:
        return node.end_mark.line
    return max(last_line(child, data) for child in compare.children(node))


def is_blank(line):
    return not line.strip()


def is_comment(line):
    return line.lstrip().startswith("#")


def blank_run(text, line, step):
    found = []
    while 0 <= line < len(text) and is_blank(text[line]):
        found.append(line)
        line += step
    return tuple(found)


def entry_lines(key, value, is_first, text, data):
    """The lines of an entry with its comments, and the blank lines above and below. None if a person could argue about one of them."""
    start, column = key.start_mark.line, key.start_mark.column
    end = max(start, last_line(value, data))
    if text[start][:column].strip():
        return None
    below = blank_run(text, end + 1, 1)
    behind = end + 1 + len(below)
    if behind < len(text) and is_comment(text[behind]):
        # directly below, it could belong to this entry, and further to the right too
        if not below or len(text[behind]) - len(text[behind].lstrip()) > column:
            return None
    top = start
    while top and is_comment(text[top - 1]):
        top -= 1
    if top < start:
        same_column = all(len(line) - len(line.lstrip()) == column for line in text[top:start])
        is_heading = not below and behind < len(text) and len(text[behind]) - len(text[behind].lstrip()) >= column
        if is_first or not same_column or is_heading:
            return None
    return tuple(range(top, end + 1)), blank_run(text, top - 1, -1), below


def targets(task, document, data):
    """Every place in a file where the task has one clear answer."""
    visits, text = collections.Counter(), compare.lines(data)
    compare.visit(document, visits)
    comments = {index for index, line in enumerate(text) if compare.COMMENT.search(line)}
    for path, node in places(document, (), visits):
        if isinstance(node, yaml.SequenceNode):
            if task in ("append", "front") and all(compare.sort_of(item) == compare.SHORT and item.tag == compare.TEXT for item in node.value):
                yield Target(task, path, size=len(node.value))
            continue
        names = {key.value for key, _ in node.value}
        if task == "add" and NEW_KEY not in names:
            yield Target(task, path)
        for index, (key, value) in enumerate(node.value):
            if key.tag != compare.TEXT or key.value == "<<" or sum(other.value == key.value for other, _ in node.value) > 1:
                continue
            line = key.start_mark.line
            if task == "rename" and key.value + "-new" not in names and key.end_mark.line == line and re.fullmatch(r"[\w./ -]+", key.value):
                yield Target(task, (*path, key.value), own=(line,))
            if task == "delete" and len(node.value) > 1 and not has_alias(value, visits):
                found = entry_lines(key, value, index == 0, text, data)
                if found and comments & set(found[0]):
                    yield Target(task, (*path, key.value), *found)


def choose(case, task, seed):
    """The place with the smallest checksum, so that everybody gets the same one."""
    (document,) = compare.compose(case.data, "1.1")
    order = lambda target: compare.sha256(f"{seed} {task} {case.name} {json.dumps(target.path)}".encode())
    return min(targets(task, document, case.data), key=order, default=None)


def change_nodes(target):
    """The same change in the nodes, for the data that every tool has to reach."""

    def change(documents):
        *parents, last = target.path or (None,)
        if target.task in ("delete", "rename"):
            node = compare.find(documents, 0, parents)
            pair = next(pair for pair in node.value if pair[0].value == last)
            if target.task == "delete":
                node.value.remove(pair)
            else:
                pair[0].value = last + "-new"
            return
        node = compare.find(documents, 0, target.path)
        if target.task == "add":
            node.value.append((yaml.ScalarNode(compare.TEXT, NEW_KEY), yaml.ScalarNode(compare.TEXT, NEW_TEXT)))
        else:
            node.value.insert(0 if target.task == "front" else target.size, yaml.ScalarNode(compare.TEXT, NEW_ITEM))

    return change


def comments_of(text):
    return collections.Counter(match.group().rstrip() for line in text for match in [compare.COMMENT.search(line)] if match)


def count(before, after, target):
    """The other lines that are gone or new, and the comments that are lost or left behind."""
    old, new = compare.lines(before), compare.lines(after)
    if target.task != "delete":
        more = 0 if target.task == "rename" else 1
        found = compare.count(before, after, target.own, more)
        return {"other lines": found["other lines"], "comments lost": found["comments lost"], "comments left": 0}
    ways = []
    for spare in ((), target.above, target.below, target.above + target.below):
        rest = [line for index, line in enumerate(old) if index not in target.own + spare]
        kept = compare.common(rest, new)
        ways.append(max(len(rest) - kept, len(new) - kept))
    rest = comments_of(line for index, line in enumerate(old) if index not in target.own)
    now, own = comments_of(new), comments_of(old[index] for index in target.own)
    return {"other lines": min(ways), "comments lost": (rest - now).total(), "comments left": ((now - rest) & own).total()}


# ---- real files: the commands ----


def quoted(command):
    return shlex.join(command)


def change_commands(case, target):
    """The best commands that the documentation of each tool gives. None: it has no command for this."""
    task, path = target.task, target.path
    dots, parent, last = compare.dots(path), path[:-1], path[-1] if path else None
    text, item, new_key = json.dumps(NEW_TEXT), json.dumps(NEW_ITEM), json.dumps(NEW_KEY)
    renamed = json.dumps(f"{last}-new", ensure_ascii=False)
    old_key = json.dumps(last, ensure_ascii=False)
    root, inside = "." if not path else dots, "" if not path else dots
    above = "." if not parent else compare.dots(parent)
    in_fig, in_yerba = compare.in_fig, compare.selector
    with_entries = f"{above} |= with_entries(if .key == {old_key} then .key = {renamed} else . end)"
    in_yq = {
        "delete": f"del({dots})",
        "add": f"{'.' if not path else dots}[{new_key}] = {text}",
        "append": f"{root} += [{item}]",
        "front": f"{root} = [{item}] + {root}",
        "rename": f"({dots} | key) = {renamed}",
    }[task]
    in_jq = {**dict.fromkeys(("delete", "add", "append", "front"), in_yq), "rename": with_entries}[task]
    in_stury = [["stury", "edit", "-i", in_jq, FILE]]
    if task == "rename":
        in_stury.append(["stury", "edit", "-i", "--sq", f"rename input{inside_of_sq(path)} -> {renamed}", FILE])
    in_yqr = {
        "delete": [f"del({dots})"],
        "add": [in_yq],
        "append": [f"{root} += {item}"],
        "front": [f"{root} += {item}", f"move({root}; {target.size}; 0)"],
        "rename": [f"key({dots}) = {renamed}"],
    }[task]
    this = "$this" + inside.removeprefix(".")
    entries = "$this" if not parent else "$this" + compare.dots(parent)[1:]
    in_dasel = {
        "delete": f"{entries} = {entries}.entries().filter(key != {old_key}).fromEntries()",
        "add": f"{this} = {{{this}..., {new_key}: {text}}}",
        "append": f"{this} = [{this}..., {item}]",
        "front": f"{this} = [{item}, {this}...]",
        "rename": f'{entries} = {entries}.entries().map(if (key == {old_key}) {{ {{"key": {renamed}, "value": value}} }} else {{ $this }}).fromEntries()',
    }[task]
    ruamel = {
        "delete": ("--delete", path, None),
        "add": ("--insert", (*path, NEW_KEY), NEW_TEXT),
        "append": ("--insert", (*path, target.size), NEW_ITEM),
        "front": ("--insert", (*path, 0), NEW_ITEM),
        "rename": ("--rename", path, f"{last}-new"),
    }[task]
    ruamel = ["ruamel_set.py", ruamel[0], FILE, "0", json.dumps(ruamel[1]), json.dumps(ruamel[2])]
    one_yq, patch = shlex.quote(in_yq), f"patch -s --no-backup-if-mismatch {FILE}"
    return {
        "confq": [
            {
                "delete": ["confq", "delete", "--", FILE, compare.pointer(path)],
                "add": ["confq", "set", "--text", "--create", "--", FILE, compare.pointer((*path, NEW_KEY)), NEW_TEXT],
                "append": ["confq", "set", "--text", "--", FILE, compare.pointer((*path, "-")), NEW_ITEM],
                "front": ["confq", "set", "--text", "--first", "--", FILE, compare.pointer((*path, "-")), NEW_ITEM],
                "rename": ["confq", "rename", "--", FILE, compare.pointer(path), f"{last}-new"],
            }[task]
        ],
        "yq": [["yq", "-i", in_yq, FILE]],
        "yq, best layout": [["yq", "-i", *flags, in_yq, FILE] for flags in compare.YQ_LAYOUTS],
        "yq-keep": [["yq-keep", in_yq, FILE]],
        "yq twice, then diff and patch": [
            command
            for flag in ("-B", "-u")
            for command in compare.with_layouts(f"yq LAYOUT {one_yq} {FILE} > new.yml && yq LAYOUT . {FILE} | diff {flag} - new.yml | {patch}")
        ],
        "yqr": [" && ".join(quoted(["yqr", "-i", change, FILE]) for change in in_yqr)],
        # edikt has no command for a new name, so this is a copy without the old entry
        "edikt": [["edikt", "-i", in_yq if task != "rename" else f"{compare.dots((*parent, f'{last}-new'))} = {dots} | del({dots})", FILE]],
        "fig": [
            {
                "delete": ["fig", "delete", "--", FILE, in_fig(path)],
                "add": ["fig", "insert", "--string", "--", FILE, in_fig((*path, NEW_KEY)), NEW_TEXT],
                "append": ["fig", "insert", "--string", "--", FILE, in_fig(path) + "[-]", NEW_ITEM],
                "front": ["fig", "insert", "--string", "--", FILE, in_fig(path) + "[0]", NEW_ITEM],
                "rename": ["fig", "rename", "--", FILE, in_fig(path), f"{last}-new"],
            }[task]
        ],
        "stury": in_stury,
        "yaml-rt": [
            {
                "delete": ["yaml-rt", "remove", "-i", "--", compare.pointer(path), FILE],
                "add": ["yaml-rt", "add", "-i", f"--value={NEW_TEXT}", "--", compare.pointer((*path, NEW_KEY)), FILE],
                "append": ["yaml-rt", "add", "-i", f"--value={NEW_ITEM}", "--", compare.pointer((*path, "-")), FILE],
                "front": ["yaml-rt", "add", "-i", f"--value={NEW_ITEM}", "--", compare.pointer((*path, 0)), FILE],
                "rename": ["yaml-rt", "rename-key", "-i", f"--to={last}-new", "--", compare.pointer(path), FILE],
            }[task]
        ],
        "yerba": [
            {
                "delete": ["yerba", "delete", "--", FILE, in_yerba(path)],
                "add": ["yerba", "insert", "--", FILE, in_yerba((*path, NEW_KEY)), NEW_TEXT],
                "append": ["yerba", "insert", "--", FILE, in_yerba(path), NEW_ITEM],
                "front": ["yerba", "insert", "--at", "0", "--", FILE, in_yerba(path), NEW_ITEM],
                "rename": ["yerba", "rename", "--", FILE, in_yerba(path), ".".join(filter(None, (in_yerba(parent), f"{last}-new")))],
            }[task]
        ],
        "yq (Python)": [
            ["python-yq", "-i", "-Y", "-w", "0", "--yml-out-ver", "1.2", *flags, in_jq, FILE] for flags in ([], ["--indentless"])
        ],
        "ruamel.yaml": [ruamel],
        "ruamel.yaml, best layout": [[*ruamel, *map(str, case.layout)]],
        "dasel": [compare.Piped(("dasel", "-i", "yaml", "--root", in_dasel), new_file=True)],
    }


def inside_of_sq(path):
    return "".join(f"[{json.dumps(step, ensure_ascii=False)}]" for step in path)


def attempt(command, case, target, wanted):
    with compare.fresh_folder() as folder:
        file = pathlib.Path(folder, FILE)
        file.write_bytes(case.data)
        outcome = compare.run(command, folder)
        after = file.read_bytes() if file.exists() else b""
    row = {"command": compare.shown(command), **compare.judge(case.data, after, outcome, wanted)}
    return row | count(case.data, after, target) if compare.is_right(row) else row


def rank(row):
    return *compare.rank(row), row.get("comments left", 0)


def examine(case, seed):
    """All five changes in one real file, each at a place that the checksum chooses."""
    rows = []
    for task in NAMES:
        target = choose(case, task, seed)
        if not target:
            continue
        wanted = compare.expected(case.data, change_nodes(target))
        for tool, commands in change_commands(case, target).items():
            row = min((attempt(command, case, target, wanted) for command in commands), key=rank)
            rows.append({"file": case.name, "task": task, "tool": tool, **row})
    return rows


# ---- 1000 values in one call ----

MANY = 1000


def many_values(number=MANY, tag="1.0"):
    """A Compose file with comments and blank lines, and one image for each service."""
    service = "  part-{0:04}:\n    image: shop/part:{1}   # part {0}\n    ports:\n    - \"{2}:80\"\n    replicas: 2\n\n"
    return ("# The shop\nservices:\n" + "".join(service.format(index, tag, 10_000 + index) for index in range(number))).encode()


def many_commands():
    new = "shop/part:2.0"
    return {
        "confq": f"confq set {FILE} 'services[*].image' {new}",
        "yq": f"yq -i '.services[].image = \"{new}\"' {FILE}",
        "yq writes for sed": f"yq '.services[].image | (line | tostring) + \"s|image: [^ ]*|image: {new}|\"' {FILE} | sed -i -f - {FILE}",
        "yq-keep": f"yq-keep '.services[].image = \"{new}\"' {FILE}",
        "yqr": None,
        "edikt": f"edikt -i '(.services | .[]).image = \"{new}\"' {FILE}",
        "fig": f"fig patch {FILE} patch.yml",
        "stury": f"stury edit -i '.services[].image = \"{new}\"' {FILE}",
        "yaml-rt": f"yaml-rt replace -i --value={new} --query '$.services[*].image' {FILE}",
        "yerba": f"yerba set --all {FILE} 'services.*.image' {new}",
        "yq (Python)": f"python-yq -i -Y -w 0 '.services[].image = \"{new}\"' {FILE}",
        "ruamel.yaml, best layout": f"ruamel_set.py --each {FILE} 0 '[\"services\", \"image\"]' '\"{new}\"' 2 0",
        "dasel": f"dasel -i yaml --root 'services = services.mapValues({{$this..., \"image\": \"{new}\"}})' < {FILE} > new.yml && mv new.yml {FILE}",
    }


def many_task(repeats, limit):
    """The time and the result, with the tools in another order each time."""
    before, after = many_values(), many_values(tag="2.0")
    wanted = {version: compare.meanings(compare.compose(after, version), version) for version in compare.READERS}
    own = tuple(range(3, 3 + 6 * MANY, 6))
    commands = many_commands()
    rows = {tool: {"task": "many", "tool": tool, "command": command, "seconds": []} for tool, command in commands.items()}
    waiting = [tool for tool in commands if commands[tool]]
    for tool in commands.keys() - set(waiting):
        rows[tool]["result"] = "cannot"
    with compare.fresh_folder() as folder:
        file = pathlib.Path(folder, FILE)
        patch = "services:\n" + "".join(f"  part-{index:04}:\n    image: shop/part:2.0\n" for index in range(MANY))
        for turn in range(repeats):
            for tool in waiting[turn % len(waiting) :] + waiting[: turn % len(waiting)]:
                row = rows[tool]
                if row.get("result", "right") != "right" or max(row["seconds"], default=0) > 5:
                    continue
                file.write_bytes(before)
                pathlib.Path(folder, "patch.yml").write_text(patch)
                outcome = compare.run(commands[tool], folder, limit=limit)
                row["seconds"].append(outcome.seconds)
                if turn == 0:
                    row |= compare.judge(before, file.read_bytes(), outcome, wanted, own)
                    if outcome.code is None:
                        row["result"] = f"over {limit} s"
    return list(rows.values())


# ---- several files, and a mistyped path ----

GOOD = b"web:\n  image: nginx:1.27   # the page\n\n  tty: true\n"
BROKEN = b"web:\n  image: nginx:1.27   # the page\n bad: [\n"
THREE = ("a.yml", "b.yml", "c.yml")


def each(command):
    return " && ".join(command.replace(FILE, name) for name in THREE)


def folder_commands():
    """A tool that takes one file at a time gets a line with && between the calls."""
    change, names = "'.web.image = \"new\"'", " ".join(THREE)
    return {
        "confq": "confq set '*.yml' web.image new",
        "yq": each(f"yq -i {change} {FILE}"),
        "yq-keep": f"yq-keep {change} {names}",
        "yqr": each(f"yqr -i {change} {FILE}"),
        "edikt": f"edikt -i {change} {names}",
        "fig": each(f"fig set {FILE} web.image new"),
        "stury": f"stury edit -i {change} {names}",
        "yaml-rt": "yaml-rt replace -i --value=new /web/image .",
        "yerba": "yerba set '*.yml' web.image new",
        "yq (Python)": f"python-yq -i -Y {change} {names}",
    }


def in_three_files(command, contents):
    with compare.fresh_folder() as folder:
        for name, content in zip(THREE, contents):
            pathlib.Path(folder, name).write_bytes(content)
        outcome = compare.run(command, folder)
        after = [pathlib.Path(folder, name).read_bytes() for name in THREE]
    return outcome, sum(b"image: new" in new or b'image: "new"' in new for new in after), after


def folder_task():
    for tool, command in folder_commands().items():
        _, all_good, _ = in_three_files(command, [GOOD] * 3)
        outcome, changed, after = in_three_files(command, [GOOD, BROKEN, GOOD])
        row = {"task": "folder", "tool": tool, "command": command, "good files": all_good, "changed": changed, "code": outcome.code}
        yield {**row, "broken file": "the same" if after[1] == BROKEN else "changed", "names it": "b.yml" in outcome.errors + outcome.output}


SHOP = b"services:\n  web:\n    image: nginx:1.27\n    tty: true\n  db:\n    image: postgres:17\n"
MISTAKES = {"wrong map": ("services", "wbe", "image"), "wrong key": ("services", "web", "imgae")}


def typo_commands(path):
    """The usual command of each tool, and the strict one if there is another."""
    dots, pointer = "." + ".".join(path), compare.pointer(path)
    change = f"'{dots} = \"new\"'"
    patch = json.dumps([{"op": "replace", "path": pointer, "value": "new"}])
    return {
        "confq": f"confq set {FILE} {dots[1:]} new",
        "yq": f"yq -i {change} {FILE}",
        "yq-keep": f"yq-keep {change} {FILE}",
        "yqr": f"yqr -i {change} {FILE}",
        "edikt": f"edikt -i {change} {FILE}",
        "edikt --no-vivify": f"edikt -i --no-vivify {change} {FILE}",
        "fig set": f"fig set {FILE} {dots[1:]} new",
        "fig replace": f"fig replace {FILE} {dots[1:]} new",
        "stury": f"stury edit -i {change} {FILE}",
        "stury with a JSON Patch": f"echo '{patch}' | stury edit -i --patch - {FILE}",
        "yaml-rt replace": f"yaml-rt replace -i --value=new {pointer} {FILE}",
        "yaml-rt add": f"yaml-rt add -i --value=new {pointer} {FILE}",
        "yerba": f"yerba set {FILE} {dots[1:]} new",
        "yq (Python)": f"python-yq -i -Y {change} {FILE}",
    }


def typo_task():
    for mistake, path in MISTAKES.items():
        for tool, command in typo_commands(path).items():
            with compare.fresh_folder() as folder:
                file = pathlib.Path(folder, FILE)
                file.write_bytes(SHOP)
                outcome = compare.run(command, folder)
                after = file.read_bytes()
            said = outcome.errors + outcome.output
            if outcome.code and after == SHOP:
                result = "stops"
            elif after == SHOP:
                result = "nothing, and no error"
            else:
                result = "a new key, and a note" if path[-1] in said or path[1] in said else "a new key"
            if outcome.code and "services.web.image" in said:
                result += ", names the right path"
            yield {"task": "typo", "mistake": mistake, "tool": tool, "command": command, "result": result, "output": said[:300]}


# ---- .env ----

ENV = b"""# the shop
PORT=8080
NAME="my shop"

DATABASE_URL=postgres://db/shop # the main one
export REGION=eu
PASSWORD='old'
LAST=1
"""
ENV_CHANGES = {
    "quotes": ("NAME", "our shop"),
    "comment": ("DATABASE_URL", "postgres://new/shop"),
    "export": ("REGION", "us"),
    "dollar": ("PASSWORD", "pa$word"),
    "quote inside": ("PASSWORD", "it's"),
}
ENV_HEADS = {
    "quotes": "Value with quotes",
    "comment": "Comment beside it",
    "export": "`export`",
    "dollar": "New value `pa$word`",
    "quote inside": "New value `it's`",
}


def env_commands(kind):
    """fig and edikt write a value as it is given, so they get it in quotes too. The best attempt counts."""
    name, value = ENV_CHANGES[kind]
    in_quotes = f"'{value}'" if "$" in value else f'"{value}"'
    program = f".{name} = {json.dumps(value)}"
    edikt = [("." + name, value), ("." + name, in_quotes), (f'.["export {name}"]', value)]
    return {
        "confq": [["confq", "set", "--text", "--", ".env", name, value]],
        "stury": [["stury", "edit", "-i", "--arg", "new", value, f".{name} = $new", ".env"]],
        "fig": [
            ["fig", "set", "--string", "--", ".env", name, value],
            ["fig", "set", "--raw", "--", ".env", name, in_quotes],
        ],
        "edikt": [["edikt", "-i", "--arg", "new", text, f"{place} = $new", ".env"] for place, text in edikt],
        "yq": [["yq", "-i", "-p", "props", "-o", "props", *flags, program, ".env"] for flags in ([], ["--properties-separator", "="])],
    }


def read_by_bash(file):
    """The variables that a script has after `. ./.env`."""
    names = ["PORT", "LAST", *dict.fromkeys(name for name, _ in ENV_CHANGES.values())]
    script = "set -a; . ./.env || exit 1; for name; do [[ -v $name ]] && printf '%s=%s\\0' \"$name\" \"${!name}\"; done; true"
    done = subprocess.run(
        ["bash", "-c", script, "bash", *names], cwd=file.parent, env={"PATH": compare.USUAL_PLACES}, capture_output=True, text=True, timeout=20
    )
    return dict(part.split("=", 1) for part in done.stdout.split("\0") if part) if done.returncode == 0 and not done.stderr else None


@functools.cache
def dotenv():
    sys.path.insert(0, str(compare.unpack("python-dotenv")))
    import dotenv

    logging.disable(logging.WARNING)  # what it cannot read is counted below
    return dotenv


def read_by_python(file):
    return dict(dotenv().dotenv_values(file))


def judge_env(command, kind):
    name, value = ENV_CHANGES[kind]
    with compare.fresh_folder() as folder:
        file = pathlib.Path(folder, ".env")
        file.write_bytes(ENV)
        wanted = {reader: read(file) | {name: value} for reader, read in (("bash", read_by_bash), ("python-dotenv", read_by_python))}
        outcome = compare.run(command, folder, file=".env")
        after = file.read_bytes()
        found = {"bash": read_by_bash(file), "python-dotenv": read_by_python(file)}
    old, new = compare.lines(ENV), compare.lines(after)
    line = next(index for index, text in enumerate(old) if text.removeprefix("export ").startswith(name + "="))
    rest = old[:line] + old[line + 1 :]
    row = {"command": compare.shown(command), "not right for": [reader for reader in wanted if found[reader] != wanted[reader]]}
    row["other lines"] = max(len(rest), len(new) - 1) - compare.common(rest, new)
    row["comments lost"] = (comments_of(old) - comments_of(new)).total()
    row["result"] = "refused" if outcome.code and after == ENV else "wrong" if row["not right for"] else "right"
    return row


def env_task():
    order = lambda row: (("right", "refused", "wrong").index(row["result"]), len(row["not right for"]), row["other lines"], row["comments lost"])
    for kind in ENV_CHANGES:
        for tool, commands in env_commands(kind).items():
            yield {"task": "env", "kind": kind, "tool": tool, **min((judge_env(command, kind) for command in commands), key=order)}


# ---- exact numbers ----

LONG_NUMBER, VERSION = "12345678901234567890", "1.10"
IN_YAML = f"id: {LONG_NUMBER}\nversion: {VERSION}\nport: 80\n".encode()
IN_JSON = f'{{\n  "id": {LONG_NUMBER},\n  "version": {VERSION},\n  "port": 80\n}}\n'.encode()


def number_commands():
    change = "'.port = 81'"
    both = {
        "confq": "confq set FILE port 81",
        "yq": f"yq -i {change} FILE",
        "edikt": f"edikt -i {change} FILE",
        "fig": "fig set FILE port 81",
        "stury": f"stury edit -i {change} FILE",
    }
    in_yaml = {
        **both,
        "yq-keep": f"yq-keep {change} FILE",
        "yqr": f"yqr -i {change} FILE",
        "yaml-rt": "yaml-rt replace -i --value=81 /port FILE",
        "yerba": "yerba set --plain FILE port 81",
        "yq (Python)": f"python-yq -i -Y {change} FILE",
        "ruamel.yaml, best layout": "ruamel_set.py FILE 0 '[\"port\"]' 81 2 0",
        "dasel": "dasel -i yaml --root 'port = 81' < FILE > new.yml && mv new.yml FILE",
    }
    in_json = {
        **both,
        "jq": f"jq {change} FILE > new.json && mv new.json FILE",
        "dasel": "dasel -i json --root 'port = 81' < FILE > new.json && mv new.json FILE",
    }
    return {"YAML": in_yaml, "JSON": in_json}


def number_task():
    for language, commands in number_commands().items():
        data, name = (IN_YAML, FILE) if language == "YAML" else (IN_JSON, "f.json")
        for tool, command in commands.items():
            command = command.replace("FILE", name)
            with compare.fresh_folder() as folder:
                file = pathlib.Path(folder, name)
                file.write_bytes(data)
                outcome = compare.run(command, folder)
                after = file.read_text(errors="replace")
            found = dict(re.findall(r'"?(\w+)"?: *([^\s,]+)', after))
            row = {"task": "numbers", "language": language, "tool": tool, "command": command, "id": found.get("id"), "version": found.get("version")}
            is_done = outcome.code == 0 and found.get("port") == "81"
            yield {**row, "result": "done" if is_done else "refused" if after.encode() == data else "wrong", "message": outcome.errors[:200]}


# ---- the file itself ----


def file_commands(number=1):
    path, value = f"services.part-{number:04}.replicas", 7
    dots = f".services[\"part-{number:04}\"].replicas"
    return {
        "confq": f"confq set {FILE} {path} {value}",
        "yq": f"yq -i '{dots} = {value}' {FILE}",
        "yq-keep": f"yq-keep '{dots} = {value}' {FILE}",
        "yqr": f"yqr -i '{dots} = {value}' {FILE}",
        "edikt": f"edikt -i '{dots} = {value}' {FILE}",
        "fig": f"fig set {FILE} {path} {value}",
        "stury": f"stury edit -i '{dots} = {value}' {FILE}",
        "yaml-rt": f"yaml-rt replace -i --value={value} /{path.replace('.', '/')} {FILE}",
        "yerba": f"yerba set --plain {FILE} {path} {value}",
        "yq (Python)": f"python-yq -i -Y -w 0 '{dots} = {value}' {FILE}",
    }


def another_owner(file):
    """Gives the file to somebody else, or at least to another group of this person. None if neither is possible."""
    if os.geteuid() == 0:
        os.chown(file, 1234, 1234)
        return 1234, 1234
    for group in os.getgroups():
        if group != file.stat().st_gid:
            os.chown(file, -1, group)
            return os.geteuid(), group
    return None


def changed_at(data, number):
    """Is the value of this service the new one?"""
    try:
        services = yaml.load(data, Loader=yaml.CSafeLoader)["services"]
        return services[f"part-{number:04}"]["replicas"] == 7
    except (yaml.YAMLError, KeyError, TypeError):
        return False


def at_the_same_time(first, second, data):
    """Starts both commands at once. How many of the two changes are in the file, and did one of the two say that it failed?"""
    with compare.fresh_folder() as folder:
        file = pathlib.Path(folder, FILE)
        file.write_bytes(data)
        environment = {"PATH": f"{compare.OUTPUT / 'programs'}:{compare.USUAL_PLACES}", "HOME": folder, "TMPDIR": folder, "LC_ALL": "C.UTF-8"}
        start = lambda command: subprocess.Popen(
            ["bash", "-c", command], cwd=folder, env=environment, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
        )
        codes = [process.wait(timeout=60) for process in [start(first), start(second)]]
        after = file.read_bytes()
    return changed_at(after, 1) + changed_at(after, 2), any(codes)


def file_task(rounds):
    data = many_values(200)
    others = file_commands(2)
    for tool, command in file_commands().items():
        row = {"task": "file", "tool": tool, "command": command}
        with compare.fresh_folder() as folder:
            real, link = pathlib.Path(folder, "real.yml"), pathlib.Path(folder, FILE)
            real.write_bytes(data)
            link.symlink_to(real.name)
            outcome = compare.run(command, folder)
            row["link"] = "refused" if outcome.code else "yes" if link.is_symlink() and changed_at(real.read_bytes(), 1) else "no"
        with compare.fresh_folder() as folder:
            file = pathlib.Path(folder, FILE)
            file.write_bytes(data)
            owner = another_owner(file)
            file.chmod(0o640)
            outcome = compare.run(command, folder)
            now = file.stat()
            row["mode"] = "refused" if outcome.code else "yes" if now.st_mode & 0o7777 == 0o640 else f"no, {now.st_mode & 0o7777:o}"
            row["owner"] = "-" if not owner else "refused" if outcome.code else "yes" if (now.st_uid, now.st_gid) == owner else "no"
        results = [at_the_same_time(command, others[tool], data) for _ in range(rounds)]
        row |= {"rounds": rounds, "both": sum(kept == 2 for kept, _ in results)}
        row["lost without a word"] = sum(kept < 2 and not failed for kept, failed in results)
        yield row


# ---- all of it ----


def run(cases, seed, pool, is_complete):
    """cases: the files with one document. The parts with a time come last and alone."""
    rows = [row for found in pool.map(examine, cases, [seed] * len(cases)) for row in found]
    rows += [*folder_task(), *typo_task(), *env_task(), *number_task(), *file_task(50 if is_complete else 5)]
    return rows


# ---- the tables ----


def of_task(rows, task):
    return [row for row in rows if row["task"] == task]


def is_exact(row):
    return compare.is_exact(row) and not row["comments lost"] and not row["comments left"]


def real_tables(rows):
    tools = {}
    for row in rows:
        if row["task"] in NAMES:
            tools.setdefault(row["tool"], {}).setdefault(row["task"], []).append(row)
    best_first = lambda item: (-sum(is_exact(row) for found in item[1].values() for row in found), item[0].lower())
    exact, right = [], []
    for tool, found in sorted(tools.items(), key=best_first):
        exact.append([tool, *(compare.share(found.get(task, []), is_exact) for task in NAMES)])
        behind = sum(bool(row.get("comments left")) for row in found.get("delete", []))
        lost = sum(bool(row.get("comments lost")) for part in found.values() for row in part)
        right.append([tool, *(compare.right_cell(found.get(task, [])) for task in NAMES), behind, lost])
    head = ["Tool", *NAMES.values()]
    about = "The same changes, but only the data counts here:\n"
    return "\n".join(
        [compare.table(head, exact), about, compare.table([*head, "Comment of the deleted entry left", "Other comments lost"], right)]
    )


def example_block(rows, heading):
    """One command of each kind in a block that can be opened."""
    found = {}
    for row in rows:
        if row.get("command"):
            found.setdefault(heading(row), row["command"])
    commands = "\n\n".join(f"# {name}\n{command}" for name, command in found.items())
    return f"<details><summary>One example of every command</summary>\n\n```text\n{commands}\n```\n\n</details>\n"


def many_table(rows, quiet):
    order = lambda row: (row["result"] == "cannot", not compare.is_right(row), statistics.median(row["seconds"] or [0]) if quiet else 0, row["tool"].lower())
    result = []
    for row in sorted(rows, key=order):
        if row["result"] == "cannot":
            result.append([row["tool"], "not in one call", "-", "-"])
            continue
        time = "-" if not quiet or not compare.is_right(row) else compare.time_cell(row["seconds"])
        result.append([row["tool"], row["result"], row.get("other lines", "-"), time])
    note = "" if quiet else "\nThere are no times here, because the computer was busy with other work.\n"
    return compare.table(["Tool", "Data", "Other lines changed", "Time"], result) + note


def folder_table(rows):
    result = []
    for row in rows:
        if row["good files"] < 3:
            result.append([row["tool"], f"{row['good files']} of 3", "-", "-"])
            continue
        others = ("none", "1 of 2", "both")[min(row["changed"], 2)]
        result.append([row["tool"], "3 of 3", others, "yes" if row["code"] and row["names it"] else "no"])
    result.sort(key=lambda cells: (("none", "both", "1 of 2", "-").index(cells[2]), cells[0].lower()))
    return compare.table(["Tool", "Three good files: changed", "One is broken: the other two changed", "Error with the name of the file"], result)


def typo_table(rows):
    found = {}
    for row in rows:
        found.setdefault(row["tool"], {})[row["mistake"]] = row["result"]
    cells = [[tool, *(results[mistake] for mistake in MISTAKES)] for tool, results in found.items()]
    cells.sort(key=lambda line: (-sum(cell.startswith("stops") for cell in line[1:]), -sum("right path" in cell for cell in line[1:]), line[0].lower()))
    return compare.table(["Command", *(f"`{'.'.join(path)}`" for path in MISTAKES.values())], cells)


def env_cell(row):
    if row["result"] == "refused":
        return "refused"
    text = "right" if row["result"] == "right" else "wrong for " + " and ".join(row["not right for"])
    if row["comments lost"]:
        text += ", comment lost"
    return text + (f", other lines changed: {row['other lines']}" if row["other lines"] else "")


def env_table(rows):
    found = {}
    for row in rows:
        found.setdefault(row["tool"], {})[row["kind"]] = row
    in_order = sorted(found.items(), key=lambda item: (-sum(env_cell(row) == "right" for row in item[1].values()), item[0].lower()))
    return compare.table(["Tool", *ENV_HEADS.values()], [[tool, *(env_cell(cells[kind]) for kind in ENV_HEADS)] for tool, cells in in_order])


def number_table(rows):
    def cell(row, name, wanted):
        if row["result"] != "done":
            return row["result"]
        return "the same" if row[name] == wanted else f"`{row[name]}`"

    lines = [[row["language"], row["tool"], cell(row, "id", LONG_NUMBER), cell(row, "version", VERSION)] for row in rows]
    lines.sort(key=lambda line: (line[0] != "YAML", -sum(cell == "the same" for cell in line[2:]), line[1].lower()))
    return compare.table(["File", "Tool", f"`{LONG_NUMBER}`", f"`{VERSION}`"], lines)


def file_table(rows):
    lines = []
    for row in rows:
        both = f"{row['both']} of {row['rounds']}"
        silent, stopped = row["lost without a word"], row["rounds"] - row["both"] - row["lost without a word"]
        both += f". One is lost without an error: {silent}" if silent else ""
        both += f". One stops with an error: {stopped}" if stopped else ""
        lines.append([row["tool"], row["link"], row["mode"], row["owner"], both])
    lines.sort(key=lambda line: (-sum(cell == "yes" for cell in line[1:4]), "lost" in line[4], line[0].lower()))
    return compare.table(["Tool", "The link stays", "The mode stays", "The owner stays", "Two changes at the same time: both are there"], lines)


def blocks(rows, quiet=True):
    """The text for each pair of marks on the page."""
    real = [row for row in rows if row["task"] in NAMES]
    files = {task: len({row["file"] for row in real if row["task"] == task}) for task in NAMES}
    about = "Files with a place for it: " + ", ".join(f"{files[task]} to {NAMES[task][0].lower()}{NAMES[task][1:]}" for task in NAMES) + ".\n"
    part = functools.partial(of_task, rows)
    by_tool = lambda row: row["tool"]
    return {
        "entries": "\n".join([real_tables(rows), about, example_block(real, lambda row: f"{NAMES[row['task']]}: {row['tool']}")]),
        "many": "\n".join([many_table(part("many"), quiet), example_block(part("many"), by_tool)]),
        "folder": "\n".join([folder_table(part("folder")), example_block(part("folder"), by_tool)]),
        "typo": "\n".join([typo_table(part("typo")), example_block(part("typo"), by_tool)]),
        "env": "\n".join([env_table(part("env")), example_block(part("env"), lambda row: f"{ENV_CHANGES[row['kind']][0]}: {row['tool']}")]),
        "exact": "\n".join([number_table(part("numbers")), example_block(part("numbers"), lambda row: f"{row['language']}: {row['tool']}")]),
        "file": "\n".join([file_table(part("file")), example_block(part("file"), by_tool)]),
    }
