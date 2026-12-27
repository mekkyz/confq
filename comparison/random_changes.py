#!/usr/bin/env python3
"""Makes random files, changes them with the program confq, and lets other parsers read the result. Needs the same as compare.py.

random_changes.py                       about a minute with target/release/confq
random_changes.py --seconds 3600        longer, for more files
random_changes.py --seed 7              other files
random_changes.py --program PATH        another program, such as target/debug/confq

The readers are PyYAML with the rules of YAML 1.1 and 1.2, ruamel.yaml, and for the other files json, tomllib, configparser, python-dotenv
and bash. None of them is a part of confq. Each result has to have the data of a change that is made here in Python, and every line that
the change does not touch. A mistake ends the run with exit code 1 and stays in target/comparison/random.
"""

import argparse
import collections
import concurrent.futures
import configparser
import copy
import dataclasses
import functools
import io
import itertools
import json
import multiprocessing
import os
import pathlib
import random
import re
import subprocess
import sys
import tempfile
import time
import tomllib

import changes
import compare
from compare import yaml

PROGRAM = compare.HERE.parent / "target/release/confq"
FOUND = compare.OUTPUT / "random"
KEYS = ["name", "image", "ports", "web", "db", "a", "b_c", "x-y", "app", "Env", "level", "path", "tls", "k8s", "one", "two", "three"]
YAML_KEYS = [*KEYS, "a b", "app.kubernetes.io/name", "größe", "/path", "a~b", "404x"]
WORDS = ["nginx:1.27", "hello world", "x", "a/b", "8080:80", "on time", "größe", "a#b", "http://x.example/?a=b", "--flag", "50%", "a, b"]
HARD = ["no", "yes", "null", "~", "1.10", "010", "0x1f", "1e3", "", " x ", "a: b", "a #b", "#a", "- a", "it's", 'say "hi"', "*x", "&x", "!x", "{a}"]
HARD += ["[a]", "%x", "@x", "`x`", "|", ">", "a\\b", "2026-01-01", "12:30", "=", "<<", "?", "日本", "🙂", "a\tb", "x" * 130, "true", "a:", "'", '"']


# ---- random files ----


def comment(rng, mark="#"):
    return f"{mark} {rng.choice(['why', 'see: the page', 'old = 1', 'it is a test', '- no item'])}"


def yaml_scalar(rng):
    kind = rng.random()
    if kind < 0.25:
        return rng.choice(["1", "80", "-3", "true", "false", "null", "~", "1.10", "0.5", "12345678901234567890", "no", "2026-01-01", "0o17"])
    if kind < 0.5:
        return rng.choice(["nginx:1.27", "hello world", "x", "a/b", "8080:80", "größe", "a#b", "on time"])
    text = rng.choice(WORDS + HARD)
    return json.dumps(text, ensure_ascii=False) if rng.random() < 0.5 or "\t" in text else "'" + text.replace("'", "''") + "'"


def yaml_flow(rng, depth):
    if depth == 0 or rng.random() < 0.6:
        text = yaml_scalar(rng)
        return text if not set(text) & set(",[]{}") or text[0] in "'\"" else json.dumps(text)
    if rng.random() < 0.5:
        return "[" + ", ".join(yaml_flow(rng, depth - 1) for _ in range(rng.randrange(4))) + "]"
    keys = rng.sample(KEYS, rng.randrange(4))
    space = rng.choice(["", " "])
    return "{" + space + ", ".join(f"{key}: {yaml_flow(rng, depth - 1)}" for key in keys) + space + "}"


def yaml_key(rng, key):
    return rng.choice([key, key, key, f'"{key}"', f"'{key}'"])


