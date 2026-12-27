#!/usr/bin/env python3
"""List the external (non-JDK, not-in-jar) API members a mod jar references.

Reads every .class in the jar (and nested META-INF/jars/*.jar), walks the constant
pool, and prints JSON: {classes: {name: {super?, methods: [...], fields: [...]}}}
for every referenced class that the jar set does not itself define and that is not
part of the JDK (java/, javax/, jdk/, sun/). Superclass/interface edges of the jar's
own classes are included, since a shim must exist for them too.

Usage: api_census.py out.json jar [jar...]
"""
import io, json, re, struct, sys, zipfile

JDK = ("java/", "javax/", "jdk/", "sun/", "com/sun/")
# `Lpkg/Name;` or `Lpkg/Name<` inside a descriptor or generic signature.
DESCRIBED = re.compile(r"L([A-Za-z_$][A-Za-z0-9_$]*(?:/[A-Za-z0-9_$]+)+)[;<]")


def cp_entries(data):
    """Parse a classfile's constant pool; return (pool, offset after pool)."""
    count = struct.unpack_from(">H", data, 8)[0]
    pool = [None] * count
    i, off = 1, 10
    while i < count:
        tag = data[off]
        if tag == 1:
            n = struct.unpack_from(">H", data, off + 1)[0]
            pool[i] = ("utf8", data[off + 3: off + 3 + n].decode("utf-8", "replace"))
            off += 3 + n
        elif tag in (3, 4):
            off += 5
        elif tag in (5, 6):
            off += 9; i += 1
        elif tag == 7:
            pool[i] = ("class", struct.unpack_from(">H", data, off + 1)[0]); off += 3
        elif tag == 8:
            off += 3
        elif tag in (9, 10, 11):
            c, nt = struct.unpack_from(">HH", data, off + 1)
            pool[i] = ({9: "field", 10: "method", 11: "imethod"}[tag], c, nt); off += 5
        elif tag == 12:
            pool[i] = ("nat",) + struct.unpack_from(">HH", data, off + 1); off += 5
        elif tag == 15:
            off += 4
        elif tag == 16:
            off += 3
        elif tag in (17, 18):
            off += 5
        elif tag in (19, 20):
            off += 3
        else:
            raise ValueError(f"bad tag {tag}")
        i += 1
    return pool, off


def utf(pool, i):
    return pool[i][1]


def walk(jar_bytes, out_classes):
    with zipfile.ZipFile(io.BytesIO(jar_bytes)) as z:
        for name in z.namelist():
            if name.endswith(".class") and not name.startswith("META-INF/versions/"):
                out_classes.append(z.read(name))
            elif name.startswith("META-INF/jars/") and name.endswith(".jar"):
                walk(z.read(name), out_classes)


def main():
    out, jars = sys.argv[1], sys.argv[2:]
    blobs = []
    for j in jars:
        walk(open(j, "rb").read(), blobs)
    defined, refs, supers, ifaces = set(), {}, {}, set()
    for data in blobs:
        pool, off = cp_entries(data)
        this, sup = struct.unpack_from(">HH", data, off + 2)
        me = utf(pool, pool[this][1])
        defined.add(me)
        n_if = struct.unpack_from(">H", data, off + 6)[0]
        parents = [utf(pool, pool[sup][1])] if sup else []
        parents += [utf(pool, pool[struct.unpack_from(">H", data, off + 8 + 2 * k)[0]][1]) for k in range(n_if)]
        supers[me] = parents
        for e in pool:
            if not e:
                continue
            if e[0] == "utf8":
                # A type named only in a descriptor or signature (a listener's event
                # parameter, `commonSetup(FMLCommonSetupEvent)`) must still load: list it.
                for n in DESCRIBED.findall(e[1]):
                    refs.setdefault(n, {"methods": set(), "fields": set()})
            elif e[0] == "class":
                n = utf(pool, e[1])
                while n.startswith("["):
                    n = n[1:]
                if n.startswith("L") and n.endswith(";"):
                    n = n[1:-1]
                if len(n) > 1:
                    refs.setdefault(n, {"methods": set(), "fields": set()})
            elif e[0] in ("field", "method", "imethod"):
                owner = utf(pool, pool[e[1]][1])
                while owner.startswith("["):
                    owner = owner[1:]
                if owner.startswith("L"):
                    owner = owner[1:-1]
                nat = pool[e[2]]
                member = utf(pool, nat[1]) + (":" if e[0] == "field" else "") + utf(pool, nat[2])
                r = refs.setdefault(owner, {"methods": set(), "fields": set()})
                (r["fields"] if e[0] == "field" else r["methods"]).add(member)
                if e[0] == "imethod":
                    ifaces.add(owner)
    ext = {}
    for n, r in sorted(refs.items()):
        if n in defined or n.startswith(JDK) or len(n) < 2:
            continue
        ext[n] = {"methods": sorted(r["methods"]), "fields": sorted(r["fields"]), "iface": n in ifaces}
    # Superclass edges from the jar's own classes into external API.
    extended = sorted({p for c, ps in supers.items() for p in ps if p not in defined and not p.startswith(JDK)})
    json.dump({"jar_classes": len(defined), "external_classes": ext, "extended_by_jar": extended,
               "member_count": sum(len(v["methods"]) + len(v["fields"]) for v in ext.values())},
              open(out, "w"), indent=1)
    print(f"{jars[0]}: {len(defined)} classes; {len(ext)} external API classes, "
          f"{sum(len(v['methods']) + len(v['fields']) for v in ext.values())} members, {len(extended)} extended")


if __name__ == "__main__":
    main()
