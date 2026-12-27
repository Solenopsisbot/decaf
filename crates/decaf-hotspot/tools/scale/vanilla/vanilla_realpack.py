#!/usr/bin/env python3
"""Real Minecraft 26.3 dedicated server + real Fabric Loader on the REAL 200-mod Modrinth pack, next to Decaf.

docs/hotspot/scale.md, "Against vanilla Fabric: the real pack". Built on vanilla_bench.py (same launcher, same
probe, same `lowmem` flags) with three differences: the jars are the pinned real pack
(crates/decaf-hotspot/scripts/realpack.manifest.json, fetched by realpack.py), so there are no replicas to refuse;
Fabric API is the pack's own jar (0.168.0+26.3), not a separately pinned one; and every vanilla launch is held
60 s after `Done` so the same launch gives the idle RSS.

Everything game-side runs under `unshare -rn` (no network, `online-mode=false`). Nothing here is committed but this
script: the Mojang jar, Fabric files, pack jars, worlds and logs stay in the scratch directory.

  settle  Launch the whole pack on real Fabric, drop what the error names, repeat until it boots. Writes
          OUT/settle.json (accepted slugs, every dropped mod with Fabric's exact text) and the failing logs.
          `--drop SLUG=reason` adds a manual drop (used when Fabric's error names no mod we can attribute).
  bench   Interleaved reps (rep -1 primes): vanilla {0-mod floor, settled set} x {lowmem, default}, then Decaf
          (lowmem, cold and warm) on the settled set, on fabric-api alone, and on the previous greedy set.
  verdicts, greedy  The harness's per-mod verdict and greedy-bootable-set phases, restricted to the settled set.
  table   Markdown tables from OUT/result.json.

    vanilla_realpack.py settle --lib L --server-jar J --jars JARS --manifest M --out OUT
    vanilla_realpack.py bench  --lib L --server-jar J --jars JARS --manifest M --out OUT \
        --decaf-bin B --decaf-cp 'rt.jar:shims.jar:libs/*.jar' --decaf-facts facts.txt --greedy greedy.json
"""
import argparse, json, os, re, shutil, statistics as st, subprocess, sys, threading, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[4] / "tools"))
import vanilla_bench as vb  # noqa: E402

IDLE_S = 60
# Real Minecraft with the pack's 198 mods runs out of memory in `lowmem`'s 512 MiB heap (OutOfMemoryError at init), so
# the bench also runs `lowmem` with the heap ceiling raised to 768 MiB, the smallest of the sizes tried (640, 768, 1024)
# at which the server boots with no OutOfMemoryError in its log. Everything else in the profile is unchanged.
vb.PROFILES["lowmem768"] = [f.replace("-Xmx512m", "-Xmx768m") for f in vb.LOWMEM.split()]
log = lambda t: print(t, file=sys.stderr, flush=True)


def jar_meta(jar: Path) -> dict:
    import zipfile
    with zipfile.ZipFile(jar) as z:
        return json.loads(z.read("fabric.mod.json").decode("utf-8-sig"), strict=False)


