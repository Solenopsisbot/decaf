#!/usr/bin/env python3
"""Write or check the pins of the state-graph Mixins Decaf recognises (lane E1).

``crates/horizon-native-java/src/graph_mixins.rs`` lets ``Block`` state graphs stay answered under a
few Mixins that were shown, on the real game, to change no answer. It recognises them by the SHA-256
of every class their code runs. This tool computes those hashes from the mods' own jars and checks
the facts the proof takes from their bytecode, so the table can be regenerated and audited. The
table holds names and hashes only, never mod or game code.

    python3 tools/graph_mixin_pins.py --jars DIR            # write the table
    python3 tools/graph_mixin_pins.py --jars DIR --check    # compare it with the committed one
    python3 tools/graph_mixin_pins.py --jars DIR --check --pack JAR...   # and look for outsiders

``DIR`` holds the jars ``GROUPS`` names (each jar's own SHA-256 is checked first). What it checks:

* **closure**: every class of the same jar that a pinned Mixin or helper refers to is pinned too, or
  listed in ``stop`` with the reason it does not matter;
* **plugins**: a pinned plugin's ``preApply`` and ``postApply`` are what ``GROUPS`` says;
* **outsiders** (``--pack``, nested jars included): which other classes name a group's private types.
  Each must be a ``reader`` below, with the reason it is harmless.

A new version of one of these mods needs the oracle run again (``docs/hotspot/mixin.md``, "State
graph Mixins that change no answer") before its hashes go in here.
"""
import argparse
import hashlib
import io
import pathlib
import re
import struct
import sys
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
TABLE = ROOT / "crates/horizon-native-java/src/graph_mixins_26_3.tsv"
STATE = "net/minecraft/world/level/block/state/"
FC = "malte0811/ferritecore/"
MF = "org/embeddedt/modernfix/"
MTH = "net/minecraft/util/Mth"

