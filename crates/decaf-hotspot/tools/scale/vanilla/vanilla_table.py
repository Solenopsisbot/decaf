#!/usr/bin/env python3
"""Markdown tables from vanilla_bench.py's result JSON (medians of the recorded repetitions, with min-max)."""
import json, statistics as st, sys

d = json.load(open(sys.argv[1]))
rng = lambda xs, f="{:.0f}": f"{f.format(st.median(xs))} ({f.format(min(xs))}–{f.format(max(xs))})"
packs = [("0", "0 (Fabric API + probe only)"), ("10", "10"), ("23", "23"), ("50a", "32 (50 minus refused)"),
         ("200a", "84 (200 minus refused)")]
for prof in ("lowmem", "default"):
    print(f"\n#### Real Fabric, `{prof}` JVM flags\n")
    print("| Pack (requested → loaded) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Server's own Done s |")
    print("|---|---:|---:|---:|---:|---:|---:|---:|")
    for k, label in packs:
        rows = [r for r in d["cells"].get(f"{k}/{prof}", []) if r["init"] and r["done"]]
        if not rows:
            print(f"| {label} | – | not run | | | | | |"); continue
        print(f"| {label} | {rows[0]['mods_loaded']} | {rng([r['init']['ms'] for r in rows])} | "
              f"{rng([r['init']['rss_mib'] for r in rows], '{:.1f}')} | {rng([r['done']['ms'] for r in rows])} | "
              f"{rng([r['done']['rss_mib'] for r in rows], '{:.1f}')} | {rng([r['done']['hwm_mib'] for r in rows], '{:.1f}')} | "
              f"{st.median([r['done']['server_s'] for r in rows]):.2f} |")
print("\n#### Decaf-on-HotSpot, `lowmem`, same machine\n")
print("| Pack | Cache | Total ms | Resolve ms | Entrypoints ms | RSS after entrypoints MiB | Peak RSS MiB |")
print("|---|---|---:|---:|---:|---:|---:|")
names = {"10": "10", "23": "23", "50a": "32 (accepted by Fabric)", "200a": "84 (accepted by Fabric)",
         "50": "50 (full, Fabric refuses)", "200": "200 (full, Fabric refuses)"}
for k, label in names.items():
    for c in ("cold", "warm"):
        rows = [r for r in d["decaf"].get(f"{k}/{c}", []) if r.get("total_ms")]
        if rows:
            print(f"| {label} | {c} | {rng([r['total_ms'] for r in rows])} | {rng([r['resolve_ms'] for r in rows])} | "
                  f"{rng([r['entry_ms'] for r in rows])} | {rng([r['rss_after_entry_mib'] for r in rows], '{:.1f}')} | "
                  f"{rng([r['hwm_mib'] for r in rows], '{:.1f}')} |")
print("\nload averages (1/5/15 min) sampled after each repetition:", [[round(x, 1) for x in l] for l in d["load"]])
