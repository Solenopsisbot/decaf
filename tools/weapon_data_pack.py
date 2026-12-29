#!/usr/bin/env python3
"""Check, and on request install, the package behind Decaf's opt-in weapon_attributes data pack.

The package holds one data pack with the 42 reviewed `weapon_attributes` files from Better Combat
and Farmer's Delight, byte for byte. Decaf's mod offers that pack to the game through
`Hooks::add_pack_finders` when the package is installed, turned on and exactly the reviewed one
(`mod/src/weapon_data_pack.rs`, which holds the list of files this tool reads).

Use a disposable game folder. Sunrise can activate this required pack in every world you open
there, and the save can retain its ID. This checks data delivery only. Better Combat also needs
a working Java resource manager.

    python3 tools/weapon_data_pack.py --game-dir GAME              check only, writes nothing
    python3 tools/weapon_data_pack.py --game-dir GAME --install    also write the package and turn it on

`--install` writes GAME/sunrise-mods/decaf_weapon_attributes.smod and turns it on in
GAME/sunrise-mods.txt, unless the player turned that id off there. To go back, delete the package.
Nothing is written unless every file is found and matches. Entries of jars inside jars are not read.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import re
import sys
import tempfile
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bake  # noqa: E402
import namespace_packages as packages  # noqa: E402
from namespace_data import Refused  # noqa: E402

SOURCE = Path(__file__).resolve().parent.parent / "mod/src/weapon_data_pack.rs"
KIND = "weapon_attributes"
PACKAGE = "decaf_weapon_attributes"
FOLDER = f"assets/{PACKAGE}/data_pack"
META = "pack.mcmeta"
# The data pack format of the pinned 26.3 (`sunrise-core/src/version.rs`, `DATA_PACK_FORMAT`).
PACK_META = json.dumps({"pack": {
    "description": "Supplied by Decaf: weapon_attributes copied from mod jars. Not loaded by Fabric.",
    "min_format": [121, 0],
    "max_format": [121, 0],
}}, indent=2) + "\n"
DESCRIPTION = "Data pack supplied by Decaf: weapon_attributes copied from mod jars. Not loaded by Fabric."
MANIFEST = (
    f'id = "{PACKAGE}"\nname = "Decaf weapon attributes"\nversion = "1.0.0"\n'
    f'description = "{DESCRIPTION}"\nauthors = []\napi = "0.2"\nside = "both"\n'
    f'capabilities = ["registries"]\nserved_by = "{bake.SERVING_MOD}"\n'
)
MAX_FILE = 64 << 10
ROW = re.compile(r'\(\s*"([^"\\]+)",\s*"([0-9a-f]{64})",?\s*\)')


def expected(source: Path = SOURCE) -> dict[str, str]:
    """Each file of the pack and its sha256, from the list the mod checks the package against."""
    text = source.read_text(encoding="utf-8")
    table = re.search(r"^const FILES: [^=]+= &\[\n(.*?)^\];", text, re.S | re.M)
    rows = ROW.findall(table[1]) if table else []
    if not rows or len(rows) != table[1].count("(") or len(dict(rows)) != len(rows):
        raise Refused(f"{source}: its list of files cannot be read")
    return dict(rows)


def is_weapon_file(name: str) -> bool:
    parts = name.replace("\\", "/").lower().split("/")
    return not name.endswith("/") and "data" in parts and KIND in parts[parts.index("data"):]


def collect(jars: list[Path], wanted: dict[str, str]) -> dict[str, bytes]:
    """The jars' weapon files, which must be exactly the `wanted` ones, each in one jar only."""
    found: dict[str, bytes] = {}
    for jar in jars:
        try:
            with zipfile.ZipFile(jar) as archive:
                for info in archive.infolist():
                    name = info.orig_filename
                    if not is_weapon_file(name):
                        continue
                    if name not in wanted or name == META:
                        raise Refused(f"{jar.name}: {name!r} is not a reviewed weapon file")
                    if name in found:
                        raise Refused(f"{jar.name}: {name} is there twice")
                    if info.file_size > MAX_FILE:
                        raise Refused(f"{jar.name}: {name} is too large")
                    with archive.open(info) as file:
                        data = file.read(MAX_FILE + 1)
                    if hashlib.sha256(data).hexdigest() != wanted[name]:
                        raise Refused(f"{jar.name}: {name} is not the reviewed file")
                    found[name] = data
        except (OSError, EOFError, ValueError, RuntimeError, zipfile.BadZipFile, zipfile.zlib.error) as error:
            raise Refused(f"{jar.name}: unreadable: {error}") from error
    missing = sorted(set(wanted) - set(found) - {META})
    if missing:
        raise Refused(f"{len(missing)} weapon files are in no jar, such as {missing[0]}")
    meta = PACK_META.encode()
    if hashlib.sha256(meta).hexdigest() != wanted.get(META):
        raise Refused(f"{META} is not the one the mod expects")
    return {**found, META: meta}


def package(files: dict[str, bytes]) -> bytes:
    """A deterministic zip: the manifest, then the sorted files."""
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w") as archive:
        rows = [(f"{FOLDER}/{name}", data) for name, data in sorted(files.items())]
        for name, data in [(packages.MANIFEST, MANIFEST.encode()), *rows]:
            info = zipfile.ZipInfo(name, bake.ZIP_TIME)
            info.external_attr = bake.ZIP_MODE
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)
    return out.getvalue()


def destination(game: Path, data: bytes) -> Path:
    """Where the package goes, if nothing else is there and no other package has its id."""
    path = game / bake.MODS_DIR / f"{PACKAGE}.smod"
    if path.is_symlink() or path.parent.is_symlink() or (game / "sunrise-mods.txt").is_symlink():
        raise Refused(f"{path}: a link is in the way")
    for other, manifest in packages.packages_in(path.parent):
        mine = other == path and path.is_file() and manifest.get("description") == DESCRIPTION
        if PACKAGE in packages.owned(manifest) and not mine:
            raise Refused(f"{PACKAGE}: already owned by {other}")
    if path.exists() and (not path.is_file() or path.stat().st_size != len(data) or path.read_bytes() != data):
        raise Refused(f"{path}: a different file is already there")
    return path


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--game-dir", type=Path, required=True, help="the --game-dir of the game")
    parser.add_argument("--java-mods", type=Path, help="default: GAME/config/horizon_java/java-mods")
    parser.add_argument("--install", action="store_true", help="write the package and turn it on")
    args = parser.parse_args(argv)
    game = args.game_dir.resolve()
    folder = args.java_mods or game / "config" / "horizon_java" / "java-mods"
    try:
        files = collect(sorted(folder.glob("*.jar")), expected())
        data = package(files)
        path = destination(game, data)
    except (OSError, Refused) as error:
        print(f"refused, nothing written: {error}", file=sys.stderr)
        return 1
    on = args.install and PACKAGE not in packages.turned_off(game)
    written = False
    if args.install:
        path.parent.mkdir(parents=True, exist_ok=True)
        if not path.exists():
            # Publish only a complete file, without replacing an existing package.
            with tempfile.NamedTemporaryFile(dir=path.parent) as temporary:
                temporary.write(data)
                temporary.flush()
                os.link(temporary.name, path)
            written = True
        if on:
            bake.enable(game, [PACKAGE])
    print(json.dumps({
        "id": PACKAGE, "weapon_files": len(files) - 1, "sha256": hashlib.sha256(data).hexdigest(),
        "written": written, "turned_on": on,
    }, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
