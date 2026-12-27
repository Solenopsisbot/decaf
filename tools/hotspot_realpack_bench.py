#!/usr/bin/env python3
"""Real-pack measurements for Decaf-on-HotSpot (docs/hotspot/scale.md, "Real pack").

The pack is the ~200 distinct Modrinth Fabric mods in
crates/decaf-hotspot/scripts/realpack.manifest.json (fetched and hash-checked by
realpack.py), not the corpus-plus-relocated-replicas pack hotspot_pack_bench.py builds.
It reuses that harness's launcher, row extraction and medians, so every number means the
same thing as in the synthetic tables: dedicated-server side, `unshare -rn`, `lowmem`,
`DECAF_SCALE_GC=1`, no archive.

Phases (``--phase``, comma separated; each writes its own JSON next to ``--out``):

  verdicts   One launch per mod: the mod plus its required-dependency closure, and one of the
             closure alone. The mod's verdict is the difference (entrypoints, failures,
             counted calls, refusals), because Fabric API's own entrypoints fail in every
             launch that holds it. Also the interpreter's verdict for the same pairs
             (``pack-memory-slope shared``). Records each mod's first stop.
  greedy     Real Fabric stops a whole launch when one mod is refused before its entrypoints,
             so a pack that boots is built the way hotspot_pack_bench's base set is: add mods in
             download order, each with the dependencies it needs, keep a group only if the pack
             still boots. The result is the bootable pack the measurements use.
  measure    Prefixes of the bootable pack (--sizes), interleaved by repetition: for each rep
             and size one resolve-only launch (DECAF_RESOLVE_ONLY, DECAF_RESOLVE_SMAPS), then a
             pure-cold launch (facts and rewrite caches emptied), a cold launch (facts kept,
             rewrite cache emptied) and a warm one. Medians of --reps. Then the interpreter on
             the whole bootable pack and on the whole 200-mod pack.
"""
import argparse
import json
import os
import re
import sys
import types
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fabric_api  # noqa: E402
import hotspot_pack_bench as hp  # noqa: E402


class Pack:
    def __init__(self, args):
        self.args = args
        manifest = json.loads(Path(args.manifest).read_text())
        self.mods = manifest["mods"]
        self.by_slug = {m["slug"]: m for m in self.mods}
        self.jar = {m["slug"]: str(Path(args.jars) / m["filename"]) for m in self.mods}
        # Required dependencies of M: every mod whose `pulled_by` names M (transitively).
        direct = {m["slug"]: set() for m in self.mods}
        for m in self.mods:
            for parent in m["pulled_by"]:
                if parent in direct:
                    direct[parent].add(m["slug"])
        self.closure = {}
        for slug in direct:
            seen, todo = set(), list(direct[slug])
            while todo:
                d = todo.pop()
                if d not in seen:
                    seen.add(d)
                    todo.extend(direct[d])
            self.closure[slug] = seen
        # Modrinth's `required` list is not Fabric's: a mod can depend on a Fabric API module in
        # fabric.mod.json without listing Fabric API on Modrinth. Fabric Loader 0.20.1 selects
        # every launch and Decaf no longer stands in for Fabric API, so a closure whose jars
        # (root or nested) depend on one of the pinned Fabric API jar's ids gets that jar, as a
        # real pack would hold it (tools/fabric_api.py). `api_added` records where this differs
        # from Modrinth's list.
        api = self.jar["fabric-api"]
        if not fabric_api.verified(api):
            raise ValueError(f"not the pinned Fabric API jar: {api}")
        ids = fabric_api.api_ids(api)
        self.api_added = set()
        for slug in direct:
            group = self.closure[slug] | {slug}
            if "fabric-api" not in group and fabric_api.needs([self.jar[s] for s in group], ids):
                self.closure[slug] |= {"fabric-api"} | self.closure["fabric-api"]
                self.api_added.add(slug)
        self.order = {m["slug"]: i for i, m in enumerate(self.mods)}

    def ordered(self, slugs):
        return sorted(slugs, key=lambda s: self.order[s])


