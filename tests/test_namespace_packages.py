"""`tools/namespace_packages.py`: ownership of a jar's namespace, and nothing beyond it."""

import contextlib
import io
import json
import sys
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import namespace_packages as tool  # noqa: E402

HOST = 'id = "horizon_java"\nside = "both"\n[native]\nserves_content = true\n'


class NamespacePackages(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.game = Path(temporary.name) / "game"
        self.app = Path(temporary.name) / "app"
        self.jars = self.game / "config/horizon_java/java-mods"
        self.jars.mkdir(parents=True)
        self.built_in("horizon_java", HOST)
        self.jar("ruby.jar", "ruby")

    def built_in(self, name, text):
        folder = self.app / "sunrise-native-mods" / name
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "sunrise-mod.toml").write_text(text)

    def jar(self, name, mod_id, files=None, **meta):
        with zipfile.ZipFile(self.jars / name, "w") as archive:
            archive.writestr("fabric.mod.json", json.dumps({"id": mod_id, **meta}))
            for path, data in (files or {f"assets/{mod_id}/items/gem.json": b"{}"}).items():
                archive.writestr(path, data)

    def package(self, name, text, files=()):
        (self.game / "sunrise-mods").mkdir(exist_ok=True)
        with zipfile.ZipFile(self.game / "sunrise-mods" / name, "w") as archive:
            archive.writestr("sunrise-mod.toml", text)
            for path in files:
                archive.writestr(path, "{}")

    def run_tool(self, *ids, extra=()):
        out, err = io.StringIO(), io.StringIO()
        only = [part for mod_id in ids for part in ("--only", mod_id)]
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = tool.main(["--game-dir", str(self.game), "--app", str(self.app), *only, *extra])
        return code, out.getvalue(), err.getvalue()

    def refused(self, *ids, why):
        def state():
            return {
                str(p): p.read_bytes() for p in self.game.rglob("*") if p.is_file()
            }

        before = state()
        code, _, err = self.run_tool(*ids)
        self.assertEqual(code, 1)
        self.assertIn(why, err)
        self.assertEqual(state(), before)

    def test_only_own_assets_and_no_declaration(self):
        self.jar("ruby.jar", "ruby", {
            "assets/ruby/items/gem.json": b"{}",
            "assets/ruby/textures/run.png": b"MZ code",
            "assets/other/items/gem.json": b"{}",
            "assets/minecraft/atlases/blocks.json": b"{}",
            "data/ruby/recipe/gem.json": b"{}",
            "data/ruby/sunrise/block/fake.json": b"{}",
            "a/B.class": b"x",
        })
        code, out, err = self.run_tool("ruby")
        self.assertEqual((code, err), (0, ""))
        path = self.game / "sunrise-mods/ruby.smod"
        with zipfile.ZipFile(path) as archive:
            self.assertEqual(archive.namelist(), ["sunrise-mod.toml", "assets/ruby/items/gem.json"])
            manifest = tomllib.loads(archive.read("sunrise-mod.toml").decode())
        self.assertEqual((manifest["id"], manifest["served_by"]), ("ruby", "horizon_java"))
        self.assertNotIn("namespaces", manifest)
        self.assertEqual(json.loads(out)["skipped"][tool.DATA_REASON], 2)
        self.assertEqual(json.loads(out)["skipped"][tool.FOREIGN_REASON], 2)
        self.assertEqual((self.game / "sunrise-mods.txt").read_text(), "mod.ruby:true\n")
        first = path.read_bytes()
        self.assertEqual(self.run_tool("ruby")[0], 0)
        self.assertEqual(path.read_bytes(), first)

    def test_a_player_choice_and_a_dry_run_are_kept(self):
        self.run_tool("ruby", extra=["--dry-run"])
        self.assertFalse((self.game / "sunrise-mods").exists())
        (self.game / "sunrise-mods.txt").write_text("mod.ruby:false\n")
        code, out, _ = self.run_tool("ruby")
        self.assertEqual((code, json.loads(out)["turned_on"]), (0, False))
        self.assertEqual((self.game / "sunrise-mods.txt").read_text(), "mod.ruby:false\n")

    def test_contested_ids(self):
        self.jar("copy.jar", "ruby")
        self.refused("ruby", why="claimed by more than one jar")
        self.jar("copy.jar", "copy", provides=["ruby"])
        self.refused("ruby", why="claimed by more than one jar")

    def test_one_bad_id_stops_the_others(self):
        self.refused("ruby", "missing", why="no jar in the pack")

    def test_a_jar_that_only_ships_the_namespaces_files_is_no_owner(self):
        self.jar("ruby.jar", "thief", {"assets/ruby/items/gem.json": b"{}"})
        self.refused("ruby", why="no jar in the pack")
        self.refused("thief", why="no assets of its own")

    def test_unreadable_jar_leaves_ownership_unknown(self):
        (self.jars / "bad.jar").write_bytes(b"no zip")
        self.refused("ruby", why="mod ids cannot be read")

    def test_reserved_and_built_in_ids(self):
        for mod_id in ("minecraft", "c", "sunrise", "sunrise_x", "horizon_java", "a-b", "con", "edit"):
            self.jar("x.jar", mod_id)
            self.refused(mod_id, why="not an id a Sunrise package may have")
        self.jar("x.jar", "x")
        self.built_in("gecko", 'id = "gecko"\nnamespaces = ["ruby"]\n')
        self.refused("ruby", why="already owned by")

    def test_installed_packages_are_not_replaced(self):
        for name, text in (
            ("ruby.smod", 'id = "ruby"\n'),
            ("other.smod", 'id = "other"\nnamespaces = ["ruby"]\n'),
            ("renamed.smod", tool.manifest_text("ruby")),
        ):
            with self.subTest(name):
                self.package(name, text, ["data/ruby/sunrise/block/ore.json"])
                self.refused("ruby", why="already owned by")
                (self.game / "sunrise-mods" / name).unlink()
        self.package("odd.smod", "not toml")
        self.refused("ruby", why="unreadable package")

    def test_the_host_must_serve_content(self):
        for text in ('id = "horizon_java"\n[native]\n', 'id = "other"\n', HOST.replace("both", "client")):
            self.built_in("horizon_java", text)
            self.refused("ruby", why="horizon_java")

    def test_an_escaping_entry_refuses_the_jar(self):
        self.jar("ruby.jar", "ruby", {"assets/ruby/items/gem.json": b"{}", "../x": b""})
        self.refused("ruby", why="unsafe entry path")


if __name__ == "__main__":
    unittest.main()
