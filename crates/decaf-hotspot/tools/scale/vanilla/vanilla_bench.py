#!/usr/bin/env python3
"""Real Minecraft 26.3 dedicated server + real Fabric Loader on the same packs Decaf's harness uses.

docs/hotspot/scale.md, "Against vanilla Fabric". Everything runs under `unshare -rn` (no network), JDK 25.
The Mojang server jar, Fabric Loader, Fabric API and the pack jars are all inputs on disk; nothing here is
committed. Per cell it records:

* ``init``: from process start until the probe mod's ``server`` entrypoint ran. The probe (``LastInit.java``)
  depends on every other mod of the pack, so Fabric orders it after all their ``main`` and ``server``
  entrypoints. Wall time is the driver's (spawn to the probe's epoch-ms line); RSS is /proc/self/status VmRSS read
  by the probe inside the JVM at that moment, and VmHWM.
* ``done``: from process start until the server logs ``Done (...)``, and the process's VmRSS read from /proc
  at that line, then ``stop`` is sent.

    vanilla_bench.py --lib DIR --server-jar JAR --fabric-api JAR --packs DIR --sizes 0,10,50,200 --reps 3 \
        --profile lowmem,default --out DIR --result JSON
"""
import argparse, json, os, re, shutil, statistics, subprocess, sys, threading, time, zipfile
from pathlib import Path

JAVA = os.environ.get("JAVA", "/home/solenopsisbot/jdks/jdk-25/bin/java")
LOWMEM = ("-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m -XX:MinHeapFreeRatio=10 "
          "-XX:MaxHeapFreeRatio=30 -XX:-ShrinkHeapInSteps -Xss512k -XX:ReservedCodeCacheSize=48m "
          "-XX:TieredStopAtLevel=1")
PROFILES = {"lowmem": LOWMEM.split(), "default": []}
MAIN = "net.fabricmc.loader.impl.launch.server.FabricServerLauncher"
PROP = {"online-mode": "false", "server-port": "25565", "motd": "bench", "enable-status": "false",
        "enable-query": "false", "level-seed": "1234", "spawn-protection": "0"}


def mod_id(jar: Path) -> str:
    with zipfile.ZipFile(jar) as z:
        return json.loads(z.read("fabric.mod.json").decode("utf-8-sig"), strict=False)["id"]


def vmstat(pid: int, key: str):
    try:
        for line in open(f"/proc/{pid}/status"):
            if line.startswith(key + ":"):
                return int(re.sub(r"\D", "", line))
    except OSError:
        pass
    return None