class Runner(hp.HotSpot):
    """hotspot_pack_bench.HotSpot plus extra environment (resolve-only) and a launch memo."""

    def __init__(self, args, out):
        super().__init__(args, out)
        self.extra_env = {}

    def env(self, archive, extra="", variant=""):
        env = super().env(archive, extra, variant)
        env.update(self.extra_env)
        return env

    def clear_facts(self):
        import shutil
        shutil.rmtree(os.path.expanduser("~/.cache/decaf/hotspot/facts"), ignore_errors=True)


def summary(r):
    """What the verdict logic needs from one launch's report."""
    return {
        "status": r.get("status"), "stage": r.get("stage"), "error": r.get("error"),
        "booted": hp.booted(r), "verdict": r.get("verdict"),
        "entrypoints": r.get("entrypoints", []) if isinstance(r.get("entrypoints"), list) else [],
        "failed": list(r.get("failed", [])), "counted": r.get("unknown_host_call_count") or 0,
        "calls": [c[0] for c in r.get("unknown_host_calls", [])],
        "refusals": list(r.get("bridge_refusals", [])),
        "exit": r.get("_process", {}).get("exit"),
        "stderr": r.get("_process", {}).get("stderr_tail", "")[-300:],
    }


# --------------------------------------------------------------------------------------
# Cause grouping (docs/hotspot/parity.md's "Where HotSpot refuses or runs hollow, by cause")
# --------------------------------------------------------------------------------------

GROUPS = [
    (r"outside the selected mod set", "nested-jar entrypoint outside the selected mod set"),
    (r"equal-version copies|byte tie-break", "duplicate id: equal-version copies (resolver tie-break)"),
    (r"requires|missing dependenc|not (?:installed|provided)|depends on|unmet", "missing dependency"),
    (r"java/io/File|java/nio/file|java/nio/channels/FileChannel|RandomAccessFile|FileInputStream|FileOutputStream|"
     r"FileReader|FileWriter", "file I/O"),
    (r"mixin config selection", "Mixin config selection refused"),
    (r"Mixin|mixin", "Mixin (other)"),
    (r"java/lang/(?:Process|Runtime)|java/net/|java/util/concurrent/(?:Executor|Thread)|java/lang/Thread",
     "threads, processes and network"),
    (r"net/minecraft/|com/mojang/", "game member (counted answer used)"),
    (r"net/fabricmc/|org/spongepowered", "Fabric API / loader member (counted)"),
    (r"java/|javax/|jdk/|sun/", "JDK member (counted)"),
]


def cause_group(text):
    for pattern, name in GROUPS:
        if re.search(pattern, text or ""):
            return name
    return "other"


def first_stop(full, base):
    """The first thing the mod itself stopped on: a refusal, a new failed entrypoint, a new
    counted call or a bridge refusal. None for a launch with no stop."""
    if full["status"] != "ok":
        return full["error"] or full["stderr"] or "no report"
    if not full["booted"]:
        return (full["failed"] or full["refusals"] or [full.get("error") or "not booted"])[0]
    base_failed = set(base["failed"]) if base else set()
    new_failed = [f for f in full["failed"] if f not in base_failed]
    if new_failed:
        return new_failed[0]
    base_calls = set(base["calls"]) if base else set()
    new_calls = [c for c in full["calls"] if c not in base_calls]
    if new_calls:
        return new_calls[0]
    base_ref = set(base["refusals"]) if base else set()
    new_ref = [x for x in full["refusals"] if x not in base_ref]
    return new_ref[0] if new_ref else None