class Real(vb.Bench):
    """vanilla_bench.Bench with the pack's own Fabric API and a 60 s idle sample after `Done`."""

    def __init__(self, a):
        a.fabric_api = a.fabric_api_jar
        super().__init__(a)
        self.manifest = json.loads(Path(a.manifest).read_text())
        self.mods = self.manifest["mods"]
        self.jar = {m["slug"]: Path(a.jars) / m["filename"] for m in self.mods}
        self.meta = {s: jar_meta(j) for s, j in self.jar.items()}
        self.ids = {}
        for s, m in self.meta.items():
            self.ids.setdefault(m["id"], s)
            for p in m.get("provides", []) or []:
                self.ids.setdefault(p if isinstance(p, str) else p.get("id"), s)

    def prepare(self, name, slugs, world):
        """A persistent server dir (keeps Fabric's own unpacked `.fabric` cache between launches) whose mods/ holds
        exactly these jars, the probe that depends on every one of their ids, and a fresh copy of the world."""
        d = self.out / f"srv-{name}"
        shutil.rmtree(d / "mods", ignore_errors=True)
        (d / "mods").mkdir(parents=True, exist_ok=True)
        for s in slugs:
            (d / "mods" / self.jar[s].name).symlink_to(self.jar[s])
        self.probe_jar([self.meta[s]["id"] for s in slugs], d / "mods" / "zz_lastinit.jar")
        (d / "eula.txt").write_text("eula=true\n")
        (d / "server.properties").write_text("".join(f"{k}={v}\n" for k, v in vb.PROP.items()))
        (d / "fabric-server-launcher.properties").write_text(f"serverJar={Path(self.a.server_jar).resolve()}\n")
        shutil.rmtree(d / "world", ignore_errors=True)
        if world:
            shutil.copytree(world, d / "world")
        return d

    def launch_idle(self, d, flags, timeout=600):
        """vanilla_bench.launch, but after `Done` the server is held IDLE_S seconds (RSS/HWM sampled at +1 s and at
        +IDLE_S) before `stop`. Same `init` and `done` records as vanilla_bench."""
        cmd = ["unshare", "-rn", "--", vb.JAVA, *flags, "-cp", self.cp, vb.MAIN, "nogui"]
        t0 = time.time()
        p = subprocess.Popen(cmd, cwd=d, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             text=True, errors="replace", bufsize=1)
        res = {"init": None, "done": None, "idle": None}
        lines = []
        stop = threading.Event()

        def idle_sampler():
            time.sleep(1)
            r1, h1 = vb.vmstat(p.pid, "VmRSS"), vb.vmstat(p.pid, "VmHWM")
            if IDLE_S > 1:
                stop.wait(IDLE_S - 1)
            r2, h2 = vb.vmstat(p.pid, "VmRSS"), vb.vmstat(p.pid, "VmHWM")
            if r2 and p.poll() is None:
                res["idle"] = {"rss_1s_mib": r1 / 1024 if r1 else None, "hwm_1s_mib": h1 / 1024 if h1 else None,
                               "rss_mib": r2 / 1024, "hwm_mib": h2 / 1024, "hold_s": IDLE_S}
            try:
                p.stdin.write("stop\n"); p.stdin.flush()
            except OSError:
                pass

        def reader():
            for line in p.stdout:
                lines.append(line)
                now = time.time()
                if "LASTINIT" in line and res["init"] is None:
                    m = dict(kv.split("=") for kv in line.split()[1:] if "=" in kv)
                    res["init"] = {"ms": float(m["epoch_ms"]) - t0 * 1000, "uptime_ms": int(m["uptime_ms"]),
                                   "rss_mib": int(m["rss_kb"]) / 1024, "hwm_mib": int(m["hwm_kb"]) / 1024}
                if re.search(r"\]: Done \(", line) and res["done"] is None:
                    rss, hwm = vb.vmstat(p.pid, "VmRSS"), vb.vmstat(p.pid, "VmHWM")
                    res["done"] = {"ms": (now - t0) * 1000, "rss_mib": rss / 1024 if rss else None,
                                   "hwm_mib": hwm / 1024 if hwm else None,
                                   "server_s": float(re.search(r"Done \(([\d.]+)s\)", line).group(1))}
                    threading.Thread(target=idle_sampler, daemon=True).start()

        th = threading.Thread(target=reader, daemon=True); th.start()
        deadline = t0 + timeout
        while p.poll() is None and time.time() < deadline:
            time.sleep(0.05)
        if p.poll() is None:
            p.kill(); res["timeout"] = True
        stop.set(); p.wait(); th.join(5)
        res["exit"] = p.returncode
        res["wall_s"] = time.time() - t0
        res["log"] = "".join(lines)
        m = re.search(r"Loading (\d+) mods", res["log"])
        res["mods_loaded"] = int(m.group(1)) if m else None
        return res


# --------------------------------------------------------------------------------------------------------------
# settle
# --------------------------------------------------------------------------------------------------------------

ID = r"[\w.\-]+"


