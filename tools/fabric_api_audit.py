#!/usr/bin/env python3
"""Realpack-r20. The original server-trace analysis describes 17 candidates.
The independent --check-events mode examines the six remaining registrations with
no measured pre-initializations and dispatches to every concrete Fabric subtype.
Neither report by itself proves the effect of an external call. See
docs/hotspot/fabric-api-audit.md for the manual boundaries and runtime conditions.
"""
import argparse
import hashlib
import io
import json
import re
import struct
import sys
import zipfile
from collections import defaultdict, deque

ROOTS = [
    ("net/fabricmc/fabric/impl/attachment/AttachmentEntrypoint", "onInitialize"),
    ("net/fabricmc/fabric/impl/attachment/sync/AttachmentSync", "onInitialize"),
    ("net/fabricmc/fabric/impl/dimension/DimensionModificationImpl", "onInitialize"),
    ("net/fabricmc/fabric/impl/event/interaction/InteractionEventsRouter", "onInitialize"),
    ("net/fabricmc/fabric/impl/event/lifecycle/LifecycleEventsImpl", "onInitialize"),
    ("net/fabricmc/fabric/impl/lookup/ApiLookupImpl", "onInitialize"),
    ("net/fabricmc/fabric/impl/menu/Networking", "onInitialize"),
    ("net/fabricmc/fabric/impl/networking/CommonPacketsImpl", "init"),
    ("net/fabricmc/fabric/impl/networking/NetworkingImpl", "init"),
    ("net/fabricmc/fabric/impl/particle/ExtendedBlockParticleOptionSync", "onInitialize"),
    ("net/fabricmc/fabric/impl/recipe/ingredient/CustomIngredientInit", "onInitialize"),
    ("net/fabricmc/fabric/impl/recipe/ingredient/CustomIngredientSync", "onInitialize"),
    ("net/fabricmc/fabric/impl/recipe/sync/RecipeSyncImpl", "onInitialize"),
    ("net/fabricmc/fabric/impl/registry/sync/FabricRegistryInit", "onInitialize"),
    ("net/fabricmc/fabric/impl/resource/conditions/ResourceConditionsImpl", "onInitialize"),
    ("net/fabricmc/fabric/impl/tag/TagInit", "onInitialize"),
    ("net/fabricmc/fabric/impl/tag/convention/v2/TranslationConventionLogWarnings", "onInitialize"),
]

# External members a reviewer must read: the file system, processes, threads, properties,
# reflection, and calls into code the closure cannot see.
FLAG = re.compile(
    r"^(java/io/(File|RandomAccess|FileOutput|FileInput|FileWriter|FileReader|PrintWriter|PrintStream)"
    r"|java/nio/file/|java/nio/channels/|java/lang/(Process|Runtime#exec|Thread#start)"
    r"|java/util/concurrent/(Executor|ExecutorService|CompletableFuture|ForkJoin|ThreadPoolExecutor|Scheduled)"
    r"|java/lang/System#(getProperty|setProperty|clearProperty|getProperties|setProperties|getenv|load|exit)"
    r"|java/lang/reflect/|java/lang/invoke/MethodHandle#invoke|java/lang/Class#(forName|newInstance|getMethod|getDeclared)"
    r"|java/lang/Runnable#run|java/util/function/|java/util/concurrent/Callable#call|java/lang/Iterable#forEach"
    r"|java/util/ServiceLoader|java/lang/ClassLoader#)"
)

# --------------------------------------------------------------------------------------------
# A minimal class-file reader: constant pool, class header, methods with their bytecode
# references, and the @Mixin annotation's targets.
# --------------------------------------------------------------------------------------------


class Pool:
    def __init__(self, data, off):
        n = struct.unpack_from(">H", data, off)[0]
        off += 2
        self.e = [None] * n
        i = 1
        while i < n:
            t = data[off]
            if t == 1:
                ln = struct.unpack_from(">H", data, off + 1)[0]
                self.e[i] = (1, data[off + 3:off + 3 + ln].decode("utf-8", "replace"))
                off += 3 + ln
            elif t in (3, 4):
                self.e[i] = (t, None); off += 5
            elif t in (5, 6):
                self.e[i] = (t, None); off += 9; i += 1
            elif t in (7, 8, 16, 19, 20):
                self.e[i] = (t, struct.unpack_from(">H", data, off + 1)[0]); off += 3
            elif t in (9, 10, 11, 12, 17, 18):
                self.e[i] = (t, struct.unpack_from(">HH", data, off + 1)); off += 5
            elif t == 15:
                self.e[i] = (t, (data[off + 1], struct.unpack_from(">H", data, off + 2)[0])); off += 4
            else:
                raise ValueError(f"constant tag {t}")
            i += 1
        self.end = off

    def utf(self, i):
        return self.e[i][1]

    def cls(self, i):
        return self.utf(self.e[i][1])

    def nat(self, i):
        a, b = self.e[i][1]
        return self.utf(a), self.utf(b)

    def ref(self, i):
        c, nt = self.e[i][1]
        return (self.cls(c),) + self.nat(nt)