class Bench:
    def __init__(self, a):
        self.a = a
        self.out = Path(a.out).resolve()
        self.lib = Path(a.lib).resolve()
        self.cp = ":".join(str(p) for p in sorted(self.lib.glob("*.jar")))
        self.probe_dir = Path(__file__).resolve().parent

    def probe_jar(self, ids, path: Path):
        loader = next(self.lib.glob("fabric-loader-*.jar"))
        subprocess.run([sys.executable, str(self.probe_dir / "build_probe.py"), str(path), str(loader), *ids], check=True)

    def server_dir(self, n, jars, world: Path | None) -> Path:
        # One persistent directory per pack size: Fabric's own `.fabric` cache (the unpacked bundler, nested
        # jars) survives between launches as it does on a player's server, so only the first (priming) launch
        # pays for it. The world is replaced before every launch.
        d = self.out / f"srv-{n}"
        if (d / "mods").exists():
            shutil.rmtree(d / "world", ignore_errors=True)
            if world:
                shutil.copytree(world, d / "world")
            return d
        (d / "mods").mkdir(parents=True)
        for j in jars:
            (d / "mods" / j.name).symlink_to(j)
        (d / "mods" / Path(self.a.fabric_api).name).symlink_to(Path(self.a.fabric_api).resolve())
        ids = [mod_id(j) for j in jars]
        probe = d / "mods" / "zz_lastinit.jar"
        self.probe_jar(ids, probe)
        (d / "eula.txt").write_text("eula=true\n")
        (d / "server.properties").write_text("".join(f"{k}={v}\n" for k, v in PROP.items()))
        (d / "fabric-server-launcher.properties").write_text(f"serverJar={Path(self.a.server_jar).resolve()}\n")
        if world:
            shutil.copytree(world, d / "world")
        return d

    def launch(self, d: Path, flags, timeout=300):
        cmd = ["unshare", "-rn", "--", JAVA, *flags, "-cp", self.cp, MAIN, "nogui"]
        t0 = time.time()
        p = subprocess.Popen(cmd, cwd=d, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             text=True, errors="replace", bufsize=1)
        res = {"init": None, "done": None, "log_tail": []}
        lines = []

        def reader():
            for line in p.stdout:
                lines.append(line)
                now = time.time()
                if "LASTINIT" in line and res["init"] is None:
                    m = dict(kv.split("=") for kv in line.split()[1:] if "=" in kv)
                    res["init"] = {"ms": float(m["epoch_ms"]) - t0 * 1000, "uptime_ms": int(m["uptime_ms"]),
                                   "rss_mib": int(m["rss_kb"]) / 1024, "hwm_mib": int(m["hwm_kb"]) / 1024}
                if re.search(r"\]: Done \(", line) and res["done"] is None:
                    rss = vmstat(p.pid, "VmRSS"); hwm = vmstat(p.pid, "VmHWM")
                    res["done"] = {"ms": (now - t0) * 1000, "rss_mib": rss / 1024 if rss else None,
                                   "hwm_mib": hwm / 1024 if hwm else None,
                                   "server_s": float(re.search(r"Done \(([\d.]+)s\)", line).group(1))}
                    try:
                        p.stdin.write("stop\n"); p.stdin.flush()
                    except OSError:
                        pass

        th = threading.Thread(target=reader, daemon=True); th.start()
        deadline = t0 + timeout
        while p.poll() is None and time.time() < deadline:
            time.sleep(0.05)
        if p.poll() is None:
            p.kill(); res["timeout"] = True
        p.wait(); th.join(5)
        res["exit"] = p.returncode
        res["wall_s"] = time.time() - t0
        res["log_tail"] = [l.rstrip() for l in lines[-25:]]
        res["log"] = "".join(lines)
        m = re.search(r"Loading (\d+) mods", res["log"])
        res["mods_loaded"] = int(m.group(1)) if m else None
        return res


def settle(b, n: int, jars, world, log):
    """Real Fabric refuses a whole launch for one bad mod (a failed Mixin injection check, a missing
    dependency). Launch the pack, drop the mod the error names, and repeat until it boots. Returns the
    accepted jars and [(jar, reason)] for the refused ones."""
    jars = list(jars)
    refused = []
    while True:
        d = b.out / f"srv-settle-{n}"
        shutil.rmtree(d / "mods", ignore_errors=True)
        (d / "mods").mkdir(parents=True, exist_ok=True)
        ids = {}
        for j in jars:
            (d / "mods" / j.name).symlink_to(j)
            ids[mod_id(j)] = j
        (d / "mods" / Path(b.a.fabric_api).name).symlink_to(Path(b.a.fabric_api).resolve())
        b.probe_jar(list(ids), d / "mods" / "zz_lastinit.jar")
        (d / "eula.txt").write_text("eula=true\n")
        (d / "server.properties").write_text("".join(f"{k}={v}\n" for k, v in PROP.items()))
        (d / "fabric-server-launcher.properties").write_text(f"serverJar={Path(b.a.server_jar).resolve()}\n")
        shutil.rmtree(d / "world", ignore_errors=True); shutil.copytree(world, d / "world")
        r = b.launch(d, PROFILES["default"], b.a.timeout)
        if r["init"] and r["done"]:
            return jars, refused, r["mods_loaded"]
        text = r["log"]
        # A Mixin failure names the mod whose mixin failed ("from mod X"); an entrypoint failure names the mod
        # that provides the entrypoint. The Mixin form goes first: a Mixin failure also happens inside the
        # server start, and other mods' names can appear earlier in the log.
        m = (re.search(r"Critical injection failure:[^\n]*? from mod (\w+)", text) or re.search(r"from mod (\w+)", text)
             or re.search(r"provided by '(\w+)'", text) or re.search(r"Mod '[^']*' \((\w+)\)", text))
        bad = ids.get(m.group(1)) if m else None
        causes = [l.strip() for l in text.splitlines() if l.startswith("Caused by") or "Critical injection" in l]
        reason = (causes[-1] if causes else next((l.strip() for l in text.splitlines() if "ERROR" in l), "unrecognised"))[:300]
        log(f"settle n={n}: refused {bad.name if bad else None}: {reason}")
        if bad is None:
            (b.out / f"settle-fail-{n}.log").write_text(text)
            sys.exit(f"settle n={n}: cannot attribute the failure; see settle-fail-{n}.log")
        refused.append((bad.name, reason))
        jars.remove(bad)