def attribute(r: Real, text: str, slugs):
    """[(slug, reason)] that Fabric's own error text names, in this order of precedence (the first rule that names a
    mod wins; several mods can be named at once). The reason is Fabric's or Minecraft's own line, verbatim.

    1. an unmet-dependency line ("Mod 'X' (id) 1.0 requires ..., which is missing!"): the requirer. A warning that
       a mod *recommends* something is not an error and is not matched;
    2. a failed Mixin injection check ("Critical injection failure: ... from mod ID ...");
    3. a data-pack registry error ("Failed to parse NS:path from pack ID"; Minecraft names the pack, and a mod's
       pack is named by its mod id);
    4. the mod a failed entrypoint stage names ("provided by 'ID'") or any "from mod ID"."""
    out = {}

    def add(mid, why):
        s = r.ids.get(mid)
        if s in slugs:
            out.setdefault(s, why.strip()[:400])

    for m in re.finditer(rf"^\s*-?\s*(Mod '[^']*' \(({ID})\)[^\n]*\b(?:requires|conflicts with|is incompatible with|"
                         rf"breaks)\b[^\n]*)$", text, re.M):
        add(m.group(2), m.group(1))
    if out:
        return list(out.items())
    for m in re.finditer(rf"(Critical injection failure:[^\n]*? from mod ({ID})[^\n]*)", text):
        add(m.group(2), m.group(1))
    if out:
        return list(out.items())
    lines = text.splitlines()
    for i, l in enumerate(lines):
        m = re.search(rf"Failed to parse \S+ from pack ({ID})", l)
        if m:
            cause = next((x.strip() for x in lines[i + 1:i + 40] if x.startswith("Caused by")), "")
            add(m.group(1), l.strip() + " | " + cause)
    if out:
        return list(out.items())
    for pat in (rf"provided by '({ID})'", rf"from mod ({ID})"):
        m = re.search(pat, text)
        if m:
            causes = [l.strip() for l in lines if l.startswith("Caused by")]
            add(m.group(1), causes[-1] if causes else m.group(0))
            if out:
                return list(out.items())
    return []


def settle(a):
    r = Real(a)
    r.out.mkdir(parents=True, exist_ok=True)
    state_f = r.out / "settle.json"
    state = json.loads(state_f.read_text()) if state_f.exists() else {"refused": {}, "rounds": []}
    for item in a.drop or []:
        slug, _, why = item.partition("=")
        state["refused"][slug] = {"reason": why or "manual", "round": "manual"}
    world = make_world(r)
    slugs = [m["slug"] for m in r.mods if m["slug"] not in state["refused"]]
    rnd = len(state["rounds"])
    while True:
        d = r.prepare("settle", slugs, world)
        t = r.launch(d, vb.PROFILES["default"], a.timeout)  # plain launch: stops at Done
        ok = bool(t["init"] and t["done"])
        state["rounds"].append({"mods": len(slugs), "ok": ok, "mods_loaded": t["mods_loaded"]})
        log(f"settle round {rnd}: {len(slugs)} mods requested, boots={ok}")
        if ok:
            break
        (r.out / f"settle-fail-{rnd:02d}.log").write_text(t["log"])
        named = attribute(r, t["log"], set(slugs))
        if not named:
            state_f.write_text(json.dumps(state, indent=1))
            sys.exit(f"cannot attribute round {rnd}; see {r.out}/settle-fail-{rnd:02d}.log (use --drop SLUG=reason)")
        for slug, why in named:
            log(f"  drop {slug}: {why[:200]}")
            state["refused"][slug] = {"reason": why, "round": rnd}
            slugs.remove(slug)
        state_f.write_text(json.dumps(state, indent=1))
        rnd += 1
    state.update(accepted=slugs, mods_loaded_by_fabric=t["mods_loaded"],
                 client_only=[s for s in slugs if r.meta[s].get("environment") == "client"],
                 server_only=[s for s in slugs if r.meta[s].get("environment") == "server"])
    state_f.write_text(json.dumps(state, indent=1))
    log(f"settled: {len(slugs)} accepted, {len(state['refused'])} dropped, Fabric loaded {t['mods_loaded']} mods")


def make_world(r: Real):
    """One world generated once (Fabric API + probe only) and copied into every launch: every cell loads an existing
    world (seed 1234, view distance 10 by default, no players)."""
    world = r.out / "world-base"
    if world.exists():
        return world
    d = r.prepare("worldgen", ["fabric-api"], None)
    t = r.launch(d, vb.PROFILES["default"], r.a.timeout)
    if not t["done"]:
        sys.exit("worldgen failed:\n" + t["log"][-3000:])
    shutil.copytree(d / "world", world)
    return world


# --------------------------------------------------------------------------------------------------------------
# bench
# --------------------------------------------------------------------------------------------------------------

