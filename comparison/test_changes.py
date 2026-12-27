"""Checks the tasks of changes.py with small files and small programs. Usage: python3 comparison/test_changes.py"""

import json
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import changes
import compare
from test_compare import StandIns, case

SHOP = """# the shop
services:
  web:
    image: nginx   # the page

  # the cache
  # of the shop
  cache:
    image: redis
    ports:
    - "1:1"
    - "2:2"

  # the database
  db:
    image: postgres
"""


def target(text, task, *path):
    (document,) = compare.compose(text.encode(), "1.1")
    return next((found for found in changes.targets(task, document, text.encode()) if found.path == path), None)


class Places(unittest.TestCase):
    def test_an_entry_goes_with_its_comments(self):
        found = target(SHOP, "delete", "services", "cache")
        self.assertEqual((found.own, found.above, found.below), (tuple(range(5, 12)), (4,), (12,)))
        self.assertEqual(target(SHOP, "delete", "services", "web").own, (2, 3))
        self.assertEqual(target(SHOP, "delete", "services", "db").own, (13, 14, 15))

    def test_only_entries_with_comments_count(self):
        self.assertIsNone(target(SHOP, "delete", "services", "cache", "image"))

    def test_what_a_person_could_argue_about_is_left_out(self):
        for name, text in {
            "a heading for two": "a: 1\n\n# both\nb: 2\nc: 3\n",
            "above the first one": "x:\n  # all or b\n  b: 2\n\n  c: 3\n",
            "directly below": "a: 1\n\n# mine\nb: 2\n# whose?\n\nc: 3\n",
            "further to the right": "a: 1\n\n# mine\nb: 2\n\n    # whose?\nc: 3\n",
            "an alias": "a: &x {c: 1}\n\n# mine\nb: *x\n\nd: 1\n",
            "the only one": "a:\n  b: 1 # mine\n",
        }.items():
            with self.subTest(name):
                path = ("a", "b") if name == "the only one" else ("x", "b") if name == "above the first one" else ("b",)
                self.assertIsNone(target(text, "delete", *path))

    def test_lists_and_keys(self):
        self.assertEqual(target(SHOP, "append", "services", "cache", "ports").size, 2)
        self.assertIsNone(target("a: [1, 2]\n", "append", "a"))
        self.assertIsNone(target("a:\n- b: 1\n", "front", "a"))
        self.assertEqual(target(SHOP, "rename", "services", "web").own, (2,))
        self.assertIsNone(target("new-key: 1\n", "add"))

    def test_everybody_gets_the_same_place(self):
        text = case(SHOP)
        self.assertEqual(changes.choose(text, "rename", "a"), changes.choose(text, "rename", "a"))
        self.assertGreater(len({changes.choose(text, "rename", seed).path for seed in "abcdefgh"}), 1)


class Counting(unittest.TestCase):
    def count(self, after, task="delete", path=("services", "cache")):
        found = changes.count(SHOP.encode(), after.encode(), target(SHOP, task, *path))
        return found["other lines"], found["comments lost"], found["comments left"]

    def lines(self, *gone):
        return "".join(line for index, line in enumerate(SHOP.splitlines(True)) if index not in gone)

    def test_a_blank_line_beside_the_entry_may_go_or_stay(self):
        for more in ((), (4,), (12,), (4, 12)):
            self.assertEqual(self.count(self.lines(*range(5, 12), *more)), (0, 0, 0))

    def test_a_comment_that_stays_behind(self):
        self.assertEqual(self.count(self.lines(*range(7, 12))), (2, 0, 2))

    def test_the_comment_of_another_entry(self):
        self.assertEqual(self.count(self.lines(*range(5, 14))), (1, 1, 0))

    def test_an_unchanged_file(self):
        self.assertEqual(self.count(SHOP)[0], 7)

    def test_a_new_line(self):
        after = SHOP.replace('    - "2:2"\n', '    - "2:2"\n    - new-item\n')
        path = ("services", "cache", "ports")
        self.assertEqual(self.count(after, "append", path), (0, 0, 0))
        self.assertEqual(self.count(after + "# x\n", "append", path), (1, 0, 0))

    def test_the_data_of_each_change(self):
        for task, path, after in (
            ("delete", ("services", "db"), self.lines(12, 13, 14, 15)),
            ("add", ("services", "db"), SHOP + "    new-key: new-value\n"),
            ("append", ("services", "cache", "ports"), SHOP.replace('"2:2"\n', '"2:2"\n    - new-item\n')),
            ("front", ("services", "cache", "ports"), SHOP.replace('    - "1:1"', '    - new-item\n    - "1:1"')),
            ("rename", ("services", "db"), SHOP.replace("db:", "db-new:")),
        ):
            with self.subTest(task):
                wanted = compare.expected(SHOP.encode(), changes.change_nodes(target(SHOP, task, *path)))
                self.assertEqual(compare.compared(wanted, after.encode()), "right")
                self.assertEqual(compare.compared(wanted, SHOP.encode()), "wrong")


