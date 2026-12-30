#!/usr/bin/env python3
"""Generate `crates/horizon-native-java/src/game_member_runs_26_3.tsv` from 26.3's jars.

For each game member a model may answer, the table says what vanilla runs to answer it: the
methods it calls, the fields it reads, and what writes those fields. It holds class, method and
field names and the edges between them. It holds no code and no values. `game_member_gate.rs`
walks it and asks the launch's Mixins about every node, so a member with no row, a row that is
cut, and a class the table does not know all count.

    python3 tools/generate_game_member_runs.py --jar client.jar --jar server-game.jar \\
        --sources crates/horizon-native-java/src --sources crates/decaf-hotspot/src \\
        --output crates/horizon-native-java/src/game_member_runs_26_3.tsv

Pass Mojang's own jars, never woven ones. A member whose code differs between the two jars has
the edges of both. `--check` compares with the committed table instead of writing.

What an edge is
---------------
* A static or special call names the one method it reaches. A virtual or interface call names a
  slot: the declaration, and every override below the named class (`v`).
* A lambda or method reference counts as run where it is made.
* A string concatenation, a JDK collection, `Objects`, `Optional` or a record's own methods can
  call `equals`, `hashCode`, `compareTo` and `toString`. The game classes that the method names
  (descriptors, generic signatures, casts) and that have one are edges. A call that is handed one
  object, of a type that the instruction before it tells, has an edge for that type only.
* A field read has an edge to whatever stores the field, and, for a field that holds a container
  or an array, to every method that reads it and calls something that may change it.
* A static field read (`s`) stands for the calls its initializer makes for that field, or the
  whole initializer when that cannot be told. The constructor of a plain object is left out: the
  field's answer is which object it holds (`plain_object`).
* `a` is a constructor that is handed what the field gets: only what may change its arguments is
  asked, there and in each constructor of the class and those below it that calls it.
* `i` is a class's whole initializer with each method it calls, one deep; `d` is a method asked
  about without what it runs.
* A call out of the game (not the JDK) names the class it goes to (`x`).

A field that is not final is `g` (of an instance) or `t` (static) in the table: any class may
store it. `u` is a member of the asked name that the table leaves out. A class marked `*` has a
row for each of its members of an asked name, so one without a row is inherited. `i` marks an
interface.
"""

from __future__ import annotations

import argparse
import re
import struct
import sys
import zipfile
from collections import defaultdict
from pathlib import Path

CAP = 1600
# A slot with more overrides than this is asked about each, one call deep.
MANY = 8
JDK = ("java/", "javax/", "jdk/", "sun/")
IDENTITY = {
    ("equals", "(Ljava/lang/Object;)Z"),
    ("hashCode", "()I"),
    ("toString", "()Ljava/lang/String;"),
}
# A call into the JDK that runs a method of the one object it is handed.
ONE_OPERAND = {
    ("valueOf", "(Ljava/lang/Object;)Ljava/lang/String;"),
    ("append", "(Ljava/lang/Object;)Ljava/lang/StringBuilder;"),
    ("toString", "()Ljava/lang/String;"),
    ("hashCode", "()I"),
}
ORDER = "compareTo"
EQUAL = frozenset({"equals", "hashCode"})
TEXT = frozenset({"toString"})
# Collections by identity call nothing of their elements.
BY_IDENTITY = re.compile(r"Identity|Reference2|Reference(Open|Linked|Set)|EnumMap|EnumSet")
BY_ORDER = re.compile(r"Tree|Sorted|Navigable|PriorityQueue|ConcurrentSkipList|Comparator|Comparable")
# What only moves elements about, or runs a function that is an edge of its own.
MOVES = re.compile(
    r"^(java/util/(function/|concurrent/atomic/|Iterator$|ListIterator$|Random|UUID|BitSet|Locale)"
    r"|java/util/(Optional\w*|stream/\w+)$)"
)


