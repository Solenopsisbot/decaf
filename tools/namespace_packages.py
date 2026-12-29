#!/usr/bin/env python3
"""Write Sunrise content packages that give a Fabric jar's own namespace to Horizon Java.

`tools/bake.py` needs the interpreter to run a jar alone, and refuses the jar when it cannot (any
jar with Mixins). The HotSpot engine runs the whole pack inside the game instead, so there the
blocks and items are declared at registration. Sunrise still needs an installed package that owns
the namespace. This tool writes that package and nothing it cannot prove from the jar:

* a manifest with `served_by = "horizon_java"`, whose only namespace is the jar's `fabric.mod.json`
  id;
* the jar's own `assets/<id>/` files, of the kinds `bake.py` copies, byte for byte.

Without `--fence` it never writes a block, item or menu declaration. By default it leaves every `data/` file out: a
recipe or loot table that names an item no engine declared can stop the game. The report counts them.

    python3 tools/namespace_packages.py --game-dir GAME --app APP --only advancednetherite

`--data ID` adds the crafting recipes, their recipe book unlocks, block loot table and mining tags of
one id, as the jar has them (`namespace_data.py` says which kinds). It needs what a start of the game with the asset
packages registered: Decaf's report, and the resource root Sunrise wrote. Run the tool again without
`--data` to go back to assets alone.

`--fence ID` is the one exception to "never a declaration", for a jar whose bytecode was read
(`namespace_fences.py`): the package then declares those wooden fences itself, with their recipes,
drops, tags and art, and nothing else of the mod. It needs only `--registrations`.

    ... --data advancednetherite:netherite_iron_block --registrations REPORT.json \\
        --content-root SUNRISE_HOME/.sunrise-cache/mod-content/HASH

Packages go to GAME/sunrise-mods/ and are turned on in GAME/sunrise-mods.txt, unless the player
turned that id off. `cargo sunrise-mod run` uses mod/target/sunrise-mod/run/{game,app} and keeps
the game folder between runs. Nothing is written unless every requested id passes.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import tomllib
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bake  # noqa: E402
import namespace_data  # noqa: E402
import namespace_fences  # noqa: E402
from namespace_data import Refused  # noqa: E402

# sunrise-mod-package `manifest::RESERVED_IDS` and `BUILTIN_PREFIX`.
SITE_IDS = {"account", "edit", "index", "mine", "policy", "registry-page", "submit"}
BUILTIN_PREFIX = "sunrise_"
MANIFEST = bake.SUNRISE.manifest
DATA_REASON = "data left out: it may name ids no engine has declared"
FOREIGN_REASON = "another namespace than the jar's mod id"


def package_manifest(path: Path) -> dict:
    """A package's manifest, from a folder or a `.smod`."""
    try:
        if path.is_dir():
            data = (path / MANIFEST).read_bytes()
        else:
            with zipfile.ZipFile(path) as archive:
                data = archive.read(MANIFEST)
        manifest = tomllib.loads(data.decode("utf-8"))
    except (OSError, KeyError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        raise Refused(f"{path}: unreadable package, so its namespaces are unknown: {error}") from error
    names = manifest.get("namespaces", [])
    if not isinstance(manifest.get("id"), str) or not (
        isinstance(names, list) and all(isinstance(name, str) for name in names)
    ):
        raise Refused(f"{path}: malformed package manifest, so its namespaces are unknown")
    return manifest


def packages_in(folder: Path) -> list[tuple[Path, dict]]:
    if not folder.is_dir():
        return []
    return [
        (path, package_manifest(path))
        for path in sorted(folder.iterdir())
        if path.suffix == ".smod" or (path / MANIFEST).exists()
    ]


def owned(manifest: dict) -> set[str]:
    return {manifest["id"], *manifest.get("namespaces", [])}


def fabric_metadata(jar: Path) -> tuple[str, set[str]]:
    """The jar's own mod id and the ids it `provides`."""
    try:
        with zipfile.ZipFile(jar) as archive:
            names = archive.namelist()
            if names.count("fabric.mod.json") != 1:
                raise ValueError("not exactly one fabric.mod.json")
            meta = json.loads(archive.read("fabric.mod.json").decode("utf-8"), strict=False)
        mod_id, provides = meta["id"], meta.get("provides", [])
        if not isinstance(mod_id, str) or not (
            isinstance(provides, list) and all(isinstance(name, str) for name in provides)
        ):
            raise ValueError("id or provides has another type")
    except (OSError, KeyError, TypeError, ValueError, RuntimeError, zipfile.BadZipFile) as error:
        raise Refused(f"{jar.name}: its mod ids cannot be read: {error}") from error
    return mod_id, set(provides)


def usable_id(mod_id: str) -> bool:
    return (
        bake.PACKAGE_ID.fullmatch(mod_id) is not None
        and mod_id not in bake.RESERVED_IDS | bake.SUNRISE_RESERVED_NAMESPACES | SITE_IDS
        and mod_id != bake.SERVING_MOD
        and not mod_id.startswith(BUILTIN_PREFIX)
    )


def description(mod_id: str) -> str:
    return f"Namespace of the Fabric mod {mod_id}, declared at registration by {bake.SERVING_MOD}."


def manifest_text(mod_id: str) -> str:
    return (
        f'id = "{mod_id}"\nname = "{mod_id}"\nversion = "1.0.0"\n'
        f'description = "{description(mod_id)}"\nauthors = []\napi = "0.2"\nside = "both"\n'
        f'capabilities = ["registries"]\nserved_by = "{bake.SERVING_MOD}"\n'
    )


def own_assets(jar: Path, mod_id: str) -> tuple[list[tuple[str, bytes]], dict[str, int]]:
    """The jar's `assets/<mod_id>/` files a package may carry, and what was left out."""
    record = bake.JarBake(jar=jar.name)
    try:
        entries = bake._zip_entries(jar, record)
    except bake.UnsafeJar as error:
        raise Refused(f"{jar.name}: {error}") from error
    files: dict[str, bytes] = {}
    for name, data in entries:
        classified = bake._classify(name)
        if classified is None:
            continue
        top, namespace, rest = classified
        if top == "data":
            record.skip(DATA_REASON, name)
        elif namespace != mod_id:
            record.skip(FOREIGN_REASON, name)
        elif bake._refused_suffix(name) or bake._executable_content(data):
            record.skip("code or an executable, never copied", name)
        elif not all(
            bake.PLAIN_PART.fullmatch(part) and part not in (".", "..") for part in name.split("/")
        ):
            record.skip("not a plain content path", name)
        elif bake._allowed(top, namespace, rest, name, record):
            if name in files:
                raise Refused(f"{jar.name}: {name} is in the jar twice")
            files[name] = data
    return sorted(files.items()), {why: row.count for why, row in record.skipped.items()}


def plan(
    jars: list[Path],
    game_dir: Path,
    app: Path,
    only: list[str],
    data: list[str] = (),
    evidence: namespace_data.Evidence | None = None,
    fences: list[str] = (),
    report: Path | None = None,
) -> list[dict]:
    """Every package to write, or `Refused`. Writes nothing."""
    # The game's own packages. The serving mod must be one of them and accept served content
    # (sunrise-mod-package `dependencies::validate_served_by`).
    built_in = packages_in(app / "sunrise-native-mods")
    host = [m for _, m in built_in if m["id"] == bake.SERVING_MOD]
    native = host[0].get("native") if len(host) == 1 else None
    if not isinstance(native, dict) or native.get("serves_content") is not True:
        raise Refused(f"{app}: no built-in {bake.SERVING_MOD} with serves_content = true")
    if host[0].get("side", "both") != "both":
        raise Refused(f"{app}: {bake.SERVING_MOD} does not cover both sides")
    taken = [(path, owned(manifest)) for path, manifest in built_in]

    out = game_dir / bake.MODS_DIR
    for path, manifest in packages_in(out):
        mine = manifest.get("description") == description(manifest["id"])
        if not (mine and path == out / f"{manifest['id']}.smod" and path.is_file()):
            taken.append((path, owned(manifest)))

    claims: dict[str, list[str]] = {}
    owner: dict[str, Path] = {}
    for jar in jars:
        mod_id, provides = fabric_metadata(jar)
        owner[mod_id] = jar
        for name in {mod_id, *provides}:
            claims.setdefault(name, []).append(jar.name)

    for name in data:
        if name.split(":", 1)[0] not in only or not namespace_data.IDENTIFIER.fullmatch(name):
            raise Refused(f"--data {name}: not an id of a mod given with --only")
    for name in fences:
        if name.split(":", 1)[0] not in only or not namespace_data.IDENTIFIER.fullmatch(name):
            raise Refused(f"--fence {name}: not an id of a mod given with --only")
        if name.split(":", 1)[0] in {other.split(":", 1)[0] for other in data}:
            raise Refused(f"--fence {name}: --data needs a package without declarations")

    rows = []
    for mod_id in dict.fromkeys(only):
        if not usable_id(mod_id):
            raise Refused(f"{mod_id}: not an id a Sunrise package may have")
        if mod_id not in owner:
            raise Refused(f"{mod_id}: no jar in the pack has this mod id")
        if len(claims[mod_id]) != 1:
            raise Refused(f"{mod_id}: claimed by more than one jar: {', '.join(claims[mod_id])}")
        for path, names in taken:
            if mod_id in names:
                raise Refused(f"{mod_id}: already owned by {path}")
        files, skipped = own_assets(owner[mod_id], mod_id)
        if not files:
            raise Refused(f"{mod_id}: the jar has no assets of its own namespace")
        row = {"id": mod_id, "jar": owner[mod_id].name, "files": files, "skipped": skipped}
        wanted = [name for name in data if name.split(":", 1)[0] == mod_id]
        if wanted:
            added, left = namespace_data.select(jars, owner[mod_id], mod_id, wanted, evidence)
            row["files"] = sorted(files + added)
            row["data"] = {"files": [name for name, _ in added], **left}
            skipped[DATA_REASON] -= len(added)
        wanted = [name for name in fences if name.split(":", 1)[0] == mod_id]
        if wanted:
            row["files"], row["fences"] = namespace_fences.select(
                jars, owner[mod_id], mod_id, wanted, dict(files), report, native.get("sunrise")
            )
            del row["skipped"]
        rows.append(row)
    return rows


def write(path: Path, mod_id: str, files: list[tuple[str, bytes]]) -> None:
    """A deterministic zip: the manifest, then the sorted files."""
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp")
    with zipfile.ZipFile(temporary, "w") as archive:
        for name, data in [(MANIFEST, manifest_text(mod_id).encode()), *files]:
            info = zipfile.ZipInfo(name, bake.ZIP_TIME)
            info.external_attr = bake.ZIP_MODE
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)
    os.replace(temporary, path)


