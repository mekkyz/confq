"""Runs every recipe of docs/yq-recipes.md twice, with yq and with confq, and compares the output and the data of all files.

Usage: python3 comparison/test_recipes.py, after cargo build. It downloads the yq of tools.json once."""

import collections
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import compare

PAGE = compare.HERE.parent / "docs/yq-recipes.md"
RECIPE = re.compile(r"^### (.+?)\n(.*?)(?=^##)", re.DOTALL | re.MULTILINE)
WITH_YQ = re.compile(r"^```sh\n(.*?)^```", re.DOTALL | re.MULTILINE)
WITH_CONFQ = re.compile(r"^```console\n\$ (.*?)$", re.MULTILINE)


def files_of(page):
    return dict(re.findall(r"^<!-- file: (\S+) -->\n```\w+\n(.*?)^```", page, re.DOTALL | re.MULTILINE))


def program():
    built = [compare.HERE.parent / "target" / kind / "confq" for kind in ("debug", "release")]
    there = [file for file in built if file.exists()]
    return max(there, key=lambda file: file.stat().st_mtime) if there else None


def meaning(data):
    """The data of a YAML file, or that at the top of a page together with the text below."""
    if data.startswith(b"---\n") and b"\n---\n" in data[4:]:
        head, body = data[4:].split(b"\n---\n", 1)
        return compare.meanings(compare.compose(head, "1.2"), "1.2"), body
    return compare.meanings(compare.compose(data, "1.2"), "1.2")


class Recipes(unittest.TestCase):
    def setUp(self):
        self.page = PAGE.read_text(encoding="utf-8")
        self.assertIsNotNone(program(), "run cargo build first")
        self.folders = {}
        for name, tool in (("yq", compare.unpack("yq") / compare.TOOLS["yq"]["program"]), ("confq", program())):
            folder = tempfile.TemporaryDirectory()
            self.addCleanup(folder.cleanup)
            place = pathlib.Path(folder.name, "files")
            for file, text in files_of(self.page).items():
                (place / file).parent.mkdir(parents=True, exist_ok=True)
                (place / file).write_text(text)
            (place.parent / "bin").mkdir()
            (place.parent / "bin" / name).symlink_to(tool)
            self.folders[name] = place

    def run_in(self, name, command):
        place = self.folders[name]
        environment = {"PATH": f"{place.parent / 'bin'}:/usr/bin:/bin", "HOME": str(place.parent), "LC_ALL": "C.UTF-8"}
        done = subprocess.run(["bash", "-c", command], cwd=place, env=environment, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode, 0, f"{command}\n{done.stderr}")
        return done.stdout

    def data(self, name):
        """What the files of the page say, and what all new files say, whatever their names are."""
        place, known = self.folders[name], files_of(self.page)
        old = {file: meaning((place / file).read_bytes()) for file in known}
        new = [file for file in place.rglob("*") if file.is_file() and str(file.relative_to(place)) not in known]
        return old, collections.Counter(document for file in new for document in meaning(file.read_bytes()))

    def texts(self, name):
        return {file: file.read_bytes() for file in self.folders[name].rglob("*") if file.is_file()}

    def test_both_commands_do_the_same(self):
        recipes = RECIPE.findall(self.page)
        self.assertGreaterEqual(len(recipes), 30)
        part = ""
        for title, text in recipes:
            part = re.findall(r"^## (.+)", self.page[: self.page.index(f"### {title}\n{text}")], re.MULTILINE)[-1]
            with self.subTest(f"{part}: {title}"):
                (with_yq,), (with_confq,) = WITH_YQ.findall(text), WITH_CONFQ.findall(text)
                before = self.texts("yq")
                output, own = self.run_in("yq", with_yq), self.run_in("confq", with_confq)
                self.assertEqual(self.data("yq"), self.data("confq"))
                if part == "Read" or "yq -i" not in with_yq and " -s " not in with_yq:
                    self.assertTrue(output.strip())
                    self.assertEqual(meaning(output.encode()), meaning(own.encode()))
                else:
                    self.assertNotEqual(self.texts("yq"), before, "this recipe changes nothing")
                if title == "Keys in order":
                    keys = [list(compare.yaml.safe_load((place / "shop.yml").read_text())["services"]["web"]) for place in self.folders.values()]
                    self.assertEqual(keys[0], sorted(keys[0]))
                    self.assertEqual(keys[0], keys[1])

    def test_the_other_commands_of_yq_work(self):
        (block,) = WITH_YQ.findall(self.page.partition("## Where yq is the better choice")[2])
        for line in block.splitlines():
            with self.subTest(line):
                self.assertTrue(self.run_in("yq", line).strip())

    def test_the_version_of_the_page(self):
        self.assertIn(f"tried with version {compare.TOOLS['yq']['version']}.", self.page)


if __name__ == "__main__":
    unittest.main()
