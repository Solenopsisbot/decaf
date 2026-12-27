"""The part of a Fabric jar's `data/` that `namespace_packages.py --data` may put in a package.

One id at a time, asked for by name. Every file is copied byte for byte or not at all, and only when
each id it names is one the last start of the game registered. Sunrise refuses to open a world over
one recipe with an unknown item, and drops an unknown entry out of a tag without a word, so an id
this module cannot resolve refuses the run.

What is copied for an id: the `crafting_shaped` and `crafting_shapeless` recipes that make it; for a
block, its loot table and the `mineable/*` and `needs_*_tool` tags that reach it; the advancements
that put those recipes in the recipe book when the player holds the items the mod names; and the
jar's own tags those files name. Everything else stays out: smithing, cooking and other recipe
types, load conditions, result components, tags of other namespaces, other advancements, and items
that do not stack. HotSpot declares such an item from an inferred template, so a pickaxe or a helmet
would be craftable but would not work as one.
"""

from __future__ import annotations

import io
import json
import re
import zipfile
from pathlib import Path

import bake

RECIPES = {"minecraft:crafting_shaped", "minecraft:crafting_shapeless"}
RECIPE_KEYS = {"type", "category", "group", "show_notification", "result"}
CATEGORIES = {"building", "redstone", "equipment", "misc"}
CONDITION_KEYS = {"fabric:load_conditions", "neoforge:conditions"}
OVERLAY_KEYS = {"overlays", "fabric:overlays", "neoforge:overlays", "filter"}
UNLOCK_KEYS = {"parent", "criteria", "requirements", "rewards", "sends_telemetry_event"}
RECIPE_ROOT = "minecraft:recipes/root"
IDENTIFIER = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
MINING_TAG = re.compile(r"data/minecraft/tags/block/(mineable/[a-z0-9_./-]+|needs_[a-z0-9_]+_tool)\.json")
SURVIVES = {"type": "minecraft:survives_explosion"}
MAX_NESTED = 64 << 20


class Refused(Exception):
    """Nothing is written: something a requested package needs is not proven."""


class Outside(Exception):
    """A file this module does not support. It is left out, or refused where it is needed."""


def identifier(text: object) -> str:
    """A full id; one without a namespace is vanilla's."""
    if not isinstance(text, str):
        raise Refused(f"{text!r} is not an id")
    full = text if ":" in text else f"minecraft:{text}"
    if not IDENTIFIER.fullmatch(full):
        raise Refused(f"{text!r} is not an id")
    return full


def strict(data: bytes, where: str) -> dict:
    value, good = bake._strict_json(data)
    if not good or not isinstance(value, dict):
        raise Refused(f"{where}: not a strict JSON object")
    return value


class Evidence:
    """The ids Java registered with a type (a Decaf report), and what Sunrise made of them (the
    resource root the game wrote on its last start with the asset packages)."""

    def __init__(self, report: Path, root: Path):
        self.root = root
        try:
            start = json.loads(report.read_bytes())
            if start["booted"] is not True or start["status"] != "ok":
                raise ValueError("the reported start did not succeed")
            self.java = {(r["registry"], r["id"]) for r in start["registrations"] if r["typed"] is True}
            registries = json.loads((root / "registries.json").read_bytes())
            self.ids = {k: set(registries[f"minecraft:{k}"]["entries"]) for k in ("block", "item")}
            self.items = json.loads((root / "items.json").read_bytes())
            self.packages = set(json.loads((root / "sunrise-enabled-mods.json").read_bytes()))
        except (OSError, KeyError, TypeError, ValueError) as error:
            raise Refused(f"registration evidence cannot be read: {error!r}") from error

    def has(self, kind: str, name: str) -> bool:
        vanilla = name.startswith("minecraft:")
        return name in self.ids[kind] and (vanilla or (f"minecraft:{kind}", name) in self.java)

    def stack(self, item: str) -> int:
        size = self.items.get(item, {}).get("minecraft:max_stack_size")
        return size if type(size) is int else 1


