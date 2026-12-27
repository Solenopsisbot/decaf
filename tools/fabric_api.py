#!/usr/bin/env python3
"""The real, pinned Fabric API jar for HotSpot launches that need it (docs/hotspot/fabric.md,
"The real resolver").

Decaf-on-HotSpot no longer stands in for Fabric API: Fabric Loader 0.20.1 selects the pack, and a
mod that depends on `fabric-api` or one of its module ids (`fabric-api-base`,
`fabric-resource-loader-v0`, ...) is refused unless the real jar is in the launch, exactly as
real Fabric refuses it. The harnesses (tools/hotspot_parity.py, tools/hotspot_realpack_bench.py)
use this module to add the one pinned jar whenever a launch's jars need it.

  fabric_api.py fetch DIR      download the pinned jar from cdn.modrinth.com into DIR (sha512 and
                               size checked; nothing else is contacted) and print its path
  fabric_api.py needs API JAR...  print `yes` if these jars need the Fabric API jar API, else `no`

The pin is realpack.manifest.json's `fabric-api` entry (0.168.0+26.3), the jar the real-pack
measurements already use. Mod jars are never committed.
"""
import hashlib
import io
import json
import sys
import time
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ROOT / "crates/decaf-hotspot/scripts/realpack.manifest.json"
CDN_HOST = "cdn.modrinth.com"
UA = "modpack-fetch/1.0"


def pin():
    """The manifest's fabric-api entry: filename, url, sha512, size."""
    mods = json.loads(MANIFEST.read_text())["mods"]
    return next(m for m in mods if m["slug"] == "fabric-api")


def verified(path):
    """True if `path` is the pinned jar, byte for byte."""
    p = pin()
    path = Path(path)
    if not path.is_file() or path.stat().st_size != p["size"]:
        return False
    return hashlib.sha512(path.read_bytes()).hexdigest() == p["sha512"]


def fetch(directory):
    """The pinned jar in `directory`, downloaded if it is not already there."""
    p = pin()
    dest = Path(directory) / p["filename"]
    if verified(dest):
        return dest
    if urllib.parse.urlparse(p["url"]).hostname != CDN_HOST:
        raise ValueError(f"refusing a non-CDN url: {p['url']}")
    for attempt in range(4):
        try:
            req = urllib.request.Request(p["url"], headers={"User-Agent": UA})
            with urllib.request.urlopen(req, timeout=120) as r:
                data = r.read()
            break
        except OSError:
            if attempt == 3:
                raise
            time.sleep(3 * (attempt + 1))
    if len(data) != p["size"] or hashlib.sha512(data).hexdigest() != p["sha512"]:
        raise ValueError(f"{p['filename']}: sha512 or size does not match the pin")
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(data)
    return dest


def _fabric_json(text):
    """A fabric.mod.json document as Fabric Loader 0.20.1's Gson reader reads it, for the
    leniencies Decaf's own reader allows (crates/horizon-native-java/src/fabric_json.rs): raw
    control characters in strings (`strict=False`), the escape `\\'` as `'`, a backslash before a
    raw line feed as a line feed, and anything after the root value ignored. Raises ValueError
    on anything else."""
    out, in_string, escaped = [], False, False
    for ch in text:
        if escaped:
            escaped = False
            if ch == "'":
                out[-1] = "'"  # drop the backslash: `\'` is a plain quote
                continue
            if ch == "\n":
                out.append("n")  # `\<LF>` is a line feed: the escape `\n`
                continue
        elif in_string and ch == "\\":
            escaped = True
        elif ch == '"':
            in_string = not in_string
        out.append(ch)
    value, _ = json.JSONDecoder(strict=False).raw_decode("".join(out).lstrip(" \t\r\n"))
    return value


def _metadata(data):
    """Every fabric.mod.json in a jar's bytes: its own, then its nested jars' (recursively).
    A jar without one, or with one that does not parse, contributes nothing: Fabric's own
    refusal of such a jar is the resolver's to report, not this helper's."""
    try:
        zf = zipfile.ZipFile(io.BytesIO(data))
        meta = _fabric_json(zf.read("fabric.mod.json").decode("utf-8-sig"))
    except (zipfile.BadZipFile, KeyError, ValueError):
        return []
    if not isinstance(meta, dict):
        return []
    found = [meta]
    for nested in meta.get("jars") or []:
        name = nested.get("file") if isinstance(nested, dict) else None
        if isinstance(name, str):
            try:
                found += _metadata(zf.read(name))
            except KeyError:
                pass
    return found


def _ids(meta):
    ids = {meta.get("id")}
    provides = meta.get("provides")
    if isinstance(provides, list):
        ids |= {p for p in provides if isinstance(p, str)}
    return {i for i in ids if isinstance(i, str)}


def api_ids(api_jar):
    """Every mod id the Fabric API jar brings: its own, its modules' and what they provide."""
    return set().union(*(_ids(m) for m in _metadata(Path(api_jar).read_bytes())))


def needs(jars, ids):
    """True if some mod in `jars` (or nested in them) depends on one of `ids` (api_ids of the
    pinned jar: 47 ids for 0.168.0+26.3) that none of `jars` provides. The ids are read from
    the jar itself, never guessed from a name pattern."""
    metas = [m for j in jars for m in _metadata(Path(j).read_bytes())]
    provided = set().union(set(), *(_ids(m) for m in metas))
    for m in metas:
        depends = m.get("depends")
        if not isinstance(depends, dict):
            continue
        if any(dep in ids and dep not in provided for dep in depends):
            return True
    return False


def main():
    if len(sys.argv) >= 3 and sys.argv[1] == "fetch":
        print(fetch(sys.argv[2]))
    elif len(sys.argv) >= 4 and sys.argv[1] == "needs":
        print("yes" if needs(sys.argv[3:], api_ids(sys.argv[2])) else "no")
    else:
        print(__doc__, file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    main()
