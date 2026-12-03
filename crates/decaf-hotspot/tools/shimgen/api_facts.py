#!/usr/bin/env python3
"""Turn API censuses into the shim generator's facts file.

Inputs: one or more census JSONs (api_census.py), a list of API jars to read class
*metadata* from (names, access flags, supertypes, member descriptors; never code), and
a list of real library jars whose classes are NOT shimmed (they load as real jars).

Output lines (space separated, `-` for empty):
  C <flags> <class> <super> <iface,iface|-> <known|unknown>
  M <flags> <owner> <name> <desc> <known|unknown>
  F <flags> <owner> <name> <desc> <known|unknown>
  E <enum> <constant> <ordinal>

A referenced member is emitted on the owner the mod names, with the access flags of the
declaration found by walking that owner's supertypes. Missing classes/members are
`unknown`: the generator still emits them (so linking succeeds) and every call to them
reaches the host, which answers or counts exactly as it does for Decaf's interpreter.

Usage: api_facts.py OUT --census a.json [b.json] --api x.jar [y.jar] --libs l.jar [m.jar]
"""
import io, json, struct, sys, zipfile

JDK = ("java/", "javax/", "jdk/", "sun/", "com/sun/")
# Only the game's and the loaders' namespaces are shimmed. Another mod's API (JEI, REI,
# Cloth Config...) stays absent, as it is when that mod isn't installed: a mod probing for
# it gets NoClassDefFoundError, as on a real loader without that dependency.
SHIM_PREFIXES = ("net/minecraft/", "com/mojang/", "net/fabricmc/", "net/neoforged/")
ACC_STATIC, ACC_INTERFACE, ACC_ENUM = 0x0008, 0x0200, 0x4000


def parse_class(data):
    """(name, flags, super, ifaces, methods[(flags,name,desc)], fields[(flags,name,desc)])"""
    count = struct.unpack_from(">H", data, 8)[0]
    pool = [None] * count
    i, off = 1, 10
    while i < count:
        tag = data[off]
        if tag == 1:
            n = struct.unpack_from(">H", data, off + 1)[0]
            pool[i] = data[off + 3: off + 3 + n].decode("utf-8", "replace"); off += 3 + n
        elif tag == 7:
            pool[i] = ("class", struct.unpack_from(">H", data, off + 1)[0]); off += 3
        elif tag in (3, 4, 9, 10, 11, 12, 17, 18):
            off += 5
        elif tag in (5, 6):
            off += 9; i += 1
        elif tag in (8, 16, 19, 20):
            off += 3
        elif tag == 15:
            off += 4
        else:
            raise ValueError(tag)
        i += 1
    cname = lambda k: pool[pool[k][1]] if k else None
    flags, this, sup, nif = struct.unpack_from(">HHHH", data, off)
    off += 8
    ifaces = [cname(struct.unpack_from(">H", data, off + 2 * k)[0]) for k in range(nif)]
    off += 2 * nif

    def members(off):
        n = struct.unpack_from(">H", data, off)[0]; off += 2
        out = []
        for _ in range(n):
            f, ni, di, na = struct.unpack_from(">HHHH", data, off); off += 8
            for _ in range(na):
                off += 6 + struct.unpack_from(">I", data, off + 2)[0]
            out.append((f, pool[ni], pool[di]))
        return out, off

    fields, off = members(off)
    methods, off = members(off)
    return cname(this), flags, cname(sup), ifaces, methods, fields


def jar_classes(blob, out, depth=0):
    with zipfile.ZipFile(io.BytesIO(blob)) as z:
        for n in z.namelist():
            if n.endswith(".class") and not n.startswith("META-INF/versions/") and "module-info" not in n:
                try:
                    c = parse_class(z.read(n))
                    out.setdefault(c[0], c)
                except Exception:
                    pass
            elif n.endswith(".jar") and depth < 3:
                jar_classes(z.read(n), out, depth + 1)