# Opcode lengths (bytes including the opcode) for fixed-size instructions; 0 = variable.
LEN = [1] * 256
for op in (0x10, 0x12, 0x15, 0x16, 0x17, 0x18, 0x19, 0x36, 0x37, 0x38, 0x39, 0x3a, 0xa9, 0xbc):
    LEN[op] = 2
for op in [0x11, 0x13, 0x14, 0x84, 0xbb, 0xbd, 0xc0, 0xc1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8,
           0xc6, 0xc7, 0xa7, 0xa8] + list(range(0x99, 0xa7)):
    LEN[op] = 3
LEN[0xc5] = 4
for op in (0xb9, 0xba, 0xc8, 0xc9):
    LEN[op] = 5
LEN[0xaa] = LEN[0xab] = LEN[0xc4] = 0


def scan(code, pool):
    """References one method body makes: invokes, field accesses, `new`, class constants, indys."""
    out = {"inv": [], "fld": [], "new": [], "indy": []}
    pc = 0
    n = len(code)
    while pc < n:
        op = code[pc]
        # The game file-effect analysis also needs non-invoke linkage edges.
        if op in (0x12, 0x13, 0x14):
            idx = code[pc + 1] if op == 0x12 else struct.unpack_from(">H", code, pc + 1)[0]
            if pool.e[idx][0] in (15, 16, 17):
                out["opaque"] = "method handle/type or dynamic constant"
        elif op in (0xa8, 0xa9, 0xc9) or op >= 0xca:
            out["opaque"] = "unsupported opcode"
        if op == 0xaa:  # tableswitch
            p = (pc + 4) & ~3
            lo, hi = struct.unpack_from(">ii", code, p + 4)
            pc = p + 12 + 4 * (hi - lo + 1)
            continue
        if op == 0xab:  # lookupswitch
            p = (pc + 4) & ~3
            np_ = struct.unpack_from(">i", code, p + 4)[0]
            pc = p + 8 + 8 * np_
            continue
        if op == 0xc4:  # wide
            pc += 6 if code[pc + 1] == 0x84 else 4
            continue
        if op in (0xb6, 0xb7, 0xb8, 0xb9):
            idx = struct.unpack_from(">H", code, pc + 1)[0]
            o, nm, d = pool.ref(idx)
            out["inv"].append(({0xb6: "virtual", 0xb7: "special", 0xb8: "static", 0xb9: "interface"}[op], o, nm, d))
        elif op in (0xb2, 0xb3, 0xb4, 0xb5):
            idx = struct.unpack_from(">H", code, pc + 1)[0]
            o, nm, d = pool.ref(idx)
            out["fld"].append(({0xb2: "getstatic", 0xb3: "putstatic", 0xb4: "getfield", 0xb5: "putfield"}[op], o, nm))
        elif op == 0xbb:
            out["new"].append(pool.cls(struct.unpack_from(">H", code, pc + 1)[0]))
        elif op == 0xba:
            idx = struct.unpack_from(">H", code, pc + 1)[0]
            bsm, nt = pool.e[idx][1]
            nm, d = pool.nat(nt)
            out["indy"].append((bsm, nm, d))
        ln = LEN[op]
        pc += ln if ln else 1
    return out


def read_class(data):
    if data[:4] != b"\xca\xfe\xba\xbe":
        return None
    pool = Pool(data, 8)
    off = pool.end
    access, this, sup = struct.unpack_from(">HHH", data, off)
    off += 6
    nif = struct.unpack_from(">H", data, off)[0]
    off += 2
    ifs = [pool.cls(struct.unpack_from(">H", data, off + 2 * k)[0]) for k in range(nif)]
    off += 2 * nif

    def skip_members(off, collect=None):
        cnt = struct.unpack_from(">H", data, off)[0]
        off += 2
        for _ in range(cnt):
            acc, ni, di, na = struct.unpack_from(">HHHH", data, off)
            off += 8
            code, anns = None, []
            for _ in range(na):
                an, al = struct.unpack_from(">HI", data, off)
                if collect is not None and pool.utf(an) == "Code":
                    cl = struct.unpack_from(">I", data, off + 6 + 4)[0]
                    code = data[off + 6 + 8:off + 6 + 8 + cl]
                elif collect is not None and pool.utf(an) in ("RuntimeInvisibleAnnotations", "RuntimeVisibleAnnotations"):
                    anns += annotations(data[off + 6:off + 6 + al], pool)
                off += 6 + al
            if collect is not None:
                collect.append((acc, pool.utf(ni), pool.utf(di), code, anns))
        return off

    off = skip_members(off)
    methods = []
    off = skip_members(off, methods)
    class_anns = []
    bootstrap = []
    handles = []
    na = struct.unpack_from(">H", data, off)[0]
    off += 2
    for _ in range(na):
        an, al = struct.unpack_from(">HI", data, off)
        name = pool.utf(an)
        body = data[off + 6:off + 6 + al]
        if name in ("RuntimeInvisibleAnnotations", "RuntimeVisibleAnnotations"):
            class_anns += annotations(body, pool)
        elif name == "BootstrapMethods":
            bootstrap = bootstrap_methods(body, pool)
            handles = bootstrap_handles(body, pool)
        off += 6 + al
    out = {"name": pool.cls(this), "super": pool.cls(sup) if sup else None, "interfaces": ifs,
           "access": access, "methods": {}, "mixin": mixin_targets(class_anns)}
    for acc, nm, d, code, anns in methods:
        refs = scan(code, pool) if code else None
        if refs:
            # A lambda's body: the indy's bootstrap names the implementation method.
            # w1220 P5: and, for the game file-effect proofs, the bootstrap method each indy names.
            refs["indy_bootstrap"] = [handles[b] if b < len(handles) else None for b, _, _ in refs["indy"]]
            refs["indy"] = [(nm2, d2, bootstrap[b] if b < len(bootstrap) else None) for b, nm2, d2 in refs["indy"]]
        m = {"name": nm, "desc": d, "access": acc, "refs": refs}
        if out["mixin"]:
            m["inject"] = injector_selectors(anns)
            for t, elems in anns:
                if t == INVOKER:
                    # @Invoker("bar") or callBar/invokeBar: calling it calls the target's bar.
                    v = (elems.get("value") or [""])[0]
                    if not v:
                        v = re.sub(r"^(call|invoke|new|create)", "", nm)
                        v = v[:1].lower() + v[1:] if v else v
                    m["invoker"] = v
        out["methods"][nm + d] = m
    return out