GROUPS = [
    {
        "name": "ferritecore-9.0.0-fastmap",
        "jar": "ferritecore-9.0.0-fabric.jar",
        "sha256": "213966c72ed967acc7392beb28a866fba301ff56b9976c2e7801c2db7de6bf22",
        "recognise": [
            (STATE + "StateHolder", FC + "mixin/fastmap/FastMapStateHolderMixin"),
            (STATE + "StateDefinition", FC + "mixin/fastmap/StateDefinitionMixin"),
        ],
        # Each of the two is only right with the other, and both read the property keys through the
        # accessor (which `array_alias` judges: it hands out the array itself).
        "with": [
            (STATE + "StateHolder", FC + "mixin/fastmap/FastMapStateHolderMixin"),
            (STATE + "StateDefinition", FC + "mixin/fastmap/StateDefinitionMixin"),
            (STATE + "StateHolder", FC + "mixin/accessors/StateHolderAccess"),
        ],
        "classes": [
            FC + "mixin/fastmap/FastMapStateHolderMixin",
            FC + "mixin/fastmap/StateDefinitionMixin",
            FC + "mixin/accessors/StateHolderAccess",
            FC + "ducks/FastMapStateHolder",
            FC + "impl/FastMapStateHolderImpl",
            FC + "fastmap/FastMap",
            FC + "fastmap/FastMap$PropertyValueGetter",
            FC + "fastmap/FastMapKey",
            FC + "fastmap/BinaryFastMapKey",
            FC + "fastmap/CompactFastMapKey",
            FC + "mixin/config/FerriteConfig",
            FC + "mixin/config/FerriteConfig$Option",
        ],
        "stop": {
            FC + "mixin/config/FerriteConfig$ConfigBuilder": "only decides the options' values; "
            "every combination of the ones the Mixins read was run",
        },
        "token": "ferritecore",
        "private": [
            FC + "fastmap/",
            FC + "ducks/FastMapStateHolder",
            FC + "impl/FastMapStateHolderImpl",
            "ferritecore_",
        ],
        "readers": {
            # Nothing calls it, and it looks up `FastMap.toKeyIndex`, which 9.0.0 does not have:
            # its static initializer catches that and turns it off.
            MF + "blockstate/FerriteCorePostProcess": "modernfix-5.27.21-build.1.jar",
        },
        # BinaryFastMapKey sizes its bit fields with these. log2 calls ceillog2, which reads the table.
        "keep-method": [
            (MTH, "isPowerOfTwo"),
            (MTH, "smallestEncompassingPowerOfTwo"),
            (MTH, "log2"),
            (MTH, "ceillog2"),
        ],
        "keep-field": [(MTH, "MULTIPLY_DE_BRUIJN_BIT_POSITION")],
    },
    {
        "name": "ferritecore-9.0.0-blockstatecache",
        "jar": "ferritecore-9.0.0-fabric.jar",
        "sha256": "213966c72ed967acc7392beb28a866fba301ff56b9976c2e7801c2db7de6bf22",
        # Hooks `BlockStateBase.initCache` HEAD/TAIL to deduplicate `cache.collisionShape` and
        # `cache.faceSturdy` (plus `ArrayVoxelShape` internal lists). Uses reflection only once in
        # `BlockStateCacheImpl.<clinit>` (`unreflectGetter` on `BlockStateBase.cache`) and never
        # mutates any state-graph field or method.
        "recognise": [
            (
                STATE + "BlockBehaviour$BlockStateBase",
                FC + "mixin/blockstatecache/BlockStateBaseMixin",
            ),
        ],
        "classes": [
            FC + "mixin/blockstatecache/BlockStateBaseMixin",
            FC + "mixin/blockstatecache/BlockStateCacheMixin",
            FC + "impl/BlockStateCacheImpl",
            FC + "ducks/BlockStateCacheAccess",
            FC + "util/Constants",
            FC + "IPlatformHooks",
            FC + "PlatformHooks",
            FC + "hash/ArrayVoxelShapeHash",
            FC + "hash/DiscreteVSHash",
            FC + "hash/SliceShapeHash",
            FC + "hash/VoxelShapeHash",
            FC + "mixin/accessors/ArrayVSAccess",
            FC + "mixin/accessors/BitSetDVSAccess",
            FC + "mixin/accessors/DiscreteVSAccess",
            FC + "mixin/accessors/SliceShapeAccess",
            FC + "mixin/accessors/SubShapeAccess",
            FC + "mixin/accessors/VoxelShapeAccess",
        ],
        "token": "ferritecore",
        "private": [
            FC + "impl/BlockStateCacheImpl",
            FC + "ducks/BlockStateCacheAccess",
        ],
    },
    {
        "name": "modernfix-5.27.21-state-definition",
        "jar": "modernfix-5.27.21-build.1.jar",
        "sha256": "b9c2f7d7a7dfa48c37fc2178b37d8bd91e749b4d8b0339ffbf70d0ffe6d448b6",
        "recognise": [
            (
                STATE + "StateDefinition",
                MF + "common/mixin/perf/state_definition_construct/StateDefinitionMixin",
            ),
        ],
        "classes": [
            MF + "common/mixin/perf/state_definition_construct/StateDefinitionMixin",
            MF + "blockstate/FakeStateMap",
            MF + "blockstate/FakeStateMap$1",
            MF + "blockstate/FakeStateMap$2",
            MF + "blockstate/FakeStateMap$2$1",
        ],
        # `@RequiresMod` only decides whether the Mixin applies.
        "stop": {MF + "annotation/RequiresMod": "read by modernfix's plugin, which the launch runs"},
        "token": "modernfix",
        "private": [MF + "blockstate/FakeStateMap"],
    },
    {
        "name": "modernfix-5.27.21-plugin",
        "jar": "modernfix-5.27.21-build.1.jar",
        "sha256": "b9c2f7d7a7dfa48c37fc2178b37d8bd91e749b4d8b0339ffbf70d0ffe6d448b6",
        "plugin": MF + "core/ModernFixMixinPlugin",
        # `postApply` edits BlockStateBase after one Mixin this version does not ship, then calls
        # `ModernFixPlatformHooks.INSTANCE.applyASMTransformers`, whose Fabric body is empty.
        # `PlatformHookLoader` tries the NeoForge implementation first.
        "classes": [
            MF + "core/ModernFixMixinPlugin",
            MF + "platform/ModernFixPlatformHooks",
            MF + "platform/PlatformHookLoader",
            MF + "platform/fabric/ModernFixPlatformHooksImpl",
        ],
        "empty": [
            (MF + "core/ModernFixMixinPlugin", "preApply"),
            (MF + "platform/fabric/ModernFixPlatformHooksImpl", "applyASMTransformers"),
        ],
        "token": "modernfix",
        "absent": [
            MF + "common/mixin/perf/reduce_blockstate_cache_rebuilds/BlockStateBaseMixin",
            MF + "platform/neoforge/ModernFixPlatformHooksImpl",
        ],
    },
]


class Class:
    """A class file's constant pool and methods: enough for the checks above."""

    def __init__(self, data):
        self.pool = pool = {}
        count = struct.unpack_from(">H", data, 8)[0]
        at, index = 10, 1
        while index < count:
            tag = data[at]
            if tag == 1:
                size = struct.unpack_from(">H", data, at + 1)[0]
                pool[index] = (tag, data[at + 3 : at + 3 + size].decode("utf-8", "replace"))
                at += 3 + size
            elif tag in (7, 8, 16, 19, 20):
                pool[index] = (tag, struct.unpack_from(">H", data, at + 1)[0])
                at += 3
            elif tag == 15:
                at += 4
            else:
                at += 9 if tag in (5, 6) else 5
                index += tag in (5, 6)
            index += 1
        self.data = data
        self.at = at

    def text(self, index):
        return self.pool[index][1]

    def named(self):
        """Every class the pool names, in a class entry or a descriptor."""
        out = set()
        for entry in self.pool.values():
            if entry[0] == 7:
                out.add(self.text(entry[1]).lstrip("[").removeprefix("L").removesuffix(";"))
            elif entry[0] == 1 and ";" in entry[1]:
                out.update(re.findall(r"L([\w/$]+);", entry[1]))
        return out

    def codes(self, name):
        """The bytecode of each method `name`."""
        u2 = lambda at: struct.unpack_from(">H", self.data, at)[0]
        at = self.at + 6
        at += 2 + 2 * u2(at)
        out = []
        for methods in (False, True):
            count = u2(at)
            at += 2
            for _ in range(count):
                member, attributes = self.text(u2(at + 2)), u2(at + 6)
                at += 8
                for _ in range(attributes):
                    size = struct.unpack_from(">I", self.data, at + 2)[0]
                    if methods and member == name and self.text(u2(at)) == "Code":
                        length = struct.unpack_from(">I", self.data, at + 10)[0]
                        out.append(self.data[at + 14 : at + 14 + length])
                    at += 6 + size
        return out


