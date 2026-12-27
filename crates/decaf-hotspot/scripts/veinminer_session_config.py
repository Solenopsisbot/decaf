#!/usr/bin/env python3
"""Print Veinminer 2.14.1's first settings file for `run --fabric-session-config`.

    veinminer_session_config.py VEINMINER_JAR FABRIC_LANGUAGE_KOTLIN_JAR

The one argument printed, `Veinminer/settings.json=TEXT`, holds what the mod itself writes when
the file is missing. The text is not kept here: the constructor of the mod's `ConfigManager` is
executed from the jar's bytecode up to its first `Path.writeText`, with the few JDK and Kotlin
members it calls supplied below. Any other instruction or member stops the script. Both jars are
pinned, the second because its kotlinx.serialization 1.13.0 decides the layout.

Declaring the file means a game folder in which an earlier launch wrote it and ended before a
world was opened (`firstInstall` is false, and blocks.json, groups.json and
enchantmentSettings.json do not exist). If the folder to compare with has the file, declare its
own bytes instead.
"""
import hashlib
import io
import struct
import sys
import zipfile

PINS = {
    "veinminer-fabric-2.14.1.jar": "9f27c343ce9e67e177e86b7d74a4c033813c2e2a1ffcde73f66948459bd207db",
    "fabric-language-kotlin-1.14.4+kotlin.2.5.0.jar": "d26682a52384a51f63d5e052e62d18629c4465edaa39a6d2d094046a3add277b",
}
NESTED = ("META-INF/jars/core-2.14.1.jar", "META-INF/jars/veinminer-common-2.14.1.jar")
MANAGER = "de/miraculixx/veinminer/config/ConfigManager"
MAX_STEPS = 100_000


class Unsupported(Exception):
    """The bytecode does something this script does not execute."""


class Written(Exception):
    """The first file write: its path and text."""


class ClassFile:
    def __init__(self, data):
        self.data = data
        if data[:4] != b"\xca\xfe\xba\xbe":
            raise Unsupported("not a class file")
        count, at = self.u2(8), 10
        self.pool = pool = [None] * count
        index = 1
        while index < count:
            tag = data[at]
            if tag == 1:
                size = self.u2(at + 1)
                # Modified UTF-8 differs only in names this script never compares.
                pool[index] = data[at + 3:at + 3 + size].decode("utf-8", "replace")
                at += 3 + size
            elif tag in (3, 4, 5, 6):
                kind, size = {3: (">i", 4), 4: (">f", 4), 5: (">q", 8), 6: (">d", 8)}[tag]
                pool[index] = struct.unpack_from(kind, data, at + 1)[0]
                at += 1 + size
                index += tag in (5, 6)
            elif tag in (7, 8, 16, 19, 20):
                pool[index] = (tag, self.u2(at + 1))
                at += 3
            elif tag in (9, 10, 11, 12, 17, 18):
                pool[index] = (tag, self.u2(at + 1), self.u2(at + 3))
                at += 5
            elif tag == 15:
                pool[index] = (tag, data[at + 1], self.u2(at + 2))
                at += 4
            else:
                raise Unsupported(f"constant pool tag {tag}")
            index += 1
        self.name = self.class_name(self.u2(at + 2))
        parent = self.u2(at + 4)
        self.parent = self.class_name(parent) if parent else None
        at += 8 + 2 * self.u2(at + 6)
        fields, at = self.u2(at), at + 2
        for _ in range(fields):
            at = self.attributes(at + 6)[1]
        self.methods = {}
        methods, at = self.u2(at), at + 2
        for _ in range(methods):
            attributes, end = self.attributes(at + 6)
            key = pool[self.u2(at + 2)], pool[self.u2(at + 4)]
            self.methods[key] = attributes.get("Code")
            at = end
        self.bootstraps = self.attributes(at)[0].get("BootstrapMethods")

    def u2(self, at):
        return struct.unpack_from(">H", self.data, at)[0]

    def attributes(self, at):
        found, count = {}, self.u2(at)
        at += 2
        for _ in range(count):
            size = struct.unpack_from(">I", self.data, at + 2)[0]
            found[self.pool[self.u2(at)]] = at + 6
            at += 6 + size
        return found, at

    def class_name(self, index):
        return self.pool[self.pool[index][1]]

    def member(self, index):
        _, owner, pair = self.pool[index]
        _, name, desc = self.pool[pair]
        return self.class_name(owner), self.pool[name], self.pool[desc]

    def lambda_target(self, index):
        """The implementation method of an `invokedynamic` made by `LambdaMetafactory`."""
        _, bootstrap, pair = self.pool[index]
        at = self.bootstraps + 2
        for _ in range(bootstrap):
            at += 4 + 2 * self.u2(at + 2)
        if self.member(self.pool[self.u2(at)][2])[:2] != ("java/lang/invoke/LambdaMetafactory", "metafactory"):
            raise Unsupported("invokedynamic other than a lambda")
        handle = self.pool[self.u2(at + 6)]
        if handle[1] != 6:
            raise Unsupported("a lambda that is not a static method")
        return self.member(handle[2]), self.pool[self.pool[pair][2]]