def main():
    a = sys.argv[1:]
    out_path = a[0]
    groups, cur = {"--census": [], "--api": [], "--libs": []}, None
    for x in a[1:]:
        if x in groups:
            cur = x
        else:
            groups[cur].append(x)
    api, libs = {}, {}
    for j in groups["--api"]:
        jar_classes(open(j, "rb").read(), api)
    for j in groups["--libs"]:
        jar_classes(open(j, "rb").read(), libs)
    refs, iface_hint = {}, set()
    for c in groups["--census"]:
        d = json.load(open(c))
        for n, v in d["external_classes"].items():
            r = refs.setdefault(n, {"methods": set(), "fields": set()})
            r["methods"].update(v["methods"]); r["fields"].update(v["fields"])
            if v.get("iface"):
                iface_hint.add(n)
        for n in d["extended_by_jar"]:
            refs.setdefault(n, {"methods": set(), "fields": set()})
    shim = lambda n: n and n.startswith(SHIM_PREFIXES) and n not in libs
    # Every shim member's declared type (a return or field type) must exist as a shim too:
    # the bridge allocates host values as that class (FeatureFlags.VANILLA_SET is a
    # FeatureFlagSet even though no mod names FeatureFlagSet).
    declared = set()
    for r in refs.values():
        for m in r["methods"]:
            ret = m[m.index(")") + 1:]
            if ret.startswith("L"):
                declared.add(ret[1:-1])
        for f in r["fields"]:
            d = f.split(":", 1)[1]
            if d.startswith("L"):
                declared.add(d[1:-1])
    # The loader hands these to a NeoForge mod's constructor (Driver.neoforge); a mod may
    # name them only in its own constructor's descriptor, which the census does not list.
    declared |= {"net/neoforged/api/distmarker/Dist", "net/neoforged/bus/api/IEventBus",
                 "net/neoforged/fml/ModContainer"}
    # Closure over supertypes, so every shim's parent exists as a shim too.
    todo, classes = [n for n in list(refs) + sorted(declared) if shim(n)], set()
    while todo:
        n = todo.pop()
        if n in classes:
            continue
        classes.add(n)
        if n in api:
            _, _, sup, ifs, _, _ = api[n]
            todo += [p for p in [sup] + ifs if shim(p)]

    def find(owner, name, desc, kind):
        seen, stack = set(), [owner]
        while stack:
            c = stack.pop(0)
            if c in seen or c not in api:
                continue
            seen.add(c)
            _, _, sup, ifs, ms, fs = api[c]
            for f, n, d in (ms if kind == "M" else fs):
                if n == name and d == desc:
                    return f
            stack += [p for p in [sup] + ifs if p]
        return None

    # A shim must answer equals/hashCode/toString wherever the real class overrides them:
    # mods key real HashMaps with game objects, and Object's identity versions would be a
    # silent wrong answer. The host answers these (or counts them).
    OBJECT_ROOTS = {"java/lang/Object", "java/lang/Record", "java/lang/Enum"}
    for n in classes:
        if n not in api or api[n][1] & ACC_INTERFACE:
            continue
        c = n
        while c in api and c not in OBJECT_ROOTS:
            _, _, sup, _, ms, _ = api[c]
            for f, mn, md in ms:
                if (mn, md) in (("equals", "(Ljava/lang/Object;)Z"), ("hashCode", "()I"), ("toString", "()Ljava/lang/String;")) and not f & ACC_STATIC:
                    refs.setdefault(n, {"methods": set(), "fields": set()})["methods"].add(mn + md)
            c = sup
    # A shim interface carries its real abstract methods: a mod's lambda or class implements
    # them without ever calling them (Fabric's event invoker does), so the census never
    # lists them, and the loader shim must be able to call the listener through them.
    for n in classes:
        if n in api and api[n][1] & ACC_INTERFACE:
            for f, mn, md in api[n][4]:
                if f & 0x0400 and not f & ACC_STATIC:
                    refs.setdefault(n, {"methods": set(), "fields": set()})["methods"].add(mn + md)
    lines, stats = [], {"classes": 0, "unknown_classes": 0, "members": 0, "unknown_members": 0}
    for n in sorted(classes):
        stats["classes"] += 1
        if n in api:
            _, flags, sup, ifs, _, fs = api[n]
            lines.append(f"C {flags:#06x} {n} {sup or '-'} {','.join(ifs) or '-'} known")
            if flags & ACC_ENUM:
                k = 0
                for f, fn, fd in fs:
                    if f & ACC_ENUM:
                        lines.append(f"E {n} {fn} {k}"); k += 1
        else:
            stats["unknown_classes"] += 1
            flags = 0x0601 if n in iface_hint else 0x0001
            lines.append(f"C {flags:#06x} {n} java/lang/Object - unknown")
        r = refs.get(n, {"methods": (), "fields": ()})
        for kind, items in (("M", r["methods"]), ("F", r["fields"])):
            for m in sorted(items):
                if kind == "M":
                    name, desc = m.split("(", 1)[0], "(" + m.split("(", 1)[1]
                else:
                    name, desc = m.split(":", 1)
                f = find(n, name, desc, kind)
                stats["members"] += 1
                if f is None:
                    stats["unknown_members"] += 1
                    lines.append(f"{kind} {0x0001:#06x} {n} {name} {desc} unknown")
                else:
                    lines.append(f"{kind} {f:#06x} {n} {name} {desc} known")
    open(out_path, "w").write("\n".join(lines) + "\n")
    print(json.dumps(stats))


if __name__ == "__main__":
    main()
