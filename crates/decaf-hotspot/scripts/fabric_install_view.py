#!/usr/bin/env python3
"""List a Fabric game folder for `run --fabric-install-view` (docs/hotspot/fabric.md, "Install view").

    fabric_install_view.py [--list-config] GAME_DIR > install.txt

Run it on the folder the game would start in, while nothing is writing to it. It only reads:
names in the game folder, mods and .fabric, and the bytes of the files in mods and
.fabric/processedMods. Everything else is listed as `opaque`, which claims nothing about it.
--list-config also lists the names in config, all `opaque`, for `--fabric-session-folder
config/NAME`. It needs a real config folder, not a link to one.
"""
import hashlib
import os
import sys

HEADER = "decaf-fabric-install 1"
# Every manifest link that can be shown to lead nowhere resolves into one of these.
LISTED = (".", "mods", ".fabric", ".fabric/processedMods")
HASHED = ("mods/", ".fabric/processedMods/")


def scan(game, list_config=False):
    """(kind, path, state) in listing order: each folder, then its children."""
    rows = []

    def folder(path):
        rows.append(("dir", path, None))
        for name in sorted(os.listdir(os.path.join(game, path))):
            child = name if path == "." else f"{path}/{name}"
            if not name.isprintable():  # also a name that is not UTF-8
                raise ValueError(f"cannot list {child!r}")
            at = os.path.join(game, child)
            if child == "config" and list_config:
                if os.path.islink(at) or not os.path.isdir(at):
                    raise ValueError("config is not a plain folder")
                folder(child)
            elif child in LISTED and os.path.isdir(at):
                folder(child)
            elif child.startswith(HASHED) and os.path.isfile(at):
                state = os.stat(at)
                rows.append(("file", child, (state.st_ino, state.st_size, state.st_mtime_ns)))
            else:
                rows.append(("opaque", child, None))

    folder(".")
    return rows


def view(game, list_config=False):
    rows = scan(game, list_config)
    if ("dir", "mods", None) not in rows:
        raise ValueError("no mods folder")
    if os.path.lexists(os.path.join(game, "MODS")) and not any(path == "MODS" for _, path, _ in rows):
        raise ValueError("file names here ignore case, so a missing name proves nothing")
    if list_config:
        paths = {path for _, path, _ in rows}
        if "config" not in paths:
            raise ValueError("no config folder")
        # A folder can ignore case on its own, whatever the game folder does.
        for path in sorted(paths):
            other = "config/" + path[len("config/"):].swapcase()
            if path.startswith("config/") and other not in paths and os.path.lexists(os.path.join(game, other)):
                raise ValueError("file names in config ignore case, so a missing name proves nothing")
    lines = [HEADER]
    for kind, path, state in rows:
        if kind == "file":
            with open(os.path.join(game, path), "rb") as file:
                path = f"{hashlib.file_digest(file, 'sha256').hexdigest()} {path}"
        lines.append(f"{kind} {path}")
    if scan(game, list_config) != rows:
        raise ValueError("the folder changed while it was read")
    return "\n".join(lines) + "\n"


if __name__ == "__main__":
    args = sys.argv[1:]
    list_config = args[:1] == ["--list-config"]
    if len(args) != 1 + list_config:
        sys.exit(__doc__)
    try:
        text = view(args[-1], list_config).encode()
    except (OSError, ValueError) as error:
        sys.exit(f"fabric_install_view: {error}")
    sys.stdout.buffer.write(text)