def bootstrap_methods(body, pool):
    """For each bootstrap method: the implementation method handle a LambdaMetafactory call names."""
    n = struct.unpack_from(">H", body, 0)[0]
    off = 2
    out = []
    for _ in range(n):
        mh, na = struct.unpack_from(">HH", body, off)
        args = [struct.unpack_from(">H", body, off + 4 + 2 * k)[0] for k in range(na)]
        off += 4 + 2 * na
        impl = None
        for a in args:
            if pool.e[a][0] == 15:
                kind, ref = pool.e[a][1]
                impl = pool.ref(ref)
        out.append(impl)
    return out


def bootstrap_handles(body, pool):
    """w1220 P5: for each bootstrap method, its method handle as (reference kind, owner, name,
    descriptor), or None when the constant is not a method handle."""
    n = struct.unpack_from(">H", body, 0)[0]
    off = 2
    out = []
    for _ in range(n):
        mh, na = struct.unpack_from(">HH", body, off)
        off += 4 + 2 * na
        handle = None
        if pool.e[mh][0] == 15:
            kind, ref = pool.e[mh][1]
            handle = (kind,) + pool.ref(ref)
        out.append(handle)
    return out


def annotations(body, pool):
    """Every annotation in an annotations attribute: (type descriptor, {element: [values]}).

    A value list holds the strings and class descriptors of the element (arrays flattened);
    nested annotations and constants other than strings are left out.
    """
    out = []
    n = struct.unpack_from(">H", body, 0)[0]
    off = 2

    def element(off, collect):
        tag = chr(body[off])
        off += 1
        if tag in "BCDFIJSZs":
            if tag == "s":
                collect.append(pool.utf(struct.unpack_from(">H", body, off)[0]))
            return off + 2
        if tag == "e":
            return off + 4
        if tag == "c":
            collect.append(pool.utf(struct.unpack_from(">H", body, off)[0]))
            return off + 2
        if tag == "@":
            return annotation(off)[0]
        if tag == "[":
            k = struct.unpack_from(">H", body, off)[0]
            off += 2
            for _ in range(k):
                off = element(off, collect)
            return off
        raise ValueError(tag)

    def annotation(off):
        t = pool.utf(struct.unpack_from(">H", body, off)[0])
        k = struct.unpack_from(">H", body, off + 2)[0]
        off += 4
        elems = {}
        for _ in range(k):
            en = pool.utf(struct.unpack_from(">H", body, off)[0])
            off += 2
            elems[en] = []
            off = element(off, elems[en])
        return off, (t, elems)

    for _ in range(n):
        off, ann = annotation(off)
        out.append(ann)
    return out


MIXIN = "Lorg/spongepowered/asm/mixin/Mixin;"
INVOKER = "Lorg/spongepowered/asm/mixin/gen/Invoker;"


def mixin_targets(anns):
    """The classes a `@Mixin` annotation names (`value` classes, `targets` strings)."""
    out = []
    for t, elems in anns:
        if t == MIXIN:
            for v in elems.get("value", []):
                if v.startswith("L") and v.endswith(";"):
                    out.append(v[1:-1])
            out += [v.replace(".", "/") for v in elems.get("targets", [])]
    return out


def injector_selectors(anns):
    """Target-method names of a mixin method's injector annotations (Mixin's and MixinExtras').

    None: not an injector. ["*"]: an injector whose targets this cannot read (a `target = @Desc`,
    a wildcard, a regex): it may run in any method of the target class.
    """
    names = None
    for t, elems in anns:
        if not (t.startswith("Lorg/spongepowered/asm/mixin/injection/") or t.startswith("Lcom/llamalad7/mixinextras/injector/")):
            continue
        if t in ("Lorg/spongepowered/asm/mixin/injection/At;", "Lorg/spongepowered/asm/mixin/injection/Slice;"):
            continue
        names = names or []
        sel = elems.get("method")
        if not sel:
            names.append("*")
            continue
        for v in sel:
            # [Lowner;]name[(desc)] or name:desc; anything else (regex, wildcard) matches all.
            v = re.sub(r"^L[^;]+;", "", v)
            name = re.split(r"[(:]", v, maxsplit=1)[0]
            names.append(name if re.fullmatch(r"[\w$<>]+", name) else "*")
    return names