def called_back(owner: str, name: str) -> frozenset:
    """The methods of its operands that a call into the JDK may run."""
    if name in ("sort", "sorted", "compareTo", "compare", "min", "max", "naturalOrder"):
        return frozenset({ORDER, "compare"})
    if owner in ("java/lang/String", "java/lang/StringBuilder", "java/io/PrintStream", "java/util/StringJoiner"):
        return TEXT if name in ("valueOf", "append", "format", "formatted", "print", "println", "join") else frozenset()
    if owner == "java/lang/Object" or name in ("equals", "hashCode", "toString"):
        return frozenset({name}) & (EQUAL | TEXT)
    if owner == "java/util/Objects":
        return {"hash": frozenset({"hashCode"}), "requireNonNull": frozenset()}.get(name, EQUAL | TEXT)
    if name in ("distinct", "collect", "toSet", "toMap", "groupingBy"):
        return EQUAL
    if not owner.startswith("java/util/") or MOVES.match(owner) or BY_IDENTITY.search(owner):
        return frozenset()
    if BY_ORDER.search(owner):
        return frozenset({ORDER, "compare"})
    if re.search(r"(List|Collection|Deque|Queue|ArrayDeque|Arrays|Collections|Vector|Stack)$", owner):
        return EQUAL if name in ("contains", "containsAll", "indexOf", "lastIndexOf", "remove", "removeAll", "retainAll", "copyOf", "deepEquals", "deepHashCode") else frozenset()
    return frozenset() if name in ("size", "isEmpty", "values", "clear", "forEach", "iterator", "entrySet", "keySet", "getKey", "getValue", "stream") else EQUAL
READS_ONLY = re.compile(
    r"^(get|is|has|contains|size|stream|iterator|values|keySet|entrySet|length|equals|hashCode|"
    r"toString|forEach|peek|first|last|indexOf|test|apply|accept|run|intValue|longValue|"
    r"floatValue|doubleValue|booleanValue|ordinal|name|charAt|compare|matcher|elements|nextElement)"
)
# Library types whose objects never change: a call on one makes another.
FIXED = re.compile(
    r"^(com/mojang/serialization/(?!\w*Builder)|java/util/(regex/Pattern|UUID|Locale|Optional|function/)"
    r"|java/lang/(String|Integer|Long|Float|Double|Boolean|Class|Enum)$|org/slf4j/Logger$"
    r"|com/google/common/collect/Immutable\w+$)"
)
# opcode -> operand bytes; the variable ones are handled in `code`.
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
        """`(offset, opcode, operand)` of a method, its branch flag, or `None`. Leaves where its
        branches go in `targets`, or `None` there for one with a switch."""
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


def game(name: str) -> bool:
    return name.startswith(("net/minecraft/", "com/mojang/blaze3d/", "com/mojang/math/", "com/mojang/renderpearl/", "com/mojang/realmsclient/"))


def named(text: str) -> set[str]:
    return {c for c in re.findall(r"L([\w/$]+)", text) if game(c)}


def params(desc: str) -> list[str]:
    return re.findall(r"\[*(?:L[^;]+;|[A-Z])", desc[1 : desc.index(")")])