def verdict_of(full, base):
    """(verdict, new entrypoints, new failed, new counted) for the mod's own contribution."""
    if full["status"] != "ok" or not full["booted"]:
        return "refused", 0, 0, 0
    base = base or {"entrypoints": [], "failed": [], "counted": 0, "refusals": []}
    entries = len(full["entrypoints"]) - len(base["entrypoints"])
    failed = len([f for f in full["failed"] if f not in set(base["failed"])])
    counted = max(0, full["counted"] - base["counted"])
    refusals = len([x for x in full["refusals"] if x not in set(base["refusals"])])
    if failed:
        return "ran-partial", entries, failed, counted
    if counted or refusals:
        return ("ran-hollow" if entries else "no-entrypoint-hollow"), entries, failed, counted
    return ("ran-clean" if entries else "no-entrypoint"), entries, failed, counted


def interpreter(binary, jars, timeout, out: Path):
    """`pack-memory-slope shared` on these jars: ran, failed, refused, counted, and the failed
    entrypoint lines."""
    manifest = out / "interp-manifest.txt"
    manifest.write_text("".join(f"{j}\n" for j in jars))
    code, maxrss, wall, stdout, stderr = hp.child([binary, "shared", manifest], dict(os.environ), timeout)
    counts = samples = None
    rows = {}
    for line in stdout.splitlines():
        p = line.split("\t")
        if p[0] == "counts":
            counts = [int(x) for x in p[1:]]
        elif p[0] == "sample":
            rows[p[1]] = (int(p[3]) / 1024, int(p[4]) / 1e3)
    failed = [l.split("\t") for l in stderr.splitlines() if l.startswith("entrypoint\t")]
    linked = [l.split("\t") for l in stderr.splitlines() if l.startswith("link\t")]
    c = counts or [0] * 9
    return {"exit": code, "linked": c[0], "refused": c[1], "booted": c[2], "ran": c[3], "failed": c[4],
            "inject_errors": c[5], "calls": c[6], "invocations": c[7], "counted": c[8],
            "failed_lines": failed, "link_lines": linked, "peak_rss_mib": maxrss / 1024, "wall_s": wall,
            "final_rss_mib": rows.get("done", (None, None))[0], "total_ms": rows.get("done", (None, None))[1]}


def interp_verdict(full, base):
    if full["exit"] != 0 or full["linked"] < (base["linked"] if base else 0) + 1:
        return "refused"
    ran = full["ran"] - (base["ran"] if base else 0)
    failed = full["failed"] - (base["failed"] if base else 0)
    counted = full["counted"] - (base["counted"] if base else 0)
    if not full["booted"]:
        return "refused"
    if failed > 0:
        return "ran-partial"
    if ran <= 0:
        return "no-entrypoint"
    return "ran-hollow" if counted > 0 else "ran-clean"


# --------------------------------------------------------------------------------------
# Phases
# --------------------------------------------------------------------------------------

def phase_verdicts(args, pack, hs, log, out):
    memo = {}

    def launch(slugs):
        key = frozenset(slugs)
        if key not in memo:
            r = hs.launch([pack.jar[s] for s in pack.ordered(slugs)], label="verdict")
            memo[key] = summary(r)
        return memo[key]

    imemo = {}

    def ilaunch(slugs):
        key = frozenset(slugs)
        if key not in imemo and args.interpreter:
            imemo[key] = interpreter(args.interpreter, [pack.jar[s] for s in pack.ordered(slugs)], args.timeout, out)
        return imemo.get(key)

    result = {}
    for i, m in enumerate(pack.mods):
        slug = m["slug"]
        closure = pack.closure[slug]
        base = launch(closure) if closure else None
        full = launch(closure | {slug})
        verdict, entries, failed, counted = verdict_of(full, base)
        stop = first_stop(full, base)
        row = {"verdict": verdict, "entrypoints": entries, "failed": failed, "counted": counted,
               "first_stop": stop, "cause": cause_group(stop) if stop else None, "closure": sorted(closure),
               "base_booted": base["booted"] if base else None, "alone_status": full["status"],
               "alone_stage": full.get("stage"), "mod_size": m["size"],
               "fabric_api_added": slug in pack.api_added}
        if args.interpreter:
            ib = ilaunch(closure) if closure else None
            iful = ilaunch(closure | {slug})
            row["interpreter"] = {"verdict": interp_verdict(iful, ib), "ran": iful["ran"] - (ib["ran"] if ib else 0),
                                  "failed": iful["failed"] - (ib["failed"] if ib else 0),
                                  "counted": iful["counted"] - (ib["counted"] if ib else 0),
                                  "refused": iful["refused"] - (ib["refused"] if ib else 0),
                                  "first_failure": next((l[4] for l in iful["failed_lines"]
                                                         if not ib or l not in ib["failed_lines"]), None)}
        result[slug] = row
        log(f"[{i + 1}/{len(pack.mods)}] {slug}: {verdict} ep+{entries} failed+{failed} counted+{counted}"
            f"{' interp ' + row['interpreter']['verdict'] if args.interpreter else ''} | {(stop or '')[:140]}")
    (out / "verdicts.json").write_text(json.dumps(result, indent=1))


