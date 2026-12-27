"""crates/decaf-hotspot/scripts/veinminer_session_config.py runs a mod's own first config write
from bytecode. A small mod assembled here has the shapes Kotlin compiles: a constructor with a
default mask, an enum with its own `toString`, a nested object of nulls and a `Json {}` lambda.
With DECAF_VEINMINER_JAR and DECAF_FABRIC_KOTLIN_JAR set, the pinned jars are read too."""

import hashlib
import importlib.util
import json
import os
import struct
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "veinminer_session_config",
    Path(__file__).resolve().parents[1] / "crates/decaf-hotspot/scripts/veinminer_session_config.py",
)
script = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(script)

STATIC, NEW, DUP, RETURN, ARETURN = 0xB8, 0xBB, 0x59, 0xB1, 0xB0
SPECIAL, VIRTUAL, INTERFACE = 0xB7, 0xB6, 0xB9
GET, PUT, GETS, PUTS = 0xB4, 0xB5, 0xB2, 0xB3
KX = "kotlinx/serialization/"
DESCRIPTOR = KX + "internal/PluginGeneratedSerialDescriptor"
ENCODER = KX + "encoding/CompositeEncoder"
JSON = KX + "json/Json"
BUILDER = KX + "json/JsonBuilder"
MARKER = "ILkotlin/jvm/internal/DefaultConstructorMarker;)V"


class Assembler:
    """One class file. An instruction is (opcode, operand...); a string marks a branch target."""

    def __init__(self, name, parent="java/lang/Object"):
        self.entries, self.index, self.methods, self.lambdas = [], {}, [], []
        self.this, self.parent = self.cls(name), self.cls(parent)

    def add(self, data):
        if data not in self.index:
            self.index[data] = len(self.entries) + 1
            self.entries.append(data)
            if data[0] == 6:  # a double takes two places
                self.entries.append(b"")
        return self.index[data]

    def utf8(self, text):
        return self.add(b"\x01" + struct.pack(">H", len(text)) + text.encode())

    def cls(self, name):
        return self.add(b"\x07" + struct.pack(">H", self.utf8(name)))

    def pair(self, name, desc):
        return self.add(struct.pack(">BHH", 12, self.utf8(name), self.utf8(desc)))

    def member(self, owner, name, desc, tag=10):
        return self.add(struct.pack(">BHH", tag, self.cls(owner), self.pair(name, desc)))

    def constant(self, value):
        if isinstance(value, float):
            return self.add(struct.pack(">Bd", 6, value))
        return self.add(struct.pack(">BH", 8, self.utf8(value)))

    def handle(self, *member):
        return self.add(struct.pack(">BBH", 15, 6, self.member(*member)))

    def encode(self, op, args):
        if op == 0xBA:
            self.lambdas.append(self.handle(*args))
            pair = self.pair("invoke", "()Lkotlin/jvm/functions/Function1;")
            return struct.pack(">BHH", op, self.add(struct.pack(">BHH", 18, len(self.lambdas) - 1, pair)), 0)
        if op == INTERFACE:
            return struct.pack(">BHBB", op, self.member(*args, tag=11), 1, 0)
        if 0xB2 <= op <= 0xB8:
            return struct.pack(">BH", op, self.member(*args, tag=9 if op <= PUT else 10))
        if op in (NEW, 0xBD, 0xC0):
            return struct.pack(">BH", op, self.cls(args[0]))
        if op in (0x13, 0x14):
            return struct.pack(">BH", op, self.constant(args[0]))
        if op == 0x11:
            return struct.pack(">Bh", op, args[0])
        if op == 0x10 or op in (0x15, 0x18, 0x19, 0x36, 0x39, 0x3A):
            return struct.pack(">BB", op, args[0])
        return bytes([op])

    def method(self, name, desc, *code):
        parts, targets, at = [], {}, 0
        for item in code:
            if isinstance(item, str):
                targets[item] = at
                continue
            branch = len(item) == 2 and item[0] in (0x99, 0x9A, 0xA7)
            data = struct.pack(">Bh", item[0], 0) if branch else self.encode(item[0], item[1:])
            parts.append((at, item, data, branch))
            at += len(data)
        body = b"".join(
            struct.pack(">Bh", item[0], targets[item[1]] - at) if branch else data
            for at, item, data, branch in parts
        )
        body = struct.pack(">HHI", 20, 20, len(body)) + body + struct.pack(">HH", 0, 0)
        self.methods.append(
            struct.pack(">HHHHHI", 9, self.utf8(name), self.utf8(desc), 1, self.utf8("Code"), len(body)) + body
        )
        return self

    def bytes(self):
        attributes = struct.pack(">H", 0)
        if self.lambdas:
            factory = self.handle("java/lang/invoke/LambdaMetafactory", "metafactory", "()V")
            table = struct.pack(">H", len(self.lambdas)) + b"".join(
                struct.pack(">HHHHH", factory, 3, self.utf8("x"), target, self.utf8("x")) for target in self.lambdas
            )
            attributes = struct.pack(">HHI", 1, self.utf8("BootstrapMethods"), len(table)) + table
        return (
            struct.pack(">IHHH", 0xCAFEBABE, 0, 69, len(self.entries) + 1)
            + b"".join(self.entries)
            + struct.pack(">HHHHHH", 1, self.this, self.parent, 0, 0, len(self.methods))
            + b"".join(self.methods)
            + attributes
        )