def turned_off(game_dir: Path) -> set[str]:
    path = game_dir / bake.MODS_FILE
    lines = path.read_text(encoding="utf-8").splitlines() if path.exists() else []
    pairs = [line.split(":", 1) for line in lines if ":" in line]
    return {k.strip().removeprefix("mod.") for k, v in pairs if v.strip() == "false"}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--game-dir", type=Path, required=True, help="the --game-dir of the game")
    parser.add_argument("--app", type=Path, required=True, help="the folder of sunrise-client")
    parser.add_argument("--java-mods", type=Path, help="default: GAME/config/horizon_java/java-mods")
    parser.add_argument("--only", action="append", required=True, metavar="MOD_ID", help="repeatable")
    parser.add_argument("--data", action="append", default=[], metavar="ID", help="repeatable")
    parser.add_argument("--fence", action="append", default=[], metavar="ID", help="repeatable")
    parser.add_argument("--registrations", type=Path, help="Decaf's report of a start")
    parser.add_argument("--content-root", type=Path, help="--data: the root Sunrise wrote then")
    parser.add_argument("--dry-run", action="store_true", help="check and report, write nothing")
    args = parser.parse_args(argv)
    if args.data and not (args.registrations and args.content_root):
        parser.error("--data needs --registrations and --content-root")
    if args.fence and not args.registrations:
        parser.error("--fence needs --registrations")
    game = args.game_dir.resolve()
    folder = args.java_mods or game / "config" / "horizon_java" / "java-mods"
    try:
        evidence = args.data and namespace_data.Evidence(args.registrations, args.content_root)
        jars = sorted(folder.glob("*.jar"))
        rows = plan(
            jars, game, args.app.resolve(), args.only, args.data, evidence or None, args.fence,
            args.registrations,
        )
    except Refused as error:
        print(f"refused, nothing written: {error}", file=sys.stderr)
        return 1
    off = turned_off(game)
    if not args.dry_run:
        for row in rows:
            write(game / bake.MODS_DIR / f"{row['id']}.smod", row["id"], row["files"])
        bake.enable(game, [row["id"] for row in rows if row["id"] not in off])
    for row in rows:
        row["files"] = len(row["files"])
        row["turned_on"] = not args.dry_run and row["id"] not in off
        print(json.dumps(row, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
