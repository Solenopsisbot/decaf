"""Prepare ordered manifests and Fabric replicas outside the measured process."""
import argparse
import json
from pathlib import Path
from zipfile import ZipFile


def pool_suffixed(data, tag):
    """Class bytes with one unused CONSTANT_Utf8 appended to the constant pool.

    Nothing references the new slot, so the class behaves exactly as before,
    but no two replicas share class-file bytes. The `distinct` series uses
    this to measure a pack whose jars do not repeat each other's classes.
    Returns the bytes unchanged when the pool is already full."""
    count = int.from_bytes(data[8:10], "big")
    if data[:4] != b"\xca\xfe\xba\xbe" or count >= 0xFFFF:
        return data
    at, slot = 10, 1
    widths = {3: 4, 4: 4, 5: 8, 6: 8, 7: 2, 8: 2, 9: 4, 10: 4, 11: 4, 12: 4,
              15: 3, 16: 2, 17: 4, 18: 4, 19: 2, 20: 2}
    while slot < count:
        kind = data[at]
        if kind == 1:
            at += 3 + int.from_bytes(data[at + 1:at + 3], "big")
        else:
            at += 1 + widths[kind]
        slot += 2 if kind in (5, 6) else 1
    text = tag.encode()
    entry = b"\x01" + len(text).to_bytes(2, "big") + text
    return data[:8] + (count + 1).to_bytes(2, "big") + data[10:at] + entry + data[at:]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("corpus", type=Path, help="contains fabric/ and neoforge/")
    parser.add_argument("oracle", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    fabric, neo, oracle = [sorted(path.glob("*.jar")) for path in
                           (args.corpus / "fabric", args.corpus / "neoforge", args.oracle)]
    if (len(fabric), len(neo), len(oracle)) != (40, 20, 10):
        raise ValueError("expected 40 Fabric, 20 NeoForge and 10 oracle jars")
    args.out.mkdir(parents=True, exist_ok=True)

    def manifest(name, paths):
        (args.out / (name + ".txt")).write_text("".join(f"{p}\n" for p in paths))

    manifest("empty", [])
    manifest("pure60", fabric + neo)
    manifest("oracle10", oracle)
    slots = fabric.copy()
    bootable = [p for p in fabric if not p.name.startswith("servux-")]
    for cycle in range(2, 7):
        for path in fabric:
            if len(bootable) >= 200 and len(slots) >= 200:
                break
            replica = args.out / f"r{cycle}-{path.name}"
            with ZipFile(path) as src, ZipFile(replica, "w") as dest:
                for entry in src.infolist():
                    data = src.read(entry)
                    if entry.filename == "fabric.mod.json":
                        meta = json.loads(data, strict=False)
                        meta["id"] += f"_r{cycle}"
                        if "provides" in meta:
                            meta["provides"] = [a + f"_r{cycle}" for a in meta["provides"]]
                        data = json.dumps(meta, ensure_ascii=False).encode()
                    dest.writestr(entry, data)
            slots.append(replica)
            if not path.name.startswith("servux-"):
                bootable.append(replica)
    for n in (10, 50, 200):
        manifest(f"fabric{n}", slots[:n])
        manifest(f"bootable{n}", bootable[:n])
    # The same bootable series, except that every replica's classes differ in
    # bytes from the original's (`pool_suffixed`). Metadata matches the
    # byte-identical replicas, so both series run the same mods.
    distinct = []
    for path in bootable[:200]:
        if path.parent != args.out:
            distinct.append(path)
            continue
        out = args.out / ("d" + path.name)
        tag = "decaf-pack-memory-" + path.name.split("-", 1)[0]
        with ZipFile(path) as src, ZipFile(out, "w") as dest:
            for entry in src.infolist():
                data = src.read(entry)
                if entry.filename.endswith(".class"):
                    data = pool_suffixed(data, tag)
                dest.writestr(entry, data)
        distinct.append(out)
    for n in (10, 50, 200):
        manifest(f"distinct{n}", distinct[:n])


if __name__ == "__main__":
    main()