def serializer(owner, names):
    """`owner`'s generated `$$serializer`: its descriptor is all the script reads."""
    name = owner + "$$serializer"
    code = [(NEW, name), (DUP,), (SPECIAL, name, "<init>", "()V"), (PUTS, name, "INSTANCE", f"L{name};")]
    code += [(NEW, DESCRIPTOR), (DUP,), (0x13, owner), (0x01,), (0x10, len(names))]
    code += [(SPECIAL, DESCRIPTOR, "<init>", f"(Ljava/lang/String;L{KX}internal/GeneratedSerializer;I)V"), (0x4B,)]
    for element in names:
        code += [(0x2A,), (0x13, element), (0x04,), (VIRTUAL, DESCRIPTOR, "addElement", "(Ljava/lang/String;Z)V")]
    code += [(0x2A,), (PUTS, name, "descriptor", f"L{KX}descriptors/SerialDescriptor;"), (RETURN,)]
    made = Assembler(name)
    made.method("<init>", "()V", (0x2A,), (SPECIAL, "java/lang/Object", "<init>", "()V"), (RETURN,))
    return made.method("<clinit>", "()V", *code)


def defaults(mask_slot, bit, value, store):
    """`if ((mask & bit) != 0) parameter = default`"""
    return [(0x15, mask_slot), (0x11, bit), (0x7E,), (0x99, f"after{bit}"), *value, store, f"after{bit}"]


def element(index, owner, field, desc, kind, serializer_field=None):
    code = [(0x2B,), (0x2C,), (0x10, index), (INTERFACE, ENCODER, "shouldEncodeElementDefault", "(LD;I)Z")]
    code += [(0x9A, f"write{index}"), (RETURN,), f"write{index}", (0x2B,), (0x2C,), (0x10, index)]
    code += [(GETS, *serializer_field)] if serializer_field else []
    code += [(0x2A,), (GET, owner, field, desc)]
    extra = "LS;LO;" if serializer_field else desc if len(desc) == 1 else "LO;"
    return [*code, (INTERFACE, ENCODER, f"encode{kind}Element", f"(LD;I{extra})V")]


