"""The fences of a proven jar that `namespace_packages.py --fence` may declare natively.

HotSpot registers these ids, but the start declares only their items: the runtime does not know
which vanilla class a jar constructed, so a `FenceBlock` row has no type and its item would place
nothing. A package that declares content itself is the only source of its namespace, so none of those
items reaches the game either; only the fences asked for do.

A native declaration states what the Java does, so it needs proof, not a name that ends in "fence".
`PROVEN` holds, per jar SHA-256, the ids `javap` shows to be exactly

    new FenceBlock(Properties.of().mapColor(WOOD).sound(SoundType.WOOD).strength(1.4F, 2.0F)
        .noOcclusion().setId(..))      with a plain      new BlockItem(block, new Properties().setId(..))

in a mod whose initialisers do nothing more to them. Any other build of the jar is refused, and so
are its subclasses (`WiredFence` hurts whoever touches it, which no template does).

The original group uses an oak fence for its sound and colour and a plain item to avoid
fuel behavior. This template also inherits the oak fence's note and lava ignition properties.
The declaration does not reproduce those two properties of the mod's fences.

`PINNED_FENCES` holds the same three styles in five more woods. Only the map colour and the `SoundType`
of their builder differ from the above, and each declaration names both. Their template is
`minecraft:warped_fence`: 26.3 builds it with a map colour, an instrument, a strength and a sound,
and `FireBlock` has no odds for it. So naming those four and `occludes` leaves nothing of the
template that `Properties.of()` does not have. (`oak_fence` also has `ignitedByLava`.) The key
`instrument` was read in one build of the game only, and a key or value it does not know stops the
start. So these ids need an app of that build (`SUNRISE`).
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import bake
import namespace_data
from namespace_data import Outside, Refused

WOODS = ("oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove")
PROVEN = {
    # mcw-fences-1.2.1-mc26.3fabric.jar
    "a27fb14e30b8c5ce3fc224a010dc8dabbac4804bfc888ad5ca32682a8d371dcb": {
        f"mcwfences:{wood}_{style}_fence" for wood in WOODS for style in ("picket", "stockade", "horse")
    },
}
# `horizon_java`'s `[native] sunrise` pins whose content reader takes `instrument` as a constant's name.
SUNRISE = {"814d486a73389a36d02a4e5b1e04e43edd13a439"}
# Wood: the `MapColor` id, and a vanilla block with the same `SoundType`.
WOOD_PROPERTIES = {
    "cherry": (20, "minecraft:cherry_planks"),  # COLOR_PINK, CHERRY_WOOD
    "bamboo": (18, "minecraft:bamboo_planks"),  # COLOR_YELLOW, BAMBOO_WOOD
    "pale_oak": (20, "minecraft:oak_planks"),  # COLOR_PINK, WOOD
    "crimson": (28, "minecraft:oak_planks"),  # COLOR_RED, WOOD
    "warped": (23, "minecraft:oak_planks"),  # COLOR_CYAN, WOOD
}
PINNED_FENCES = {
    # mcw-fences-1.2.1-mc26.3fabric.jar
    "a27fb14e30b8c5ce3fc224a010dc8dabbac4804bfc888ad5ca32682a8d371dcb": {
        f"mcwfences:{wood}_{style}_fence": look
        for wood, look in WOOD_PROPERTIES.items() for style in ("picket", "stockade", "horse")
    },
}
BLOCK = {
    "template": "minecraft:oak_fence",
    "properties": {"hardness": 1.4, "explosion_resistance": 2.0, "occludes": False},
    "item": False,
}
ITEM = {"template": "minecraft:brick"}


def fence_with_properties(look: tuple[int, str]) -> dict[str, object]:
    """Override the warped fence template with the properties set by the jar."""
    color, sounds = look
    properties = {**BLOCK["properties"], "instrument": "HARP", "map_color": color, "sounds": sounds}
    return {**BLOCK, "template": "minecraft:warped_fence", "properties": properties}


# Every fence must be in all of them: a fence joins only fences of the same `wooden_fences` side.
TAGS = tuple(
    f"data/minecraft/tags/{name}.json"
    for name in ("block/fences", "block/wooden_fences", "block/mineable/axe", "item/fences", "item/wooden_fences")
)


class Known:
    """Vanilla's own ids and the fences of this run: all a recipe here may name."""

    def __init__(self, fences: list[str]):
        vanilla = bake.vanilla_tables()
        if vanilla is None:
            raise Refused("no vanilla item table to check the recipes against")
        self.items = vanilla.items | set(fences)

    def has(self, kind: str, name: str) -> bool:
        return kind == "item" and name in self.items

    def stack(self, item: str) -> int:
        return 64