# --------------------------------------------------------------------------------------------
# Loading both jars
# --------------------------------------------------------------------------------------------


def load(fabric_api, server):
    classes, origin, modules = {}, {}, {}
    outer = zipfile.ZipFile(fabric_api)
    for n in outer.namelist():
        if not (n.startswith("META-INF/jars/") and n.endswith(".jar")):
            continue
        raw = outer.read(n)
        z = zipfile.ZipFile(io.BytesIO(raw))
        meta = json.loads(z.read("fabric.mod.json")) if "fabric.mod.json" in z.namelist() else {}
        mid = meta.get("id", n)
        modules[mid] = {"jar": n.split("/")[-1], "sha256": hashlib.sha256(raw).hexdigest(),
                        "version": meta.get("version")}
        for c in z.namelist():
            if c.endswith(".class"):
                k = read_class(z.read(c))
                if k:
                    classes[k["name"]] = k
                    origin[k["name"]] = mid
    if server is None:
        return classes, origin, modules, hashlib.sha256(open(fabric_api, "rb").read()).hexdigest()
    sz = zipfile.ZipFile(server)
    for c in sz.namelist():
        if c.endswith(".class") and (c.startswith("net/minecraft/") or c.startswith("com/mojang/")):
            k = read_class(sz.read(c))
            if k and k["name"] not in classes:
                classes[k["name"]] = k
                origin[k["name"]] = "minecraft"
    return classes, origin, modules, hashlib.sha256(open(fabric_api, "rb").read()).hexdigest()


# --------------------------------------------------------------------------------------------
# The closure
# --------------------------------------------------------------------------------------------


# Single-abstract-method names of the JDK functional interfaces: an external call that takes one
# of these as a parameter may call it back (`Map#computeIfAbsent` runs its `Function`).
JDK_SAM = {
    "java/lang/Runnable": "run", "java/util/concurrent/Callable": "call",
    "java/util/Comparator": "compare", "java/lang/Iterable": "iterator",
    "java/util/function/Function": "apply", "java/util/function/BiFunction": "apply",
    "java/util/function/UnaryOperator": "apply", "java/util/function/BinaryOperator": "apply",
    "java/util/function/IntFunction": "apply", "java/util/function/ToIntFunction": "applyAsInt",
    "java/util/function/ToLongFunction": "applyAsLong", "java/util/function/ToDoubleFunction": "applyAsDouble",
    "java/util/function/Supplier": "get", "java/util/function/Consumer": "accept",
    "java/util/function/BiConsumer": "accept", "java/util/function/Predicate": "test",
    "java/util/function/BiPredicate": "test", "java/util/function/IntPredicate": "test",
    "java/util/function/IntConsumer": "accept", "java/util/function/IntUnaryOperator": "applyAsInt",
    "java/util/function/BooleanSupplier": "getAsBoolean", "java/util/function/IntSupplier": "getAsInt",
}
# Fabric API classes whose instances a mod can create through public API before the call, though
# the measured boot creates none: `EventFactory.invoker` builds a `CombinedInvokerFactory` for a
# mod's event. Treating them as live puts the invoker-upgrade path (`generateUnrolled`, `dump`)
# in every closure that can reach an event upgrade.
ASSUMED_LIVE = ["net/fabricmc/fabric/impl/base/event/CombinedInvokerFactory"]

# Methods a JDK collection or string operation calls on the objects it is given.
CALLBACKS = ("hashCode()I", "equals(Ljava/lang/Object;)Z", "toString()Ljava/lang/String;",
             "compareTo(Ljava/lang/Object;)I")


def params(desc):
    return re.findall(r"L([^;]+);", desc[1:desc.index(")")])