def parameters(desc):
    """The one-character kind of each parameter: `L` for any reference."""
    kinds, at = [], 1
    while desc[at] != ")":
        start = at
        while desc[at] == "[":
            at += 1
        if desc[at] == "L":
            at = desc.index(";", at)
        kinds.append("L" if desc[start] in "[L" else desc[start])
        at += 1
    return kinds


class Object:
    def __init__(self, type):
        self.type = type
        self.fields = {}


class Json:
    """kotlinx.serialization 1.13.0's `Json` with the settings a mod's builder block made."""

    # The other members of JsonBuilder would change the text, so they are not accepted.
    NO_OUTPUT = {"setIgnoreUnknownKeys", "setLenient", "setSerializersModule"}

    def __init__(self):
        self.pretty = self.defaults = False


class Encoder:
    """`StreamingJsonEncoder` over `ComposerWithPrettyPrint`, for objects only."""

    def __init__(self, vm, json):
        if not (json.pretty and json.defaults):
            raise Unsupported("a Json without prettyPrint and encodeDefaults")
        self.vm, self.out, self.level = vm, [], 0

    def line(self):
        self.out.append("\n" + "    " * self.level)

    def string(self, value):
        if not isinstance(value, str) or not value.isascii() or not value.isprintable() or set(value) & set('"\\'):
            raise Unsupported(f"string {value!r}")
        self.out.append(f'"{value}"')

    def value(self, kind, value):
        if kind == "String":
            self.string(value)
        elif kind == "Boolean" and value in (0, 1):
            self.out.append("true" if value else "false")
        elif kind == "Int" and isinstance(value, int):
            self.out.append(str(value))
        # In this range Python's shortest form is also Java's `String.valueOf(double)`.
        elif kind == "Double" and isinstance(value, float) and (value == 0 or 1e-3 <= abs(value) < 1e7):
            self.out.append(repr(value))
        else:
            raise Unsupported(f"{kind} {value!r}")

    def serialize(self, serializer, value):
        """A generated `$$serializer`'s `serialize`, or a serializer the mod wrote."""
        vm, name = self.vm, serializer.type
        if not name.endswith("$$serializer"):
            for key in vm.load(name).methods:
                if key[0] == "serialize" and key[1] != "(Lkotlinx/serialization/encoding/Encoder;Ljava/lang/Object;)V":
                    return vm.invoke(name, *key, [serializer, self, value])
            raise Unsupported(f"serializer {name}")
        names = vm.static(name, "descriptor").fields["names"]
        owner = name[:-len("$$serializer")]
        write = [key for key in vm.load(owner).methods if key[0].startswith("write$Self")]
        if value.type != owner or len(write) != 1 or len(parameters(write[0][1])) != 3:
            raise Unsupported(f"serializer {name}")
        frame, self.frame = getattr(self, "frame", None), [names, 0]
        self.out.append("{")
        self.level += 1
        vm.invoke(owner, *write[0], [value, self, names])
        if self.frame[1] != len(names):
            raise Unsupported(f"{owner} left out an element")
        self.level -= 1
        self.line()
        self.out.append("}")
        self.frame = frame

    def element(self, index):
        names, expected = self.frame
        if index != expected:
            raise Unsupported("elements out of order")
        self.frame[1] += 1
        if index:
            self.out.append(",")
        self.line()
        self.string(names[index])
        self.out.append(": ")

    def call(self, name, args):
        if name == "encodeString":
            return self.string(args[0])
        if name == "shouldEncodeElementDefault":
            return 1
        self.element(args[1])
        if name == "encodeSerializableElement":
            self.serialize(args[2], args[3])
        elif name == "encodeNullableSerializableElement" and args[3] is None:
            self.out.append("null")  # explicitNulls is on unless the builder turns it off
        elif name in ("encodeIntElement", "encodeBooleanElement", "encodeDoubleElement", "encodeStringElement"):
            self.value(name[len("encode"):-len("Element")], args[2])
        else:
            raise Unsupported(f"encoder {name}")


