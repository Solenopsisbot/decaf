#!/usr/bin/env python3
"""Generate `crates/horizon-native-java/src/game_member_runs_26_3.tsv` from 26.3's jars.

For each game member a model may answer, the table says what vanilla runs to answer it: the
methods it calls, the fields it reads, and what writes those fields. It holds class, method and
field names, jar SHA-256 digests, access bits and edges only. It holds no code, constants or
values. `game_member_gate.rs` walks it and asks the launch's Mixins and `FieldScan` about every
node, so a member with no row, a `u` row (not known whole), a mismatched game version or jar
digest, and a class the table does not know all count.

    python3 tools/generate_game_member_runs.py --jar client.jar --jar server-game.jar \\
        --sources crates/horizon-native-java/src --sources crates/decaf-hotspot/src \\
        --output crates/horizon-native-java/src/game_member_runs_26_3.tsv

Pass Mojang's own jars, never woven ones. A member whose code differs between the two jars has
the edges of both. `--check` compares with the committed table instead of writing.

Fail-closed design (walker-closed-3)
------------------------------------
Every place where the walk would otherwise truncate or guess marks the node "not known whole"
(`u`), so the gate counts it:

* No `shallow()`, no `MANY = 8` virtual-slot cap, no `d`/`i` truncated nodes, no `plain_object`
  constructor skip, no `above` superclass-constructor subtraction, and no `<init>`/`<clinit>`
  lambda downgrade.
* A `native` method (`ACC_NATIVE`), an `ldc` of a `MethodHandle` (tag 15) or `ConstantDynamic`
  (tag 17), an unknown `invokedynamic` bootstrap, an external field store, an unapproved external
  field read, a closure exceeding `CAP`, or any call leaving the game's own classes that is not on
  the short explicit pure-JDK `NO_CALLBACK_EXTERNAL` allow-list (tested in
  `game_member_gate_tests.rs`) marks the node `u`.
* Straight-line `<clinit>` slicing runs only when a class has a single bytecode version, no
  branches or exception handlers, no foreign `putstatic`, and at most one `putstatic` per static
  field; any other `<clinit>` falls back to walking the whole `<clinit>`.
* A virtual call (`v`) with no concrete game implementation is marked `u`; otherwise it links to
  its resolved declaration and every concrete override in the game cone.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import re
import struct
import sys
import zipfile
from collections import defaultdict
from pathlib import Path

CAP = 1600
JDK = ("java/", "javax/", "jdk/", "sun/")
IDENTITY = {
    ("equals", "(Ljava/lang/Object;)Z"),
    ("hashCode", "()I"),
    ("toString", "()Ljava/lang/String;"),
}
PRIMS = set("BCDFIJSZ")
BOXES = {
    "java/lang/Boolean",
    "java/lang/Byte",
    "java/lang/Short",
    "java/lang/Character",
    "java/lang/Integer",
    "java/lang/Long",
    "java/lang/Float",
    "java/lang/Double",
}
STD_EXCEPTIONS = {
    "java/lang/RuntimeException",
    "java/lang/IllegalArgumentException",
    "java/lang/IllegalStateException",
    "java/lang/NullPointerException",
    "java/lang/IndexOutOfBoundsException",
    "java/lang/UnsupportedOperationException",
    "java/lang/AssertionError",
    "java/lang/MatchException",
    "java/util/NoSuchElementException",
}
OPT_CLASSES = {
    "java/util/Optional",
    "java/util/OptionalInt",
    "java/util/OptionalLong",
    "java/util/OptionalDouble",
}
# Immutable JDK static final constants that cannot be modified by mods or call back.
FINAL_JDK_STATIC_FIELDS = {
    ("java/lang/Boolean", "TRUE", "Ljava/lang/Boolean;"),
    ("java/lang/Boolean", "FALSE", "Ljava/lang/Boolean;"),
    ("java/util/Locale", "ROOT", "Ljava/util/Locale;"),
}
# Sentinel edge indicating a node cannot be proved whole -> becomes `u` in the output table.
UNKNOWN_EDGE = ("!", "", "", "")

READS_ONLY = re.compile(
    r"^(get|is|has|contains|size|stream|iterator|values|keySet|entrySet|length|equals|hashCode|"
    r"toString|forEach|peek|first|last|indexOf|test|apply|accept|run|intValue|longValue|"
    r"floatValue|doubleValue|booleanValue|ordinal|name|charAt|compare|matcher|elements|nextElement)"
)
FIXED = re.compile(
    r"^(com/mojang/serialization/(?!\w*Builder)|java/util/(regex/Pattern|UUID|Locale|Optional|function/)"
    r"|java/lang/(String|Integer|Long|Float|Double|Boolean|Class|Enum)$|org/slf4j/Logger$"
    r"|com/google/common/collect/Immutable\w+$)"
)

# opcode -> operand bytes; the variable ones are handled in `Class.code`.
SIZE = {}
for _op in range(256):
    SIZE[_op] = 0
for _op in (16, 18, *range(21, 26), *range(54, 59), 169, 188):
    SIZE[_op] = 1
for _op in (17, 19, 20, 132, *range(153, 169), *range(178, 185), 187, 189, 192, 193, 198, 199):
    SIZE[_op] = 2
SIZE[197] = 3
for _op in (185, 186, 200, 201):
    SIZE[_op] = 4


def game(name: str) -> bool:
    return name.startswith(
        (
            "net/minecraft/",
            "com/mojang/blaze3d/",
            "com/mojang/math/",
            "com/mojang/renderpearl/",
            "com/mojang/realmsclient/",
        )
    )


def params(desc: str) -> list[str]:
    return re.findall(r"\[*(?:L[^;]+;|[A-Z])", desc[1 : desc.index(")")])


def prim_only(desc: str) -> bool:
    return all(t in PRIMS for t in params(desc))


def prim_or_string(desc: str) -> bool:
    return all(t in PRIMS or t == "Ljava/lang/String;" for t in params(desc))


def no_callback_external(owner: str, name: str, desc: str) -> bool:
    """Short, pure-JDK allow-list of external calls proven never to call back into game/mod code.

    Every family here is verified by `no_callback_external_allowlist_cannot_call_back` in
    `crates/horizon-native-java/src/game_member_gate_tests.rs`.
    """
    if owner == "java/lang/Object":
        return (name, desc) in {("<init>", "()V"), ("getClass", "()Ljava/lang/Class;")}
    if owner == "java/lang/Record":
        return (name, desc) == ("<init>", "()V")
    if owner == "java/lang/Enum":
        return (name, desc) in {
            ("<init>", "(Ljava/lang/String;I)V"),
            ("ordinal", "()I"),
            ("name", "()Ljava/lang/String;"),
            ("getDeclaringClass", "()Ljava/lang/Class;"),
        }
    if owner in ("java/lang/Math", "java/lang/StrictMath"):
        return prim_only(desc)
    if owner in BOXES:
        return prim_or_string(desc)
    if owner == "java/lang/String":
        if (name, desc) == ("equals", "(Ljava/lang/Object;)Z"):
            return True
        if name in ("toLowerCase", "toUpperCase") and desc == "(Ljava/util/Locale;)Ljava/lang/String;":
            return True
        return prim_or_string(desc)
    if owner in ("java/lang/StringBuilder", "java/lang/StringBuffer"):
        if name in ("<init>", "append", "toString", "length", "charAt", "setLength"):
            return prim_or_string(desc)
        return False
    if owner in STD_EXCEPTIONS:
        return name == "<init>" and desc in ("()V", "(Ljava/lang/String;)V")
    if owner == "java/lang/System":
        return (name, desc) == ("arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V")
    if owner == "java/lang/Class":
        return (name, desc) in {
            ("desiredAssertionStatus", "()Z"),
            ("isInstance", "(Ljava/lang/Object;)Z"),
            ("cast", "(Ljava/lang/Object;)Ljava/lang/Object;"),
            ("getName", "()Ljava/lang/String;"),
            ("getSimpleName", "()Ljava/lang/String;"),
        }
    if owner == "java/util/Objects":
        return (name, desc) in {
            ("requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;"),
            ("requireNonNull", "(Ljava/lang/Object;Ljava/lang/String;)Ljava/lang/Object;"),
            ("isNull", "(Ljava/lang/Object;)Z"),
            ("nonNull", "(Ljava/lang/Object;)Z"),
        }
    if owner in OPT_CLASSES:
        return name in (
            "empty",
            "of",
            "ofNullable",
            "isPresent",
            "isEmpty",
            "get",
            "getAsInt",
            "getAsLong",
            "getAsDouble",
            "orElse",
        )
    return False


# Pure stack-push opcodes allowed before `super.<init>` when proving unconditional-first
# intrusive-holder constructors (`intrusive_first`). None can dereference a reference, branch,
# call a method, read/write a field, or throw.
PURE_PUSH_OPS = {
    *range(1, 18),  # aconst_null, iconst_*, lconst_*, fconst_*, dconst_*, bipush, sipush
    *range(21, 46),  # iload/lload/fload/dload/aload (+ _0.._3)
    89, 90, 91, 92,  # dup, dup_x1, dup_x2, dup2
}


class Class:
    """What the table needs of one class file."""

    def __init__(self, data: bytes):
        self.data = data
        n = struct.unpack_from(">H", data, 8)[0]
        cp: list = [None] * n
        at, i = 10, 1
        while i < n:
            tag = data[at]
            if tag == 1:
                size = struct.unpack_from(">H", data, at + 1)[0]
                cp[i] = data[at + 3 : at + 3 + size].decode("utf-8", "replace")
                at += 3 + size
            elif tag in (3, 4):
                cp[i] = (tag,)
                at += 5
            elif tag in (5, 6):
                cp[i] = (tag,)
                at += 9
                i += 1
            elif tag in (7, 8, 16, 19, 20):
                cp[i] = (tag, struct.unpack_from(">H", data, at + 1)[0])
                at += 3
            elif tag in (9, 10, 11, 12, 17, 18):
                cp[i] = (tag, *struct.unpack_from(">HH", data, at + 1))
                at += 5
            elif tag == 15:
                cp[i] = (tag, data[at + 1], struct.unpack_from(">H", data, at + 2)[0])
                at += 4
            else:
                raise ValueError(f"constant {tag}")
            i += 1
        self.cp = cp
        self.flags, this, sup, count = struct.unpack_from(">HHHH", data, at)
        self.name = self.cls(this)
        self.super = self.cls(sup) if sup else None
        at += 8
        self.interfaces = [
            self.cls(struct.unpack_from(">H", data, at + 2 * k)[0]) for k in range(count)
        ]
        at += 2 * count
        self.fields, at = self.members(at)
        self.methods, at = self.members(at)
        attrs, at = self.attributes(at)
        self.bootstraps = []
        for name, start, _size in attrs:
            if name == "BootstrapMethods":
                k = struct.unpack_from(">H", data, start)[0]
                p = start + 2
                for _ in range(k):
                    ref, argc = struct.unpack_from(">HH", data, p)
                    args = struct.unpack_from(f">{argc}H", data, p + 4)
                    p += 4 + 2 * argc
                    self.bootstraps.append((ref, args))
        self.targets: set[int] | None = None

    def cls(self, i: int) -> str:
        return self.cp[self.cp[i][1]]

    def nat(self, i: int) -> tuple[str, str]:
        _, name, desc = self.cp[i]
        return self.cp[name], self.cp[desc]

    def ref(self, i: int) -> tuple[str, str, str, bool]:
        tag, owner, nat = self.cp[i]
        return (self.cls(owner), *self.nat(nat), tag == 11)

    def attributes(self, at: int):
        count = struct.unpack_from(">H", self.data, at)[0]
        at += 2
        out = []
        for _ in range(count):
            name, size = struct.unpack_from(">HI", self.data, at)
            out.append((self.cp[name], at + 6, size))
            at += 6 + size
        return out, at

    def members(self, at: int):
        count = struct.unpack_from(">H", self.data, at)[0]
        at += 2
        out = {}
        for _ in range(count):
            flags, name, desc = struct.unpack_from(">HHH", self.data, at)
            attrs, at = self.attributes(at + 6)
            out[(self.cp[name], self.cp[desc])] = (flags, attrs)
        return out, at

    def code(self, attrs):
        """`(offset, opcode, operand)` of a method, its branch/handler flag, or `None`."""
        for name, start, _ in attrs:
            if name != "Code":
                continue
            size = struct.unpack_from(">I", self.data, start + 4)[0]
            base = start + 8
            d, at, out, branches = self.data, base, [], False
            self.targets = set()
            end = base + size
            while at < end:
                op = d[at]
                pc = at - base
                if op == 196:
                    wide = d[at + 1]
                    out.append((pc, wide, struct.unpack_from(">H", d, at + 2)[0]))
                    at += 6 if wide == 132 else 4
                    continue
                if op in (170, 171):
                    branches = True
                    self.targets = None
                    p = base + ((pc + 4) & ~3)
                    if op == 170:
                        _, low, high = struct.unpack_from(">iii", d, p)
                        at = p + 12 + 4 * (high - low + 1)
                    else:
                        _, pairs = struct.unpack_from(">ii", d, p)
                        at = p + 8 + 8 * pairs
                    out.append((pc, op, 0))
                    continue
                n = SIZE[op]
                arg = 0
                if n == 1:
                    arg = d[at + 1]
                elif n >= 2:
                    arg = struct.unpack_from(">H", d, at + 1)[0]
                if 153 <= op <= 168 or op in (198, 199, 200, 201):
                    branches = True
                    if self.targets is not None:
                        wide = struct.unpack_from(">i", d, at + 1)[0] if op > 199 else 0
                        self.targets.add(pc + (wide or arg - (arg >> 15 << 16)))
                out.append((pc, op, arg))
                at += 1 + n
            handlers = struct.unpack_from(">H", d, end)[0]
            return out, branches or handlers > 0
        return None, False

    def handler_count(self, attrs) -> int:
        for name, start, _ in attrs:
            if name == "Code":
                size = struct.unpack_from(">I", self.data, start + 4)[0]
                return struct.unpack_from(">H", self.data, start + 8 + size)[0]
        return 0


class World:
    def __init__(self, jars: list[str]):
        self.classes: dict[str, list[Class]] = {}
        self.client_jar: str | None = None
        self.server_jar: str | None = None
        for jar in jars:
            raw = Path(jar).read_bytes()
            with zipfile.ZipFile(io.BytesIO(raw)) as z:
                names = z.namelist()
                bundled = [n for n in names if n.startswith("META-INF/versions/") and n.endswith(".jar")]
                if bundled:
                    raw = z.read(bundled[0])
            digest = hashlib.sha256(raw).hexdigest()
            with zipfile.ZipFile(io.BytesIO(raw)) as z:
                names = z.namelist()
                if "net/minecraft/client/main/Main.class" in names:
                    self.client_jar = digest
                else:
                    self.server_jar = digest
                for entry in names:
                    if entry.endswith(".class") and game(entry):
                        data = z.read(entry)
                        c = Class(data)
                        have = self.classes.setdefault(c.name, [])
                        if all(h.data != data for h in have):
                            have.append(c)
        if not self.client_jar or not self.server_jar:
            raise ValueError(
                f"expected both client and server game jars (client={self.client_jar}, server={self.server_jar})"
            )
        self.below = defaultdict(set)
        for name, versions in self.classes.items():
            for c in versions:
                for up in [c.super, *c.interfaces]:
                    if up:
                        self.below[up].add(name)
        self.cones: dict[str, frozenset] = {}
        self.holds: dict[str, bool] = {}
        self.edges: dict = {}
        self.unknown: set = set()
        self.has_code: set = set()
        self.writers = defaultdict(set)
        self.changers = defaultdict(set)
        self.slices: dict = {}
        self.lists: dict = {}
        for name in self.classes:
            for c in self.classes[name]:
                for key, (flags, attrs) in c.methods.items():
                    self.scan(c, key, flags, attrs)

    def cone(self, name: str) -> frozenset:
        if name not in self.cones:
            out, todo = set(), [name]
            while todo:
                x = todo.pop()
                if x not in out:
                    out.add(x)
                    todo.extend(self.below.get(x, ()))
            self.cones[name] = frozenset(out)
        return self.cones[name]

    def ups(self, name: str) -> list[str]:
        out, todo = [], [name]
        while todo:
            x = todo.pop(0)
            if x in out or x not in self.classes:
                continue
            out.append(x)
            for c in self.classes[x]:
                todo.extend(u for u in [c.super, *c.interfaces] if u)
        return out

    def declares(self, name: str, kind: str, key) -> bool:
        return any(key in getattr(c, kind) for c in self.classes.get(name, ()))

    def resolve(self, owner: str, kind: str, key):
        """The game class that declares the member, or `None` for one outside the game."""
        return next((u for u in self.ups(owner) if self.declares(u, kind, key)), None)

    def is_concrete_non_generic_game(self, name: str) -> bool:
        if not game(name):
            return False
        if name not in self.holds:
            self.holds[name] = any(
                flags & 8 == 0
                and any(
                    attr == "Signature"
                    and re.search(
                        r"(^|[;<*+\-\[])T[^;<]+;",
                        v.cp[struct.unpack_from(">H", v.data, start)[0]],
                    )
                    for attr, start, _ in attrs
                )
                for t in {u for low in self.cone(name) for u in self.ups(low)}
                for v in self.classes.get(t, ())
                for flags, attrs in v.fields.values()
            )
        return not self.holds[name]

    def operand(self, c: Class, code, at: int) -> str | None:
        """The game class of what the instruction before a call hands it, `""` for a `String`, or
        `None` when that cannot be proved."""
        if not at or c.targets is None or code[at][0] in c.targets:
            return None
        _pc, op, arg = code[at - 1]
        if op in (178, 180):
            desc = c.ref(arg)[2]
        elif op in (182, 183, 184, 185):
            desc = c.ref(arg)[2].rpartition(")")[2]
        elif op == 192:
            desc = f"L{c.cls(arg)};"
        else:
            return None
        if desc == "Ljava/lang/String;":
            return ""
        if desc[0] != "L":
            return None
        name = desc[1:-1]
        return name if self.is_concrete_non_generic_game(name) else None

    def handle(self, c: Class, a: int) -> tuple[set, bool]:
        k = c.cp[a]
        if k[0] != 15:
            return set(), False
        ref = c.ref(k[2])
        if k[1] in (1, 2, 3, 4):
            if not game(ref[0]):
                if k[1] == 2 and (ref[0], ref[1], ref[2]) in FINAL_JDK_STATIC_FIELDS:
                    return set(), False
                return set(), True
            where = self.resolve(ref[0], "fields", ref[1:3]) or ref[0]
            return {("s" if k[1] in (2, 4) else "f", where, *ref[1:3])}, False
        if not game(ref[0]):
            if no_callback_external(ref[0], ref[1], ref[2]):
                return set(), False
            return set(), True
        where = self.resolve(ref[0], "methods", (ref[1], ref[2]))
        if k[1] in (6, 7, 8):
            return {("m", where or ref[0], ref[1], ref[2])}, False
        return {("v", ref[0], ref[1], ref[2])}, False

    def check_external(self, c: Class, code, at: int, ref) -> tuple[set, bool]:
        owner, name, desc, _ = ref
        if owner.startswith("["):
            if (name, desc) == ("clone", "()Ljava/lang/Object;"):
                return set(), False
            return set(), True
        if no_callback_external(owner, name, desc):
            return set(), False
        if (owner, name, desc) in {
            ("java/lang/String", "valueOf", "(Ljava/lang/Object;)Ljava/lang/String;"),
            ("java/lang/StringBuilder", "append", "(Ljava/lang/Object;)Ljava/lang/StringBuilder;"),
            ("java/lang/StringBuffer", "append", "(Ljava/lang/Object;)Ljava/lang/StringBuffer;"),
        }:
            told = self.operand(c, code, at)
            if told == "":
                return set(), False
            if told:
                return {("v", told, "toString", "()Ljava/lang/String;")}, False
        return set(), True

    def check_indy(self, c: Class, arg: int) -> tuple[set, bool]:
        boot, nat = c.cp[arg][1:]
        factory, args = c.bootstraps[boot]
        by_owner, by_name, _, _ = c.ref(c.cp[factory][2])
        nat_name, nat_desc = c.nat(nat)
        if by_owner == "java/lang/invoke/LambdaMetafactory":
            made = set()
            for a in args:
                e, unk = self.handle(c, a)
                if unk:
                    return set(), True
                made |= e
            return made, False
        if by_owner == "java/lang/invoke/StringConcatFactory":
            made = set()
            for t in params(nat_desc):
                if t in PRIMS or t == "Ljava/lang/String;":
                    continue
                if t[0] == "L" and self.is_concrete_non_generic_game(t[1:-1]):
                    made.add(("v", t[1:-1], "toString", "()Ljava/lang/String;"))
                else:
                    return set(), True
            return made, False
        if by_owner == "java/lang/runtime/ObjectMethods":
            made = set()
            for a in args:
                e, unk = self.handle(c, a)
                if unk:
                    return set(), True
                made |= e
            for e in list(made):
                if e[0] in ("f", "s"):
                    t = e[3]
                    if t in PRIMS or t == "Ljava/lang/String;":
                        continue
                    if t[0] == "L" and self.is_concrete_non_generic_game(t[1:-1]):
                        if nat_name == "equals":
                            made.add(("v", t[1:-1], "equals", "(Ljava/lang/Object;)Z"))
                        elif nat_name == "hashCode":
                            made.add(("v", t[1:-1], "hashCode", "()I"))
                        elif nat_name == "toString":
                            made.add(("v", t[1:-1], "toString", "()Ljava/lang/String;"))
                        else:
                            return set(), True
                    else:
                        return set(), True
            return made, False
        if by_owner == "java/lang/runtime/SwitchBootstraps" and by_name in ("typeSwitch", "enumSwitch"):
            return set(), False
        return set(), True

    def scan(self, c: Class, key, flags: int, attrs):
        me = ("m", c.name, *key)
        if flags & 0x100:  # ACC_NATIVE
            self.unknown.add(me)
            return
        code, branches = c.code(attrs)
        edges = self.edges.setdefault(me, set())
        if code is None:
            return
        self.has_code.add(me)
        read_fields = set()
        stores = False
        changes = set()
        for at, (_pc, op, arg) in enumerate(code):
            if op in (178, 179, 180, 181):
                owner, name, desc, _ = c.ref(arg)
                if not game(owner):
                    if op == 178 and (owner, name, desc) in FINAL_JDK_STATIC_FIELDS:
                        continue
                    self.unknown.add(me)
                    continue
                where = self.resolve(owner, "fields", (name, desc)) or owner
                node = ("s" if op in (178, 179) else "f", where, name, desc)
                if op in (178, 180):
                    edges.add(node)
                    read_fields.add(node)
                else:
                    self.writers[node].add(me)
            elif op in (182, 183, 184, 185):
                ref = c.ref(arg)
                if not game(ref[0]):
                    ext_edges, unk = self.check_external(c, code, at, ref)
                    if unk:
                        self.unknown.add(me)
                    else:
                        edges |= ext_edges
                    if not READS_ONLY.match(ref[1]) and ref[1] != "<init>" and not FIXED.match(ref[0]):
                        changes.add(f"L{ref[0]};")
                else:
                    where = self.resolve(ref[0], "methods", (ref[1], ref[2]))
                    if op in (183, 184):
                        edges.add(("m", where or ref[0], ref[1], ref[2]))
                    else:
                        edges.add(("v", ref[0], ref[1], ref[2]))
            elif op == 186:
                made, unk = self.check_indy(c, arg)
                if unk:
                    self.unknown.add(me)
                else:
                    edges |= made
            elif 79 <= op <= 86:
                stores = True
            elif op in (18, 19, 20):
                k = c.cp[arg]
                if k[0] in (15, 17):
                    self.unknown.add(me)
        for node in read_fields:
            if node[3] in changes or (stores and node[3][0] == "["):
                self.changers[node].add(me)
        if key[0] == "<clinit>" and not branches and len(self.classes[c.name]) == 1:
            self.slice(c, code)

    def slice(self, c: Class, code):
        """Straight-line dataflow slice of a single-version, branchless `<clinit>`.

        Aborts (leaving every static field of `c` to walk `<clinit>` whole) on any branch,
        exception handler, foreign `putstatic`, repeated `putstatic` to the same field, or
        unrecognized opcode. Any unknown external call or field access marks the value with
        `UNKNOWN_EDGE` so the static field becomes `u`.
        """
        stack: list[set] = []
        local: dict[int, set] = {}
        written: dict = {}

        def pop(n: int):
            out = [stack.pop() for _ in range(n)]
            return out[::-1]

        def width(t: str) -> int:
            return 2 if t in "JD" else 1

        try:
            for at, (_pc, op, arg) in enumerate(code):
                if 153 <= op <= 171 or op in (198, 199, 200, 201):
                    raise IndexError
                if (
                    op in (0, 190, 191, 192, 193, 194, 195, 177)
                    or 145 <= op <= 147
                    or op in (116, 118, 134, 139, 117, 119, 138, 143)
                ):
                    if op in (194, 195, 191):
                        pop(1)
                    if op in (193, 190):
                        stack[-1] = set(stack[-1])
                elif op in (133, 135, 140, 141):
                    stack.append(stack[-1])
                elif op in (136, 137, 142, 144):
                    pop(1)
                elif op in (9, 10, 14, 15, 20):
                    v: set = set()
                    if op == 20 and c.cp[arg][0] in (15, 17):
                        v.add(UNKNOWN_EDGE)
                    stack += [v, v]
                elif op <= 19:
                    v = set()
                    if op in (18, 19) and c.cp[arg][0] in (15, 17):
                        v.add(UNKNOWN_EDGE)
                    stack.append(v)
                elif 21 <= op <= 53:
                    if op in (21, 23, 25) or 26 <= op <= 29 or 34 <= op <= 37 or 42 <= op <= 45:
                        i = arg if op <= 25 else (op - 26) % 4
                        stack.append(local.setdefault(i, set()))
                    elif op in (22, 24) or 30 <= op <= 33 or 38 <= op <= 41:
                        i = arg if op <= 25 else (op - 26) % 4
                        v = local.setdefault(i, set())
                        stack += [v, v]
                    else:
                        array = pop(2)[0]
                        stack += [array, array] if op in (47, 49) else [array]
                elif 54 <= op <= 78:
                    wide = op in (55, 57) or 63 <= op <= 66 or 71 <= op <= 74
                    i = arg if op <= 58 else (op - 59) % 4
                    local[i] = pop(2 if wide else 1)[0]
                elif 79 <= op <= 86:
                    v = pop(4 if op in (80, 82) else 3)
                    v[0] |= v[-1]
                elif op == 87:
                    pop(1)
                elif op == 88:
                    pop(2)
                elif op == 89:
                    stack.append(stack[-1])
                elif op == 90:
                    a, b = pop(2)
                    stack += [b, a, b]
                elif op == 91:
                    a, b, d = pop(3)
                    stack += [d, a, b, d]
                elif op == 92:
                    stack += stack[-2:]
                elif op == 95:
                    a, b = pop(2)
                    stack += [b, a]
                elif 96 <= op <= 131:
                    wide = (op - 96) % 4 in (1, 3)
                    if 120 <= op <= 125:
                        pop(1)
                    elif op < 116 or op > 125:
                        b = pop(2 if wide else 1)
                        stack[-1] = stack[-1] | b[0]
                        if wide:
                            stack[-2] = stack[-1]
                elif op == 132:
                    pass
                elif op == 178:
                    owner, name, desc, _ = c.ref(arg)
                    if not game(owner):
                        v = set() if (owner, name, desc) in FINAL_JDK_STATIC_FIELDS else {UNKNOWN_EDGE}
                    else:
                        where = self.resolve(owner, "fields", (name, desc)) or owner
                        v = written.get(("s", where, name, desc)) if where == c.name else None
                        if v is None:
                            v = {("s", where, name, desc)}
                    stack += [v] * width(desc)
                elif op == 179:
                    owner, name, desc, _ = c.ref(arg)
                    if owner != c.name:
                        raise IndexError
                    slot_key = ("s", c.name, name, desc)
                    if slot_key in written:
                        raise IndexError
                    written[slot_key] = pop(width(desc))[0]
                elif op == 180:
                    owner, name, desc, _ = c.ref(arg)
                    v = pop(1)[0]
                    if game(owner):
                        where = self.resolve(owner, "fields", (name, desc)) or owner
                        v = v | {("f", where, name, desc)}
                    else:
                        v = v | {UNKNOWN_EDGE}
                    stack += [v] * width(desc)
                elif op == 181:
                    owner, name, desc, _ = c.ref(arg)
                    v = pop(width(desc))[0]
                    recv = pop(1)[0]
                    recv.update(v)
                    if not game(owner):
                        recv.add(UNKNOWN_EDGE)
                elif op in (182, 183, 184, 185, 186):
                    if op == 186:
                        _boot, nat = c.cp[arg][1:]
                        _name, desc = c.nat(nat)
                        edge, unk = self.check_indy(c, arg)
                        if unk:
                            edge = {UNKNOWN_EDGE}
                    else:
                        ref = c.ref(arg)
                        _name, desc = ref[1], ref[2]
                        if not game(ref[0]):
                            edge, unk = self.check_external(c, code, at, ref)
                            if unk:
                                edge = {UNKNOWN_EDGE}
                        else:
                            where = self.resolve(ref[0], "methods", (ref[1], ref[2]))
                            edge = (
                                {("m", where or ref[0], ref[1], ref[2])}
                                if op in (183, 184)
                                else {("v", ref[0], ref[1], ref[2])}
                            )
                    used = pop(sum(width(t) for t in params(desc)))
                    if op not in (184, 186):
                        used = pop(1) + used
                    out = set(edge)
                    for v in used:
                        out |= v
                    for v in used:
                        v |= out
                    back = desc[desc.index(")") + 1 :]
                    if back != "V":
                        stack += [out] * width(back)
                elif op in (187, 188, 189):
                    if op != 187:
                        pop(1)
                    stack.append(set())
                else:
                    raise IndexError
            self.slices.update(written)
        except (IndexError, KeyError):
            pass

    def constant(self, node) -> bool:
        return any(
            node[2:] in c.fields and any(a[0] == "ConstantValue" for a in c.fields[node[2:]][1])
            for c in self.classes.get(node[1], ())
        )

    def next(self, node) -> set:
        kind = node[0]
        if kind == "m":
            return set(self.edges.get(node, ()))
        if kind == "v":
            _, owner, name, desc = node
            out = set()
            where = self.resolve(owner, "methods", (name, desc))
            if where:
                out.add(("m", where, name, desc))
            for low in self.cone(owner):
                if low != where and self.declares(low, "methods", (name, desc)):
                    out.add(("m", low, name, desc))
            if (name, desc) not in IDENTITY and not any(m in self.has_code for m in out):
                return {UNKNOWN_EDGE}
            return out
        if kind == "a":
            made = ("m", *node[1:])
            out = set()
            for low in self.cone(node[1]):
                for c in self.classes.get(low, ()):
                    for k in c.methods:
                        if k[0] == "<init>" and made in self.edges.get(("m", low, *k), ()):
                            if ("a", low, *k) != node:
                                out.add(("a", low, *k))
                                out.add(("m", low, *k))
            return out
        if kind == "f":
            return self.stored(node)
        if kind == "s":
            if self.constant(node) or node[2] == "$assertionsDisabled":
                return set()
            if node in self.slices:
                out = {w for w in self.stored(node) if w[2] != "<clinit>"}
                if ("m", node[1], "<clinit>", "()V") in self.changers[node]:
                    out.add(("m", node[1], "<clinit>", "()V"))
                out |= self.slices[node]
                return out
            return self.stored(node)
        return set()

    def stored(self, node) -> set:
        out = set()
        for w in self.writers[node] | self.changers[node]:
            out.add(w)
            if w[2] == "<init>":
                out.add(("a", *w[1:]))
        return out

    def letter(self, node) -> str:
        """The node's kind in the table, which tells a field that is not final."""
        if node[0] not in "fs":
            return node[0]
        flags = [c.fields[node[2:]][0] for c in self.classes.get(node[1], ()) if node[2:] in c.fields]
        final = flags and all(f & 0x10 for f in flags)
        return node[0] if final else {"f": "g", "s": "t"}[node[0]]

    def closure(self, root, cap: int):
        seen, todo = {root}, [root]
        while todo:
            x = todo.pop()
            if x == UNKNOWN_EDGE or x in self.unknown:
                return None
            if x[0] == "a" and ("m", *x[1:]) in self.unknown:
                return None
            for y in self.edge_list(x):
                if y == UNKNOWN_EDGE or y in self.unknown:
                    return None
                if y not in seen:
                    seen.add(y)
                    todo.append(y)
                    if len(seen) > cap:
                        return None
        return seen

    def edge_list(self, node) -> tuple:
        if node not in self.lists:
            self.lists[node] = tuple(sorted(self.next(node)))
        return self.lists[node]

    def compute_intrusive_first(self) -> list[tuple[str, str]]:
        """Sorted `(owner, desc)` of every `<init>` proven across all jar versions to reach
        `BuiltInRegistries.<FIELD>.createIntrusiveHolder(this)` unconditionally before any
        argument dereference, branch, field read/write, or non-Object super call."""
        def direct_field(c: Class, attrs) -> str | None:
            code, _ = c.code(attrs)
            if not code or c.handler_count(attrs) > 0 or len(code) < 6:
                return None
            ops = [(op, arg) for _, op, arg in code[:6]]
            if ops[0][0] != 42:  # aload_0
                return None
            if ops[1][0] != 183 or c.ref(ops[1][1])[:3] != ("java/lang/Object", "<init>", "()V"):
                return None
            if ops[2][0] != 42 or ops[3][0] != 178:  # aload_0; getstatic
                return None
            fref = c.ref(ops[3][1])
            if fref[0] != "net/minecraft/core/registries/BuiltInRegistries":
                return None
            if ops[4][0] != 42 or ops[5][0] != 185:  # aload_0; invokeinterface
                return None
            mref = c.ref(ops[5][1])
            if (
                mref[0] in ("net/minecraft/core/Registry", "net/minecraft/core/DefaultedRegistry")
                and mref[1] == "createIntrusiveHolder"
            ):
                return fref[1]
            return None

        def super_init_if_pure_prefix(c: Class, attrs) -> tuple[str, str] | None:
            code, _ = c.code(attrs)
            if not code or c.handler_count(attrs) > 0:
                return None
            for _, op, arg in code:
                if op in (18, 19, 20):
                    if c.cp[arg][0] in (15, 17):
                        return None
                    continue
                if op in PURE_PUSH_OPS:
                    continue
                if op == 183:
                    ref = c.ref(arg)
                    if ref[1] == "<init>" and ref[0] in (c.super, c.name):
                        return (ref[0], ref[2])
                    return None
                return None
            return None

        found: dict[tuple[str, str], str] = {}
        for name, versions in self.classes.items():
            init_descs = {k[1] for c in versions for k in c.methods if k[0] == "<init>"}
            for mdesc in init_descs:
                fields = set()
                ok = True
                for c in versions:
                    if ("<init>", mdesc) not in c.methods:
                        ok = False
                        break
                    f = direct_field(c, c.methods[("<init>", mdesc)][1])
                    if f is None:
                        ok = False
                        break
                    fields.add(f)
                if ok and len(fields) == 1:
                    found[(name, mdesc)] = next(iter(fields))

        changed = True
        while changed:
            changed = False
            for name, versions in self.classes.items():
                init_descs = {k[1] for c in versions for k in c.methods if k[0] == "<init>"}
                for mdesc in init_descs:
                    if (name, mdesc) in found:
                        continue
                    fields = set()
                    ok = True
                    for c in versions:
                        if ("<init>", mdesc) not in c.methods:
                            ok = False
                            break
                        sup = super_init_if_pure_prefix(c, c.methods[("<init>", mdesc)][1])
                        if sup not in found:
                            ok = False
                            break
                        fields.add(found[sup])
                    if ok and len(fields) == 1:
                        found[(name, mdesc)] = next(iter(fields))
                        changed = True
        return sorted(found)


