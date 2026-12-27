"""Changes a file with ruamel.yaml. Usage: ruamel_set.py [HOW] FILE DOCUMENT PATH VALUE [INDENT_OF_MAPS INDENT_OF_LISTS]

HOW is --set, or --delete, --rename (VALUE is the new key), --insert (PATH ends with the new key or with the place in the list), or --each
(PATH is [MAP, KEY], and the value is set at KEY in every entry of MAP)."""

import json
import sys

from ruamel.yaml import YAML
from ruamel.yaml.scalarstring import ScalarString

how = sys.argv.pop(1) if sys.argv[1].startswith("--") else "--set"
file, document, path, value, *layout = sys.argv[1:]
path, value = json.loads(path), json.loads(value)
with open(file, encoding="utf-8", newline="") as stream:
    text = stream.read()


def starts_with_dashes():
    for line in text.split("\n"):
        if line.strip() and not line.lstrip().startswith("#"):
            return line.startswith("---")
    return False


def without_offset(output):
    return "\n".join(line.removeprefix(" " * lists) for line in output.split("\n"))


class Null:
    """null, ~ or nothing, as it stands in the file. Without this, ruamel.yaml writes nothing for each of them."""

    def __init__(self, text):
        self.text = text


yaml = YAML()
if layout:
    maps, lists = map(int, layout)
    yaml.preserve_quotes = True
    yaml.width = 1_000_000
    yaml.indent(mapping=maps, sequence=lists + 2, offset=lists)
    yaml.explicit_start = starts_with_dashes()
    yaml.line_break = "\r\n" if "\r\n" in text else None
    # the constructor only sees the settings from before its first use
    null = "tag:yaml.org,2002:null"
    yaml.constructor.add_constructor(null, lambda _, node: Null(node.value))
    yaml.representer.add_representer(Null, lambda representer, found: representer.represent_scalar(null, found.text))

documents = list(yaml.load_all(text))
place = documents[int(document)]
*parents, last = path
for key in parents:
    place = place[key]


def set_value(place, last):
    old = place[last]
    place[last] = type(old)(value) if isinstance(old, ScalarString) else value
    for name in ("comment", "fold_pos"):
        if hasattr(old, name):
            setattr(place[last], name, getattr(old, name))


def rename(place, last):
    index = list(place).index(last)
    comment = place.ca.items.pop(last, None)
    place.insert(index, value, place.pop(last))
    if comment:
        place.ca.items[value] = comment


if how == "--set":
    set_value(place, last)
elif how == "--delete":
    del place[last]
elif how == "--rename":
    rename(place, last)
elif how == "--insert" and isinstance(place, list):
    place.insert(last, value)
elif how == "--insert":
    place[last] = value
elif how == "--each":
    for entry in place.values():
        set_value(entry, last)
else:
    sys.exit(f"{how} is no way to change a file")

# the offset of lists is also written for a list at the top, but there files have none
at_the_top = layout and all(isinstance(content, list) and content.lc.col == 0 for content in documents)
with open(file, "w", encoding="utf-8", newline="") as stream:
    yaml.dump_all(documents, stream, transform=without_offset if at_the_top else None)
