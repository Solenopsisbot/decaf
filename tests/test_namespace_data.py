"""`namespace_packages.py --data`: supported data whose every id is registered, and nothing else."""

import contextlib
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import namespace_packages as tool  # noqa: E402

HOST = 'id = "horizon_java"\nside = "both"\n[native]\nserves_content = true\n'
BLOCK, GEM = "ruby:ruby_block", "ruby:gem"
MINEABLE = "data/minecraft/tags/block/mineable/pickaxe.json"
LOOT = "data/ruby/loot_table/blocks/ruby_block.json"
PACK = "data/ruby/recipe/pack.json"
UNPACK = "data/ruby/recipe/unpack.json"
ALLOY = "data/ruby/recipe/alloy.json"
BASES = "data/ruby/tags/item/bases.json"
BLOCKS = "data/ruby/tags/block/blocks.json"
UNLOCK = "data/ruby/advancement/recipes/misc/"
UNLOCKS = {UNLOCK + name for name in ("pack.json", "unpack.json", "alloy.json")}
ROOT = "data/minecraft/advancement/recipes/root.json"


def pool(**changes):
    return {
        "condition": {"type": "minecraft:survives_explosion"},
        "entries": [{"type": "minecraft:item", "name": BLOCK}],
        "rolls": 1,
        **changes,
    }


def loot(**changes):
    return {"type": "minecraft:block", "pools": [pool(**changes)]}


def shapeless(ingredients, result):
    return {"type": "minecraft:crafting_shapeless", "ingredients": ingredients, "result": result}


def unlock(recipe, *items, **changes):
    """What Minecraft's data generator writes for a recipe unlocked by holding any of `items`."""
    held = {
        f"has_{i}": {"trigger": "minecraft:inventory_changed", "conditions": {"items": [{"items": item}]}}
        for i, item in enumerate(items)
    }
    known = {"trigger": "minecraft:recipe_unlocked", "conditions": {"recipes": recipe}}
    return {
        "parent": "minecraft:recipes/root",
        "criteria": {**held, "has_the_recipe": known},
        "requirements": [["has_the_recipe", *held]],
        "rewards": {"recipes": [recipe]},
        **changes,
    }


def files():
    return {
        PACK: {
            "type": "minecraft:crafting_shaped",
            "category": "building",
            "key": {"#": GEM},
            "pattern": ["##", "##"],
            "result": {"id": BLOCK},
        },
        UNPACK: shapeless([BLOCK], {"id": GEM, "count": 4}),
        ALLOY: shapeless(["#ruby:bases", "minecraft:iron_ingot"], {"id": GEM}),
        BASES: {"values": ["#minecraft:coals"]},
        LOOT: loot(),
        BLOCKS: {"values": [BLOCK]},
        MINEABLE: {"values": ["#ruby:blocks"]},
        "data/minecraft/tags/block/beacon_base_blocks.json": {"values": ["#ruby:blocks"]},
        "data/ruby/recipe/sword.json": shapeless([GEM], {"id": "ruby:sword"}),
        "data/ruby/advancement/root.json": {},
        UNLOCK + "pack.json": unlock("ruby:pack", GEM),
        UNLOCK + "unpack.json": unlock("ruby:unpack", BLOCK),
        UNLOCK + "alloy.json": unlock("ruby:alloy", "#ruby:bases", ["minecraft:iron_ingot"]),
        UNLOCK + "sword.json": unlock("ruby:sword", GEM),
    }