def rows(w: World, sources: list[Path], version: str) -> str:
    """The table: every static field of a class the sources name, and every other member of one by a
    name they name, whose whole closure is known and has at most `CAP` nodes."""
    text = "".join(
        f.read_text(errors="replace") for d in sources for f in sorted(d.rglob("*.rs"))
    )
    owners = set(re.findall(r"(?:net/minecraft|com/mojang)/[\w/$]+", text)) & set(w.classes)
    for name in list(owners):
        owners.update(w.ups(name))
    names = set(re.findall(r'"([\w$<>]+)"', text))
    keep: set = set()
    unread: set = set()
    for owner in sorted(owners):
        for c in w.classes[owner]:
            for key, (flags, _) in c.methods.items():
                if key[0] not in names or key[0] == "<clinit>":
                    continue
                slot = not flags & 0xA and key[0] != "<init>"
                found = w.closure(("v" if slot else "m", owner, *key), CAP)
                if found is None:
                    unread.add(("u", owner, *key))
                else:
                    keep |= found
            for key in c.fields:
                static = bool(c.fields[key][0] & 8)
                if static or key[0] in names:
                    found = w.closure(("s" if static else "f", owner, *key), CAP)
                    if found is None:
                        unread.add(("u", owner, *key))
                    else:
                        keep |= found
        for key in IDENTITY:
            if w.resolve(owner, "methods", key) is None:
                found = w.closure(("v", owner, *key), CAP)
                if found is None:
                    unread.add(("u", owner, *key))
                else:
                    keep |= found
    keep |= unread
    classes = {n[1] for n in keep}
    for n in list(keep):
        if n[0] == "v":
            classes |= w.cone(n[1])
    for name in list(classes) + sorted(owners):
        classes.update(w.ups(name))
    order = sorted(classes)
    at = {c: i for i, c in enumerate(order)}
    out = [
        f"# Written by tools/generate_game_member_runs.py from {version}'s jars. Names, digests and edges only.",
        f"version {version}",
        f"client_jar {w.client_jar}",
        f"server_jar {w.server_jar}",
        f"classes {len(order)}",
    ]
    last = ""
    for name in order:
        same = 0
        while same < min(len(name), len(last)) and name[same] == last[same]:
            same += 1
        ups = sorted(
            {at[u] for c in w.classes.get(name, ()) for u in [c.super, *c.interfaces] if u in at}
        )
        out.append(
            f"{same} {name[same:]} {','.join(map(str, ups)) if name in w.classes else 'x'}"
            f"{'i' if any(c.flags & 0x200 for c in w.classes.get(name, ())) else ''}"
            f"{'*' if name in owners else ''}"
        )
        last = name
    words = sorted({n[2] for n in keep} | {n[3] for n in keep})
    word = {t: i for i, t in enumerate(words)}
    out.append(f"words {len(words)}")
    out += words
    intrusive_first = w.compute_intrusive_first()
    out.append(f"intrusive_first {len(intrusive_first)}")
    for owner, desc in intrusive_first:
        out.append(f"{owner} {desc}")
    nodes = sorted(keep)
    index = {n: i for i, n in enumerate(nodes)}
    out.append(f"nodes {len(nodes)}")
    for n in nodes:
        edges = " ".join(str(index[e]) for e in w.edge_list(n)) if n[0] != "u" else ""
        out.append(f"{w.letter(n)}{at[n[1]]} {word[n[2]]} {word[n[3]]} {edges}".rstrip())
    print(
        f"{len(nodes)} nodes, {len(order)} classes, {len(unread)} members left out, intrusive_first={len(intrusive_first)}",
        file=sys.stderr,
    )
    return "\n".join(out) + "\n"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--jar", action="append", required=True)
    p.add_argument("--sources", action="append", required=True, type=Path)
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--version", default="26.3")
    p.add_argument("--check", action="store_true")
    a = p.parse_args()
    table = rows(World(a.jar), a.sources, a.version)
    if a.check:
        if a.output.read_text() != table:
            sys.exit(f"{a.output} is not what these jars and sources give")
    else:
        a.output.write_text(table)


if __name__ == "__main__":
    main()