def registered(report: Path, ids: list[str]) -> dict[str, object]:
    """The jar ran in this pack and registered each id, and no start types its block yet."""
    try:
        start = json.loads(report.read_bytes())
        if start["booted"] is not True or start["status"] != "ok":
            raise ValueError("the reported start did not succeed")
        rows = {}
        for r in start["registrations"]:
            key = (r["registry"], r["id"])
            if key[1] in ids and key[0] in ("minecraft:item", "minecraft:block"):
                if key in rows:
                    raise ValueError(f"ambiguous registration of {key[1]}")
                rows[key] = r["typed"]
        mains = [
            e["returned"] for e in start.get("entrypoint_results", [])
            if e["stage"] == "main" and e["class"] == "net.kikoz.mcwfences.MacawsFences"
        ]
    except (OSError, KeyError, TypeError, ValueError) as error:
        raise Refused(f"registration evidence cannot be read: {error!r}") from error
    for name in ids:
        if rows.get(("minecraft:item", name)) is not True or ("minecraft:block", name) not in rows:
            raise Refused(f"{name}: the reported start did not register its block and item")
        if rows["minecraft:block", name] is not False:
            raise Refused(f"{name}: its block is typed now, so use --data")

    return {
        "launch_verdict": start.get("verdict"),
        "main_returned": mains[0] if len(mains) == 1 else None,
        "delivery": "native fence declarations",
    }


def art(assets: dict[str, bytes], mod_id: str, paths: list[str]) -> tuple[dict[str, bytes], set[str]]:
    """The item definitions, block states, models and textures of `paths`, and the vanilla assets
    they name. A name that is neither the jar's nor vanilla's is refused."""
    taken: dict[str, bytes] = {}
    vanilla: set[str] = set()

    def take(file: str) -> None:
        if file in taken:
            return
        if file not in assets:
            raise Refused(f"{file} is not in the jar")
        taken[file] = assets[file]
        if file.endswith(".json"):
            follow(namespace_data.strict(assets[file], file), "/models/" in file)
        elif f"{file}.mcmeta" in assets:
            taken[f"{file}.mcmeta"] = assets[f"{file}.mcmeta"]

    def name(kind: str, text: str, suffix: str) -> None:
        namespace, path = namespace_data.identifier(text).split(":", 1)
        if namespace == mod_id:
            take(f"assets/{mod_id}/{kind}/{path}{suffix}")
        elif namespace == "minecraft":
            vanilla.add(f"assets/minecraft/{kind}/{path}{suffix}")
        else:
            raise Refused(f"{text} belongs to another mod")

    def follow(value: object, model: bool) -> None:
        if model:
            if "parent" in value:
                name("models", value["parent"], ".json")
            for texture in value.get("textures", {}).values():
                if not isinstance(texture, str):
                    raise Refused("a texture that is not a name")
                if not texture.startswith("#"):
                    name("textures", texture, ".png")
        elif isinstance(value, dict):
            for key, inner in value.items():
                if key == "model" and isinstance(inner, str):
                    name("models", inner, ".json")
                else:
                    follow(inner, False)
        elif isinstance(value, list):
            for inner in value:
                follow(inner, False)

    for path in paths:
        take(f"assets/{mod_id}/items/{path}.json")
        take(f"assets/{mod_id}/blockstates/{path}.json")
    return taken, vanilla


