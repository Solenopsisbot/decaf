"""`tools/weapon_data_pack.py`: only the reviewed weapon files, and nothing installed unless asked."""

import contextlib
import hashlib
import io
import json
import sys
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import weapon_data_pack as tool  # noqa: E402

SWORD = "data/moda/weapon_attributes/sword.json"
IRON = "data/minecraft/weapon_attributes/iron_sword.json"
PAN = "data/modb/weapon_attributes/pan.json"
BYTES = {SWORD: b'{"a": 1}', IRON: b'{"parent": "moda:sword"}\n', PAN: b"{}"}


def sha(data):
    return hashlib.sha256(data).hexdigest()


class WeaponDataPack(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.game = Path(temporary.name).resolve() / "game"
        self.jars = self.game / "config/horizon_java/java-mods"
        self.jars.mkdir(parents=True)
        self.path = self.game / "sunrise-mods/decaf_weapon_attributes.smod"
        self.jar("a.jar", SWORD, IRON)
        self.jar("b.jar", PAN)
        wanted = {name: sha(data) for name, data in BYTES.items()}
        wanted[tool.META] = sha(tool.PACK_META.encode())
        patch = mock.patch.object(tool, "expected", lambda: wanted)
        patch.start()
        self.addCleanup(patch.stop)

    def jar(self, name, *paths, **other):
        with zipfile.ZipFile(self.jars / name, "w") as archive:
            archive.writestr("fabric.mod.json", "{}")
            archive.writestr("data/moda/weapon_attributes/", "")
            archive.writestr("data/moda/recipe/weapon.json", "{}")
            for path in paths:
                archive.writestr(path, BYTES[path])
            for path, data in other.get("files", {}).items():
                archive.writestr(path, data)

    def run_tool(self, *extra):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = tool.main(["--game-dir", str(self.game), *extra])
        return code, out.getvalue(), err.getvalue()

    def files(self):
        return {str(p): p.read_bytes() for p in self.game.rglob("*") if p.is_file()}

    def refused(self, why):
        before = self.files()
        code, _, err = self.run_tool("--install")
        self.assertEqual(code, 1)
        self.assertIn(why, err)
        self.assertEqual(self.files(), before)

    def test_the_default_writes_nothing(self):
        before = self.files()
        code, out, err = self.run_tool()
        self.assertEqual((code, err), (0, ""))
        row = json.loads(out)
        self.assertEqual((row["weapon_files"], row["written"], row["turned_on"]), (3, False, False))
        self.assertEqual(self.files(), before)

    def test_install_writes_one_pack_folder_under_the_packages_own_namespace(self):
        code, out, err = self.run_tool("--install")
        self.assertEqual((code, err), (0, ""))
        with zipfile.ZipFile(self.path) as archive:
            names = archive.namelist()
            manifest = tomllib.loads(archive.read("sunrise-mod.toml").decode())
            for name, data in BYTES.items():
                self.assertEqual(archive.read(f"{tool.FOLDER}/{name}"), data)
            meta = json.loads(archive.read(f"{tool.FOLDER}/pack.mcmeta"))["pack"]
        self.assertEqual(names, ["sunrise-mod.toml", *(
            f"{tool.FOLDER}/{name}" for name in sorted([*BYTES, "pack.mcmeta"])
        )])
        self.assertTrue(all(name.startswith("assets/decaf_weapon_attributes/") for name in names[1:]))
        self.assertEqual((manifest["id"], manifest["served_by"]), (tool.PACKAGE, "horizon_java"))
        self.assertNotIn("namespaces", manifest)
        self.assertEqual(set(meta), {"description", "min_format", "max_format"})
        self.assertIn("Not loaded by Fabric", meta["description"])
        self.assertEqual((self.game / "sunrise-mods.txt").read_text(), "mod.decaf_weapon_attributes:true\n")
        first = self.path.read_bytes()
        self.assertEqual(json.loads(out)["sha256"], sha(first))
        self.assertEqual(self.run_tool("--install")[0], 0)
        self.assertEqual(self.path.read_bytes(), first)

    def test_never_replaces_another_package_or_temporary_file(self):
        self.path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.path.with_name(self.path.name + ".tmp")
        tmp.write_bytes(b"keep")
        with zipfile.ZipFile(self.path, "w") as archive:
            archive.writestr("sunrise-mod.toml", 'id = "another"\n')
        self.refused("a different file")
        self.path.unlink()
        self.assertEqual(self.run_tool("--install")[0], 0)
        self.assertEqual(tmp.read_bytes(), b"keep")
        self.assertFalse(json.loads(self.run_tool("--install")[1])["written"])

    def test_no_linked_settings(self):
        other = self.game / "other"
        other.write_text("preserve")
        (self.game / "sunrise-mods.txt").symlink_to(other)
        self.refused("a link")

    def test_a_player_choice_is_kept(self):
        (self.game / "sunrise-mods.txt").write_text("mod.decaf_weapon_attributes:false\n")
        code, out, _ = self.run_tool("--install")
        self.assertEqual((code, json.loads(out)["turned_on"]), (0, False))
        self.assertEqual(
            (self.game / "sunrise-mods.txt").read_text(), "mod.decaf_weapon_attributes:false\n"
        )

    def test_other_weapon_files_are_refused(self):
        for extra in (
            "data/moda/weapon_attributes/new.json",
            "overlay/data/moda/weapon_attributes/sword.json",
            "Data/moda/weapon_attributes/sword.json",
            "data/../data/moda/weapon_attributes/sword.json",
        ):
            with self.subTest(extra):
                self.jar("c.jar", files={extra: "{}"})
                self.refused("is not a reviewed weapon file")
        self.jar("c.jar", files={PAN: BYTES[PAN]})
        self.refused("is there twice")

    def test_missing_changed_and_unreadable(self):
        self.jar("b.jar")
        self.refused("1 weapon files are in no jar")
        self.jar("b.jar", files={PAN: "{ }"})
        self.refused("is not the reviewed file")
        self.jar("b.jar", files={PAN: b" " * (tool.MAX_FILE + 1)})
        self.refused("too large")
        (self.jars / "b.jar").write_bytes(b"no zip")
        self.refused("unreadable")

    def test_another_owner_is_not_replaced(self):
        self.path.parent.mkdir()
        for name, text in (
            (self.path.name, 'id = "decaf_weapon_attributes"\n'),
            ("x.smod", 'id = "x"\nnamespaces = ["decaf_weapon_attributes"]\n'),
            ("renamed.smod", tool.MANIFEST),
        ):
            with self.subTest(name):
                with zipfile.ZipFile(self.path.parent / name, "w") as archive:
                    archive.writestr("sunrise-mod.toml", text)
                self.refused("already owned by")
                (self.path.parent / name).unlink()


class ReviewedList(unittest.TestCase):
    def test_the_mods_list(self):
        wanted = tool.expected()
        self.assertEqual(list(wanted), sorted(wanted))
        self.assertEqual(wanted.pop(tool.META), sha(tool.PACK_META.encode()))
        spaces = [name.split("/")[1] for name in wanted]
        self.assertEqual(
            {space: spaces.count(space) for space in spaces},
            {"bettercombat": 33, "farmersdelight": 1, "minecraft": 8},
        )
        self.assertTrue(all(tool.is_weapon_file(name) for name in wanted))

    def test_the_mod_names_the_same_package_and_folder(self):
        source = tool.SOURCE.read_text()
        self.assertIn(f'const PACKAGE: &str = "{tool.PACKAGE}";', source)
        self.assertIn(f'const FOLDER: &str = "{tool.FOLDER}/";', source)
        self.assertIn(f'const LOCATION: &str = "{tool.PACKAGE}:{tool.FOLDER}";', source)

    def test_an_unreadable_list_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "x.rs"
            for text in ("", 'const FILES: &[(&str, &str)] = &[\n    ("a", "short"),\n];\n'):
                source.write_text(text)
                with self.assertRaises(tool.Refused):
                    tool.expected(source)


if __name__ == "__main__":
    unittest.main()