def closure(classes, origin, root, sub, mixins_on, preinit, callbacks=True, cold=False):
    """Methods one call of `root` can run, by rapid type analysis.

    A virtual or interface call dispatches to the override of every subtype of its owner that the
    closure instantiates (`new`, or a lambda it creates). An object the closure did not create
    can also be a receiver: one read from a static field, a registry, an event, or handed back by
    the JDK. Those receivers are not modelled; every call site where one could appear is listed
    as an *open site* (owner is not final and has a loaded subtype, or is an interface) so the
    write-up can say which object each receiver is.
    """
    sup_cache = {}

    def supers(c):
        if c in sup_cache:
            return sup_cache[c]
        seen, q = [], deque([c])
        while q:
            x = q.popleft()
            if x in seen or x not in classes:
                continue
            seen.append(x)
            # A Fabric API mixin's members become its target's: resolve through them too.
            q.extend(mixins_on.get(x, ()))
            k = classes[x]
            if k["super"]:
                q.append(k["super"])
            q.extend(k["interfaces"])
        sup_cache[c] = seen
        return seen

    def resolve(owner, nd):
        for c in supers(owner):
            m = classes[c]["methods"].get(nd)
            if m is not None and m["refs"] is not None:
                return c
        return None

    reached, touched, inits, made = set(), set(), set(), set()
    ext, why = defaultdict(int), {}
    sites = defaultdict(set)  # (owner, name+desc) of every virtual call -> callers
    lambdas = defaultdict(list)  # SAM name -> lambda implementations created so far
    lambdas_of = defaultdict(list)  # functional interface -> lambda implementations
    called_names = set()
    q = deque()

    def add(c, nd, parent):
        if (c, nd) in reached:
            return
        m = classes.get(c, {}).get("methods", {}).get(nd)
        if m is None or m["refs"] is None:
            return
        reached.add((c, nd))
        touched.add(c)
        why[f"{c}#{nd}"] = parent
        q.append((c, nd))
        # Fabric API mixins into this class: an injector whose selector names this method runs
        # inside it; an @Overwrite (or a merged constructor/initializer) replaces or joins it.
        name = nd.split("(")[0]
        for mx in mixins_on.get(c, []):
            for nd2, m in classes[mx]["methods"].items():
                sel = m.get("inject")
                if sel is not None:
                    if "*" in sel or name in sel:
                        touched.add(mx)
                        add(mx, nd2, f"injector {mx} into {c}#{nd}")
                elif nd2 == nd or (name in ("<init>", "<clinit>") and m["name"] == name):
                    touched.add(mx)
                    add(mx, nd2, f"merged {mx} into {c}#{nd}")

    def init(c, parent):
        for s in supers(c):
            # A mixin class is never initialized itself: its static initializer merges into
            # its target's (see `add`).
            if s in inits or (classes[s]["mixin"] and origin.get(s) != "minecraft"):
                continue
            inits.add(s)
            # Initialized before Fabric calls any `main` entrypoint (measured): not run again.
            if s not in preinit:
                add(s, "<clinit>()V", parent)

    def dispatch(o, nd, parent):
        for s in [o] + sorted(sub.get(o, ())):
            if s in made or (cold and s in classes and not classes[s]["access"] & 0x0600):
                r = resolve(s, nd)
                if r:
                    # The receiver's class counts even when it inherits the method: a mixin
                    # into it could add an override.
                    touched.add(s)
                    add(r, nd, parent)

    def instantiate(c, parent):
        if c in made:
            return
        made.add(c)
        init(c, parent)
        # Every pending virtual call this class can now receive.
        for x in supers(c):
            for (o, nd), callers in list(sites.items()):
                if o == x:
                    r = resolve(c, nd)
                    if r:
                        touched.add(c)
                        add(r, nd, next(iter(callers)) + f" (receiver {c})")
        for nd in jdk_callbacks:
            r = resolve(c, nd)
            if r:
                add(r, nd, f"JDK callback on {c}")

    def called(name, parent):
        """A call by name: every lambda created for a functional method of that name may run."""
        if name in called_names:
            return
        called_names.add(name)
        for impl in lambdas.get(name, []):
            add(impl[0], impl[1], parent + " (lambda)")

    jdk_callbacks = set()
    external_params = set()  # library interfaces the closure has handed objects of

    def jdk_callback(nd, parent):
        """The JDK may call `nd` (hashCode, equals...) on any object it holds: every live class."""
        if nd in jdk_callbacks:
            return
        jdk_callbacks.add(nd)
        for c in sorted(made):
            r = resolve(c, nd)
            if r:
                add(r, nd, f"JDK callback on {c}")

    # Objects that exist before the call: any class initialized before the entrypoints may have
    # instances (a vanilla registry, a codec) the call reaches through a static field.
    made.update(c for c in preinit if c in classes and not classes[c]["access"] & 0x0600)
    # Objects a mod can create through Fabric API before this call, of a class the vanilla boot
    # never instantiates: see ASSUMED_LIVE.
    made.update(ASSUMED_LIVE)
    init(root[0], "root")
    instantiate(root[0], "root")  # the entrypoint object Fabric constructs
    if cold:
        add(root[0], "<init>()V", "default adapter")
    add(root[0], root[1], "root")
    while q:
        c, nd = q.popleft()
        here = f"{c}#{nd}"
        refs = classes[c]["methods"][nd]["refs"]
        for o in refs["new"]:
            if o in classes:
                instantiate(o, here)
        for kind, o, nm, d in refs["inv"]:
            target = nm + d
            if o.startswith("[") or o not in classes:
                ext[f"{o}#{nm}{d}"] += 1
                if FLAG.match(f"{o}#{nm}"):
                    why.setdefault(f"EXT {o}#{nm}{d}", here)
                # The JDK (or a library) may call back what it is handed.
                for t in params(d):
                    if t in JDK_SAM:
                        called(JDK_SAM[t], here)
                    if t not in classes:
                        # A lambda for a library interface (Guava's Function, ...): its body may
                        # run, whatever the functional method's name.
                        for impl in lambdas_of.get(t, []):
                            add(impl[0], impl[1], here + " (lambda to library)")
                        external_params.add(t)
                    elif t in classes:
                        for nd2, m in classes[t]["methods"].items():
                            if m["access"] & 0x400:
                                called(m["name"], here)
                if callbacks:
                    for cb in CALLBACKS:
                        jdk_callback(cb, here)
                if kind in ("virtual", "interface"):
                    called(nm, here)
                continue
            inv = classes[o]["methods"].get(target, {}).get("invoker")
            if inv:
                # A mixin @Invoker: the call runs the target class's method of that name.
                for t in classes[o]["mixin"]:
                    for x in supers(t):
                        for nd2, m in classes[x]["methods"].items():
                            if m["name"] == inv:
                                touched.add(t)
                                add(x, nd2, here + " (invoker)")
            if kind == "static":
                init(o, here)
                r = resolve(o, target)
                if r:
                    add(r, target, here)
            elif kind == "special":
                r = resolve(o, target)
                if r:
                    add(r, target, here)
            else:
                sites[(o, target)].add(here)
                called(nm, here)
                dispatch(o, target, here)
        # A field access runs no code of the field's class (bar its initializer, below).
        for kind, o, nm in refs["fld"]:
            if o in classes:
                if kind in ("getstatic", "putstatic"):
                    init(o, here)
        for nm, d, impl in refs["indy"]:
            if not impl or impl[0] not in classes:
                continue
            entry = (impl[0], impl[1] + impl[2])
            iface = d[d.index(")") + 2:-1] if d[d.index(")") + 1] == "L" else None
            if entry not in lambdas[nm]:
                lambdas[nm].append(entry)
                if iface:
                    lambdas_of[iface].append(entry)
            if nm in called_names or (iface and iface in external_params):
                add(entry[0], entry[1], here + " (lambda)")

    # Open sites: a receiver the closure did not create could be any subtype, a mod's included.
    open_sites = {}
    for (o, nd), callers in sites.items():
        k = classes[o]
        final = k["access"] & 0x0010 and not (k["access"] & 0x0200)
        if final and not sub.get(o):
            continue
        open_sites[f"{o}#{nd}"] = sorted(callers)
    return reached, touched, ext, why, open_sites, made