def bench(a):
    import hotspot_pack_bench as hp
    r = Real(a)
    state = json.loads((r.out / "settle.json").read_text())
    settled = state["accepted"]
    greedy = json.loads(Path(a.greedy).read_text())["kept"]
    world = make_world(r)
    # Decaf refuses the whole settled set at resolve, so the like-for-like pack is the one both sides run: Decaf's
    # greedy set minus the mods real Fabric refuses. `--common` measures only that, vanilla and Decaf interleaved.
    common = [s for s in greedy if s in set(settled)]
    vanilla = {"floor": ["fabric-api"], "settled": settled}
    decaf = {"fabric-api": ["fabric-api"], "settled": settled, "greedy": greedy}
    if a.common:
        vanilla, decaf = {"common": common}, {"common": common}
    profiles = a.profile.split(",")
    # Decaf's rewrite and facts caches live under HOME; use a private one so the other sessions on this machine are
    # not touched (hotspot_pack_bench.HotSpot would otherwise replace ~/.cache/decaf/hotspot/rewrites).
    home = r.out / "home"
    home.mkdir(exist_ok=True)
    os.environ["HOME"] = str(home)
    os.environ["LD_LIBRARY_PATH"] = str(Path(vb.JAVA).parent.parent / "lib/server")
    os.environ["JAVA_HOME"] = str(Path(vb.JAVA).parent.parent)  # the binary otherwise looks for /usr/lib/jvm/default-runtime
    dargs = argparse.Namespace(bin=a.decaf_bin, cp=a.decaf_cp, facts=a.decaf_facts, timeout=a.timeout)
    hs = hp.HotSpot(dargs, r.out)
    jar = lambda slugs: [str(r.jar[s]) for s in slugs]
    res = {"machine": os.uname().nodename, "cpus": os.cpu_count(), "reps": a.reps, "load": [], "profiles": profiles,
           "vanilla": {f"{k}/{p}": [] for k in vanilla for p in profiles}, "decaf": {}, "sets":
           {"settled": settled, "common": common, "greedy": greedy, "overlap": sorted(set(settled) & set(greedy)),
            "settled_only": sorted(set(settled) - set(greedy)), "greedy_only": sorted(set(greedy) - set(settled))}}
    out = Path(a.result)
    for rep in range(-1, a.reps):
        for k, slugs in vanilla.items():
            for prof in profiles:
                d = r.prepare(k, slugs, world)
                t = r.launch_idle(d, vb.PROFILES[prof], a.timeout)
                i, dn, idl = t["init"], t["done"], t["idle"]
                log(f"vanilla {k}/{prof} rep{rep}: init {i and round(i['ms'])} ms/{i and round(i['rss_mib'])} MiB "
                    f"done {dn and round(dn['ms'])} ms/{dn and round(dn['rss_mib'])} MiB idle {idl and round(idl['rss_mib'])} MiB "
                    f"exit {t['exit']} load {os.getloadavg()[0]:.1f}")
                if not (i and dn):
                    (r.out / f"fail-{k}-{prof}-{rep}.log").write_text(t["log"])
                if rep >= 0:
                    (r.out / "logs").mkdir(exist_ok=True)
                    if rep == 0:
                        (r.out / "logs" / f"{k}-{prof}.log").write_text(t["log"])
                    t["log_tail"] = [l for l in t.pop("log").splitlines() if "OutOfMemoryError" in l or "Failed to start" in l][:3]
                    t["load1"] = os.getloadavg()[0]
                    res["vanilla"][f"{k}/{prof}"].append(t)
        for k, slugs in decaf.items():
            for mode in ("cold", "warm"):
                if mode == "cold":
                    hs.clear_cache()  # cold = rewrite cache emptied, facts kept (as the real-pack section's "cold")
                gc_log = r.out / "gc" / f"{k}-{mode}-{rep}.log"
                rep_json = hs.launch(jar(slugs), label=f"{k} {mode} {rep}", gc_log=gc_log)
                row = hp.hotspot_row(rep_json)
                row.update(hp.gc_row(gc_log))
                row["load1"] = os.getloadavg()[0]
                row["error"], row["stage"] = rep_json.get("error"), rep_json.get("stage")
                log(f"decaf {k} {mode} rep{rep}: {row['status']} total {row['total_ms'] and round(row['total_ms'])} ms "
                    f"rss {row['rss_after_entry_mib']:.0f} gc-rss {row['rss_after_gc_mib']:.0f} peak {row['peak_rss_mib']:.0f} "
                    f"ep {row['entrypoints']}/{row['failed']}/{row['counted']}/{row['refusals']} load {os.getloadavg()[0]:.1f}")
                if rep >= 0:
                    res["decaf"].setdefault(f"{k}/{mode}", []).append(row)
                    if rep == 0 and mode == "warm":
                        (r.out / f"report-{k}.json").write_text(json.dumps(rep_json, indent=1))
        if rep >= 0:
            res["load"].append(os.getloadavg())
            out.write_text(json.dumps(res, indent=1))
    out.write_text(json.dumps(res, indent=1))


