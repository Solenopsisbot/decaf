"""`namespace_packages.py --fence`: native fences of a proven jar, complete or not at all."""

import contextlib
import hashlib
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import namespace_fences as fences  # noqa: E402
import namespace_packages as tool  # noqa: E402

HOST = 'id = "horizon_java"\nside = "both"\n[native]\nserves_content = true\n'
OAK, ELM = "ruby:oak_fence", "ruby:elm_fence"
RECIPE = "data/ruby/recipe/oak_fence.json"
LOOT = "data/ruby/loot_table/blocks/oak_fence.json"
STATE = "assets/ruby/blockstates/oak_fence.json"
SIDE = "assets/ruby/models/block/oak_side.json"
AXE = "data/minecraft/tags/block/mineable/axe.json"


def files():
    out = {tag: {"replace": False, "values": ["ruby:wired_fence", ELM, OAK]} for tag in fences.TAGS}
    for wood in ("oak", "elm"):
        name = f"{wood}_fence"
        out |= {
            f"assets/ruby/items/{name}.json": {
                "model": {"type": "minecraft:model", "model": f"ruby:block/{wood}_side"}
            },
            f"assets/ruby/blockstates/{name}.json": {
                "multipart": [{"when": {"north": "true"}, "apply": {"model": f"ruby:block/{wood}_side"}}]
            },
            f"assets/ruby/models/block/{wood}_side.json": {
                "parent": "minecraft:block/block",
                "textures": {"side": f"ruby:block/{wood}", "top": "minecraft:block/oak_log", "end": "#top"},
            },
            f"assets/ruby/textures/block/{wood}.png": "art",
            f"data/ruby/recipe/{name}.json": {
                "type": "minecraft:crafting_shaped",
                "group": "picket",
                "pattern": ["CBC", "CAC"],
                "key": {"A": "minecraft:stick", "B": "minecraft:oak_planks", "C": "minecraft:oak_log"},
                "result": {"count": 3, "id": f"ruby:{name}"},
            },
            f"data/ruby/loot_table/blocks/{name}.json": {
                "type": "minecraft:block",
                "pools": [{
                    "rolls": 1,
                    "entries": [{"type": "minecraft:item", "name": f"ruby:{name}"}],
                    "conditions": [{"condition": "minecraft:survives_explosion"}],
                }],
            },
        }
    out["assets/ruby/lang/en_us.json"] = {"block.ruby.oak_fence": "Oak Fence"}
    out["assets/ruby/blockstates/hedge.json"] = {}
    out["data/ruby/advancement/recipes/oak.json"] = {"rewards": {"recipes": [OAK]}}
    return out