class Decaf:
    """The same pack on `decaf-hotspot run --kind fabric`, the harness's launch (tools/hotspot_pack_bench.py)."""

    def __init__(self, a, out: Path):
        self.a, self.out = a, out
        self.cache = out / "rewrite-cache"
        self.home_link = Path(os.path.expanduser("~/.cache/decaf/hotspot/rewrites"))
        self.backup = self.home_link.with_name("rewrites.vanilla-bench-bak")

    def __enter__(self):
        # The rewrite cache is at the JDK-visible default path; point it at our own fixed directory for the run
        # (restored in __exit__), as the harness does, so cold means an empty directory.
        self.home_link.parent.mkdir(parents=True, exist_ok=True)
        if self.home_link.is_symlink():
            self.home_link.unlink()
        elif self.home_link.exists():
            self.home_link.rename(self.backup)
        self.cache.mkdir(parents=True, exist_ok=True)
        self.home_link.symlink_to(self.cache)
        return self

    def __exit__(self, *exc):
        if self.home_link.is_symlink():
            self.home_link.unlink()
        if self.backup.exists():
            self.backup.rename(self.home_link)

    def clear(self):
        shutil.rmtree(self.cache, ignore_errors=True); self.cache.mkdir(parents=True)

    def run(self, jars, timeout):
        import resource
        report = self.out / "decaf-report.json"
        report.unlink(missing_ok=True)
        env = dict(os.environ, DECAF_JVM_PROFILE="lowmem", DECAF_SCALE_GC="1", LANG="C.UTF-8", TZ="UTC",
                   LD_LIBRARY_PATH=str(Path(JAVA).parent.parent / "lib/server"))
        env.pop("DECAF_ARCHIVE_MODE", None)
        cmd = ["unshare", "-rn", "--", self.a.decaf_bin, "run", "--kind", "fabric", "--facts", self.a.decaf_facts,
               "--cp", self.a.decaf_cp, "--report-file", str(report), *map(str, jars)]
        t0 = time.time()
        before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        p = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=timeout)
        wall = time.time() - t0
        try:
            d = json.loads(report.read_text())
        except (OSError, ValueError):
            return {"status": "unparsable", "exit": p.returncode, "stderr": p.stderr[-1500:]}
        t, rss = d.get("timing", {}), d.get("rss_kib", {})
        sc = d.get("scale", {})
        return {"status": d.get("status"), "verdict": d.get("verdict"), "exit": p.returncode, "wall_s": wall,
                "total_ms": t.get("total_ms"), "resolve_ms": t.get("seed_ms"), "entry_ms": t.get("load_and_entry_ms"),
                "rss_after_entry_mib": rss.get("after_entry", 0) / 1024, "hwm_mib": rss.get("hwm", 0) / 1024,
                "load1": os.getloadavg()[0]}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", required=True); ap.add_argument("--server-jar", required=True)
    ap.add_argument("--fabric-api", required=True); ap.add_argument("--packs", required=True)
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--profile", default="lowmem,default"); ap.add_argument("--out", required=True)
    ap.add_argument("--result", required=True); ap.add_argument("--timeout", type=float, default=600)
    ap.add_argument("--prior-settle", help="a previous --result: its refusals are applied up front")
    ap.add_argument("--decaf-bin"); ap.add_argument("--decaf-cp"); ap.add_argument("--decaf-facts")
    a = ap.parse_args()
    b = Bench(a)
    b.out.mkdir(parents=True, exist_ok=True)
    log = lambda t: print(t, file=sys.stderr, flush=True)
    result = {"cells": {}, "decaf": {}, "load": [], "machine": os.uname().nodename, "cpus": os.cpu_count(),
              "settle": {}}
    # One world generated once (no mods but Fabric API) and copied into every launch, so every cell loads an
    # existing world instead of generating one.
    d = b.server_dir(0, [], None)
    r = b.launch(d, PROFILES["default"])
    log(f"worldgen: {r['done']} exit {r['exit']}")
    if not r["done"]:
        print(r["log"][-3000:], file=sys.stderr); sys.exit(1)
    world = b.out / "world-base"
    shutil.rmtree(world, ignore_errors=True); shutil.copytree(d / "world", world)
    full = {n: [Path(l.strip()) for l in (Path(a.packs) / f"pack{n}.txt").read_text().splitlines()]
            for n in (10, 23, 50, 200)}
    known = {}
    if a.prior_settle:
        for v in json.load(open(a.prior_settle))["settle"].values():
            known.update(dict(v["refused"]))
    sets = {"10": full[10], "23": full[23], "50": full[50], "200": full[200]}
    for n in (10, 23, 50, 200):
        pre = [(j.name, known[j.name]) for j in full[n] if j.name in known]
        acc, refused, loaded = settle(b, n, [j for j in full[n] if j.name not in known], world, log)
        known.update(dict(refused))
        result["settle"][str(n)] = {"requested": n, "accepted": len(acc), "refused": pre + refused,
                                    "mods_loaded_by_fabric": loaded}
        log(f"settle n={n}: accepted {len(acc)} of {n}, refused {len(pre) + len(refused)}")
        if len(acc) != n:
            sets[f"{n}a"] = acc
        (b.out / f"accepted-{n}.txt").write_text("".join(f"{j}\n" for j in acc))
    vanilla = {"0": []} | {k: v for k, v in sets.items() if k in ("10", "23") or k.endswith("a")}
    decaf_sets = dict(sets)
    profiles = a.profile.split(",")
    for k in vanilla:
        for prof in profiles:
            result["cells"][f"{k}/{prof}"] = []
    ctx = Decaf(a, b.out) if a.decaf_bin else None
    if ctx:
        ctx.__enter__()
    try:
        for rep in range(-1, a.reps):  # rep -1 primes (cold .fabric, file cache) and is not recorded
            for k, jars in vanilla.items():
                for prof in profiles:
                    d = b.server_dir(k, jars, world)
                    r = b.launch(d, PROFILES[prof], a.timeout)
                    log(f"vanilla {k} {prof} rep{rep}: init {r['init'] and round(r['init']['ms'])} ms/"
                        f"{r['init'] and round(r['init']['rss_mib'])} MiB done {r['done'] and round(r['done']['ms'])} ms/"
                        f"{r['done'] and round(r['done']['rss_mib'])} MiB exit {r['exit']} load {os.getloadavg()[0]:.1f}")
                    if not (r["init"] and r["done"]):
                        (b.out / f"fail-{k}-{prof}-{rep}.log").write_text(r["log"])
                    if rep >= 0:
                        (b.out / "logs").mkdir(exist_ok=True)
                        if rep == 0:
                            (b.out / "logs" / f"{k}-{prof}.log").write_text(r["log"])
                        r.pop("log"); r["load1"] = os.getloadavg()[0]
                        result["cells"][f"{k}/{prof}"].append(r)
            if ctx:
                for k, jars in decaf_sets.items():
                    ctx.clear()
                    for cache in ("cold", "warm"):
                        r = ctx.run(jars, a.timeout)
                        log(f"decaf {k} {cache} rep{rep}: {r.get('status')} total {r.get('total_ms') and round(r['total_ms'])} ms "
                            f"rss {r.get('rss_after_entry_mib') and round(r['rss_after_entry_mib'])} MiB load {os.getloadavg()[0]:.1f}")
                        if rep >= 0:
                            result["decaf"].setdefault(f"{k}/{cache}", []).append(r)
            result["load"].append(os.getloadavg())
    finally:
        if ctx:
            ctx.__exit__()
    Path(a.result).write_text(json.dumps(result, indent=1))


if __name__ == "__main__":
    main()
