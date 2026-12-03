#!/usr/bin/env python3
"""Tables for docs/spikes/decaf-on-hotspot.md from scratch/results/measure/all.jsonl.

Medians of 3 runs unless a line says otherwise. RSS in MiB (KiB / 1024).

Usage: summarize.py RESULTS_DIR
"""
import glob, json, re, statistics, sys
from collections import defaultdict

R = sys.argv[1]
rows = []
for path in [f"{R}/all.jsonl"] + sorted(glob.glob(f"{R}/../measure2/all.jsonl")):
    for l in open(path):
        if not l.strip():
            continue
        r = json.loads(l)
        # HotSpot may print a verification note to stdout ahead of the report: the report is
        # the last line.
        if r.get("status") == "unparsable" and r.get("raw", "").strip():
            try:
                d = json.loads(r["raw"].strip().splitlines()[-1])
                d.update(label=r["label"], config=r["config"], run=r["run"])
                if d.get("cmd") == "copies":
                    d["label"] = "copies_n%d" % d["n"]
                r = d
            except Exception:
                pass
        rows.append(r)
by = defaultdict(list)
for r in rows:
    by[(r["label"], r["config"])].append(r)

med = lambda xs: statistics.median(xs) if xs else float("nan")
mib = lambda k: k / 1024
ok = lambda rs: [r for r in rs if r.get("status") == "ok"]

configs = ["default", "noCDS", "tuned", "tuned_xss", "tuned_codecache", "tuned_metaspace", "tuned_c1",
           "tuned_all", "tuned_aot", "tuned_hostonly"]

print("## bare JVM (create via JNI; RSS after create)")
print("| config | create ms | RSS MiB | runs ok |")
for c in configs:
    rs = ok(by.get(("bare", c), []))
    if rs:
        print(f"| {c} | {med([r['jvm_create_ms'] for r in rs]):.1f} | {mib(med([r['rss_after_create_kib'] for r in rs])):.1f} | {len(rs)} |")

print("\n## per jar: verdict, counted, regs; times ms; RSS MiB (process; VM delta; jar delta; peak)")
print("| jar | config | verdict | unknown | refusals | regs | seed | jvm create | load+entry | total | RSS before VM | +VM | +jar | peak |")
for j in ["runes", "collective", "naturescompass", "carryon"]:
    for c in configs:
        rs = ok(by.get((j, c), []))
        if not rs:
            continue
        t = lambda k: med([r["timing"][k] for r in rs])
        m = lambda k: med([r["rss_kib"][k] for r in rs])
        v = sorted({r["verdict"] for r in rs})
        print(f"| {j} | {c} | {'/'.join(v)} | {med([r['unknown_host_call_count'] for r in rs]):.0f} | "
              f"{med([len(r['bridge_refusals']) for r in rs]):.0f} | {med([len(r['registrations']) for r in rs]):.0f} | "
              f"{t('seed_ms'):.1f} | {t('jvm_create_ms'):.1f} | {t('load_and_entry_ms'):.1f} | {t('total_ms'):.1f} | "
              f"{mib(m('before_vm')):.1f} | {mib(m('after_vm') - m('before_vm')):.1f} | "
              f"{mib(m('after_entry') - m('after_vm')):.1f} | {mib(m('hwm_end')):.1f} |")

print("\n## N copies of the 40-jar Fabric corpus (each copy its own loader; every class loaded + linked)")
print("| config | N | create ms | load+link ms | classes | failed | class MiB | RSS after MiB | metaspace MiB | heap after GC MiB |")
slope = {}
for c in ["default", "tuned", "tuned_c1"]:
    pts = []
    for n in [0, 10, 50, 200]:
        rs = ok(by.get((f"copies_n{n}", c), []))
        if not rs:
            continue
        g = lambda k: med([r[k] for r in rs])
        pts.append((n, g("rss_after_kib"), g("load_link_ms"), g("metaspace_used_bytes"), g("classes_loaded")))
        print(f"| {c} | {n} | {g('jvm_create_ms'):.1f} | {g('load_link_ms'):.1f} | {g('classes_loaded'):.0f} | "
              f"{g('classes_failed'):.0f} | {g('class_bytes') / 2**20:.1f} | {mib(g('rss_after_kib')):.1f} | "
              f"{g('metaspace_used_bytes') / 2**20:.1f} | {g('heap_used_after_gc_bytes') / 2**20:.1f} |")
    if len(pts) >= 2:
        # Least squares over N: MiB and ms per mod copy.
        xs = [p[0] for p in pts]
        def fit(ys):
            mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
            b = sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / sum((x - mx) ** 2 for x in xs)
            return b, my - b * mx
        slope[c] = {"rss_mib_per_mod": fit([mib(p[1]) for p in pts])[0],
                    "load_ms_per_mod": fit([p[2] for p in pts])[0],
                    "metaspace_mib_per_mod": fit([p[3] / 2**20 for p in pts])[0],
                    "classes_per_mod": fit([p[4] for p in pts])[0],
                    "rss_mib_intercept": fit([mib(p[1]) for p in pts])[1]}
