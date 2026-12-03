"""Prepare ordered manifests and Fabric replicas outside the measured process."""
import argparse
import json
from pathlib import Path
from zipfile import ZipFile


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


if __name__ == "__main__":
    main()