def phase_greedy(args, pack, hs, log, out):
    kept, dropped = [], {}
    for m in pack.mods:
        slug = m["slug"]
        if slug in kept:
            continue
        group = [s for s in pack.ordered(pack.closure[slug] | {slug}) if s not in kept]
        if any(s in dropped for s in pack.closure[slug]):
            dropped[slug] = {"why": "a dependency was dropped", "stop": None}
            log(f"greedy skip {slug}: dependency dropped")
            continue
        r = hs.launch([pack.jar[s] for s in kept + group], label=f"greedy {slug}")
        s = summary(r)
        if s["booted"]:
            kept += group
            log(f"greedy +{slug} (+{len(group)}): kept, pack {len(kept)}, {r.get('verdict')}, "
                f"{r.get('timing', {}).get('total_ms', 0):.0f} ms")
        else:
            stop = first_stop(s, None)
            dropped[slug] = {"why": "refused", "stop": stop, "cause": cause_group(stop or ""), "status": s["status"],
                             "stage": s.get("stage")}
            log(f"greedy -{slug}: refused: {(stop or '')[:200]}")
    (out / "greedy.json").write_text(json.dumps({"kept": kept, "dropped": dropped}, indent=1))


def phase_measure(args, pack, hs, log, out):
    kept = json.loads((out / "greedy.json").read_text())["kept"]
    def closed_prefix(n):
        """The largest prefix of the bootable pack, at most n long, that holds every member's
        required dependencies (a cut through a dependency pair would be refused at resolve)."""
        for k in range(min(n, len(kept)), 0, -1):
            members = set(kept[:k])
            if all(pack.closure[m] <= members for m in members):
                return k
        return len(kept)

    sizes = sorted({closed_prefix(int(s)) for s in args.sizes.split(",")} | {len(kept)})
    rows = {n: {"resolve": [], "pure_cold": [], "cold": [], "warm": []} for n in sizes}
    for rep in range(args.reps):
        for n in sizes:
            jars = [pack.jar[s] for s in kept[:n]]
            hs.extra_env = {"DECAF_RESOLVE_ONLY": "1", "DECAF_RESOLVE_SMAPS": "1"}
            hs.clear_cache()
            hs.launch(jars, label=f"resolve {n}")
            try:
                res = json.loads(hs.last_stdout.strip().splitlines()[-1])
            except (ValueError, IndexError):
                res = {}
            proc = {}
            hs.extra_env = {}
            mem = (res.get("memory") or {})
            rows[n]["resolve"].append({
                "resolve_ms": res.get("seed_ms"), "rss_mib": (res.get("rss_kib") or 0) / 1024,
                "hwm_mib": (res.get("hwm_kib") or 0) / 1024, "malloc_mib": (res.get("malloc_bytes") or 0) / 2**20,
                "entrypoints": res.get("entrypoints"), "dormant": res.get("dormant"), "revived": res.get("revived"),
                "reparsed": res.get("reparsed")})
            for mode in ("pure_cold", "cold", "warm"):
                if mode == "pure_cold":
                    hs.clear_facts()
                    hs.clear_cache()
                elif mode == "cold":
                    hs.clear_cache()
                gc_log = out / "gc" / f"{n}-{mode}-{rep}.log"
                r = hs.launch(jars, label=f"{n} {mode} {rep}", gc_log=gc_log)
                row = hp.hotspot_row(r)
                row.update(hp.gc_row(gc_log))
                rows[n][mode].append(row)
                log(f"n={n} {mode} rep{rep}: total {row['total_ms'] or 0:.0f} ms, rss {row['rss_after_entry_mib']:.1f}, "
                    f"gc-rss {row['rss_after_gc_mib']:.1f}, peak {row['peak_rss_mib']:.1f}, heap {row['heap_after_gc_mib']:.1f}, "
                    f"malloc {row['malloc_mib']:.1f}, verdict {row['verdict']} ep {row['entrypoints']} failed {row['failed']} "
                    f"counted {row['counted']} refusals {row['refusals']}")
                if rep == 0 and mode == "warm":
                    (out / f"report-{n}-warm.json").write_text(json.dumps(r, indent=1))
        log(f"load {os.getloadavg()}")
    result = {"kept": kept, "sizes": sizes, "reps": args.reps, "cpus": os.cpu_count(), "machine": os.uname().nodename,
              "median": {str(n): {k: hp.median_row(v) for k, v in modes.items()} for n, modes in rows.items()},
              "runs": {str(n): modes for n, modes in rows.items()}}
    if args.interpreter:
        result["interpreter"] = {}
        for label, slugs in (("bootable", kept), ("all", [m["slug"] for m in pack.mods])):
            runs = [interpreter(args.interpreter, [pack.jar[s] for s in slugs], args.timeout, out)
                    for _ in range(args.reps)]
            result["interpreter"][label] = {"n": len(slugs), "runs": runs}
            r = runs[0]
            log(f"interpreter {label} ({len(slugs)} mods): linked {r['linked']} refused {r['refused']} booted {r['booted']} "
                f"ran {r['ran']} failed {r['failed']} counted {r['counted']} rss {r['final_rss_mib']} "
                f"peak {r['peak_rss_mib']:.0f} total {r['total_ms']} ms")
    (out / "measure.json").write_text(json.dumps(result, indent=1))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--phase", default="verdicts,greedy,measure")
    p.add_argument("--bin", required=True)
    p.add_argument("--cp", required=True)
    p.add_argument("--facts", required=True)
    p.add_argument("--jars", required=True, help="directory the manifest's jars were fetched into")
    p.add_argument("--manifest", required=True)
    p.add_argument("--out", default="scratch/realpack-run")
    p.add_argument("--interpreter")
    p.add_argument("--sizes", default="10,32,84,200")
    p.add_argument("--reps", type=int, default=3)
    p.add_argument("--timeout", type=float, default=900)
    args = p.parse_args()
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    logf = (out / "log.txt").open("a")

    def log(text):
        print(text, file=sys.stderr, flush=True)
        logf.write(text + "\n")
        logf.flush()

    pack = Pack(args)
    log(f"Fabric API added to {len(pack.api_added)} closures beyond Modrinth's required list: "
        f"{sorted(pack.api_added)}")
    hs = Runner(args, out)
    for phase in args.phase.split(","):
        hs.clear_cache()
        log(f"== phase {phase}")
        {"verdicts": phase_verdicts, "greedy": phase_greedy, "measure": phase_measure}[phase](args, pack, hs, log, out)
        log(f"== phase {phase} done")
    log("ALL DONE")


if __name__ == "__main__":
    main()