class Tools(StandIns):
    """Small scripts take the place of the programs."""

    def test_real_files(self):
        text = case("a:\n- x\n- y\n")
        self.write_program("confq", """[[ $1 == rename ]] && sed -i 's/^a:/a-new:/' f.yml || exit 2""")
        found = {row["task"]: row for row in changes.examine(text, "s") if row["tool"] == "confq"}
        self.assertEqual({task: row["result"] for task, row in found.items()}, dict.fromkeys(("add", "append", "front"), "refused") | {"rename": "right"})
        self.assertTrue(changes.is_exact(found["rename"]))
        self.assertEqual(found["front"]["command"], "confq set --text --first -- f.yml /a/- new-item")

    def test_many_values(self):
        self.write_program("confq", "sed -i 's/part:1.0/part:2.0/' f.yml")
        self.write_program("yerba", "sed -i 's/part:1.0/part:2.0/; /^$/d' f.yml")
        rows = {row["tool"]: row for row in changes.many_task(2, 20)}
        self.assertEqual([(rows[tool]["result"], rows[tool].get("other lines")) for tool in ("confq", "yerba", "stury", "yqr")],
                         [("right", 0), ("right", 1000), ("refused", None), ("cannot", None)])
        self.assertEqual(len(rows["confq"]["seconds"]), 2)

    def test_several_files(self):
        change = "sed -i 's/nginx:1.27/new/' {}; "
        self.write_program("confq", "grep -l 'bad:' *.yml >&2 && exit 2; " + change.format("*.yml"))
        self.write_program("stury", change.format("a.yml c.yml") + "grep -q bad: b.yml || " + change.format("b.yml"))
        self.write_program("edikt", change.format("a.yml") + "true")
        rows = {row["tool"]: row for row in changes.folder_task()}
        table = changes.folder_table([rows[tool] for tool in ("edikt", "stury", "confq")])
        self.assertEqual(table.splitlines()[2:], ["| confq | 3 of 3 | none | yes |", "| stury | 3 of 3 | both | no |", "| edikt | 1 of 3 | - | - |"])

    def test_a_mistyped_path(self):
        for script, result in (
            ("echo did you mean services.web.image; exit 2", "stops, names the right path"),
            ("exit 1", "stops"),
            ("true", "nothing, and no error"),
            ("echo x: 1 >> f.yml", "a new key"),
            ("echo x: 1 >> f.yml; echo note: $3 is new", "a new key, and a note"),
        ):
            with self.subTest(script):
                self.write_program("confq", script)
                self.assertEqual({row["result"] for row in changes.typo_task() if row["tool"] == "confq"}, {result})

    def test_env(self):
        self.write_program("confq", r"""python3 - "$@" <<'END'
import re, sys
name, value = sys.argv[-2:]
text = open(".env").read()
quote = '"' if "'" in value else "'"
if name == "REGION": quote = ""
if name == "DATABASE_URL": text = text.replace(" # the main one", "")
new = f"{name}={value}" if name == "NAME" else f"{name}={quote}{value}{quote}"
open(".env", "w").write(re.sub(rf"{name}=[^\n]*", lambda _: new, text))
END""")
        cells = {row["kind"]: changes.env_cell(row) for row in changes.env_task() if row["tool"] == "confq"}
        self.assertEqual(cells, {
            "quotes": "wrong for bash", "comment": "right, comment lost", "export": "right", "dollar": "right", "quote inside": "right",
        })

    def test_numbers(self):
        self.write_program("confq", """sed -i 's/80/81/; s/1\\.10/1.1/' "$2" """)
        self.write_program("stury", "exit 1")
        rows = [row for row in changes.number_task() if row["tool"] in ("confq", "stury")]
        self.assertEqual(
            changes.number_table(rows).splitlines()[2:],
            [f"| {language} | {tool} | {cells} |" for language in ("YAML", "JSON") for tool, cells in (("confq", "the same | `1.1`"), ("stury", "refused | refused"))],
        )

    def test_the_file_itself(self):
        self.write_program("confq", 'number=${3:14:4}; sed "/part-$number:/,/replicas/s/replicas: 2/replicas: 7/" f.yml > "$number"; chmod 600 "$number"; sleep 0.1; mv "$number" f.yml')
        self.write_program("yq", "exit 1")
        rows = {row["tool"]: row for row in changes.file_task(1) if row["tool"] in ("confq", "yq")}
        self.assertEqual((rows["confq"]["link"], rows["confq"]["mode"], rows["confq"]["both"], rows["confq"]["lost without a word"]), ("no", "no, 600", 0, 1))
        self.assertEqual((rows["yq"]["link"], rows["yq"]["lost without a word"]), ("refused", 0))
        self.assertIn("One stops with an error: 1", changes.file_table(rows.values()))

    def test_every_block_of_the_page(self):
        rows = [*changes.examine(case(SHOP), "s"), *changes.many_task(1, 20), *changes.folder_task(), *changes.typo_task()]
        rows += [*changes.env_task(), *changes.number_task(), *changes.file_task(1)]
        found = changes.blocks(json.loads(json.dumps(rows)))
        page = (compare.HERE.parent / "docs/comparison.md").read_text()
        for name, text in found.items():
            self.assertIn(compare.start_mark(name), page)
            self.assertIn("| confq |", text)
        self.assertNotRegex(changes.blocks(rows, quiet=False)["many"], r"\d ms")


class Ruamel(unittest.TestCase):
    """The ways of ruamel_set.py that only this file uses."""

    def test_each_way(self):
        import test_compare

        change = test_compare.Ruamel().change
        for how, path, value, result in (
            ("--delete", ["b"], None, "a: 1 # x\nc:\n- 1\n"),
            ("--rename", ["a"], "z", "z: 1 # x\nb: 2 # y\nc:\n- 1\n"),
            ("--insert", ["d"], 3, "a: 1 # x\nb: 2 # y\nc:\n- 1\nd: 3\n"),
            ("--insert", ["c", 0], 0, "a: 1 # x\nb: 2 # y\nc:\n- 0\n- 1\n"),
        ):
            with self.subTest(how):
                self.assertEqual(change("a: 1 # x\nb: 2 # y\nc:\n- 1\n", path, value, 2, 0, how=how), result)


if __name__ == "__main__":
    unittest.main()
