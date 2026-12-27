"""Checks that random_changes.py finds mistakes, and that its files are good for something. Usage: python3 comparison/test_random_changes.py"""

import pathlib
import random
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import random_changes
from random_changes import Change

YAML = "# top\na: one # x\nb:\n- 1\n- two\nc: 'no'\n"


class Judge(unittest.TestCase):
    def judge(self, change, after, before=YAML, name="f.yml"):
        return random_changes.mistake(name, change, before, after)

    def test_right_changes(self):
        for change, after in (
            (Change("set", ("a",), "1.10"), YAML.replace("one", '"1.10"')),
            (Change("set", ("b", 0), 7), YAML.replace("- 1", "- 7")),
            (Change("add", ("d",), "x"), YAML + "d: x\n"),
            (Change("append", ("b", 2), "x"), YAML.replace("two", "two\n- x")),
            (Change("front", ("b", 0), "x"), YAML.replace("- 1", "- x\n- 1")),
            (Change("delete", ("a",)), YAML.replace("a: one # x\n", "")),
            (Change("rename", ("a",), "z"), YAML.replace("a:", "z:")),
        ):
            with self.subTest(change.what):
                self.assertIsNone(self.judge(change, after))

    def test_mistakes(self):
        change = Change("set", ("a",), "1.10")
        right = YAML.replace("one", '"1.10"')
        for after, why in (
            (YAML, "ruamel.yaml reads"),
            (YAML.replace("one", "1.10"), "ruamel.yaml reads"),
            (right.replace("- 1", "- 2"), "ruamel.yaml reads"),
            (right.replace("'no'", "no"), "PyYAML: right for YAML 1.2"),
            (right.replace("# top\n", ""), "another line is different"),
            (right.replace("- 1", "-  1"), "another line is different"),
            (right + "e: [\n", "cannot read it"),
        ):
            with self.subTest(after):
                self.assertIn(why, self.judge(change, after))

    def test_lines_around_an_entry(self):
        for change, after, why in (
            (Change("add", ("d",), "x"), YAML.replace("# top\n", "") + "d: x\n", "another line is gone"),
            (Change("append", ("b", 2), "x"), YAML.replace("- 1\n- two", "  - 1\n  - two\n  - x"), "another line is gone"),
            (Change("delete", ("a",)), YAML.replace("a: one # x\n", "").replace("- 1\n- two", "  - 1\n  - two"), "another line is different"),
            (Change("delete", ("b", 0)), YAML.replace("- 1\n", ""), None),
            (Change("delete", ("b",)), "# top\na: one # x\nc: 'no'\n", None),
        ):
            with self.subTest(after):
                self.assertEqual(self.judge(change, after), why)
        self.assertIsNone(self.judge(Change("delete", ("a", 0)), "a:\n- - 2\n", "a:\n-\n  # x\n  - 1\n- - 2\n"))
        # a dash on a line of its own goes with its item, but no other line
        before = "a:\n-   -  # old\n        b: 1\n\n    - c\n"
        self.assertIsNone(self.judge(Change("delete", ("a", 0, 0)), "a:\n-   - c\n", before))
        self.assertIsNone(self.judge(Change("delete", ("a", 0, "b")), "a:\n- c: 2\n", "a:\n- b: 1\n  c: 2\n"))

    def test_the_end_of_a_block_text(self):
        change = Change("set", ("a",), "x")
        self.assertIsNone(self.judge(change, "a: x\nb: 1\n", "a: |-\n  one\n    \nb: 1\n"))
        self.assertIsNone(self.judge(change, "a: x\nb: 1\n", "a: |-\n  one\n\n    \nb: 1\n"))
        self.assertEqual(self.judge(change, "a: x\nb: 1\n", "a: |-\n  one\n\nb: 1\n"), "another line is different")

    def test_mistakes_in_other_files(self):
        for name, before, after, change in (
            ("f.json", '{"a": 1, "b": 1}', '{"a": 2, "b": 1.0}', Change("set", ("a",), 2)),
            ("f.toml", "a = 1\nb = 1.10\n", "a = 2\nb = '1.10'\n", Change("set", ("a",), 2)),
            ("f.ini", "[x]\na = 1\n; c\n", "[x]\na = 2\n; d\n", Change("set", ("x", "a"), "2")),
            (".env", "A=1\nB=2\n", "A=$x\nB=2\n", Change("set", ("A",), "$x")),
            (".env", "A=1\nexport B=2\n", "A=2\nB=2 \n", Change("set", ("A",), "2")),
        ):
            with self.subTest(after):
                self.assertIsNotNone(self.judge(change, after, before, name))


class Files(unittest.TestCase):
    def results(self, script, number=150):
        with tempfile.TemporaryDirectory() as folder:
            program = pathlib.Path(folder, "program")
            program.write_text(f"#!/bin/sh\n{script}\n")
            program.chmod(0o755)
            rng = random.Random(1)
            return [random_changes.one(rng, program, folder) for _ in range(number)]

    def test_a_program_that_does_nothing(self):
        found = [(name, result) for name, result, _ in self.results("exit 0") if result != "no use"]
        self.assertEqual({name for name, _ in found}, set(random_changes.FILES))
        # to set a value to what it already is changes nothing, and that is right
        self.assertGreater(sum(result == "wrong" for _, result in found), 0.9 * len(found))

    def test_a_program_that_refuses(self):
        self.assertLessEqual({result for _, result, _ in self.results("exit 2")}, {"no use", "refused"})
        found = self.results("for file in f.* .env; do [ -f $file ] && echo >> $file; done; exit 2")
        self.assertLessEqual({result for _, result, _ in found}, {"no use", "wrong"})
        found = self.results("echo this is a mistake in confq >&2; exit 2")
        self.assertLessEqual({result for _, result, _ in found}, {"no use", "wrong"})

    def test_most_files_are_of_use_to_every_reader(self):
        rng = random.Random(2)
        for name, (make, readers) in random_changes.FILES.items():
            for reader, read in readers.items():
                with self.subTest(reader):
                    fits = 0
                    for _ in range(100):
                        try:
                            fits += bool(read(make(rng)))
                        except Exception:  # noqa: BLE001 - only how many
                            pass
                    self.assertGreater(fits, 60)


if __name__ == "__main__":
    unittest.main()