class NamespaceData(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        top = Path(temporary.name)
        self.game, self.app, self.root = top / "game", top / "app", top / "root"
        self.report = top / "report.json"
        self.jars = self.game / "config/horizon_java/java-mods"
        self.jars.mkdir(parents=True)
        host = self.app / "sunrise-native-mods/horizon_java"
        host.mkdir(parents=True)
        (host / "sunrise-mod.toml").write_text(HOST)
        self.files = files()
        self.blocks, self.items = [BLOCK], {BLOCK: 64, GEM: 64, "ruby:sword": 1}
        self.vanilla = {"minecraft:iron_ingot": 64, "minecraft:coal": 64, "minecraft:charcoal": 64}
        self.packages = {"ruby": "both", "horizon_java": "both"}
        self.registered()
        root = self.root / ROOT
        root.parent.mkdir(parents=True)
        root.write_text("{}")
        coals = self.root / "data/minecraft/tags/item/coals.json"
        coals.parent.mkdir(parents=True)
        coals.write_text(json.dumps({"values": ["minecraft:coal", "minecraft:charcoal"]}))

    def registered(self, **report):
        """Both kinds of evidence, for the ids now in `blocks` and `items`."""
        typed = [("block", name) for name in self.blocks] + [("item", name) for name in self.items]
        rows = [{"registry": f"minecraft:{k}", "id": name, "typed": True} for k, name in typed]
        self.report.write_text(json.dumps({"status": "ok", "booted": True, "registrations": rows, **report}))
        items = self.vanilla | self.items
        self.root.mkdir(exist_ok=True)
        (self.root / "registries.json").write_text(json.dumps({
            "minecraft:block": {"entries": dict.fromkeys(self.blocks, {})},
            "minecraft:item": {"entries": dict.fromkeys(items, {})},
        }))
        (self.root / "items.json").write_text(json.dumps(
            {name: {"minecraft:max_stack_size": size} for name, size in items.items()}
        ))
        (self.root / "sunrise-enabled-mods.json").write_text(json.dumps(self.packages))

    def jar(self, name, mod_id, content):
        with zipfile.ZipFile(self.jars / name, "w") as archive:
            archive.writestr("fabric.mod.json", json.dumps({"id": mod_id}))
            archive.writestr(f"assets/{mod_id}/items/gem.json", "{}")
            for path, value in content.items():
                archive.writestr(path, value if isinstance(value, bytes) else json.dumps(value))

    def run_tool(self, *ids):
        self.jar("ruby.jar", "ruby", self.files)
        extra = [part for name in ids for part in ("--data", name)]
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = tool.main([
                "--game-dir", str(self.game), "--app", str(self.app), "--only", "ruby",
                "--registrations", str(self.report), "--content-root", str(self.root), *extra,
            ])
        return code, out.getvalue(), err.getvalue()

    def packed(self):
        with zipfile.ZipFile(self.game / "sunrise-mods/ruby.smod") as archive:
            return {n: archive.read(n) for n in archive.namelist() if n.startswith("data/")}

    def refused(self, *ids, why):
        code, out, err = self.run_tool(*(ids or (BLOCK, GEM)))
        self.assertEqual((code, out), (1, ""))
        self.assertIn(why, err)
        self.assertFalse((self.game / "sunrise-mods").exists())
        self.assertFalse((self.game / "sunrise-mods.txt").exists())

    def test_the_jars_own_files_are_copied_whole(self):
        code, out, err = self.run_tool(BLOCK, GEM)
        self.assertEqual((code, err), (0, ""))
        chosen = {PACK, UNPACK, ALLOY, BASES, LOOT, BLOCKS, MINEABLE, *UNLOCKS}
        self.assertEqual(self.packed(), {name: json.dumps(self.files[name]).encode() for name in chosen})
        row = json.loads(out)
        self.assertEqual(row["data"], {
            "files": sorted(chosen), "recipes_left_out": {},
            "unlocks_left_out": {}, "recipes_without_unlock": [],
        })
        self.assertEqual(row["skipped"][tool.DATA_REASON], len(self.files) - len(chosen))

    def test_only_the_ids_asked_for(self):
        self.assertEqual(self.run_tool(GEM)[0], 0)
        unlocks = UNLOCKS - {UNLOCK + "pack.json"}
        self.assertEqual(set(self.packed()), {UNPACK, ALLOY, BASES, *unlocks})
        self.assertEqual(self.run_tool()[0], 0)
        self.assertEqual(self.packed(), {}, "a run without --data goes back to assets alone")

    def test_both_kinds_of_evidence_are_needed(self):
        self.packages.pop("ruby")
        self.registered()
        self.refused(why="built without the package ruby")
        self.packages["ruby"] = "both"
        self.registered(registrations=[])
        self.refused(why="no item with this id is registered")
        self.registered(booted=False)
        self.refused(why="did not succeed")
        self.report.write_text("{}")
        self.refused(why="cannot be read")

    def test_an_untyped_row_is_no_registration(self):
        row = {"registry": "minecraft:item", "id": GEM, "typed": False}
        self.registered(registrations=[row])
        self.refused(GEM, why="no item with this id is registered")

    def test_an_id_of_another_mod_or_none(self):
        self.refused("other:gem", why="not an id of a mod given with --only")
        self.refused("ruby:", why="not an id of a mod given with --only")
        self.refused("ruby:nope", why="no item with this id is registered")

    def test_an_item_that_is_more_than_an_item(self):
        self.refused("ruby:sword", why="does not stack")

    def test_the_item_of_an_undelivered_block(self):
        self.files["assets/ruby/blockstates/gem.json"] = {}
        self.refused(GEM, why="the item of a block that is not registered")

    def test_dangling_references(self):
        for file, value, why in (
            (PACK, {**self.files[PACK], "key": {"#": "ruby:gone"}}, "item ruby:gone is not registered"),
            (PACK, {**self.files[PACK], "key": {"#": "minecraft:gone"}}, "item minecraft:gone is not"),
            (ALLOY, shapeless(["#ruby:gone"], {"id": GEM}), "item tag #ruby:gone is not in the jar"),
            (ALLOY, shapeless(["#minecraft:gone"], {"id": GEM}), "item tag #minecraft:gone does not exist"),
            (BASES, {"values": ["ruby:gone"]}, "item ruby:gone is not registered"),
            (BASES, {"values": ["#ruby:bases"]}, "contains itself"),
            (BASES, {"values": []}, "item tag #ruby:bases is empty"),
            (BLOCKS, {"values": [BLOCK, "ruby:gone"]}, "block ruby:gone is not registered"),
            (LOOT, loot(entries=[{"type": "minecraft:item", "name": "ruby:gone"}]), "item ruby:gone"),
        ):
            with self.subTest(why):
                self.files = files() | {file: value}
                self.refused(why=why)

    def test_an_optional_tag_entry_may_be_missing(self):
        self.files[BASES]["values"].append({"id": "other:gem", "required": False})
        self.assertEqual(self.run_tool(GEM)[0], 0)
        self.assertEqual(self.packed()[BASES], json.dumps(self.files[BASES]).encode())

    def test_malformed_recipes(self):
        shaped = self.files[PACK]
        for value in (
            {**shaped, "pattern": ["##", "#"]},
            {**shaped, "pattern": ["#?"]},
            {**shaped, "key": {"#": GEM, "X": GEM}},
            {**shaped, "result": {"id": BLOCK, "count": 65}},
            {**shaped, "result": {"id": BLOCK, "count": True}},
            {**shaped, "category": "gems"},
            shapeless([], {"id": BLOCK}),
            shapeless([GEM] * 10, {"id": BLOCK}),
            b'{"type": "minecraft:crafting_shaped",}',
        ):
            with self.subTest(value):
                self.files[PACK] = value
                self.refused(why=PACK)

    def test_unsupported_recipes_are_named_and_left_out(self):
        condition = {"fabric:load_conditions": [{"condition": "fabric:all_mods_loaded", "values": ["x"]}]}
        for value, why in (
            ({"type": "minecraft:smithing_transform", "result": {"id": GEM}}, "smithing_transform"),
            ({**self.files[ALLOY], **condition}, "load conditions"),
            (shapeless(["other:gem"], {"id": GEM}), "belongs to another mod"),
            (shapeless(["#c:gems"], {"id": GEM}), "belongs to another mod"),
            (shapeless([{"fabric:type": "fabric:any"}], {"id": GEM}), "custom ingredient"),
            (shapeless([GEM], {"id": GEM, "components": {}}), "components"),
        ):
            with self.subTest(why):
                self.files[ALLOY] = value
                code, out, err = self.run_tool(GEM)
                self.assertEqual((code, err), (0, ""))
                self.assertIn(why, json.loads(out)["data"]["recipes_left_out"][ALLOY])
                self.assertEqual(set(self.packed()), {UNPACK, UNLOCK + "unpack.json"})

    def unlocks(self, value):
        """The report after `value` replaces the advancement of `ruby:unpack`."""
        self.files[UNLOCK + "unpack.json"] = value
        code, out, err = self.run_tool(GEM)
        self.assertEqual((code, err), (0, ""))
        data = json.loads(out)["data"]
        self.assertEqual(UNLOCK + "unpack.json" in data["files"], not data["unlocks_left_out"])
        return data

    def test_other_ways_to_say_the_same_unlock(self):
        held = {"trigger": "inventory_changed", "conditions": {"items": [{"items": BLOCK}]}}
        for value in (
            unlock("ruby:unpack", BLOCK, sends_telemetry_event=False),
            unlock("ruby:unpack", criteria={"held": held}, requirements=[["held"]]),
            {k: v for k, v in unlock("ruby:unpack", criteria={"held": held}).items() if k != "requirements"},
        ):
            with self.subTest(value):
                self.assertEqual(self.unlocks(value)["recipes_without_unlock"], [])

    def test_an_unlock_that_is_not_by_held_items_stays_out(self):
        good = unlock("ruby:unpack", BLOCK)

        def held(conditions, trigger="minecraft:inventory_changed"):
            """`good` with another item criterion."""
            row = {"trigger": trigger, "conditions": conditions}
            return {**good, "criteria": {**good["criteria"], "has_0": row}}

        def known(conditions):
            row = {"trigger": "minecraft:recipe_unlocked", "conditions": conditions}
            return {**good, "criteria": {**good["criteria"], "has_the_recipe": row}}

        for value, why in (
            # Sunrise would match these with any item, or any recipe: an unlock at world start.
            (held({"items": [{"item": BLOCK}]}), "not a plain list of held items"),
            (held({"items": [{"tag": "ruby:bases"}]}), "not a plain list of held items"),
            (held({"items": [{}]}), "not a plain list of held items"),
            (held({"items": []}), "not a plain list of held items"),
            (held({}), "not a plain list of held items"),
            (held(None), "not a plain list of held items"),
            (known({"recipe": "ruby:unpack"}), "not about the recipe it unlocks"),
            (known({}), "not about the recipe it unlocks"),
            (known({"recipes": "ruby:pack"}), "not about the recipe it unlocks"),
            (known({"recipes": "#ruby:all"}), "not about the recipe it unlocks"),
            (held({}, "minecraft:tick"), "has the trigger minecraft:tick"),
            (held({"items": [{"items": BLOCK}], "slots": {}}), "not a plain list of held items"),
            (held({"items": [{"items": BLOCK, "count": 9}]}), "not a plain list of held items"),
            (held({"items": [{"items": "#c:gems"}]}), "belongs to another mod"),
            (unlock("ruby:unpack"), "holding items does not complete it"),
            ({**good, "requirements": [["has_0"], ["has_the_recipe"]]}, "does not complete it"),
            ({**good, "display": {}}, "more than a recipe book entry"),
            ({**good, "parent": "ruby:root"}, "more than a recipe book entry"),
            ({**good, "rewards": {"recipes": ["ruby:unpack"], "experience": 5}}, "something else"),
            ({**good, "rewards": {"recipes": ["ruby:unpack", "ruby:sword"]}}, "also unlocks ruby:sword"),
            ({**good, "fabric:load_conditions": []}, "load conditions"),
        ):
            with self.subTest(why, value=value):
                data = self.unlocks(value)
                self.assertIn(why, data["unlocks_left_out"][UNLOCK + "unpack.json"])
                self.assertEqual(data["recipes_without_unlock"], ["ruby:unpack"])
                self.assertIn(UNPACK, data["files"], "the recipe itself is still delivered")

    def test_a_recipe_without_an_advancement_is_named(self):
        del self.files[UNLOCK + "unpack.json"]
        code, out, _ = self.run_tool(GEM)
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["data"]["recipes_without_unlock"], ["ruby:unpack"])

    def test_an_unlock_brings_its_own_tag(self):
        self.files["data/ruby/tags/item/held.json"] = {"values": [BLOCK]}
        self.assertIn("data/ruby/tags/item/held.json", self.unlocks(unlock("ruby:unpack", "#ruby:held"))["files"])

    def test_unlocks_that_would_stop_the_game(self):
        good = unlock("ruby:unpack", BLOCK)
        for value, why in (
            (unlock("ruby:unpack", "ruby:gone"), "item ruby:gone is not registered"),
            (unlock("ruby:unpack", "#ruby:gone"), "item tag #ruby:gone is not in the jar"),
            ({**good, "criteria": {}}, "needs criteria"),
            ({**good, "requirements": []}, "do not match the criteria"),
            ({**good, "requirements": [["has_0"]]}, "do not match the criteria"),
            ({**good, "requirements": [["has_0", "has_the_recipe"], []]}, "do not match the criteria"),
            ({**good, "requirements": [["has_0", "has_the_recipe", "x"]]}, "do not match the criteria"),
            (json.dumps(good).encode() + b",", "not a strict JSON object"),
        ):
            with self.subTest(why, value=value):
                self.files[UNLOCK + "unpack.json"] = value
                self.refused(GEM, why=why)
        self.files = files()
        (self.root / ROOT).unlink()
        self.refused(GEM, why="advancement minecraft:recipes/root does not exist")

    def test_an_unlock_another_jar_has_too(self):
        self.jar("other.jar", "other", {UNLOCK + "unpack.json": {}})
        self.refused(GEM, why="other.jar has some of the same data files")

    def test_a_block_needs_loot_the_tool_supports(self):
        for value in (
            loot(condition={"type": "minecraft:match_tool"}),
            loot(conditions=[{"condition": "minecraft:survives_explosion"}]),
            loot(rolls={"min": 1, "max": 2}),
            loot(rolls=2),
            loot(bonus_rolls=1),
            loot(modifier={"type": "minecraft:set_count"}),
            loot(entries=[{"type": "minecraft:loot_table", "value": "minecraft:blocks/stone"}]),
            {**loot(), "type": "minecraft:chest"},
            {"type": "minecraft:block", "pools": []},
            {**loot(), "neoforge:conditions": []},
        ):
            with self.subTest(value):
                self.files[LOOT] = value
                self.refused(BLOCK, why=LOOT)
        del self.files[LOOT]
        self.refused(BLOCK, why=f"the jar has no {LOOT}")

    def test_a_shared_tag_is_only_added_to(self):
        for changes in ({"replace": True}, {"remove": ["minecraft:stone"]}):
            with self.subTest(changes):
                self.files[MINEABLE] = {"values": [BLOCK], **changes}
                self.refused(BLOCK, why="may only add values")

    def test_another_jar_with_the_same_file(self):
        self.jar("other.jar", "other", {MINEABLE: {"values": []}})
        self.assertEqual(self.run_tool(BLOCK)[0], 0, "a shared tag may have several contributors")
        (self.game / "sunrise-mods/ruby.smod").unlink()
        (self.game / "sunrise-mods").rmdir()
        (self.game / "sunrise-mods.txt").unlink()
        self.jar("other.jar", "other", {PACK: {}})
        self.refused(why="other.jar has some of the same data files")
        inner = (self.jars / "other.jar").read_bytes()
        self.jar("other.jar", "other", {"META-INF/jars/inner.jar": inner})
        self.refused(why="other.jar!/META-INF/jars/inner.jar has some")
        self.jar("other.jar", "other", {"META-INF/jars/inner.jar": b"no zip"})
        self.refused(why="cannot be checked")

    def test_a_jar_that_overlays_its_data(self):
        self.files["pack.mcmeta"] = {"pack": {}, "overlays": {"entries": []}}
        self.refused(why="pack.mcmeta changes")


if __name__ == "__main__":
    unittest.main()