class World:
    def __init__(self, jars):
        self.classes: dict[str, list[Class]] = {}
        for jar in jars:
            with zipfile.ZipFile(jar) as z:
                for entry in z.namelist():
                    if entry.endswith(".class") and game(entry):
                        data = z.read(entry)
                        c = Class(data)
                        have = self.classes.setdefault(c.name, [])
                        if all(h.data != data for h in have):
                            have.append(c)
        self.below = defaultdict(set)
        for name, versions in self.classes.items():
            for c in versions:
                for up in [c.super, *c.interfaces]:
                    if up:
                        self.below[up].add(name)
        self.cones: dict[str, frozenset] = {}
        self.holds: dict[str, bool] = {}
        self.edges: dict = {}
        self.sites = defaultdict(set)
        # The call of the constructor above, of each constructor that makes no such object.
        self.above: dict = {}
        self.writers = defaultdict(set)
        self.changers = defaultdict(set)
        # Whether each store of a field by a method is of that method's own argument.
        self.hands_over: dict = {}
        self.slices: dict = {}
        self.lists: dict = {}
        for name in self.classes:
            for c in self.classes[name]:
                for key, (_flags, attrs) in c.methods.items():
                    self.scan(c, key, attrs)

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

    def ups(self, name: str):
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

    def edge_of(self, ref, special: bool):
        owner, name, desc, _ = ref
        if owner.startswith("["):
            return None
        if not game(owner):
            return None if owner.startswith(JDK) else ("x", owner, "", "")
        where = self.resolve(owner, "methods", (name, desc))
        if special:
            return ("m", where or owner, name, desc)
        return ("v", owner, name, desc)

    def scan(self, c: Class, key, attrs):
        me = ("m", c.name, *key)
        code, branches = c.code(attrs)
        edges = self.edges.setdefault(me, set())
        if code is None:
            return
        types = named(key[1])
        back: dict[str, set] = defaultdict(set)
        wide: set = set()
        for name, start, _ in attrs:
            if name == "Signature":
                types |= named(c.cp[struct.unpack_from(">H", c.data, start)[0]])
        read_fields = set()
        stores = made_above = False
        changes = set()
        arguments = self.arguments(c, key, code)
        for at, (_pc, op, arg) in enumerate(code):
            if op in (178, 179, 180, 181):
                owner, name, desc, _ = c.ref(arg)
                if not game(owner):
                    continue
                where = self.resolve(owner, "fields", (name, desc)) or owner
                node = ("s" if op in (178, 179) else "f", where, name, desc)
                types |= named(desc) | self.field_types(where, (name, desc))
                if op in (178, 180):
                    edges.add(node)
                    read_fields.add(node)
                else:
                    self.writers[node].add(me)
                    whole = at > 1 and code[at - 2][1] == 42 and code[at - 1][0] in arguments
                    self.hands_over[node, me] = self.hands_over.get((node, me), True) and whole
            elif op in (182, 183, 184, 185):
                ref = c.ref(arg)
                types |= named(ref[2])
                if not game(ref[0]) and not (op == 183 and ref[1] != "<init>"):
                    told = self.operand(c, code, at) if ref[1:3] in ONE_OPERAND else None
                    if told is None:
                        wide |= called_back(ref[0], ref[1])
                    elif told and called_back(ref[0], ref[1]) & (EQUAL | TEXT):
                        run = "hashCode" if ref[1] == "hashCode" else "toString"
                        edges.add(("v", told, run, "()I" if run == "hashCode" else "()Ljava/lang/String;"))
                if not game(ref[0]) and not READS_ONLY.match(ref[1]) and ref[1] != "<init>" and not FIXED.match(ref[0]):
                    changes.add(f"L{ref[0]};")
                special = op in (183, 184)
                edge = self.edge_of(ref, special)
                if edge:
                    edges.add(edge)
                    if op == 183 and key[0] == ref[1] == "<init>" and ref[0] == c.super:
                        self.above.setdefault(me, set()).add(edge)
            elif op == 186:
                boot, nat = c.cp[arg][1:]
                factory, args = c.bootstraps[boot]
                types |= named(c.nat(nat)[1])
                by = c.ref(c.cp[factory][2])[0]
                made: set = set()
                for a in args:
                    made |= self.handle(c, a, types)
                if key[0] in ("<init>", "<clinit>"):
                    # Kept for later: whoever runs it is asked about it then.
                    made = {("d", *e[1:]) if e[0] in "mv" else e for e in made}
                if by == "java/lang/runtime/ObjectMethods":
                    # A record's own method: that of each component.
                    edges |= {e for e in made if e[0] != "v"}
                    for e in made:
                        for t in named(e[3]) | self.field_types(e[1], e[2:4]):
                            back[t].add(c.nat(nat)[0])
                    continue
                edges |= made
                if by == "java/lang/invoke/StringConcatFactory":
                    for t in named(c.nat(nat)[1]):
                        back[t].add("toString")
            elif op in (192, 193, 187, 189):
                name = c.cls(arg)
                types |= {name} if game(name) else named(name)
                if op == 187 and name == c.super:
                    made_above = True
            elif 79 <= op <= 86:
                stores = True
            elif op in (18, 19):
                k = c.cp[arg]
                if k[0] == 7 and game(c.cls(arg)):
                    types.add(c.cls(arg))
        for t in types:
            back[t] |= wide
        edges |= {("b", t, *sorted(names)) for t, names in back.items() if names}
        for node in read_fields:
            if node[3] in changes or (stores and node[3][0] == "["):
                self.changers[node].add(me)
        if made_above:
            self.above.pop(me, None)
        if key[0] == "<clinit>":
            self.slice(c, code, branches)

    def operand(self, c: Class, code, at: int) -> str | None:
        """The game class of what the instruction before a call hands it, `""` for a text, and
        `None` when that is not told: a value of two origins, of an erased or a library type, or
        of a class that holds values of a type parameter and may ask those in turn."""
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
        name = desc[1:-1]
        if desc[0] != "L" or not game(name):
            return None
        if name not in self.holds:
            self.holds[name] = any(
                flags & 8 == 0 and any(
                    attr == "Signature" and re.search(r"(^|[;<*+\-\[])T[^;<]+;", v.cp[struct.unpack_from(">H", v.data, start)[0]])
                    for attr, start, _ in attrs
                )
                for t in {u for low in self.cone(name) for u in self.ups(low)}
                for v in self.classes.get(t, ())
                for flags, attrs in v.fields.values()
            )
        return None if self.holds[name] else name

    @staticmethod
    def arguments(c: Class, key, code) -> set:
        """Where a constructor loads an argument that it never stores over."""
        if key[0] != "<init>":
            return set()
        slots, at = set(), 1
        for t in params(key[1]):
            slots.add(at)
            at += 2 if t in ("J", "D") else 1
        loads = {}
        for pc, op, arg in code:
            if 21 <= op <= 25:
                loads[pc] = arg
            elif 26 <= op <= 45:
                loads[pc] = (op - 26) % 4
            elif 54 <= op <= 58 or op == 132:
                # `iinc` keeps its slot in the high byte.
                slots.discard(arg >> 8 if op == 132 and arg > 255 else arg)
            elif 59 <= op <= 78:
                slots.discard((op - 59) % 4)
        return {pc for pc, slot in loads.items() if slot in slots}

    def handle(self, c: Class, a: int, types) -> set:
        k = c.cp[a]
        if k[0] != 15:
            return set()
        ref = c.ref(k[2])
        types |= named(ref[2])
        if k[1] in (1, 2, 3, 4):
            if not game(ref[0]):
                return set()
            where = self.resolve(ref[0], "fields", ref[1:3]) or ref[0]
            return {("s" if k[1] in (2, 4) else "f", where, *ref[1:3])}
        edge = self.edge_of(ref, k[1] in (6, 7, 8))
        return {edge} if edge else set()

    def field_types(self, owner, key) -> set[str]:
        out = set()
        for c in self.classes.get(owner, ()):
            if key in c.fields:
                for name, start, _ in c.fields[key][1]:
                    if name == "Signature":
                        out |= named(c.cp[struct.unpack_from(">H", c.data, start)[0]])
        return out

    def slice(self, c: Class, code, branches):
        """What an initializer calls for each static field it stores before its first branch.
        After it, a field stands for the whole initializer."""
        stack: list[set] = []
        local: dict[int, set] = {}

        def pop(n):
            out = [stack.pop() for _ in range(n)]
            return out[::-1]

        def width(t):
            return 2 if t in "JD" else 1

        try:
            for _pc, op, arg in code:
                if 153 <= op <= 171 or op in (198, 199, 200, 201):
                    break
                if op in (0, 190, 191, 192, 193, 194, 195, 177) or 145 <= op <= 147 or op in (116, 118, 134, 139, 117, 119, 138, 143):
                    if op in (194, 195, 191):
                        pop(1)
                    if op == 193 or op == 190:
                        stack[-1] = set(stack[-1])
                elif op in (133, 135, 140, 141):  # to a wider value
                    stack.append(stack[-1])
                elif op in (136, 137, 142, 144):
                    pop(1)
                elif op in (9, 10, 14, 15, 20):
                    v: set = set()
                    stack += [v, v]
                elif op <= 19:
                    v = set()
                    if op in (18, 19) and c.cp[arg][0] == 7:
                        pass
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
                    where = self.resolve(owner, "fields", (name, desc)) or owner
                    v = self.slices.get(("s", where, name, desc)) if where == c.name else None
                    if v is None:
                        v = {("s", where, name, desc)} if game(where) else set()
                    stack += [v] * width(desc)
                elif op == 179:
                    owner, name, desc, _ = c.ref(arg)
                    v = pop(width(desc))[0]
                    self.slices[("s", c.name, name, desc)] = v
                elif op == 180:
                    v = pop(1)[0]
                    stack += [v] * width(c.ref(arg)[2])
                elif op == 181:
                    desc = c.ref(arg)[2]
                    v = pop(width(desc))[0]
                    pop(1)[0].update(v)
                elif op in (182, 183, 184, 185, 186):
                    if op == 186:
                        boot, nat = c.cp[arg][1:]
                        name, desc = c.nat(nat)
                        edge = set()
                        for a in c.bootstraps[boot][1]:
                            for e in self.handle(c, a, set()):
                                edge.add(("d", *e[1:]) if e[0] in "mv" else e)
                    else:
                        ref = c.ref(arg)
                        name, desc = ref[1], ref[2]
                        e = self.edge_of(ref, op in (183, 184))
                        edge = {e} if e else set()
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
                elif op == 197:
                    raise IndexError
                else:
                    raise IndexError
        except (IndexError, KeyError):
            for key in [k for k in self.slices if k[1] == c.name]:
                del self.slices[key]

    def constant(self, node) -> bool:
        """A static field with a `ConstantValue`: a reader has the value in its own code."""
        return any(
            node[2:] in c.fields and any(a[0] == "ConstantValue" for a in c.fields[node[2:]][1])
            for c in self.classes.get(node[1], ())
        )

    def plain_object(self, e) -> bool:
        """Whether an edge constructs an object that is asked by rows of the game alone: no argument
        is an array or a codec, and one of an interface or of a library type goes to a class that
        is itself of no library type. What the constructor does is then a question about the
        object's members, which have their own rows. It cannot change which object it is."""
        if e[0] != "m" or e[2] != "<init>":
            return False
        ups = self.ups(e[1])
        supers = {u for t in ups for c in self.classes[t] for u in [c.super, *c.interfaces] if u}
        if any("Codec" in u for u in supers | set(ups)):
            return False
        own = all(game(u) or u in ("java/lang/Object", "java/lang/Record", "java/lang/Enum") for u in supers)
        for t in params(e[3]):
            if t[0] == "[" or "Codec" in t:
                return False
            if not own and t[0] == "L" and t[1:-1] not in ("java/lang/String", "com/mojang/serialization/Lifecycle"):
                versions = self.classes.get(t[1:-1], ())
                if not versions or any(c.flags & 0x200 for c in versions):
                    return False
        return True

    def next(self, node) -> set:
        """The edges of a node, as nodes."""
        kind = node[0]
        if kind == "m":
            out = set()
            for e in self.edges.get(node, ()):
                if e[0] == "b":
                    for k in IDENTITY:
                        where = self.resolve(e[1], "methods", k) if k[0] in e[2:] else None
                        if where:
                            out.add(("m", where, *k))
                    for low in self.cone(e[1]):
                        for c in self.classes.get(low, ()):
                            out |= {
                                ("m", low, *k)
                                for k in c.methods
                                if k[0] in e[2:] and (k in IDENTITY or k[0] in (ORDER, "compare"))
                            }
                else:
                    out.add(e)
            return out
        if kind == "v":
            _, owner, name, desc = node
            out = set()
            where = self.resolve(owner, "methods", (name, desc))
            if where:
                out.add(("m", where, name, desc))
            over = {low for low in self.cone(owner) if self.declares(low, "methods", (name, desc))}
            over.discard(where)
            for low in over:
                if len(over) > MANY:
                    out |= self.shallow(("m", low, name, desc))
                else:
                    out.add(("m", low, name, desc))
            return out
        if kind == "a":
            made = ("m", *node[1:])
            return {
                ("a", low, *k)
                for low in self.cone(node[1])
                for c in self.classes.get(low, ())
                for k in c.methods
                if k[0] == "<init>" and made in self.edges.get(("m", low, *k), ())
            } - {node}
        if kind == "i":
            return self.shallow(("m", *node[1:]))
        if kind == "f":
            return self.stored(node)
        if kind == "s":
            # `$assertionsDisabled` is javac's, and the JVM's flags decide it.
            if self.constant(node) or node[2] == "$assertionsDisabled":
                return set()
            if node in self.slices:
                out = {w for w in self.stored(node) if w[2] != "<clinit>"}
                if ("m", node[1], "<clinit>", "()V") in self.changers[node]:
                    out.add(("d", node[1], "<clinit>", "()V"))
                for e in self.slices[node]:
                    if self.plain_object(e):
                        continue
                    calls = {e} if e[0] == "m" and e[2] != "<init>" else self.next(e) if e[0] == "v" else set()
                    if calls:
                        for t in calls:
                            out |= {x for x in self.shallow(t) if not self.plain_object(("m", *x[1:]))}
                    elif e[0] == "v":
                        pass
                    else:
                        out.add(e)
                return out
            return self.stored(node)
        return set()

    def stored(self, node) -> set:
        """What stores a field, or changes what it holds. A constructor is asked about in full, but
        for its call of the one above it.
        Any other method, an initializer included, may do a great deal besides: it is asked
        about itself, and so is each method it calls, and no more."""
        out = set()
        for w in self.writers[node] | self.changers[node]:
            if w[2] == "<init>":
                out.add(("a", *w[1:]))
                if w in self.changers[node] or not self.hands_over[node, w]:
                    # What the constructor above stored, the field's own value can only come from by
                    # a field that has a row.
                    out.add(("d", *w[1:]))
                    out |= self.next(("m", *w[1:])) - self.above.get(w, set())
            elif w[2] == "<clinit>":
                out.add(("i", *w[1:]))
            else:
                out |= self.shallow(w)
        return out

    def shallow(self, m) -> set:
        out = {("d", *m[1:])}
        for e in self.edges.get(("m", *m[1:]), ()):
            if e[0] in "mvd":
                out.add(("d", *e[1:]))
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
            for y in self.edge_list(todo.pop()):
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