# --------------------------------------------------------------------------------------------------------------
# verdicts
# --------------------------------------------------------------------------------------------------------------

def verdicts(a):
    """Per-mod verdicts on the settled set with the binary under test: hotspot_realpack_bench's own `verdicts` phase
    (a mod with its required-dependency closure, minus the closure alone), restricted to the settled set."""
    import hotspot_realpack_bench as rb
    state = json.loads((Path(a.out) / "settle.json").read_text())
    keep = set(state["accepted"])
    margs = argparse.Namespace(manifest=a.manifest, jars=a.jars, bin=a.decaf_bin, cp=a.decaf_cp, facts=a.decaf_facts,
                               timeout=a.timeout, interpreter=None)
    pack = rb.Pack(margs)
    pack.mods = [m for m in pack.mods if m["slug"] in keep]
    home = Path(a.out) / "home"
    home.mkdir(exist_ok=True)
    os.environ["HOME"] = str(home)
    os.environ["LD_LIBRARY_PATH"] = str(Path(vb.JAVA).parent.parent / "lib/server")
    os.environ["JAVA_HOME"] = str(Path(vb.JAVA).parent.parent)  # the binary otherwise looks for /usr/lib/jvm/default-runtime
    out = Path(a.out) / "verdicts"
    out.mkdir(exist_ok=True)
    hs = rb.Runner(margs, out)
    hs.clear_cache()
    rb.phase_verdicts(margs, pack, hs, log, out)


def greedy(a):
    """hotspot_realpack_bench's `greedy` phase on the settled set with the binary under test: mods in download order,
    each with its dependencies, kept only while Decaf still boots (the largest pack this binary runs, built the way
    greedy.json was). Not timed; run it beside nothing else that is."""
    import hotspot_realpack_bench as rb
    state = json.loads((Path(a.out) / "settle.json").read_text())
    keep = set(state["accepted"])
    margs = argparse.Namespace(manifest=a.manifest, jars=a.jars, bin=a.decaf_bin, cp=a.decaf_cp, facts=a.decaf_facts,
                               timeout=a.timeout, interpreter=None)
    pack = rb.Pack(margs)
    pack.mods = [m for m in pack.mods if m["slug"] in keep]
    home = Path(a.out) / "home-greedy"
    home.mkdir(exist_ok=True)
    os.environ["HOME"] = str(home)
    os.environ["LD_LIBRARY_PATH"] = str(Path(vb.JAVA).parent.parent / "lib/server")
    os.environ["JAVA_HOME"] = str(Path(vb.JAVA).parent.parent)
    out = Path(a.out) / "greedy"
    out.mkdir(exist_ok=True)
    hs = rb.Runner(margs, out)
    hs.clear_cache()
    rb.phase_greedy(margs, pack, hs, log, out)


# --------------------------------------------------------------------------------------------------------------
# table
# --------------------------------------------------------------------------------------------------------------