def yaml_block(rng, indent, depth, step):
    """The lines of a map or a list. Comments, blank lines and quotes are everywhere where YAML allows them."""
    space, result = " " * indent, []
    is_list = rng.random() < 0.3
    names = [None] * rng.randint(1, 4) if is_list else rng.sample(YAML_KEYS, rng.randint(1, 5))
    for name in names:
        if rng.random() < 0.2:
            result.append("" if rng.random() < 0.8 else "  " * rng.randrange(3))
        if rng.random() < 0.2:
            result.append(space + comment(rng))
        head = space + ("-" if is_list else yaml_key(rng, name) + ":")
        behind = rng.choice(["", "", "", "  " + comment(rng), " " + comment(rng)])
        kind = rng.random()
        if depth and kind < 0.4:
            inside = yaml_block(rng, indent + step, depth - 1, step)
            first = inside[0]
            if is_list and first.strip() and not first.lstrip().startswith("#") and step >= 2 and rng.random() < 0.7:
                result += [head + " " * (step - 1) + first.lstrip(), *inside[1:]]
            else:
                result += [head + behind, *inside]
        elif kind < 0.5:
            sign = rng.choice(["|", ">", "|-", ">-", "|+"])
            text = [rng.choice(["one", "# no comment", "two: three", "", "  far"]) for _ in range(rng.randint(1, 4))]
            result += [f"{head} {sign}{behind}", " " * (indent + step) + "first", *(" " * (indent + step) + line if line else "" for line in text)]
        elif kind < 0.65:
            result.append(f"{head} {yaml_flow(rng, 2)}{behind}")
        else:
            result.append(f"{head} {yaml_scalar(rng)}{behind}")
    return result


def yaml_file(rng):
    lines = yaml_block(rng, 0, rng.randint(1, 3), rng.choice([2, 2, 2, 4]))
    top = rng.choice([[], [], ["# the top", ""], ["---"], ["# the top", "---"]])
    text = "\n".join([*top, *lines]) + rng.choice(["\n", "\n", "\n", "", "\n\n", "\n# the end\n"])
    return text if rng.random() < 0.9 else text.replace("\n", "\r\n")


def plain_data(rng, depth, is_top=True, texts=None):
    texts = texts or WORDS + HARD
    if not is_top and (depth == 0 or rng.random() < 0.5):
        return rng.choice([rng.choice(texts), rng.choice(texts), rng.randint(-5, 99999), rng.random() < 0.5])
    if is_top or rng.random() < 0.6:
        return {key: plain_data(rng, depth - 1, False, texts) for key in rng.sample(KEYS, rng.randint(1, 5))}
    kind = rng.choice(["text", "map"])
    if kind == "text":
        return [rng.choice(texts) for _ in range(rng.randint(1, 4))]
    return [{key: rng.randint(0, 9) for key in rng.sample(KEYS, 2)} for _ in range(rng.randint(1, 3))]


def json_file(rng):
    space = rng.choice([2, 2, 4, "\t", None])
    return json.dumps(plain_data(rng, 3), indent=space, ensure_ascii=rng.random() < 0.3) + rng.choice(["\n", ""])