class Machine:
    """Executes the classes in `classes` (name to bytes). Every other class is a library's."""

    def __init__(self, classes):
        self.classes, self.loaded = classes, {}
        self.statics, self.started, self.steps = {}, set(), 0

    def load(self, name):
        if name not in self.loaded:
            if name not in self.classes:
                raise Unsupported(f"class {name}")
            self.loaded[name] = ClassFile(self.classes[name])
        return self.loaded[name]

    def start(self, name):
        if name in self.classes and name not in self.started:
            self.started.add(name)
            if ("<clinit>", "()V") in self.load(name).methods:
                self.invoke(name, "<clinit>", "()V", [])

    def static(self, owner, name):
        self.start(owner)
        if owner not in self.classes:
            # A library object that is only ever passed on.
            return self.statics.setdefault((owner, name), Object(f"{owner}/{name}"))
        if (owner, name) not in self.statics:
            raise Unsupported(f"field {owner}.{name} was never set")
        return self.statics[owner, name]

    def call(self, op, owner, name, desc, args):
        if op == 0xB6 and isinstance(args[0], Object) and args[0].type in self.classes:
            owner = args[0].type
        at = owner
        while at in self.classes:
            if (name, desc) in self.load(at).methods:
                if op == 0xB8:
                    self.start(at)
                return self.invoke(at, name, desc, args)
            at = self.load(at).parent
        return self.library(at, name, args)

    def library(self, owner, name, args):
        match owner, name:
            case "java/lang/Object", "<init>":
                return None
            case "java/lang/Enum", "<init>":
                args[0].fields["name"] = args[1]
                return None
            case "java/lang/Enum", ("name" | "toString"):
                return args[0].fields["name"]
            case "java/lang/String", "toLowerCase" if args[0].isascii() and args[1].type == "java/util/Locale/ROOT":
                return args[0].lower()
            case "kotlin/jvm/internal/Intrinsics", ("checkNotNull" | "checkNotNullParameter" | "checkNotNullExpressionValue"):
                if args[0] is None:
                    raise Unsupported("a null value where Kotlin has none")
                return None
            case "kotlin/enums/EnumEntriesKt", "enumEntries":
                return Object(owner)
            case "java/nio/file/Paths", "get" if args[1] == []:
                return args[0]
            case "java/nio/file/Path", "resolve" if not args[1].startswith("/"):
                return f"{args[0]}/{args[1]}"
            case "java/util/Arrays", "copyOf" if len(args[0]) == args[1]:
                return list(args[0])
            case "java/nio/file/Files", "exists" if args[1] == []:
                return 0  # the state asked about: nothing is there yet
            case "kotlin/io/path/PathsKt", "createParentDirectories" if args[1] == []:
                return args[0]
            case "kotlin/io/path/PathsKt", "writeText$default" if args[2:] == [None, [], 2, None]:
                raise Written(args[0], args[1])  # UTF-8, create or truncate
            case "kotlinx/serialization/json/JsonKt", "Json$default" if args[0] is None and args[2] == 1:
                json, (target, captured) = Json(), args[1]
                self.invoke(*target, [*captured, json])
                return json
            case "kotlinx/serialization/json/JsonBuilder", "setPrettyPrint":
                args[0].pretty = bool(args[1])
                return None
            case "kotlinx/serialization/json/JsonBuilder", "setEncodeDefaults":
                args[0].defaults = bool(args[1])
                return None
            case "kotlinx/serialization/json/JsonBuilder", _ if name in Json.NO_OUTPUT:
                return None
            case "kotlinx/serialization/json/Json", "getSerializersModule":
                return Object(owner)
            case "kotlinx/serialization/json/Json", "encodeToString":
                encoder = Encoder(self, args[0])
                encoder.serialize(args[1], args[2])
                return "".join(encoder.out)
            case ("kotlinx/serialization/encoding/CompositeEncoder" | "kotlinx/serialization/encoding/Encoder"), _:
                return args[0].call(name, args[1:])
            case "kotlinx/serialization/internal/PluginGeneratedSerialDescriptor", "<init>":
                args[0].fields["names"] = []
                return None
            case "kotlinx/serialization/internal/PluginGeneratedSerialDescriptor", "addElement":
                args[0].fields["names"].append(args[1])
                return None
            # The module's contextual serializer is for block names. No settings field has one.
            case "kotlinx/serialization/modules/SerializersModuleBuilder", ("<init>" | "contextual"):
                return None
            case "kotlinx/serialization/modules/SerializersModuleBuilder", "build":
                return Object(owner)
            case "kotlin/jvm/internal/Reflection", "getOrCreateKotlinClass":
                return Object(owner)
            case "kotlinx/serialization/descriptors/SerialDescriptorsKt", "PrimitiveSerialDescriptor":
                return Object(owner)
        raise Unsupported(f"{owner}.{name}")

    def invoke(self, owner, name, desc, args):
        cls = self.load(owner)
        at = cls.methods.get((name, desc))
        if at is None:
            raise Unsupported(f"{owner}.{name}{desc}")
        code = cls.data[at + 8:at + 8 + struct.unpack_from(">I", cls.data, at + 4)[0]]
        kinds = parameters(desc)
        kinds = ["L"] * (len(args) - len(kinds)) + kinds
        slots, local = {}, 0
        for kind, value in zip(kinds, args, strict=True):
            slots[local] = value
            local += 2 if kind in "JD" else 1
        stack, pc = [], 0
        while True:
            self.steps += 1
            if self.steps > MAX_STEPS:
                raise Unsupported("too many steps")
            op = code[pc]
            u1 = code[pc + 1] if pc + 1 < len(code) else 0
            s2 = struct.unpack_from(">h", code, pc + 1)[0] if pc + 2 < len(code) else 0
            u2 = s2 & 0xFFFF
            size = 1
            if op == 0x00:  # nop
                pass
            elif op == 0x01:
                stack.append(None)
            elif 0x02 <= op <= 0x08:
                stack.append(op - 3)
            elif op in (0x0E, 0x0F):
                stack.append(float(op - 0x0E))
            elif op == 0x10:
                stack.append(u1 - 256 if u1 > 127 else u1)
                size = 2
            elif op == 0x11:
                stack.append(s2)
                size = 3
            elif op in (0x12, 0x13, 0x14):
                value = cls.pool[u1 if op == 0x12 else u2]
                if isinstance(value, tuple):
                    if value[0] not in (7, 8):
                        raise Unsupported("constant")
                    value = cls.pool[value[1]]
                stack.append(value)
                size = 2 if op == 0x12 else 3
            elif op in (0x15, 0x18, 0x19):
                stack.append(slots[u1])
                size = 2
            elif 0x1A <= op <= 0x1D or 0x26 <= op <= 0x2D:  # iload_n, dload_n, aload_n
                stack.append(slots[(op - 0x1A) % 4])
            elif op in (0x36, 0x39, 0x3A):
                slots[u1] = stack.pop()
                size = 2
            elif 0x3B <= op <= 0x3E or 0x47 <= op <= 0x4E:  # istore_n, dstore_n, astore_n
                slots[(op - 0x3B) % 4] = stack.pop()
            elif op == 0x53:  # aastore
                value, index, array = stack.pop(), stack.pop(), stack.pop()
                array[index] = value
            elif op == 0x57:
                stack.pop()
            elif op == 0x59:
                stack.append(stack[-1])
            elif op == 0x5F:
                stack[-1], stack[-2] = stack[-2], stack[-1]
            elif op == 0x7E:
                right = stack.pop()
                stack.append(stack.pop() & right)
            elif op in (0x99, 0x9A, 0xC6, 0xC7):  # ifeq, ifne, ifnull, ifnonnull
                value = stack.pop()
                hit = value is None if op >= 0xC6 else value == 0
                size = s2 if hit == (op in (0x99, 0xC6)) else 3
            elif op in (0x9F, 0xA0):  # if_icmpeq, if_icmpne
                size = s2 if (stack.pop() == stack.pop()) == (op == 0x9F) else 3
            elif op == 0xA7:
                size = s2
            elif op == 0xB0:
                return stack.pop()
            elif op == 0xB1:
                return None
            elif op in (0xB2, 0xB3):
                field = cls.member(u2)[:2]
                if op == 0xB2:
                    stack.append(self.static(*field))
                else:
                    self.statics[field] = stack.pop()
                size = 3
            elif op == 0xB4:
                stack.append(stack.pop().fields[cls.member(u2)[1]])
                size = 3
            elif op == 0xB5:
                value = stack.pop()
                stack.pop().fields[cls.member(u2)[1]] = value
                size = 3
            elif op in (0xB6, 0xB7, 0xB8, 0xB9):
                target = cls.member(u2)
                count = len(parameters(target[2])) + (op != 0xB8)
                passed = stack[len(stack) - count:]
                del stack[len(stack) - count:]
                result = self.call(op, *target, passed)
                if not target[2].endswith(")V"):
                    stack.append(result)
                size = 5 if op == 0xB9 else 3
            elif op == 0xBA:
                target, desc_ = cls.lambda_target(u2)
                count = len(parameters(desc_))
                captured = stack[len(stack) - count:]
                del stack[len(stack) - count:]
                stack.append((target, captured))
                size = 5
            elif op == 0xBB:
                self.start(cls.class_name(u2))
                stack.append(Object(cls.class_name(u2)))
                size = 3
            elif op == 0xBD:
                stack.append([None] * stack.pop())
                size = 3
            elif op == 0xBE:
                stack.append(len(stack.pop()))
            elif op == 0xC0:  # checkcast: every value here has the type javac or kotlinc gave it
                size = 3
            else:
                raise Unsupported(f"instruction {op:#x} in {owner}.{name}")
            pc += size