def fail(why):
    sys.exit(f"graph_mixin_pins: {why}")


def open_jar(jars, name, sha256=None):
    path = jars / name
    if not path.is_file():
        fail(f"{path} is missing")
    data = path.read_bytes()
    if sha256 and hashlib.sha256(data).hexdigest() != sha256:
        fail(f"{path} is another file than the one the oracle ran")
    return zipfile.ZipFile(io.BytesIO(data))


def check_group(group, jar):
    names = set(jar.namelist())
    read = lambda name: Class(jar.read(name + ".class"))
    if group.get("recognise"):
        for name in group["classes"]:
            for other in read(name).named():
                if other + ".class" in names and other not in group["classes"]:
                    if other not in group.get("stop", {}):
                        fail(f"{group['name']}: {name} uses {other}, which is not pinned")
    for name, method in group.get("empty", []):
        if [code for code in read(name).codes(method) if code != b"\xb1"] or not read(name).codes(method):
            fail(f"{group['name']}: {name}.{method} is not a bare return")
    for name in group.get("absent", []):
        if name + ".class" in names:
            fail(f"{group['name']}: {name} is there")


def table(jars):
    lines = [
        "# Written by tools/graph_mixin_pins.py; see graph_mixins.rs for what each row means.",
    ]
    for group in GROUPS:
        jar = open_jar(jars, group["jar"], group["sha256"])
        check_group(group, jar)
        sha = lambda source, name: hashlib.sha256(source.read(name + ".class")).hexdigest()
        lines.append(f"group\t{group['name']}")
        for kind in ("recognise", "with"):
            lines += [f"{kind}\t{target}\t{mixin}" for target, mixin in group.get(kind, [])]
        if "plugin" in group:
            lines.append(f"plugin\t{group['plugin']}")
        lines += [f"class\t{name}\t{sha(jar, name)}" for name in group["classes"]]
        lines.append(f"token\t{group['token']}")
        lines += [f"private\t{name}" for name in group.get("private", [])]
        for name, source in group.get("readers", {}).items():
            lines.append(f"reader\t{name}\t{sha(open_jar(jars, source), name)}")
        for kind in ("keep-method", "keep-field"):
            lines += [f"{kind}\t{owner}\t{name}" for owner, name in group.get(kind, [])]
        lines += [f"absent\t{name}" for name in group.get("absent", [])]
    return "\n".join(lines) + "\n"


def classes(data, label):
    with zipfile.ZipFile(io.BytesIO(data)) as jar:
        for name in jar.namelist():
            if name.endswith(".jar"):
                yield from classes(jar.read(name), name)
            elif name.endswith(".class"):
                yield label, name.removesuffix(".class"), jar.read(name)


def outsiders(pack):
    """The classes `NameScan` would hold against a group: the same two rules."""
    found = 0
    mixin = b"Lorg/spongepowered/asm/mixin/Mixin;"
    spellings = lambda name: (name.encode(), name.replace("/", ".").encode())
    for path in pack:
        for label, name, data in classes(path.read_bytes(), path.name):
            for group in GROUPS:
                if not group.get("recognise") or name in group["classes"]:
                    continue
                if group["token"].encode() not in data or name in group.get("readers", {}):
                    continue
                hits = [n for n in group["private"] if any(s in data for s in spellings(n))]
                if not hits and mixin in data:
                    hits = [n for n in group["classes"] if any(s in data for s in spellings(n))]
                if hits:
                    found += 1
                    print(f"{group['name']}: {label}: {name} names {hits[0]}")
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--jars", type=pathlib.Path, required=True)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--pack", type=pathlib.Path, nargs="*", default=[])
    args = parser.parse_args()
    text = table(args.jars)
    if not args.check:
        TABLE.write_text(text)
        print(f"wrote {TABLE}")
    elif TABLE.read_text() != text:
        fail(f"{TABLE} is not what the jars give; run without --check")
    else:
        print("the committed table matches the jars")
    if args.pack:
        found = outsiders(args.pack)
        print(f"{found} classes of the pack name a recognised mixin's own types")
        sys.exit(1 if found else 0)


if __name__ == "__main__":
    main()
