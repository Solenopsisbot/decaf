#!/usr/bin/env python3
"""Markdown tables for scale.md's "Real pack" section, from hotspot_realpack_bench.py's
verdicts.json, greedy.json and measure.json (and the manifest).

    hotspot_realpack_report.py RUN_DIR [MANIFEST]
"""
import collections
import json
import re
import statistics
import sys
from pathlib import Path


def norm(stop):
    """(group, key) for a first stop, grouped like parity.md's "by cause" table."""
    s = stop or ""
    if "no fabric entrypoint" in s:
        return "no entrypoint (library or Mixin-only)", "no entrypoint"
    if "no Fabric mod for this side" in s:
        return "client-only mod on a dedicated server", "no Fabric mod for this side"
    if "outside the selected mod set" in s:
        return "Fabric API nested modules", "entrypoint class outside the selected mod set"
    if "equal-version copies" in s:
        return "resolver refusal", "equal-version copies of a bundled library (byte tie-break)"
    if "Fabric's mod resolver would decide dependencies" in s:
        return "resolver refusal", "dependencies of a Fabric API module (cannot prove dependency)"
    if re.search(r" requires \S+", s) and "mixin" not in s.lower():
        return "missing dependency (resolve)", "requires " + re.sub(r"^\S+ requires ", "", s)[:60]
    if "control character" in s:
        return "fabric.mod.json parse (strict JSON)", "control character in fabric.mod.json"
    if "linked class table cannot hold more than 256 jars" in s:
        return "pack limits", "linked class table cannot hold more than 256 jars"
    if "missing fabric.mod.json" in s:
        return "metadata", "jar without fabric.mod.json"
    if "NoClassDefFoundError: Could not initialize class" in s:
        return "cascade from a library whose class init failed", "NoClassDefFoundError: Could not initialize class " + \
            re.search(r"Could not initialize class (\S+)", s).group(1)
    if "BootstrapMethodError" in s:
        m = re.search(r"caused by (\S+?): (\S+)", s)
        return "BootstrapMethodError (invokedynamic)", "BootstrapMethodError <- " + (f"{m.group(1)}: {m.group(2)[:70]}" if m else "?")
    if "ServiceConfigurationError" in s:
        return "Mixin config selection refused", "ServiceConfigurationError in a platform service"
    m = re.search(r"counted host call (\S+)", s)
    callee = m.group(1) if m else None
    if callee is None:
        m = re.match(r"^(?:\w+ )?(?:[\w.$]+: )?([\w/$]+#[\w<>$]+)", s)
        callee = m.group(1) if m else None
    if callee:
        owner, _, member = callee.partition("#")
        member = re.split(r"[(L]", member, maxsplit=1)[0] if "(" in callee else re.sub(r"L[\w/$]+;.*$", "", member)
        key = f"{owner}#{member}"
        select = "mixin config selection" in s
        if re.search(r"java/io/|java/nio/file|java/nio/channels|FileChannel", owner + s[:200]):
            g = "file I/O"
        elif owner.startswith("net/fabricmc/loader"):
            g = "Fabric Loader API (ModContainer, ModMetadata, FabricLoader)"
        elif owner.startswith(("net/minecraft", "com/mojang")):
            g = "game member (counted answer used)"
        elif owner.startswith("org/spongepowered"):
            g = "Mixin API (IMixinTransformer, MixinService)"
        elif owner.startswith(("java/", "javax/", "jdk/")):
            g = "JDK member"
        else:
            g = "mod or library member"
        if select:
            g = "Mixin config selection refused: " + g
        return g, key
    if "mixin config selection" in s:
        return "Mixin config selection refused", s[:100]
    if "Mixin transformation" in s:
        return "Mixin weave failed", "Mixin transformation failed"
    return "other", s[:100]


def pct(a, b):
    return f"{a} → {b} ({(b - a) / a * 100:+.0f}%)" if a else str(b)