print("\nslope (least squares over N = 0, 10, 50, 200):")
for c, s in slope.items():
    print(f"  {c}: " + ", ".join(f"{k} {v:.3f}" for k, v in s.items()))

print("\n## tick: Collective lambda$onInitialize$4 -> CollectiveEvents.onWorldTick")
for lab, c in [("tick", "default"), ("tick", "tuned"), ("tick", "tuned_c1"), ("tick_hostonly", "tuned")]:
    rs = [r for r in ok(by.get((lab, c), [])) if "tick_bench" in r and "error" not in r["tick_bench"]]
    if not rs:
        errs = [r.get("tick_bench") for r in by.get((lab, c), [])]
        print(f"  {lab}/{c}: no data {errs[:1]}")
        continue
    tb = lambda k: med([r["tick_bench"][k] for r in rs])
    print(f"  {lab}/{c}: warm median {tb('warm_ns_per_call_median'):.1f} ns/call, cold {tb('cold_ms_per_1000'):.2f} ms/1000, "
          f"from Rust {tb('fired_from_rust_ns_per_call_median'):.1f} ns, host calls/call {tb('host_calls_per_listener_call')}, "
          f"unknown during bench {tb('unknown_calls_during_bench'):.0f}, shim static call {tb('shim_static_call_2_strings_ns'):.1f} ns, "
          f"peak RSS {mib(med([r['rss_kib']['hwm_end'] for r in rs])):.1f} MiB")
    cr = [r["crossings"] for r in rs if "crossings" in r and "error" not in r["crossings"]]
    if cr:
        print("    crossings: " + ", ".join(f"{k} {med([x[k] for x in cr]):.2f}" for k in cr[0]))

print("\n## GC on a tick loop (3000 ticks x 20 listener calls + 2 MiB garbage, 1/64 retained in a 200k ring; -Xmx512m, COH)")
pause_re = re.compile(r"Pause.*?([0-9.]+)ms\s*$")
sp_re = re.compile(r"Total: (\d+) ns")
for g in ["serial", "g1", "zgc"]:
    rs = [r for r in ok(by.get(("gc", g), [])) if "tick_loop" in r.get("tick_bench", {})]
    pauses, sps = [], []
    for f in sorted(glob.glob(f"{R}/../measure2/gc/{g}.*.log")):
        for line in open(f):
            if "[gc" in line and "safepoint" not in line:
                m = pause_re.search(line)
                if m:
                    pauses.append(float(m.group(1)))
            m = sp_re.search(line)
            if m and "[safepoint" in line:
                sps.append(int(m.group(1)) / 1e6)
    tl = [r["tick_bench"]["tick_loop"] for r in rs]
    def q(xs, p):
        xs = sorted(xs)
        return xs[min(len(xs) - 1, int(p * len(xs)))] if xs else float("nan")
    if tl:
        keys = [k for k in tl[0] if k.startswith("tick_ms")]
        print(f"  {g}: runs {len(rs)}; " + ", ".join(f"{k} {med([t[k] for t in tl]):.3f}" for k in keys))
    print(f"    GC pauses (3 runs): n {len(pauses)}, p50 {q(pauses, .5):.3f} ms, p99 {q(pauses, .99):.3f} ms, max {max(pauses or [float('nan')]):.3f} ms;"
          f" safepoints n {len(sps)}, p99 {q(sps, .99):.3f} ms, max {max(sps or [float('nan')]):.3f} ms")