def first_write(classes, manager=MANAGER):
    """The path and text of the first file the class initializer of `manager` writes."""
    try:
        Machine(classes).start(manager)
    except Written as written:
        return written.args
    raise Unsupported(f"{manager} writes no file")


def argument(classes, manager=MANAGER):
    path, text = first_write(classes, manager)
    if not path.startswith("config/"):
        raise Unsupported(f"{path} is not a config file")
    return f"{path[len('config/'):]}={text}"


def read_pinned(path, name):
    with open(path, "rb") as file:
        data = file.read()
    if hashlib.sha256(data).hexdigest() != PINS[name]:
        raise Unsupported(f"{path} is not the pinned {name}")
    return data


def mod_classes(data):
    classes = {}
    with zipfile.ZipFile(io.BytesIO(data)) as mod:
        for nested in NESTED:
            with zipfile.ZipFile(io.BytesIO(mod.read(nested))) as jar:
                for name in jar.namelist():
                    if name.endswith(".class"):
                        classes[name[:-len(".class")]] = jar.read(name)
    return {name: data for name, data in classes.items() if name.startswith("de/miraculixx/")}


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    try:
        mod, kotlin = PINS
        read_pinned(sys.argv[2], kotlin)
        text = argument(mod_classes(read_pinned(sys.argv[1], mod)))
    except (OSError, Unsupported) as error:
        sys.exit(f"veinminer_session_config: {error}")
    sys.stdout.buffer.write(text.encode())