class JarData:
    """One jar's data files, and the ones chosen from them."""

    def __init__(self, jar: Path, mod_id: str, evidence: Evidence):
        self.jar, self.mod_id, self.evidence = jar, mod_id, evidence
        self.files: dict[str, bytes] = {}
        self.assets: set[str] = set()
        self.chosen: set[str] = set()
        try:
            entries = bake._zip_entries(jar, bake.JarBake(jar=jar.name))
        except bake.UnsafeJar as error:
            raise Refused(f"{jar.name}: {error}") from error
        for name, data in entries:
            if name.startswith("assets/"):
                self.assets.add(name)
            elif name.startswith("data/") and name.endswith(".json"):
                if name in self.files:
                    raise Refused(f"{jar.name}: {name} is in the jar twice")
                self.files[name] = data
            elif name == "pack.mcmeta" and OVERLAY_KEYS & strict(data, name).keys():
                raise Refused(f"{jar.name}: pack.mcmeta changes which data files are used")

    def parsed(self, name: str) -> dict:
        if not all(bake.PLAIN_PART.fullmatch(part) for part in name.split("/")):
            raise Refused(f"{name}: not a plain content path")
        value = strict(self.files[name], name)
        if CONDITION_KEYS & value.keys():
            raise Outside("it has load conditions, and the package list is not the Java mod list")
        return value

    def known(self, name: str) -> None:
        if name.split(":")[0] not in ("minecraft", self.mod_id):
            raise Outside(f"it needs {name}, which belongs to another mod")

    def item(self, text: object) -> str:
        name = identifier(text)
        self.known(name)
        if name == "minecraft:air" or not self.evidence.has("item", name):
            raise Refused(f"item {name} is not registered")
        return name

    def tag(self, kind: str, name: str, need: set[str], path: tuple[str, ...] = ()) -> set[str]:
        """The members of a tag. Adds the jar's own tag files it takes to `need`."""
        self.known(name)
        if name in path:
            raise Refused(f"tag #{name} contains itself")
        namespace, rest = name.split(":", 1)
        file = f"data/{namespace}/tags/{kind}/{rest}.json"
        if namespace == "minecraft":
            try:
                value = strict((self.evidence.root / file).read_bytes(), file)
            except OSError as error:
                raise Refused(f"{kind} tag #{name} does not exist") from error
        elif file in self.files:
            value = self.parsed(file)
            need.add(file)
        else:
            raise Refused(f"{kind} tag #{name} is not in the jar")
        return self.members(kind, value, need, (*path, name))

    def members(self, kind: str, value: dict, need: set[str], path: tuple[str, ...]) -> set[str]:
        if value.keys() - {"values", "replace"} or value.get("replace", False) is not False:
            raise Outside("a tag file here may only add values")
        if not isinstance(value.get("values"), list):
            raise Refused("a tag has no list of values")
        out: set[str] = set()
        for entry in value["values"]:
            required = True
            if isinstance(entry, dict):
                if entry.keys() - {"id", "required"} or type(entry.get("required", True)) is not bool:
                    raise Outside("a tag entry with other keys than id and required")
                entry, required = entry.get("id"), entry.get("required", True)
            if not isinstance(entry, str):
                raise Refused(f"{entry!r} is not a tag entry")
            name = identifier(entry.removeprefix("#"))
            try:
                if entry.startswith("#"):
                    taken: set[str] = set()
                    out |= self.tag(kind, name, taken, path)
                    need |= taken
                else:
                    self.known(name)
                    if not self.evidence.has(kind, name):
                        raise Refused(f"{kind} {name} is not registered")
                    out.add(name)
            except (Refused, Outside):
                if required:
                    raise
        return out

    def ingredient(self, value: object, need: set[str]) -> None:
        if isinstance(value, str) and value.startswith("#"):
            name = identifier(value[1:])
            if not self.tag("item", name, need):
                raise Refused(f"item tag #{name} is empty")
        elif isinstance(value, str):
            self.item(value)
        elif isinstance(value, list) and value and all(isinstance(v, str) and v[:1] != "#" for v in value):
            for name in value:
                self.item(name)
        else:
            raise Outside("a custom ingredient")

    def recipe(self, value: dict, need: set[str]) -> None:
        shaped = value["type"].endswith("shaped")
        if value.keys() - RECIPE_KEYS - ({"key", "pattern"} if shaped else {"ingredients"}):
            raise Outside("a recipe with other keys than vanilla's")
        if (
            value.get("category", "misc") not in CATEGORIES
            or not isinstance(value.get("group", ""), str)
            or type(value.get("show_notification", True)) is not bool
        ):
            raise Refused("malformed category, group or show_notification")
        if shaped:
            rows, key = value.get("pattern"), value.get("key")
            if not (
                isinstance(rows, list)
                and 1 <= len(rows) <= 3
                and all(isinstance(row, str) and 1 <= len(row) <= 3 for row in rows)
                and len({len(row) for row in rows}) == 1
                and isinstance(key, dict)
                and all(len(symbol) == 1 for symbol in key)
                and " " not in key
                and set("".join(rows)) - {" "} == key.keys() != set()
            ):
                raise Refused("malformed pattern or key")
            ingredients = list(key.values())
        else:
            ingredients = value.get("ingredients")
            if not isinstance(ingredients, list) or not 1 <= len(ingredients) <= 9:
                raise Refused("a shapeless recipe takes 1 to 9 ingredients")
        for one in ingredients:
            self.ingredient(one, need)
        result = value["result"]
        if isinstance(result, dict) and result.keys() - {"id", "count"}:
            raise Outside("a result with components")
        name = self.item(result["id"] if isinstance(result, dict) else result)
        count = result.get("count", 1) if isinstance(result, dict) else 1
        if type(count) is not int or not 1 <= count <= self.evidence.stack(name):
            raise Refused(f"{count!r} is not a count of {name}")

    def unlock(self, value: dict, rewards: set[str], need: set[str]) -> None:
        """An advancement that only puts `rewards` in the recipe book, once certain items are held.

        Sunrise reads an absent or misspelt field of a condition as "anything", so an old
        `{"item": ...}` predicate or `{"recipe": ...}` condition would unlock at the first item or
        recipe. Only the exact current form is taken."""
        if value.keys() - UNLOCK_KEYS or value.get("parent") != RECIPE_ROOT:
            raise Outside("more than a recipe book entry")
        if type(value.get("sends_telemetry_event", False)) is not bool:
            raise Refused("malformed sends_telemetry_event")
        if value["rewards"].keys() != {"recipes"}:
            raise Outside("it also gives something else than recipes")
        if not (self.evidence.root / "data/minecraft/advancement/recipes/root.json").is_file():
            raise Refused(f"advancement {RECIPE_ROOT} does not exist")
        criteria = value.get("criteria")
        if not isinstance(criteria, dict) or not criteria:
            raise Refused("an advancement needs criteria")
        by_item = set()
        for name, criterion in criteria.items():
            if not isinstance(criterion, dict) or criterion.keys() - {"trigger", "conditions"}:
                raise Refused(f"malformed criterion {name}")
            trigger, conditions = identifier(criterion.get("trigger")), criterion.get("conditions")
            if trigger == "minecraft:recipe_unlocked":
                if (
                    not isinstance(conditions, dict)
                    or conditions.keys() != {"recipes"}
                    or not isinstance(conditions["recipes"], str)
                    or conditions["recipes"].startswith("#")
                    or identifier(conditions["recipes"]) not in rewards
                ):
                    raise Outside(f"criterion {name} is not about the recipe it unlocks")
            elif trigger == "minecraft:inventory_changed":
                items = conditions.get("items") if isinstance(conditions, dict) else None
                if (
                    not isinstance(items, list)
                    or not items
                    or conditions.keys() != {"items"}
                    or not all(isinstance(one, dict) and one.keys() == {"items"} for one in items)
                ):
                    raise Outside(f"criterion {name} is not a plain list of held items")
                for one in items:
                    self.ingredient(one["items"], need)
                by_item.add(name)
            else:
                raise Outside(f"criterion {name} has the trigger {trigger}")
        groups = value.get("requirements", [[name] for name in criteria])
        if (
            not isinstance(groups, list)
            or not all(isinstance(g, list) and all(isinstance(n, str) for n in g) for g in groups)
            or {name for group in groups for name in group} != criteria.keys()
            or [] in groups
        ):
            raise Refused("the requirements do not match the criteria")
        if not all(by_item & set(group) for group in groups):
            raise Outside("holding items does not complete it")

    def choose_unlocks(self) -> tuple[dict[str, str], list[str]]:
        """Takes the advancements that unlock the chosen recipes. Returns the ones for them that
        stay out, and why, and the recipes no advancement taken here unlocks."""
        prefix = f"data/{self.mod_id}/recipe/"
        recipes = {
            f"{self.mod_id}:{file.removeprefix(prefix).removesuffix('.json')}"
            for file in self.chosen
            if file.startswith(prefix)
        }
        take: set[str] = set()
        left: dict[str, str] = {}
        unlocked: set[str] = set()
        for file in sorted(f for f in self.files if f.startswith(f"data/{self.mod_id}/advancement/")):
            try:
                value = strict(self.files[file], file)
                rewards = value.get("rewards")
                named = rewards.get("recipes") if isinstance(rewards, dict) else None
                if not isinstance(named, list) or not all(isinstance(name, str) for name in named):
                    continue
                named = {name if ":" in name else f"minecraft:{name}" for name in named}
                if not named & recipes:
                    continue
                if named - recipes:
                    raise Outside(f"it also unlocks {min(named - recipes)}, which is not delivered")
                need: set[str] = set()
                self.unlock(self.parsed(file), named, need)
                take |= {file, *need}
                unlocked |= named
            except Outside as error:
                left[file] = str(error)
            except Refused as error:
                raise Refused(f"{file}: {error}") from error
        self.chosen |= take
        return left, sorted(recipes - unlocked)

    def loot(self, value: dict) -> None:
        """Pools that drop named items, always or when the block survives an explosion."""
        if value.keys() - {"type", "pools", "random_sequence"} or value.get("type") != "minecraft:block":
            raise Outside("not a plain block loot table")
        if "random_sequence" in value:
            identifier(value["random_sequence"])
        if not isinstance(value.get("pools"), list) or not value["pools"]:
            raise Outside("a loot table that drops nothing")
        for pool in value["pools"]:
            if (
                not isinstance(pool, dict)
                or pool.keys() - {"rolls", "entries", "condition"}
                or type(pool.get("rolls")) not in (int, float)
                or pool["rolls"] != 1
                or pool.get("condition", SURVIVES) != SURVIVES
                or not isinstance(pool.get("entries"), list)
                or len(pool["entries"]) != 1
                or not isinstance(pool["entries"][0], dict)
                or pool["entries"][0].keys() != {"type", "name"}
                or pool["entries"][0]["type"] != "minecraft:item"
            ):
                raise Outside("a loot pool that is not one item, at most behind survives_explosion")
            self.item(pool["entries"][0]["name"])

    def choose(self, name: str) -> dict[str, str]:
        """Takes the files of one id. Returns the recipes for it that stay out, and why."""
        path = name.split(":", 1)[1]
        evidence = self.evidence
        if self.mod_id not in evidence.packages:
            raise Refused(f"the resource root was built without the package {self.mod_id}")
        if not evidence.has("item", name):
            raise Refused(f"{name}: no item with this id is registered")
        block = evidence.has("block", name)
        if not block and f"assets/{self.mod_id}/blockstates/{path}.json" in self.assets:
            raise Refused(f"{name}: the item of a block that is not registered")
        if evidence.stack(name) < 2:
            raise Refused(f"{name}: does not stack, so it is more than a plain item or block")

        take: set[str] = set()
        left: dict[str, str] = {}
        for file in sorted(f for f in self.files if f.startswith(f"data/{self.mod_id}/recipe/")):
            try:
                value = strict(self.files[file], file)
                result = value.get("result")
                made = result.get("id") if isinstance(result, dict) else result
                if made != name:
                    continue
                if value.get("type") not in RECIPES:
                    raise Outside(f"recipe type {value.get('type')!r}")
                need: set[str] = set()
                self.recipe(self.parsed(file), need)
                take |= {file, *need}
            except Outside as error:
                left[file] = str(error)
            except Refused as error:
                raise Refused(f"{file}: {error}") from error
        if block:
            file = f"data/{self.mod_id}/loot_table/blocks/{path}.json"
            if file not in self.files:
                raise Refused(f"{name}: the jar has no {file}")
            try:
                self.loot(self.parsed(file))
            except (Refused, Outside) as error:
                raise Refused(f"{file}: {error}") from error
            take.add(file)
            for file in sorted(filter(MINING_TAG.fullmatch, self.files)):
                need = set()
                try:
                    reached = self.members("block", self.parsed(file), need, ())
                except (Refused, Outside) as error:
                    raise Refused(f"{file}: {error}") from error
                if name in reached:
                    take |= {file, *need}
        if not take:
            raise Refused(f"{name}: no supported data in {self.jar.name}")
        self.chosen |= take
        return left