def main():
    run = Path(sys.argv[1])
    manifest = json.loads(Path(sys.argv[2] if len(sys.argv) > 2 else
                               "crates/decaf-hotspot/scripts/realpack.manifest.json").read_text())
    out = []
    p = out.append
    verdicts = json.loads((run / "verdicts.json").read_text())
    greedy = json.loads((run / "greedy.json").read_text())
    # --- manifest ---
    mods = manifest["mods"]
    chosen = [m for m in mods if m["download_rank"] is not None]
    p(f"manifest: {len(mods)} mods, {sum(m['size'] for m in mods) / 2**20:.0f} MiB, "
      f"{len(chosen)} chosen by downloads, {len(mods) - len(chosen)} pulled in as dependencies, "
      f"{manifest['skipped_client_only_in_ranking']} client-only skipped in ranking\n")
    # --- verdicts ---
    def bucket(slug, x):
        stop = x["first_stop"] or ""
        if x["verdict"] == "refused":
            g, _ = norm(stop)
            if g.startswith("no entrypoint"):
                return "no entrypoint (library or Mixin-only)"
            if g.startswith("client-only"):
                return "client-only (skipped on a server)"
        return {"ran-clean": "clean", "ran-partial": "partial", "ran-hollow": "hollow", "refused": "refused",
                "no-entrypoint": "no entrypoint (library or Mixin-only)",
                "no-entrypoint-hollow": "no entrypoint (library or Mixin-only)"}[x["verdict"]]

    order = ["clean", "hollow", "partial", "refused", "no entrypoint (library or Mixin-only)",
             "client-only (skipped on a server)"]
    hb = collections.Counter(bucket(k, x) for k, x in verdicts.items())
    p("| Verdict (mod plus its dependencies, alone) | HotSpot | Interpreter |\n|---|---:|---:|")
    def ibucket(x):
        i = x.get("interpreter")
        if not i:
            return None
        v = i["verdict"]
        hv = bucket("", x)
        if hv.startswith("client-only"):
            return "client-only (skipped on a server)"
        return {"ran-clean": "clean", "ran-partial": "partial", "ran-hollow": "hollow", "refused": "refused",
                "no-entrypoint": "no entrypoint (library or Mixin-only)"}[v]
    ib = collections.Counter(ibucket(x) for x in verdicts.values())
    for o in order:
        p(f"| {o} | {hb[o]} | {ib[o]} |")
    p(f"| **total** | {sum(hb.values())} | {sum(ib.values())} |\n")
    pair = collections.Counter((bucket(k, x), ibucket(x)) for k, x in verdicts.items())
    p("pairs (HotSpot, interpreter): " + "; ".join(f"{a}/{b} {n}" for (a, b), n in pair.most_common()) + "\n")
    # --- greedy pack ---
    kept, dropped = greedy["kept"], greedy["dropped"]
    p(f"bootable pack: {len(kept)} of {len(mods)} mods; dropped {len(dropped)}")
    dc = collections.Counter(norm(d.get("stop") or d["why"])[0] if d.get("stop") else d["why"] for d in dropped.values())
    p("dropped by cause: " + "; ".join(f"{k}: {n}" for k, n in dc.most_common()) + "\n")
    p("| dropped mod | first stop |\n|---|---|")
    for k, d in dropped.items():
        p(f"| {k} | {(d.get('stop') or d['why'])[:150].replace('|', '/')} |")
    p("")
    # --- causes across the pack ---
    keyed = collections.defaultdict(list)
    for k, x in verdicts.items():
        if x["first_stop"] and bucket(k, x) in ("partial", "hollow", "refused"):
            g, key = norm(x["first_stop"])
            keyed[(g, key)].append(k)
    groups = collections.defaultdict(set)
    for (g, key), mods_ in keyed.items():
        groups[g].update(mods_)
    p("| Cause group | mods |\n|---|---:|")
    for g, s in sorted(groups.items(), key=lambda kv: -len(kv[1])):
        p(f"| {g} | {len(s)} |")
    p("\n| Top first stops | group | mods | examples |\n|---|---|---:|---|")
    for (g, key), s in sorted(keyed.items(), key=lambda kv: -len(kv[1]))[:25]:
        p(f"| `{key[:110]}` | {g} | {len(s)} | {', '.join(s[:4])} |")
    p("")
    # --- measurements ---
    mp = run / "measure.json"
    if mp.exists():
        m = json.loads(mp.read_text())
        p("| N | mode | total ms | seed / open / entry ms | RSS entry MiB | GC-RSS MiB | peak MiB | live heap MiB | metaspace | malloc MiB | census ep/fail/cnt/ref/reg | verdict |")
        p("|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---|---|")
        for n in m["sizes"]:
            for mode in ("pure_cold", "cold", "warm"):
                r = m["median"][str(n)][mode]
                v = lambda k: r[k]
                p(f"| {n} | {mode} | {v('total_ms'):,.0f} | {v('resolve_ms'):,.0f} / {v('open_ms'):,.0f} / {v('entry_ms'):,.0f} | "
                  f"{v('rss_after_entry_mib'):.1f} | {v('rss_after_gc_mib'):.1f} | {v('peak_rss_mib'):.1f} | "
                  f"{v('heap_after_gc_mib'):.1f} | {v('metaspace_mib'):.1f} | {v('malloc_mib'):.1f} | "
                  f"{v('entrypoints'):.0f}/{v('failed'):.0f}/{v('counted'):.0f}/{v('refusals'):.0f}/{v('registrations'):.0f} | {', '.join(json.loads(x) for x in r['verdict'])} |")
        p("\nresolve-only:\n\n| N | resolve ms | RSS MiB | peak MiB | malloc MiB | dormant / revived / reparsed |\n|---:|---:|---:|---:|---:|---|")
        for n in m["sizes"]:
            r = m["median"][str(n)]["resolve"]
            p(f"| {n} | {r['resolve_ms']:,.0f} | {r['rss_mib']:.1f} | {r['hwm_mib']:.1f} | {r['malloc_mib']:.1f} | "
              f"{r['dormant']} / {r['revived']} / {r['reparsed']} |")
        # slope between smallest and largest
        a, b = m["sizes"][0], m["sizes"][-1]
        for mode in ("cold", "warm"):
            ra, rb = m["median"][str(a)][mode], m["median"][str(b)][mode]
            p(f"\nslope {mode} {a}→{b}: GC-RSS {(rb['rss_after_gc_mib'] - ra['rss_after_gc_mib']) / (b - a):.3f} MiB/mod, "
              f"RSS entry {(rb['rss_after_entry_mib'] - ra['rss_after_entry_mib']) / (b - a):.3f} MiB/mod, "
              f"total {(rb['total_ms'] - ra['total_ms']) / (b - a):.1f} ms/mod")
        for label, d in (m.get("interpreter") or {}).items():
            runs = d["runs"]
            med = lambda k: statistics.median(r[k] for r in runs)
            p(f"\ninterpreter {label} ({d['n']} jars): linked {runs[0]['linked']} refused {runs[0]['refused']} "
              f"booted {runs[0]['booted']} ran {runs[0]['ran']} failed {runs[0]['failed']} counted {runs[0]['counted']}; "
              f"final RSS {med('final_rss_mib'):.0f} MiB, peak {med('peak_rss_mib'):.0f} MiB, total {med('total_ms'):,.0f} ms")
    print("\n".join(out))


if __name__ == "__main__":
    main()