# Independently recheck the much smaller event-only boundary. The original
# trace report remains reproducible, including its historical constructor omission.
EVENTS = {
    "AttachmentEntrypoint", "DimensionModificationImpl", "InteractionEventsRouter",
    "LifecycleEventsImpl", "ApiLookupImpl", "TranslationConventionLogWarnings",
}


def check_events(fabric_api, data_path):
    data = json.load(open(data_path, encoding="utf-8"))
    classes, origin, modules, sha = load(fabric_api, None)
    if sha != data["fabric_api"]["sha256"] or modules != data["modules"]:
        raise SystemExit("outer or nested pins differ")
    sub = defaultdict(set)
    mixins = defaultdict(list)
    for name, c in classes.items():
        for target in c["mixin"]:
            mixins[target].append(name)
        for base in [c["super"], *c["interfaces"]]:
            sub[base].add(name)
    for base in list(sub):
        todo = list(sub[base])
        while todo:
            new = sub.get(todo.pop(), set()) - sub[base]
            sub[base].update(new)
            todo.extend(new)
    found = set()
    for member in data["members"]:
        owner, name = member["owner"], member["name"]
        methods = classes[owner]["methods"]
        if origin[owner] != member["module"]:
            raise SystemExit(f"wrong module for {owner}")
        if name == "onInitialize":
            ctor = methods["<init>()V"]
            if ctor["access"] != 1 or ctor["refs"] != {
                "inv": [("special", "java/lang/Object", "<init>", "()V")],
                "new": [], "fld": [], "indy": [], "indy_bootstrap": [],
            }:
                raise SystemExit(f"unreviewed constructor of {owner}")
        elif name != "init" or methods["init()V"]["access"] != 9:
            raise SystemExit(f"unreviewed method entry {owner}")
        short = owner.rsplit("/", 1)[1]
        if short not in EVENTS:
            continue
        found.add(short)
        reached, touched, ext, why, sites, _ = closure(
            classes, origin, (owner, name + "()V"), sub, mixins, set(), callbacks=False, cold=True)
        if (owner, "<init>()V") not in reached:
            raise SystemExit(f"missed constructor {owner}")
        game = ("net/minecraft/", "com/mojang/")
        calls = {m for m in ext if m.startswith(game)}
        for c, nd in reached:
            refs = classes[c]["methods"][nd]["refs"]
            calls.update(o for o in refs["new"] if o.startswith(game))
            calls.update(f"{o}#{f}" for _, o, f in refs["fld"] if o.startswith(game))
        print(short, len(reached), "core methods")
        for m in sorted(calls):
            print("  game", m)
        for m in sorted(ext):
            if FLAG.match(m):
                print("  external", m, "from", why["EXT " + m])
        for site in sorted(sites):
            print("  virtual", site)
        allowed = {
            "net/minecraft/resources/Identifier#fromNamespaceAndPath(Ljava/lang/String;Ljava/lang/String;)Lnet/minecraft/resources/Identifier;",
            "net/minecraft/resources/Identifier#toString()Ljava/lang/String;",
        }
        if calls - allowed:
            raise SystemExit(f"unreviewed game boundary at {owner}: {calls - allowed}")
    if found != EVENTS:
        raise SystemExit(f"missing event entries: {EVENTS - found}")
    print("verified input pins, adapter shapes and event game boundary")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--fabric-api", required=True)
    ap.add_argument("--check-events", metavar="AUDIT_JSON",
                    help="check the event-only boundary from the pinned API alone")
    ap.add_argument("--server")
    ap.add_argument("--preinit", help="tools/trace_fabric_preinit_classes.py output")
    ap.add_argument("--facts", help="the shim facts file (its `# decaf-shims 1 <digest>` header is pinned)")
    ap.add_argument("--data", help="write the runtime data (crates/decaf-hotspot/data/fabric-api-audit.json)")
    ap.add_argument("--report", help="write the closures as markdown (docs/hotspot/fabric-api-audit-closures.md)")
    ap.add_argument("--out", help="write the full evidence (every path, external call and open site) as JSON")
    a = ap.parse_args()
    if a.check_events:
        if any((a.out, a.data, a.report, a.server, a.preinit, a.facts)):
            ap.error("--check-events takes only --fabric-api and the audit JSON path")
        return check_events(a.fabric_api, a.check_events)
    if not all((a.server, a.preinit, a.facts)):
        ap.error("the historical report requires --server, --preinit and --facts")
    # Pin the historical evidence, including JDK, loader, boundary and class set.
    if hashlib.sha256(open(a.preinit, "rb").read()).hexdigest() != "003a7e33075cdaac97107f8328f415a760eb7704bd218b91f5e0a6c2a9984ac0":
        raise SystemExit("unreviewed preinit trace")
    classes, origin, modules, outer_sha = load(a.fabric_api, a.server)
    if outer_sha != "74a96cedd1bf0a16a7e93912dfba4efda6f53e65954fe77b3d3b922a41b7f94f" or (
            hashlib.sha256(open(a.server, "rb").read()).hexdigest() != "a362163eec5d1612d520772bc16e5b39c09e3b234fdc045f56bf544284ee8ae6"):
        raise SystemExit("server or Fabric API differs from the historical trace")
    preinit = {l.strip() for l in open(a.preinit) if l.strip() and not l.startswith("#")}
    sub = defaultdict(set)
    mixins_on = defaultdict(list)
    for c, k in classes.items():
        parents = ([k["super"]] if k["super"] else []) + k["interfaces"]
        for p in parents:
            sub[p].add(c)
        if origin[c] != "minecraft" and k["mixin"]:
            # A Fabric API mixin's members merge into each target (see closure's `supers`), and
            # each target gains the mixin's interfaces; an interface mixin (accessor, invoker)
            # becomes an interface of its targets.
            for t in k["mixin"]:
                mixins_on[t].append(c)
                for p in k["interfaces"]:
                    sub[p].add(t)
                if k["access"] & 0x0200:
                    sub[c].add(t)
    # Transitive subtypes.
    tsub = {}

    def all_sub(c):
        if c in tsub:
            return tsub[c]
        tsub[c] = set()
        acc = set()
        for s in sub.get(c, ()):
            acc.add(s)
            acc |= all_sub(s)
        tsub[c] = acc
        return acc

    for c in list(sub):
        all_sub(c)
    facts_line = open(a.facts, encoding="utf-8").readline().strip()
    if not facts_line.startswith("# decaf-shims 1 "):
        raise SystemExit(f"{a.facts}: no '# decaf-shims 1 <digest>' header")
    facts_digest = facts_line.split()[-1]
    result = {"fabric_api_sha256": outer_sha, "modules": modules, "members": []}
    callback_union = defaultdict(set)
    data_members = []
    for owner, name in ROOTS:
        root = (owner, name + "()V")
        core = closure(classes, origin, root, tsub, mixins_on, preinit, callbacks=False)
        full = closure(classes, origin, root, tsub, mixins_on, preinit, callbacks=True)
        reached, touched, ext, why, open_sites, made = full
        core_classes = set(core[1])
        # A static field the core reads or writes: its owner's code put the object there, so a
        # mixin into the owner could change what the core receives (docs: "Static fields").
        static_owners = set()
        for c, nd in core[0]:
            for kind, o, _ in classes[c]["methods"][nd]["refs"]["fld"]:
                if kind in ("getstatic", "putstatic") and o in classes:
                    static_owners.add(o)
        # Methods only the JDK-callback tier reaches, by class (see the module docstring).
        callback = defaultdict(list)
        for c, nd in sorted(reached - core[0]):
            callback[c].append(nd)
            callback_union[c].add(nd.split("(")[0])
        flags = sorted(k[4:] for k in why if k.startswith("EXT "))
        result["members"].append({
            "owner": owner, "name": name, "desc": "()V", "module": origin.get(owner),
            "core_methods": sorted(f"{c}#{nd}" for c, nd in core[0]),
            "core_classes": sorted(core_classes),
            "static_owners": sorted(static_owners),
            "callback_methods": dict(callback),
            "external": dict(sorted(ext.items())),
            "flags": {f: why[f"EXT {f}"] for f in flags},
            "open_sites": open_sites,
            "instantiated": sorted(made - preinit),
            "paths": {k: v for k, v in why.items() if not k.startswith("EXT ")},
        })
        data_members.append({
            "owner": owner, "name": name, "desc": "()V", "module": origin.get(owner),
            "classes": sorted(core_classes | static_owners),
        })
        print(f"{owner}#{name}: core {len(core[0])} methods / {len(core_classes)} classes "
              f"(+{len(static_owners - core_classes)} static owners); "
              f"callback tier {len(reached - core[0])} methods / {len(callback)} classes; "
              f"{len(flags)} flagged, {len(open_sites)} open", file=sys.stderr)
    if a.out:
        open(a.out, "w").write(json.dumps(result, indent=1, sort_keys=True) + "\n")
    if a.data:
        data = {
            "about": "Realpack-r20 file-inert entries for Fabric API's host-shim entrypoints "
                     "(docs/hotspot/fabric-api-audit.md). Generated by tools/fabric_api_audit.py; "
                     "do not edit by hand.",
            "fabric_api": {"jar": a.fabric_api.split("/")[-1], "sha256": outer_sha},
            "facts_digest": facts_digest,
            "minecraft_server_sha256": hashlib.sha256(open(a.server, "rb").read()).hexdigest(),
            "modules": modules,
            "members": data_members,
            "callback": {c: sorted(v) for c, v in sorted(callback_union.items())},
            "mod_scan": mod_scan(classes, origin, tsub),
        }
        open(a.data, "w").write(json.dumps(data, indent=1, sort_keys=True) + "\n")
    if a.report:
        write_report(a.report, result, data_members, preinit)