def holders(source: object, where: str, wanted: set[str], depth: int = 0) -> list[str]:
    """This archive and its nested jars, those that hold a wanted path."""
    found = []
    try:
        with zipfile.ZipFile(source) as archive:
            if wanted & set(archive.namelist()):
                found.append(where)
            for info in archive.infolist():
                if info.filename.endswith(".jar"):
                    if info.file_size > MAX_NESTED or depth == 4:
                        raise ValueError(f"{info.filename} is too large or too deep to check")
                    inner = io.BytesIO(archive.read(info))
                    found += holders(inner, f"{where}!/{info.filename}", wanted, depth + 1)
    except (*bake.JAR_READ_ERRORS, RuntimeError, zipfile.BadZipFile) as error:
        raise Refused(f"{where}: cannot be checked for the same data files: {error}") from error
    return found


def sole_owner(jars: list[Path], owner: Path, files: set[str]) -> None:
    """Refuses a file of the mod's namespace that another jar has too: pack order picks one."""
    wanted = {name for name in files if not name.startswith("data/minecraft/")}
    for jar in jars:
        for holder in holders(jar, jar.name, wanted):
            if holder != owner.name:
                raise Refused(f"{owner.name}: {holder} has some of the same data files")


def select(
    jars: list[Path], owner: Path, mod_id: str, ids: list[str], evidence: Evidence
) -> tuple[list[tuple[str, bytes]], dict[str, object]]:
    """The data files to add to the package of `mod_id`, and what was left out."""
    data = JarData(owner, mod_id, evidence)
    left: dict[str, str] = {}
    for name in dict.fromkeys(ids):
        left.update(data.choose(name))
    unlocks_left, locked = data.choose_unlocks()
    sole_owner(jars, owner, data.chosen)
    return [(name, data.files[name]) for name in sorted(data.chosen)], {
        "recipes_left_out": left,
        "unlocks_left_out": unlocks_left,
        "recipes_without_unlock": locked,
    }
