#!/usr/bin/env python3
"""List a Fabric game folder for `run --fabric-install-view` (docs/hotspot/fabric.md, "Install view").

    fabric_install_view.py GAME_DIR > install.txt

Run it on the folder the game would start in, while nothing is writing to it. It only reads:
names in the game folder, mods and .fabric, and the bytes of the files in mods and
.fabric/processedMods. Everything else is listed as `opaque`, which claims nothing about it.
"""
import hashlib
import os
import sys

HEADER = "decaf-fabric-install 1"
# Every manifest link that can be shown to lead nowhere resolves into one of these.
LISTED = (".", "mods", ".fabric", ".fabric/processedMods")
HASHED = ("mods/", ".fabric/processedMods/")


def scan(game):
    """(kind, path, state) in listing order: each folder, then its children."""
    rows = []

    def folder(path):
        rows.append(("dir", path, None))
        for name in sorted(os.listdir(os.path.join(game, path))):
            child = name if path == "." else f"{path}/{name}"
            if not name.isprintable():  # also a name that is not UTF-8
                raise ValueError(f"cannot list {child!r}")
            at = os.path.join(game, child)
            if child in LISTED and os.path.isdir(at):
                folder(child)
            elif child.startswith(HASHED) and os.path.isfile(at):
                state = os.stat(at)
                rows.append(("file", child, (state.st_ino, state.st_size, state.st_mtime_ns)))
            else:
                rows.append(("opaque", child, None))

    folder(".")
    return rows


def view(game):
    rows = scan(game)
    if ("dir", "mods", None) not in rows:
        raise ValueError("no mods folder")
    if os.path.lexists(os.path.join(game, "MODS")) and not any(path == "MODS" for _, path, _ in rows):
        raise ValueError("file names here ignore case, so a missing name proves nothing")
    lines = [HEADER]
    for kind, path, state in rows:
        if kind == "file":
            with open(os.path.join(game, path), "rb") as file:
                path = f"{hashlib.file_digest(file, 'sha256').hexdigest()} {path}"
        lines.append(f"{kind} {path}")
    if scan(game) != rows:
        raise ValueError("the folder changed while it was read")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    try:
        text = view(sys.argv[1]).encode()
    except (OSError, ValueError) as error:
        sys.exit(f"fabric_install_view: {error}")
    sys.stdout.buffer.write(text)