def mod_scan(classes, origin, sub):
    """What no mod class may contain for the entries to apply (docs: "Mod-supplied receivers").

    - `declares`: a method of this name and descriptor. `menu/Networking#onInitialize` calls
      `ExtendedMenuType#getStreamCodec` on every `ExtendedMenuType` already in the menu
      registry; a mod's subclass could override it.
    - `constructs`: a constructor call (`<init>`) on this class. `GlobalReceiverRegistry`'s
      `handleRegistration` (networking roots) runs `registerChannel` on every tracked network
      addon. Addons exist only once one is constructed: by Fabric's packet-listener mixins
      (their targets' constructors), or by a class extending an addon (its constructor calls
      its superclass's).
    - `calls`: a call to this member (`startSession`, which tracks an addon).
    """
    addon = "net/fabricmc/fabric/impl/networking/AbstractNetworkAddon"
    addons = sorted({addon} | set(sub.get(addon, ())))
    addons = [c for c in addons if origin.get(c) != "minecraft"]
    listeners = set()
    for c, k in classes.items():
        if origin.get(c) == "minecraft" or not k["mixin"]:
            continue
        for m in k["methods"].values():
            for kind, o, nm, d in (m["refs"] or {}).get("inv", []):
                if nm == "<init>" and o in addons and o != c:
                    listeners.update(k["mixin"])
    return {
        "declares": [["getStreamCodec", "()Lnet/minecraft/network/codec/StreamCodec;"]],
        "constructs": sorted(addons) + sorted(listeners),
        "calls": [["net/fabricmc/fabric/impl/networking/GlobalReceiverRegistry", "startSession"]],
    }