class NamespaceFences(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        top = Path(temporary.name)
        self.game, self.app, self.report = top / "game", top / "app", top / "report.json"
        self.jars = self.game / "config/horizon_java/java-mods"
        self.jars.mkdir(parents=True)
        host = self.app / "sunrise-native-mods/horizon_java"
        host.mkdir(parents=True)
        (host / "sunrise-mod.toml").write_text(HOST)
        self.files = files()
        self.rows = {("item", OAK): True, ("block", OAK): False, ("item", ELM): True, ("block", ELM): False}
        self.booted, self.proven, self.looks = True, {OAK, ELM}, {}
        self.host = host / "sunrise-mod.toml"

    def run_tool(self, *extra, ids=(OAK,)):
        jar = self.jars / "ruby.jar"
        with zipfile.ZipFile(jar, "w") as archive:
            archive.writestr("fabric.mod.json", json.dumps({"id": "ruby"}))
            for path, data in self.files.items():
                archive.writestr(path, data if isinstance(data, str) else json.dumps(data))
        self.report.write_text(json.dumps({
            "booted": self.booted, "status": "ok",
            "registrations": [
                {"registry": f"minecraft:{kind}", "id": name, "typed": typed}
                for (kind, name), typed in self.rows.items()
            ],
        }))
        sha = hashlib.sha256(jar.read_bytes()).hexdigest()
        proven = {sha: self.proven} if self.proven else {}
        out, err = io.StringIO(), io.StringIO()
        argv = ["--game-dir", str(self.game), "--app", str(self.app), "--only", "ruby",
                "--registrations", str(self.report), *extra]
        for name in ids:
            argv += ["--fence", name]
        with mock.patch.multiple(fences, PROVEN=proven, PINNED_FENCES={sha: self.looks}):
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = tool.main(argv)
        return code, out.getvalue(), err.getvalue()

    def package(self):
        with zipfile.ZipFile(self.game / "sunrise-mods/ruby.smod") as archive:
            return {name: archive.read(name) for name in archive.namelist()}

    def refused(self, why, *extra, ids=(OAK,)):
        code, _, err = self.run_tool(*extra, ids=ids)
        self.assertEqual(code, 1, err)
        self.assertIn(why, err)
        self.assertFalse((self.game / "sunrise-mods").exists())
        self.assertFalse((self.game / "sunrise-mods.txt").exists())

    def test_one_fence_with_everything_it_needs_and_nothing_else(self):
        code, out, err = self.run_tool()
        self.assertEqual((code, err), (0, ""))
        package = self.package()
        self.assertEqual(set(package), {
            "sunrise-mod.toml", "assets/ruby/items/oak_fence.json", STATE, SIDE,
            "assets/ruby/textures/block/oak.png", "assets/ruby/lang/en_us.json", RECIPE, LOOT,
            "data/ruby/sunrise/block/oak_fence.json", "data/ruby/sunrise/item/oak_fence.json", *fences.TAGS,
        })
        self.assertEqual(json.loads(package["data/ruby/sunrise/block/oak_fence.json"]), {
            "template": "minecraft:oak_fence", "item": False, "block_item": OAK,
            "properties": {"hardness": 1.4, "explosion_resistance": 2.0, "occludes": False},
        })
        self.assertEqual(json.loads(package["data/ruby/sunrise/item/oak_fence.json"]),
                         {"template": "minecraft:brick", "block": OAK})
        self.assertEqual(package[RECIPE], json.dumps(self.files[RECIPE]).encode())
        self.assertEqual(json.loads(package[LOOT])["pools"],
                         [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": OAK}]}])
        for tag in fences.TAGS:
            self.assertEqual(json.loads(package[tag]), {"replace": False, "values": [OAK]})
        row = json.loads(out)
        self.assertEqual(row["fences"]["vanilla_assets"], [
            "assets/minecraft/models/block/block.json", "assets/minecraft/textures/block/oak_log.png"])
        self.assertEqual((self.game / "sunrise-mods.txt").read_text(), "mod.ruby:true\n")

    def test_source_verdict_and_conflicting_rows(self):
        self.assertEqual(self.run_tool()[0], 0)
        report = json.loads(self.report.read_bytes())
        report["verdict"] = "ran-partial"
        report["entrypoint_results"] = [
            {"stage": "main", "class": "net.kikoz.mcwfences.MacawsFences", "returned": False}
        ]
        self.report.write_text(json.dumps(report))
        self.assertEqual(fences.registered(self.report, [OAK]), {
            "launch_verdict": "ran-partial", "main_returned": False, "delivery": "native fence declarations"
        })
        report["registrations"].append({"registry": "minecraft:block", "id": OAK, "typed": True})
        self.report.write_text(json.dumps(report))
        with self.assertRaisesRegex(fences.Refused, "ambiguous registration"):
            fences.registered(self.report, [OAK])

    def test_several_fences_and_the_same_bytes_again(self):
        self.assertEqual(self.run_tool(ids=(OAK, ELM))[0], 0)
        first = self.package()
        self.assertEqual(json.loads(first[AXE])["values"], [ELM, OAK])
        self.assertEqual(self.run_tool(ids=(ELM, OAK, OAK))[0], 0)
        self.assertEqual(self.package(), first)

    def pin(self, sunrise):
        self.host.write_text(f'{HOST}sunrise = "{sunrise}"\n')

    def test_a_fence_that_sets_its_template_back(self):
        self.proven, self.looks = {OAK}, {ELM: (28, "minecraft:oak_planks")}
        self.assertEqual(self.run_tool()[0], 0)
        oak = self.package()
        self.pin(*fences.SUNRISE)
        code, _, err = self.run_tool(ids=(OAK, ELM))
        self.assertEqual((code, err), (0, ""))
        both = self.package()
        self.assertEqual(json.loads(both["data/ruby/sunrise/block/elm_fence.json"]), {
            "template": "minecraft:warped_fence", "item": False, "block_item": ELM,
            "properties": {
                "hardness": 1.4, "explosion_resistance": 2.0, "occludes": False,
                "instrument": "HARP", "map_color": 28, "sounds": "minecraft:oak_planks",
            },
        })
        self.assertEqual(json.loads(both["data/ruby/sunrise/item/elm_fence.json"]),
                         {"template": "minecraft:brick", "block": ELM})
        self.assertEqual(json.loads(both[AXE])["values"], [ELM, OAK])
        # The other fence is what it was, but for the tags both are in.
        self.assertEqual({name for name in oak if both[name] != oak[name]}, set(fences.TAGS))

    def test_such_a_fence_needs_the_build_that_was_read(self):
        self.proven, self.looks = {OAK}, {ELM: (28, "minecraft:oak_planks")}
        self.refused("not read for this build", ids=(OAK, ELM))
        self.pin("0" * 40)
        self.refused("not read for this build", ids=(ELM,))
        self.assertEqual(self.run_tool()[0], 0)

    def test_without_fences_the_package_has_assets_alone_again(self):
        self.assertEqual(self.run_tool()[0], 0)
        self.assertEqual(self.run_tool(ids=())[0], 0)
        self.assertFalse([name for name in self.package() if name.startswith("data/")])

    def test_only_a_jar_and_ids_that_were_read(self):
        self.refused("not proven to be a plain wooden FenceBlock", ids=("ruby:wired_fence",))
        self.refused("not an id of a mod given with --only", ids=("other:oak_fence",))
        self.proven = None
        self.refused("not a build whose fences were read")

    def test_only_what_this_pack_registered(self):
        for change, why in (
            ({("item", OAK): False}, "did not register its block and item"),
            ({("item", OAK): None}, "did not register its block and item"),
            ({("block", OAK): None}, "did not register its block and item"),
            ({("block", OAK): True}, "its block is typed now"),
        ):
            with self.subTest(change=change):
                rows = {**self.rows, **change}
                self.rows = {key: typed for key, typed in rows.items() if typed is not None}
                self.refused(why)
                self.setUp()
        self.booted = False
        self.refused("the reported start did not succeed")

    def test_a_missing_or_changed_part_refuses_the_package(self):
        side, recipe, loot = self.files[SIDE], self.files[RECIPE], self.files[LOOT]
        for file, value, why in (
            (STATE, None, "is not in the jar"),
            (SIDE, None, "is not in the jar"),
            (SIDE, {**side, "parent": "other:block/side"}, "belongs to another mod"),
            ("assets/ruby/textures/block/oak.png", None, "is not in the jar"),
            (RECIPE, None, "no recipe"),
            (RECIPE, {**recipe, "type": "minecraft:stonecutting"}, "recipe type"),
            (RECIPE, {**recipe, "key": {**recipe["key"], "A": "ruby:gone"}}, "ruby:gone is not registered"),
            (RECIPE, {**recipe, "fabric:load_conditions": []}, "load conditions"),
            (LOOT, None, "not the drop of one fence"),
            (LOOT, {**loot, "pools": loot["pools"] * 2}, "not the drop of one fence"),
            (AXE, None, "does not add every requested fence"),
            (AXE, {"values": [ELM]}, "does not add every requested fence"),
            (AXE, {"replace": True, "values": [OAK]}, "does not add every requested fence"),
        ):
            with self.subTest(file=file, why=why, value=value):
                self.files = files()
                if value is None:
                    del self.files[file]
                else:
                    self.files[file] = value
                self.refused(why)

    def test_another_jar_with_the_same_file(self):
        with zipfile.ZipFile(self.jars / "copy.jar", "w") as archive:
            archive.writestr("fabric.mod.json", json.dumps({"id": "copy"}))
            archive.writestr(RECIPE, "{}")
        self.refused("copy.jar has some of the same data files")

    def test_not_together_with_data(self):
        root = self.app / "root"
        root.mkdir()
        (root / "registries.json").write_text(json.dumps(
            {f"minecraft:{kind}": {"entries": {}} for kind in ("block", "item")}))
        (root / "items.json").write_text("{}")
        (root / "sunrise-enabled-mods.json").write_text("{}")
        self.refused("without declarations", "--data", ELM, "--content-root", str(root))


class Proven(unittest.TestCase):
    def test_the_table_is_the_plain_wooden_fences(self):
        (ids,) = fences.PROVEN.values()
        self.assertEqual(len(ids), 21)
        self.assertFalse([i for i in ids if "wired" in i or "crimson" in i or "warped" in i])

    def test_the_fences_that_set_their_template_back(self):
        self.assertEqual(fences.PINNED_FENCES.keys(), fences.PROVEN.keys())
        (looks,), (ids,) = fences.PINNED_FENCES.values(), fences.PROVEN.values()
        self.assertEqual(len(looks), 15)
        self.assertFalse(looks.keys() & ids)
        self.assertEqual({i.split(":")[1].rsplit("_", 2)[0] for i in looks},
                         {"cherry", "bamboo", "pale_oak", "crimson", "warped"})
        self.assertEqual({i.rsplit("_", 2)[1] for i in looks}, {"picket", "stockade", "horse"})
        table = (fences.bake.VANILLA_TABLES / "map_colors_26_3.tsv").read_text()
        colors = {row.split("\t")[0]: int(row.split("\t")[1]) for row in table.splitlines()}
        self.assertEqual({wood: look[0] for wood, look in fences.WOOD_PROPERTIES.items()}, {
            "cherry": colors["COLOR_PINK"], "bamboo": colors["COLOR_YELLOW"],
            "pale_oak": colors["COLOR_PINK"], "crimson": colors["COLOR_RED"],
            "warped": colors["COLOR_CYAN"],
        })
        blocks = fences.bake.vanilla_tables().blocks
        for _, sounds in looks.values():
            self.assertIn(sounds, blocks)


if __name__ == "__main__":
    unittest.main()