def mod(*, setters=("setPrettyPrint", "setLenient", "setEncodeDefaults"), range_value=0.0, swap=False, before=()):
    """The class files of a mod that writes config/Demo/settings.json when it is missing."""
    mode, inner, outer, main = "demo/Mode", "demo/Limits", "demo/Settings", "demo/Config"
    L = "L{};".format
    enum = Assembler(mode, "java/lang/Enum")
    enum.method("<init>", "(Ljava/lang/String;I)V", (0x2A,), (0x2B,), (0x1C,),
                (SPECIAL, "java/lang/Enum", "<init>", "(Ljava/lang/String;I)V"), (RETURN,))
    enum.method("toString", "()Ljava/lang/String;", (0x2A,), (VIRTUAL, mode, "name", "()Ljava/lang/String;"),
                (GETS, "java/util/Locale", "ROOT", "Ljava/util/Locale;"),
                (VIRTUAL, "java/lang/String", "toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;"), (ARETURN,))
    enum.method("<clinit>", "()V", (NEW, mode), (DUP,), (0x13, "OFF"), (0x03,),
                (SPECIAL, mode, "<init>", "(Ljava/lang/String;I)V"), (PUTS, mode, "OFF", L(mode)), (RETURN,))
    own = "demo/ModeSerializer"
    mode_serializer = Assembler(own)
    mode_serializer.method("<init>", "()V", (0x2A,), (SPECIAL, "java/lang/Object", "<init>", "()V"), (RETURN,))
    mode_serializer.method("<clinit>", "()V", (NEW, own), (DUP,), (SPECIAL, own, "<init>", "()V"),
                           (PUTS, own, "INSTANCE", L(own)), (RETURN,))
    mode_serializer.method("serialize", f"(L{KX}encoding/Encoder;L{mode};)V", (0x2B,), (0x2C,),
                           (VIRTUAL, mode, "toString", "()Ljava/lang/String;"),
                           (INTERFACE, KX + "encoding/Encoder", "encodeString", "(Ljava/lang/String;)V"), (RETURN,))

    limits = Assembler(inner)
    limits.method("<init>", "(Ljava/lang/Integer;)V", (0x2A,), (SPECIAL, "java/lang/Object", "<init>", "()V"),
                  (0x2A,), (0x2B,), (PUT, inner, "chain", "Ljava/lang/Integer;"), (RETURN,))
    limits.method("<init>", "(Ljava/lang/Integer;" + MARKER, *defaults(2, 1, [(0x01,)], (0x4C,)),
                  (0x2A,), (0x2B,), (SPECIAL, inner, "<init>", "(Ljava/lang/Integer;)V"), (RETURN,))
    ints = KX + "internal/IntSerializer"
    limits.method("write$Self$demo", f"(L{inner};LE;LD;)V",
                  *element(0, inner, "chain", "Ljava/lang/Integer;", "NullableSerializable",
                           (ints, "INSTANCE", L(ints))), (RETURN,))

    settings = Assembler(outer)
    fields = [("cooldown", "I"), ("mode", L(mode)), ("range", "D"), ("active", "Z"), ("limits", L(inner))]
    primary = "(" + "".join(desc for _, desc in fields)
    loads = [(0x1B,), (0x2C,), (0x18, 3), (0x15, 5), (0x19, 6)]
    stores = [step for (name, desc), load in zip(fields, loads) for step in ((0x2A,), load, (PUT, outer, name, desc))]
    settings.method("<init>", primary + ")V", (0x2A,), (SPECIAL, "java/lang/Object", "<init>", "()V"),
                    *stores, (RETURN,))
    nested = [(NEW, inner), (DUP,), (0x01,), (0x04,), (0x01,), (SPECIAL, inner, "<init>", "(Ljava/lang/Integer;" + MARKER)]
    settings.method("<init>", primary + MARKER,
                    *defaults(7, 1, [(0x10, 20)], (0x3C,)),
                    *defaults(7, 2, [(GETS, mode, "OFF", L(mode))], (0x4D,)),
                    *defaults(7, 4, [(0x14, range_value)], (0x39, 3)),
                    *defaults(7, 8, [(0x04,)], (0x36, 5)),
                    *defaults(7, 16, nested, (0x3A, 6)),
                    (0x2A,), *loads, (SPECIAL, outer, "<init>", primary + ")V"), (RETURN,))
    inner_serializer = inner + "$$serializer"
    writes = [
        element(0, outer, "cooldown", "I", "Int"),
        element(1, outer, "mode", L(mode), "Serializable", (own, "INSTANCE", L(own))),
        element(2, outer, "range", "D", "Double"),
        element(3, outer, "active", "Z", "Boolean"),
        element(4, outer, "limits", L(inner), "Serializable", (inner_serializer, "INSTANCE", L(inner_serializer))),
    ]
    if swap:
        writes[0], writes[1] = writes[1], writes[0]
    settings.method("write$Self$demo", f"(L{outer};LE;LD;)V", *sum(writes, []), (RETURN,))

    config = Assembler(main)
    block = [step for name in setters for step in ((0x2A,), (0x04,), (VIRTUAL, BUILDER, name, "(Z)V"))]
    config.method("json$lambda$0", f"(L{BUILDER};)Lkotlin/Unit;", *block,
                  (GETS, "kotlin/Unit", "INSTANCE", "Lkotlin/Unit;"), (ARETURN,))
    options = "[Ljava/nio/file/LinkOption;"
    outer_serializer = outer + "$$serializer"
    config.method(
        "<clinit>", "()V", *before,
        (0x13, "config/Demo"), (0x03,), (0xBD, "java/lang/String"),
        (STATIC, "java/nio/file/Paths", "get", "(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;"),
        (0x13, "settings.json"),
        (INTERFACE, "java/nio/file/Path", "resolve", "(Ljava/lang/String;)Ljava/nio/file/Path;"), (0x4B,),
        (0x2A,), (0x03,), (0xBD, "java/nio/file/LinkOption"),
        (STATIC, "java/nio/file/Files", "exists", f"(Ljava/nio/file/Path;{options})Z"), (0x9A, "present"),
        (0x2A,),
        (0x01,), (0xBA, main, "json$lambda$0", f"(L{BUILDER};)Lkotlin/Unit;"), (0x04,), (0x01,),
        (STATIC, KX + "json/JsonKt", "Json$default", f"(L{JSON};LF;ILO;)L{JSON};"),
        (GETS, outer_serializer, "INSTANCE", L(outer_serializer)),
        (NEW, outer), (DUP,), (0x03,), (0x01,), (0x0E,), (0x03,), (0x01,), (0x10, 31), (0x01,),
        (SPECIAL, outer, "<init>", primary + MARKER),
        (VIRTUAL, JSON, "encodeToString", "(LS;LO;)Ljava/lang/String;"),
        (0x01,), (0x03,), (0xBD, "java/nio/file/OpenOption"), (0x05,), (0x01,),
        (STATIC, "kotlin/io/path/PathsKt", "writeText$default",
         "(Ljava/nio/file/Path;Ljava/lang/CharSequence;Ljava/nio/charset/Charset;[Ljava/nio/file/OpenOption;ILO;)V"),
        "present", (RETURN,),
    )
    made = {mode: enum, own: mode_serializer, inner: limits, outer: settings, main: config}
    made[inner_serializer] = serializer(inner, ["chain"])
    made[outer_serializer] = serializer(outer, [name for name, _ in fields])
    return {name: each.bytes() for name, each in made.items()}