def write_report(path, result, data_members, preinit):
    """The closures as markdown: per member, every core method and every flagged call."""
    out = ["<!-- Generated by tools/fabric_api_audit.py; do not edit by hand. -->",
           "# Fabric API audit: closures (realpack-r20)", "",
           "The core closure of each audited member, as `tools/fabric_api_audit.py` computes it",
           "(docs/hotspot/fabric-api-audit.md explains the rules and the verdicts). `classes` is",
           "the set the runtime checks mixins against: classes whose code the core runs, the",
           "receivers it dispatches on, and the owners of the static fields it reads.", ""]
    for m, dm in zip(result["members"], data_members):
        out += [f"## `{m['owner']}#{m['name']}{m['desc']}`", "",
                f"Module `{m['module']}`. {len(m['core_methods'])} core methods, "
                f"{len(dm['classes'])} classes checked against mixins.", "",
                "<details><summary>Core methods</summary>", ""]
        out += [f"- `{x}`" for x in m["core_methods"]]
        out += ["", "</details>", "", "Flagged external calls in the core (caller):", ""]
        core = set(m["core_methods"])
        fl = [(f, src) for f, src in m["flags"].items() if src in core or src == "root"]
        out += [f"- `{f}` ← `{src}`" for f, src in fl] or ["- none"]
        out += ["", "Open sites in the core (receivers the closure did not create):", ""]
        op = [(k, [c for c in v if c in core]) for k, v in m["open_sites"].items()]
        out += [f"- `{k}` ← `{v[0]}`" for k, v in sorted(op) if v] or ["- none"]
        out.append("")
    open(path, "w").write("\n".join(out))


if __name__ == "__main__":
    main()