def rows(w: World, sources: list[Path]) -> str:
    """The table: every static field of a class the sources name, and every other member of one by a
    name they name, whose closure has at most `CAP` nodes."""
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
            # `Object`'s own, where no game class above declares it.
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
    out = ["# Written by tools/generate_game_member_runs.py from 26.3's jars. Names and edges only.", f"classes {len(order)}"]
    last = ""
    for name in order:
        same = 0
        while same < min(len(name), len(last)) and name[same] == last[same]:
            same += 1
        ups = sorted({at[u] for c in w.classes.get(name, ()) for u in [c.super, *c.interfaces] if u in at})
        out.append(f"{same} {name[same:]} {','.join(map(str, ups)) if name in w.classes else 'x'}{'i' if any(c.flags & 0x200 for c in w.classes.get(name, ())) else ''}{'*' if name in owners else ''}")
        last = name
    words = sorted({n[2] for n in keep} | {n[3] for n in keep})
    word = {t: i for i, t in enumerate(words)}
    out.append(f"words {len(words)}")
    out += words
    nodes = sorted(keep)
    index = {n: i for i, n in enumerate(nodes)}
    out.append(f"nodes {len(nodes)}")
    for n in nodes:
        edges = " ".join(str(index[e]) for e in w.edge_list(n)) if n[0] != "u" else ""
        out.append(f"{w.letter(n)}{at[n[1]]} {word[n[2]]} {word[n[3]]} {edges}".rstrip())
    print(f"{len(nodes)} nodes, {len(order)} classes, {len(unread)} members left out", file=sys.stderr)
    return "\n".join(out) + "\n"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--jar", action="append", required=True)
    p.add_argument("--sources", action="append", required=True, type=Path)
    p.add_argument("--output", required=True, type=Path)
    p.add_argument("--check", action="store_true")
    a = p.parse_args()
    table = rows(World(a.jar), a.sources)
    if a.check:
        if a.output.read_text() != table:
            sys.exit(f"{a.output} is not what these jars and sources give")
    else:
        a.output.write_text(table)


if __name__ == "__main__":
    main()