def toml_value(rng, value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return f"'{value}'" if rng.random() < 0.3 and "'" not in value and "\t" not in value else json.dumps(value, ensure_ascii=False)
    if isinstance(value, list):
        inside = [toml_value(rng, item) for item in value]
        return "[" + ", ".join(inside) + "]" if rng.random() < 0.6 else "[\n" + "".join(f"  {item},\n" for item in inside) + "]"
    if isinstance(value, dict):
        return "{ " + ", ".join(f"{key} = {toml_value(rng, item)}" for key, item in value.items()) + " }"
    return str(value)


def toml_file(rng):
    result = []

    def table(data, path):
        inner = {key: value for key, value in data.items() if isinstance(value, dict) and rng.random() < 0.8}
        for key, value in data.items():
            if key not in inner:
                if rng.random() < 0.2:
                    result.append(comment(rng))
                result.append(f"{key} = {toml_value(rng, value)}" + rng.choice(["", "", "  " + comment(rng)]))
        for key, value in inner.items():
            result.extend(["", f"[{'.'.join([*path, key])}]"])
            table(value, [*path, key])

    table(plain_data(rng, 3), [])
    return "\n".join(result).lstrip("\n") + "\n"


SIMPLE = ["nginx", "hello", "a/b", "8080", "http://x.example/a", "x-y", "1.10"]


def env_file(rng):
    result = []
    for name in rng.sample(["PORT", "NAME", "URL", "DEBUG", "PASSWORD", "A_B", "LEVEL"], rng.randint(2, 6)):
        if rng.random() < 0.3:
            result.append(rng.choice(["", comment(rng)]))
        value = rng.choice([rng.choice(SIMPLE), f'"{rng.choice(SIMPLE)} two"', f"'{rng.choice(SIMPLE)} two'", '""'])
        result.append(rng.choice(["", "", "export "]) + f"{name}={value}" + rng.choice(["", "", " " + comment(rng)]))
    return "\n".join(result) + "\n"


def ini_file(rng):
    result = []
    for section in rng.sample(KEYS, rng.randint(1, 3)):
        result += [f"[{section}]"]
        for key in rng.sample([key for key in KEYS if key != "Env"], rng.randint(1, 4)):
            if rng.random() < 0.2:
                result.append(rng.choice(["", comment(rng), comment(rng, ";")]))
            result.append(f"{key}{rng.choice([' = ', '=', ' ='])}{rng.choice(SIMPLE)}")
        result.append("")
    return "\n".join(result)


# ---- the readers ----


@functools.cache
def ruamel():
    sys.path.insert(0, str(compare.unpack("ruamel.yaml")))
    from ruamel.yaml import YAML

    return YAML


def by_ruamel(text):
    return ruamel()(typ="safe", pure=True).load(io.StringIO(text, newline=""))


def by_configparser(text):
    parser = configparser.RawConfigParser(strict=True)
    parser.optionxform = str
    parser.read_string(text)
    return {name: dict(parser[name]) for name in parser.sections()}


def by_dotenv(text):
    return dict(changes.dotenv().dotenv_values(stream=io.StringIO(text), interpolate=False))


def by_bash(text):
    """What a script sees after `. ./.env`, without the variables that bash has by itself."""
    with tempfile.TemporaryDirectory() as folder:
        pathlib.Path(folder, ".env").write_text(text)
        script = "set -a; . ./.env || exit 1; exec /usr/bin/env -0"
        done = subprocess.run(["/bin/bash", "-c", script], cwd=folder, env={}, capture_output=True, timeout=20)
    if done.returncode or done.stderr:
        raise ValueError(done.stderr.decode())
    found = dict(part.split("=", 1) for part in done.stdout.decode().split("\0") if part)
    return {name: value for name, value in found.items() if name not in ("PWD", "SHLVL", "_", "OLDPWD")}


FILES = {
    "f.yml": (yaml_file, {"ruamel.yaml": by_ruamel}),
    "f.json": (json_file, {"json": json.loads}),
    "f.toml": (toml_file, {"tomllib": tomllib.loads}),
    ".env": (env_file, {"python-dotenv": by_dotenv, "bash": by_bash}),
    "f.ini": (ini_file, {"configparser": by_configparser}),
}
SHARE = {"f.yml": 6, "f.json": 2, "f.toml": 2, ".env": 1, "f.ini": 1}


# ---- random changes ----


@dataclasses.dataclass(frozen=True)
class Change:
    """what: set, add, append, front, delete or rename. path: with the new key or the place in the list. value: the new text, number or key."""

    what: str
    path: tuple
    value: object = None

    def command(self, name):
        *parents, last = self.path
        text = str(self.value)
        kind = ["--text"] if isinstance(self.value, str) else ["--yaml"]
        if self.what == "delete":
            return ["delete", "--", name, compare.pointer(self.path)]
        if self.what == "rename":
            return ["rename", "--", name, compare.pointer(self.path), text]
        if self.what in ("append", "front"):
            first = ["--first"] if self.what == "front" else []
            return ["set", *kind, *first, "--", name, compare.pointer((*parents, "-")), text]
        return ["set", *kind, *(["--create"] if self.what == "add" else []), "--", name, compare.pointer(self.path), text]

    def make(self, data):
        """The same change in plain Python data."""
        *parents, last = self.path
        place = functools.reduce(lambda place, key: place[key], parents, data)
        if self.what == "delete":
            del place[last]
        elif self.what == "rename":
            place[self.value] = place.pop(last)
        elif self.what in ("append", "front"):
            place.insert(last, self.value)
        else:
            place[last] = self.value
        return data

    def make_nodes(self, documents):
        """The same change in the nodes of PyYAML."""
        *parents, last = self.path
        place = compare.find(documents, 0, parents)
        new = yaml.ScalarNode(compare.TEXT if isinstance(self.value, str) else compare.NUMBER, str(self.value))
        if isinstance(place, yaml.SequenceNode):
            if self.what == "delete":
                del place.value[last]
            elif self.what == "set":
                place.value[last] = new
            else:
                place.value.insert(last, new)
            return
        index = next((index for index, (key, _) in enumerate(place.value) if key.value == last), None)
        if self.what == "add":
            place.value.append((yaml.ScalarNode(compare.TEXT, last), new))
        elif self.what == "delete":
            del place.value[index]
        elif self.what == "rename":
            place.value[index] = (new, place.value[index][1])
        else:
            place.value[index] = (place.value[index][0], new)


def every_place(data, path=()):
    if path:
        yield path, data
    for key, value in data.items() if isinstance(data, dict) else enumerate(data) if isinstance(data, list) else ():
        if isinstance(key, (str, int)) and not isinstance(key, bool):
            yield from every_place(value, (*path, key))


def pick(rng, name, data):
    """A random change that has one clear answer. None if this file has no place for it."""
    places = list(every_place(data))
    scalars = [path for path, value in places if not isinstance(value, (dict, list))]
    maps = [path for path, value in [((), data), *places] if isinstance(value, dict)]
    lists = [(path, value) for path, value in places if isinstance(value, list)]
    in_maps = [path for path, _ in places if isinstance(path[-1], str)]
    is_flat = name in (".env", "f.ini")
    value = rng.choice(WORDS + HARD) if rng.random() < 0.75 else rng.randint(0, 9999)
    if is_flat:
        value = rng.choice([*SIMPLE, "two words", "it's", "pa$word", "a #b", 'say "hi"', "a\\b"] if name == ".env" else [*SIMPLE, "two words", "it's"])
        maps = [()] if name == ".env" else [path for path in maps if path]
        in_maps = [path for path in in_maps if len(path) == (1 if name == ".env" else 2)]
    what = rng.choice(["set", "set", "set", "add", "delete", "rename", *([] if is_flat else ["append", "front"])])
    if what == "set" and scalars:
        return Change(what, rng.choice(scalars), value)
    if what == "delete" and places:
        return Change(what, rng.choice(in_maps if is_flat else [path for path, _ in places]))
    if what in ("append", "front") and lists:
        path, items = rng.choice(lists)
        if name != "f.toml" or not any(isinstance(item, dict) for item in items):
            return Change(what, (*path, len(items) if what == "append" else 0), value)
    if what in ("add", "rename"):
        new = "NEW_KEY" if name == ".env" else "new-key"
        if what == "add" and maps:
            return Change(what, (*rng.choice(maps), new), value)
        if what == "rename" and in_maps:
            return Change(what, rng.choice(in_maps), new)
    return None


# ---- the judge ----


def is_part(few, many):
    """Are all these lines there, in this order?"""
    rest = iter(many)
    return all(line in rest for line in few)


def lines_of_change(change, before):
    """The lines on which the old value stands, with PyYAML."""
    documents = compare.compose(before.encode(), "1.2")
    *parents, last = change.path
    place = compare.find(documents, 0, parents)
    lines, start = compare.lines(before.encode()), None
    if isinstance(place, yaml.SequenceNode):
        key = value = place.value[last]
        if change.what == "delete" and not lines[key.start_mark.line][: key.start_mark.column].strip():
            # the dash stands alone on a line further up, and it goes too
            start = next(index for index in range(key.start_mark.line - 1, -1, -1) if re.search(r"-(\s+[#&!].*|\s*)$", lines[index]))
    else:
        key, value = next(pair for pair in place.value if pair[0].value == last)
    if change.what == "rename":
        return set(range(key.start_mark.line, key.end_mark.line + 1))
    end = max(key.start_mark.line, changes.last_line(value, before.encode()))
    if getattr(value, "style", None) in ("|", ">"):
        # a line with only spaces belongs to a block text above it if it goes further to the right, with the empty lines before it
        behind = itertools.takewhile(lambda index: not lines[index].strip(), range(end + 1, len(lines)))
        end = max((index for index in behind if lines[index]), default=end)
    return set(range(key.start_mark.line if start is None else start, end + 1))


def mistake(name, change, before, after):
    """None if everything is right."""
    for reader, read in FILES[name][1].items():
        try:
            wanted = change.make(copy.deepcopy(read(before)))
        except Exception as error:  # noqa: BLE001 - this reader could not read the file before the change either
            if name == "f.yml":
                continue
            raise error
        try:
            found = read(after)
        except Exception as error:  # noqa: BLE001 - every kind of error of a parser is a mistake here
            return f"{reader} cannot read it: {error}"
        if repr_of(found) != repr_of(wanted):
            return f"{reader} reads {found!r}, and not {wanted!r}"
    old, new = compare.lines(before.encode()), compare.lines(after.encode())
    if name == "f.yml":
        result = compare.compared(compare.expected(before.encode(), change.make_nodes), after.encode())
        if result != "right":
            return f"PyYAML: {result}"
        if change.what in ("set", "rename"):
            own = lines_of_change(change, before)
            if not is_part([line for index, line in enumerate(old) if index not in own], new):
                return "another line is different"
        else:
            place = compare.find(compare.compose(before.encode(), "1.2"), 0, change.path[:-1])
            is_short = place.flow_style or not place.value
            # a map or a list in { } or [ ] stands on lines that may change, and {} or [] may get a line of its own
            own = set(range(place.start_mark.line, changes.last_line(place, before.encode()) + 1)) if is_short else set()
            if change.what == "delete" and not is_short:
                own = lines_of_change(change, before)
                # the entry behind the first one moves up to the dash, and an empty list becomes []
                if len(new) - compare.common(old, new) > 1:
                    return "another line is different"
            rest = [line for index, line in enumerate(old) if index not in own and (change.what != "delete" or line.strip() and line.strip()[0] != "#")]
            # "- - x" needs a second line for x then, and a text at the end of a file without a line break gets |- to stay as it is
            is_behind_a_dash = change.what == "front" and old[place.start_mark.line][: place.start_mark.column].strip()
            has_open_end = change.what in ("add", "append") and not before.endswith("\n")
            most = 1 if change.what == "delete" or is_behind_a_dash or has_open_end else 0
            # without its only item, the line of the list and the one with the dash become one line with []
            most += change.what == "delete" and len(place.value) == 1
            if len(rest) - compare.common(rest, new) > most:
                return "another line is gone"
    if name in (".env", "f.ini"):
        few = {"add": old, "delete": new}.get(change.what)
        if few is None:
            if len(old) != len(new) or sum(a != b for a, b in zip(old, new)) > 1:
                return "another line is different"
        elif not is_part(few, new if few is old else old):
            return "another line is different"
    return None


def repr_of(data):
    """Equal for equal data, with 1 and 1.0 and True apart, and without the order of keys."""
    if isinstance(data, dict):
        return "{" + ",".join(sorted(f"{key!r}:{repr_of(value)}" for key, value in data.items())) + "}"
    if isinstance(data, list):
        return "[" + ",".join(map(repr_of, data)) + "]"
    return f"{type(data).__name__} {data!r}"


def one(rng, program, folder):
    """One random file with one random change. The name of the file, what came out, and what to keep if it is a mistake."""
    name = rng.choices(list(SHARE), SHARE.values())[0]
    make, readers = FILES[name]
    before = make(rng)
    try:
        data = next(iter(readers.values()))(before)
        if name == "f.yml":
            documents = compare.compose(before.encode(), "1.2")
            compare.compose(before.encode(), "1.1")
            if len(documents) != 1:
                return name, "no use", None
    except Exception:  # noqa: BLE001 - only files that the others can read are of use here
        return name, "no use", None
    change = pick(rng, name, data)
    if not change:
        return name, "no use", None
    file = pathlib.Path(folder, name)
    file.write_bytes(before.encode())
    command = [str(program), *change.command(name)]
    done = subprocess.run(command, cwd=folder, env={"HOME": folder}, stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
    after = file.read_bytes().decode()
    said = done.stderr.decode(errors="replace")
    if done.returncode == 2 and after == before:
        wrong = "this is a mistake in confq" if "mistake in confq" in said else None
        result = "refused"
    elif done.returncode != 0:
        wrong, result = f"exit code {done.returncode}, and the file {'is the same' if after == before else 'is different'}", ""
    else:
        wrong, result = mistake(name, change, before, after), "right"
    if wrong:
        return name, "wrong", {"why": wrong, "command": command[1:], "file": name, "before": before, "after": after, "said": said}
    return name, result, said if result == "refused" else None


def work(seed, program, end):
    rng, counts, found, refusals = random.Random(seed), collections.Counter(), [], collections.Counter()
    with tempfile.TemporaryDirectory(prefix="random-") as folder:
        while time.monotonic() < end and len(found) < 5:
            name, result, more = one(rng, program, folder)
            counts[name, result] += 1
            if result == "wrong":
                found.append(more)
            elif result == "refused":
                refusals[more.split(": ", 2)[-1].splitlines()[0][:90]] += 1
    return counts, found, refusals


def main():
    options = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    options.add_argument("--seconds", type=float, default=55)
    options.add_argument("--seed", type=int, default=0)
    options.add_argument("--program", type=pathlib.Path, default=PROGRAM)
    options.add_argument("--processes", type=int, default=min(4, os.cpu_count() or 1))
    options = options.parse_args()
    program = options.program.resolve()
    if not program.is_file():
        sys.exit(f"{program} is not there. Build it first: cargo build --release")
    changes.dotenv(), ruamel()
    end = time.monotonic() + options.seconds
    seeds = [f"{options.seed} {number}" for number in range(options.processes)]
    with concurrent.futures.ProcessPoolExecutor(options.processes, multiprocessing.get_context("fork")) as pool:
        parts = list(pool.map(work, seeds, [program] * len(seeds), [end] * len(seeds)))
    counts = sum((part[0] for part in parts), collections.Counter())
    mistakes = [found for part in parts for found in part[1]]
    refusals = sum((part[2] for part in parts), collections.Counter())
    for name in FILES:
        print(f"{name}: {counts[name, 'right']} right, {counts[name, 'refused']} refused without a change, {counts[name, 'wrong']} wrong")
    for text, number in refusals.most_common(8):
        print(f"  refused {number} times: {text}")
    FOUND.mkdir(parents=True, exist_ok=True)
    for number, found in enumerate(mistakes):
        file = FOUND / f"{options.seed}-{number}.json"
        file.write_text(json.dumps(found, indent=1, ensure_ascii=False) + "\n")
        print(f"{file}: {found['why']}\n  confq {' '.join(found['command'])}")
    if not counts.total() or not sum(number for (_, result), number in counts.items() if result == "right"):
        sys.exit("nothing was tested")
    sys.exit(1 if mistakes else 0)


if __name__ == "__main__":
    main()