class FirstWriteTest(unittest.TestCase):
    def refused(self, message, **changes):
        with self.assertRaisesRegex(script.Unsupported, message):
            script.argument(mod(**changes), "demo/Config")

    def test_the_mods_own_defaults_and_layout(self):
        self.assertEqual(
            script.argument(mod(), "demo/Config"),
            'Demo/settings.json={\n    "cooldown": 20,\n    "mode": "off",\n    "range": 0.0,\n'
            '    "active": true,\n    "limits": {\n        "chain": null\n    }\n}',
        )

    def test_the_text_follows_the_bytecode(self):
        self.assertIn('"range": 1.5,', script.argument(mod(range_value=1.5), "demo/Config"))

    def test_a_member_without_a_model_stops_it(self):
        self.refused("System.nanoTime", before=[(STATIC, "java/lang/System", "nanoTime", "()J")])

    def test_an_instruction_without_a_model_stops_it(self):
        self.refused("instruction 0xbf", before=[(0x01,), (0xBF,)])

    def test_a_json_setting_that_changes_the_layout_stops_it(self):
        self.refused("setAllowTrailingComma", setters=("setPrettyPrint", "setEncodeDefaults", "setAllowTrailingComma"))

    def test_left_out_defaults_or_compact_output_stop_it(self):
        self.refused("encodeDefaults", setters=("setPrettyPrint",))
        self.refused("encodeDefaults", setters=("setEncodeDefaults",))

    def test_elements_out_of_order_stop_it(self):
        self.refused("out of order", swap=True)

    def test_a_double_java_may_print_otherwise_stops_it(self):
        self.refused("Double", range_value=1e9)

    def test_another_jar_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            other = Path(folder) / "other.jar"
            other.write_bytes(b"PK")
            for name in script.PINS:
                with self.assertRaisesRegex(script.Unsupported, "not the pinned"):
                    script.read_pinned(other, name)


JARS = [os.environ.get(name) for name in ("DECAF_VEINMINER_JAR", "DECAF_FABRIC_KOTLIN_JAR")]


@unittest.skipUnless(all(JARS), "set DECAF_VEINMINER_JAR and DECAF_FABRIC_KOTLIN_JAR")
class PinnedJarTest(unittest.TestCase):
    def test_the_pinned_mods_settings(self):
        data = [script.read_pinned(path, name) for path, name in zip(JARS, script.PINS)]
        name, text = script.argument(script.mod_classes(data[0])).split("=", 1)
        self.assertEqual(name, "Veinminer/settings.json")
        self.assertEqual(hashlib.sha256(text.encode()).hexdigest(), "b4114330a83f89da546992389701bf727cc5b90a4d6f94ed8a72709674fcc306")
        settings = json.loads(text)
        self.assertEqual(text, json.dumps(settings, indent=4))
        self.assertEqual((len(settings), len(settings["client"]["overrides"])), (18, 12))
        self.assertEqual((settings["mustSneak"], settings["maxChain"]), ("off", 100))


if __name__ == "__main__":
    unittest.main()