def select(
    jars: list[Path], owner: Path, mod_id: str, ids: list[str], assets: dict[str, bytes], report: Path,
    sunrise: str | None = None,
) -> tuple[list[tuple[str, bytes]], dict[str, object]]:
    """Every file of a package that declares `ids`, and what a reader should know about them.
    `sunrise` is the build of the game the package is for; only the ids of `PINNED_FENCES` need it."""
    ids = sorted(set(ids))
    sha = hashlib.sha256(owner.read_bytes()).hexdigest()
    proven, looks = PROVEN.get(sha), PINNED_FENCES.get(sha, {})
    if proven is None:
        raise Refused(f"{owner.name}: not a build whose fences were read")
    for name in ids:
        if name in looks:
            if sunrise not in SUNRISE:
                raise Refused(f"{name}: its declaration was not read for this build of the game")
        elif name not in proven:
            raise Refused(f"{name}: not proven to be a plain wooden FenceBlock")
    evidence = registered(report, ids)

    paths = [name.split(":", 1)[1] for name in ids]
    files, vanilla = art(assets, mod_id, paths)
    files |= {file: data for file, data in assets.items() if file.startswith(f"assets/{mod_id}/lang/")}
    data = namespace_data.JarData(owner, mod_id, Known(ids))
    for name, path in zip(ids, paths):
        recipes = []
        for file in sorted(f for f in data.files if f.startswith(f"data/{mod_id}/recipe/")):
            value = namespace_data.strict(data.files[file], file)
            result = value.get("result")
            if (result.get("id") if isinstance(result, dict) else result) == name:
                try:
                    if value.get("type") not in namespace_data.RECIPES:
                        raise Outside(f"recipe type {value.get('type')!r}")
                    need: set[str] = set()
                    data.recipe(data.parsed(file), need)
                    if need:
                        raise Outside("it names a tag of the jar")
                except (Outside, Refused) as error:
                    raise Refused(f"{file}: {error}") from error
                recipes.append(file)
        if not recipes:
            raise Refused(f"{name}: no recipe, so it cannot be made in survival")
        files |= {file: data.files[file] for file in recipes}

        # 26.3 reads a pool's `condition`. The jar still has the older `conditions`, which vanilla
        # skips, so its fences always drop. Written without that key, the table says just that.
        file = f"data/{mod_id}/loot_table/blocks/{path}.json"
        pool = {"rolls": 1, "entries": [{"type": "minecraft:item", "name": name}]}
        old = {**pool, "conditions": [{"condition": "minecraft:survives_explosion"}]}
        if file not in data.files or data.parsed(file) != {"type": "minecraft:block", "pools": [old]}:
            raise Refused(f"{file}: not the drop of one fence")
        files[file] = bake._declaration_bytes({"type": "minecraft:block", "pools": [pool]})

        files[f"data/{mod_id}/sunrise/block/{path}.json"] = bake._declaration_bytes(
            {**(fence_with_properties(looks[name]) if name in looks else BLOCK), "block_item": name}
        )
        files[f"data/{mod_id}/sunrise/item/{path}.json"] = bake._declaration_bytes({**ITEM, "block": name})

    # The jar's tags name all its fences, and most are not declared: only these entries are kept.
    for file in TAGS:
        value = data.parsed(file) if file in data.files else {}
        if value.get("replace", False) is not False or not set(ids) <= set(value.get("values", [])):
            raise Refused(f"{file}: does not add every requested fence")
        files[file] = bake._declaration_bytes({"replace": False, "values": ids})
    namespace_data.sole_owner(jars, owner, set(files))
    return sorted(files.items()), {
        "declared": ids,
        "source": evidence,
        "vanilla_assets": sorted(vanilla),
        "recipes_without_unlock": ids,
    }