def table(a):
    d = json.load(open(a.file))
    rng = lambda xs, f="{:.0f}": f"{f.format(st.median(xs))} ({f.format(min(xs))}–{f.format(max(xs))})" if xs else "–"
    for prof in d["profiles"]:
        print(f"\n#### Real Fabric, `{prof}` JVM flags\n")
        print("| Pack | Boots (of reps) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | "
              "Idle +60 s RSS MiB | Idle HWM MiB | Server's own Done s |")
        print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
        for k, label in (("floor", "0 mods (Fabric API + probe only)"), ("settled", f"settled set ({len(d['sets']['settled'])} jars)"),
                         ("common", f"common set ({len(d['sets'].get('common', []))} jars)")):
            allr = d["vanilla"].get(f"{k}/{prof}", [])
            if not allr:
                continue
            rows = [r for r in allr if r["init"] and r["done"]]
            oom = sum("OutOfMemoryError" in " ".join(r.get("log_tail", [])) for r in allr)
            if not rows:
                print(f"| {label} | 0 of {len(allr)} | – | does not boot ({oom} OutOfMemoryError) | | | | | | | |"); continue
            idl = [r["idle"] for r in rows if r.get("idle")]
            print(f"| {label} | {len(rows)} of {len(allr)} | {rows[0]['mods_loaded']} | {rng([r['init']['ms'] for r in rows])} | "
                  f"{rng([r['init']['rss_mib'] for r in rows], '{:.1f}')} | {rng([r['done']['ms'] for r in rows])} | "
                  f"{rng([r['done']['rss_mib'] for r in rows], '{:.1f}')} | {rng([r['done']['hwm_mib'] for r in rows], '{:.1f}')} | "
                  f"{rng([i['rss_mib'] for i in idl], '{:.1f}')} | {rng([i['hwm_mib'] for i in idl], '{:.1f}')} | "
                  f"{st.median([r['done']['server_s'] for r in rows]):.2f} |")
    print("\n#### Decaf-on-HotSpot, `lowmem`, same machine\n")
    print("| Pack | Cache | Launches ok | Total ms | Resolve ms | Entrypoints ms | RSS after entrypoints MiB | GC-RSS MiB | Peak RSS MiB | "
          "ep / failed / counted / refused |")
    print("|---|---|---:|---:|---:|---:|---:|---:|---:|---|")
    for k, label in (("fabric-api", "fabric-api alone"), ("settled", f"settled set ({len(d['sets']['settled'])})"),
                     ("greedy", f"greedy.json set ({len(d['sets']['greedy'])})"),
                     ("common", f"common set ({len(d['sets'].get('common', []))})")):
        for c in ("cold", "warm"):
            allr = d["decaf"].get(f"{k}/{c}", [])
            rows = [r for r in allr if r.get("total_ms")]
            if rows:
                x = rows[0]
                print(f"| {label} | {c} | {len(rows)} of {len(allr)} | {rng([r['total_ms'] for r in rows])} | {rng([r['resolve_ms'] for r in rows])} | "
                      f"{rng([r['entry_ms'] for r in rows])} | {rng([r['rss_after_entry_mib'] for r in rows], '{:.1f}')} | "
                      f"{rng([r['rss_after_gc_mib'] for r in rows], '{:.1f}')} | {rng([r['peak_rss_mib'] for r in rows], '{:.1f}')} | "
                      f"{x['entrypoints']} / {x['failed']} / {x['counted']} / {x['refusals']} |")
            elif allr:
                print(f"| {label} | {c} | 0 of {len(allr)} | refused at {allr[0].get('stage')}: {str(allr[0].get('error'))[:160]} | | | | | | |")
    print("\nload averages (1/5/15 min) after each repetition:", [[round(x, 1) for x in l] for l in d["load"]])


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("settle", "bench", "verdicts", "greedy"):
        p = sub.add_parser(name)
        p.add_argument("--lib", required=True); p.add_argument("--server-jar", required=True)
        p.add_argument("--jars", required=True); p.add_argument("--manifest", required=True)
        p.add_argument("--out", required=True); p.add_argument("--timeout", type=float, default=600)
        p.add_argument("--fabric-api-jar", help="default: the manifest's fabric-api jar")
        p.add_argument("--drop", action="append", help="SLUG=reason: a manual drop (settle)")
        p.add_argument("--reps", type=int, default=3); p.add_argument("--profile", default="lowmem,lowmem768,default")
        p.add_argument("--result"); p.add_argument("--greedy")
        p.add_argument("--common", action="store_true", help="bench: only the set both sides run (greedy minus refused)")
        p.add_argument("--decaf-bin"); p.add_argument("--decaf-cp"); p.add_argument("--decaf-facts")
    t = sub.add_parser("table"); t.add_argument("file")
    a = ap.parse_args()
    if a.cmd == "table":
        return table(a)
    if not a.fabric_api_jar:
        fa = next(m for m in json.loads(Path(a.manifest).read_text())["mods"] if m["slug"] == "fabric-api")
        a.fabric_api_jar = str(Path(a.jars) / fa["filename"])
    {"settle": settle, "bench": bench, "verdicts": verdicts, "greedy": greedy}[a.cmd](a)


if __name__ == "__main__":
    main()
