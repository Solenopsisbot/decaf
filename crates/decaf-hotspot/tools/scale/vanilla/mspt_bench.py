#!/usr/bin/env python3
"""In-game tick speed (MSPT) and refreshed memory/time comparison:
Vanilla Fabric 0.20.1 + Mojang 26.3, Sunrise dedicated server (unmodded, or an optional
integrated Sunrise+Decaf binary), and Decaf-on-HotSpot standalone.

Everything game-side runs under `unshare -rn` (no network namespace; loopback only for
Sunrise's local control socket). No Mojang services are contacted; every server log is
audited for `services` / Mojang hosts and any successful connection aborts the run.

Workload (0 players, identical across Vanilla Fabric and Sunrise):
  - Fixed seed 1234, view-distance=10, simulation-distance=10, difficulty=easy,
    online-mode=false, white-list=false, pause-when-empty-seconds=0.
  - Pre-generated world copied fresh before every launch.
  - Phase A (idle spawn chunks): 20 s warmup after Done, then 10 x 5 s `/tick query`
    samples (1,000 ticks at 20 TPS), plus RSS/HWM at Done and Done + 60 s.
  - Phase B (forceloaded 9x9 = 81 chunks): `forceload add -64 -64 64 64`, 20 s warmup,
    then 10 x 5 s `/tick query` samples (1,000 ticks), plus chunk count and end RSS/HWM.

Subcommands:
  census        One-shot Decaf check on fabric-api, settled-186, greedy-188, settled-198.
                Exits non-zero if settled-186 or greedy-188 does not boot.
  verify        Shortened end-to-end dry run (Vanilla 0-mod, Sunrise 0-mod, services audit,
                disk check).
  bench         Full interleaved benchmark (rep -1 priming to Done, then --reps measured).
                Pass --integrated-sunrise-dir to also benchmark an integrated Sunrise+Decaf
                binary on the same workload when the in-game integration lands.
  table         Render Markdown tables from a saved result JSON.
  _sunrise-once Internal helper invoked inside `unshare -rn` with loopback up.
"""
import argparse
import json
import os
import re
import shutil
import signal
import statistics as st
import subprocess
import sys
import threading
import time
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[4] / "tools"))
import vanilla_bench as vb  # noqa: E402

vb.PROFILES["lowmem768"] = [f.replace("-Xmx512m", "-Xmx768m") for f in vb.LOWMEM.split()]

log = lambda msg: print(msg, file=sys.stderr, flush=True)

# Tick query output lines (identical format in Vanilla 26.3 TickCommand and Sunrise cmd_tick):
#   Average time per tick: 1.2ms
#   Percentiles: P50: 1.1ms P95: 1.8ms P99: 2.3ms, sample: 100
TICK_AVERAGE_RE = re.compile(r"Average time per tick:\s*([0-9]+(?:\.[0-9]+)?)\s*ms")
TICK_PERCENTILES_RE = re.compile(
    r"P50:\s*([0-9]+(?:\.[0-9]+)?)\s*ms\s+"
    r"P95:\s*([0-9]+(?:\.[0-9]+)?)\s*ms\s+"
    r"P99:\s*([0-9]+(?:\.[0-9]+)?)\s*ms"
    r"(?:[.,]\s*sample:\s*(\d+))?",
    re.I,
)
FORCELOAD_COUNT_RE = re.compile(
    r"(?:There are\s+(\d+)\s+force[- ]?loaded chunks?|(\d+)\s+force[- ]?loaded chunks?|"
    r"Marked\s+(\d+)\s+chunks?\b|No force[- ]?loaded chunks)",
    re.I,
)
DONE_RE = re.compile(r"\]: Done \(([\d.]+)s\)")

# Mandatory services / Mojang host audit patterns.
SERVICES_MATCH_RE = re.compile(
    r"services|minecraftservices|sessionserver|api\.mojang\.com|authserver\.mojang\.com",
    re.I,
)
SERVICES_BLOCKED_RE = re.compile(
    r"Failed to request|Failed to read from|MinecraftClientException|"
    r"Services are unavailable|UnknownHostException|Couldn'?t fetch|Unable to fetch|"
    r"ConnectException|NoRouteToHostException|Network is unreachable|"
    r"dns error|failed to lookup|Name or service not known|Temporary failure in name resolution|"
    r"connection refused|error sending request|offline",
    re.I,
)
SERVICES_SUCCESS_RE = re.compile(
    r"(?:fetched|loaded|received|refreshed|downloaded)\s+(?:minecraft\s+)?services\s+public\s+key|"
    r"https?://[^\s]*(?:minecraftservices\.com|mojang\.com)[^\s]*\s+(?:200|OK)\b|"
    r"Connected to [^\s]*(?:minecraftservices\.com|mojang\.com)",
    re.I,
)

# Server properties identical across Vanilla Fabric and Sunrise.
# pause-when-empty-seconds=0 is mandatory so 0-player servers do not pause at 60 s.
SERVER_PROPS = {
    "online-mode": "false",
    "server-port": "25565",
    "motd": "bench",
    "enable-status": "false",
    "enable-query": "false",
    "level-seed": "1234",
    "spawn-protection": "0",
    "view-distance": "10",
    "simulation-distance": "10",
    "difficulty": "easy",
    "white-list": "false",
    "pause-when-empty-seconds": "0",
}

FORCELOAD_CMD = "forceload add -64 -64 64 64"  # 9x9 = 81 chunks around (0, 0)

TABLE_HEADER_BANNER = (
    "Note: Decaf mods do not tick inside Sunrise yet — the in-game HotSpot engine is "
    "still a single-jar entrypoint-only skeleton (docs/hotspot/mod-integration.md). "
    "Sunrise (0 mods) and Decaf (standalone) are shown separately and must NOT be summed."
)


def parse_tick_query(lines):
    """Parse `/tick query` console output lines into a dict, or None if incomplete."""
    avg = None
    pct = None
    sample = None
    for line in lines:
        if avg is None:
            m = TICK_AVERAGE_RE.search(line)
            if m:
                avg = float(m.group(1))
        if pct is None:
            m = TICK_PERCENTILES_RE.search(line)
            if m:
                pct = (float(m.group(1)), float(m.group(2)), float(m.group(3)))
                sample = int(m.group(4)) if m.group(4) else None
    if avg is None or pct is None:
        return None
    return {
        "average": avg,
        "p50": pct[0],
        "p95": pct[1],
        "p99": pct[2],
        "sample": sample,
    }


def parse_forceload_query(lines):
    """Parse `/forceload query` output into an integer chunk count, or None."""
    for line in lines:
        m = FORCELOAD_COUNT_RE.search(line)
        if m:
            for g in m.groups():
                if g is not None:
                    return int(g)
            if "no force" in line.lower():
                return 0
    return None


def audit_services(log_text: str, engine: str) -> dict:
    """Audit a server log for Mojang/Services activity.

    Any line indicating a successful connection to a Mojang host or fetched Services key
    sets `ok=False`, which aborts the run.
    """
    matches = []
    blocked = []
    suspicious = []
    for raw in log_text.splitlines():
        if not SERVICES_MATCH_RE.search(raw):
            continue
        line = raw.strip()
        matches.append(line)
        if SERVICES_SUCCESS_RE.search(line):
            suspicious.append(line)
        elif SERVICES_BLOCKED_RE.search(line):
            blocked.append(line)
        elif re.search(r"minecraftservices\.com|sessionserver|api\.mojang\.com|authserver\.mojang\.com", line, re.I):
            # Benign config/URL echo vs real network activity: flag unless clearly blocked or local config echo.
            if not re.search(r"Environment\[discoveryUrl=|property|config|disabled|skipping|offline", line, re.I):
                suspicious.append(line)
    return {
        "engine": engine,
        "ok": len(suspicious) == 0,
        "match_count": len(matches),
        "blocked_count": len(blocked),
        "blocked_lines": blocked[:10],
        "suspicious_lines": suspicious[:10],
    }


def summarize_phase(samples):
    """Aggregate a list of `/tick query` dicts from one run phase."""
    valid = [s for s in samples if s is not None]
    if not valid:
        return None
    return {
        "windows": len(valid),
        "ticks_approx": sum((s.get("sample") or 100) for s in valid),
        "average": round(st.fmean(s["average"] for s in valid), 3),
        "p50": round(st.fmean(s["p50"] for s in valid), 3),
        "p95": round(st.fmean(s["p95"] for s in valid), 3),
        "p99": round(st.fmean(s["p99"] for s in valid), 3),
        "worst_p99": round(max(s["p99"] for s in valid), 3),
        "raw": valid,
    }


def proc_smaps_pss(pid: int):
    """Read Pss and Pss_Anon (KiB) from /proc/<pid>/smaps_rollup."""
    pss = pss_anon = None
    try:
        for line in open(f"/proc/{pid}/smaps_rollup"):
            if line.startswith("Pss:"):
                pss = int(re.sub(r"\D", "", line))
            elif line.startswith("Pss_Anon:"):
                pss_anon = int(re.sub(r"\D", "", line))
    except OSError:
        pass
    return pss, pss_anon


def proc_rss_hwm(pid: int):
    """Read VmRSS and VmHWM (MiB) from /proc/<pid>/status."""
    rss = vb.vmstat(pid, "VmRSS")
    hwm = vb.vmstat(pid, "VmHWM")
    return (round(rss / 1024, 2) if rss is not None else None,
            round(hwm / 1024, 2) if hwm is not None else None)


def find_child_by_comm(ppid: int, comm: str):
    """Find a direct child process of ppid whose /proc/<pid>/comm equals `comm`."""
    try:
        for entry in os.listdir("/proc"):
            if not entry.isdigit():
                continue
            pid = int(entry)
            try:
                stat = Path(f"/proc/{pid}/stat").read_text()
                # Format: pid (comm) state ppid ...
                rparen = stat.rfind(")")
                name = stat[stat.find("(") + 1:rparen]
                fields = stat[rparen + 2:].split()
                if int(fields[1]) == ppid and name == comm:
                    return pid
            except OSError:
                continue
    except OSError:
        pass
    return None


def terminate_process(p: subprocess.Popen, stop_cmd="stop\n", graceful_s=15.0):
    """Send graceful stop, then SIGTERM, then SIGKILL so hangs never burn 600 s."""
    if p.poll() is not None:
        return
    try:
        if p.stdin:
            p.stdin.write(stop_cmd)
            p.stdin.flush()
    except OSError:
        pass
    deadline = time.time() + graceful_s
    while p.poll() is None and time.time() < deadline:
        time.sleep(0.1)
    if p.poll() is None:
        try:
            p.send_signal(signal.SIGTERM)
        except OSError:
            pass
        deadline = time.time() + 5.0
        while p.poll() is None and time.time() < deadline:
            time.sleep(0.1)
    if p.poll() is None:
        try:
            p.kill()
        except OSError:
            pass


def jar_meta(jar: Path) -> dict:
    with zipfile.ZipFile(jar) as z:
        return json.loads(z.read("fabric.mod.json").decode("utf-8-sig"), strict=False)


class VanillaRunner:
    """Runs Vanilla Fabric 0.20.1 + Mojang 26.3 under `unshare -rn`, reusing one `.fabric` cache."""

    def __init__(self, args):
        self.a = args
        self.out = Path(args.out).resolve()
        self.lib = Path(args.lib).resolve()
        self.cp = ":".join(str(p) for p in sorted(self.lib.glob("*.jar")))
        self.manifest = json.loads(Path(args.manifest).read_text())
        self.jar = {m["slug"]: Path(args.jars).resolve() / m["filename"] for m in self.manifest["mods"]}
        self.meta = {s: jar_meta(j) for s, j in self.jar.items()}
        self.shared_dir = self.out / "srv-vanilla"

    def probe_jar(self, ids, path: Path):
        loader = next(self.lib.glob("fabric-loader-*.jar"))
        subprocess.run([sys.executable, str(HERE / "build_probe.py"), str(path), str(loader), *ids], check=True)

    def prepare(self, slugs, world: Path | None) -> Path:
        """Prepare the single shared server directory (keeping `.fabric` cache across cells)."""
        d = self.shared_dir
        d.mkdir(parents=True, exist_ok=True)
        shutil.rmtree(d / "mods", ignore_errors=True)
        (d / "mods").mkdir(parents=True)
        for s in slugs:
            (d / "mods" / self.jar[s].name).symlink_to(self.jar[s])
        self.probe_jar([self.meta[s]["id"] for s in slugs], d / "mods" / "zz_lastinit.jar")
        (d / "eula.txt").write_text("eula=true\n")
        (d / "server.properties").write_text("".join(f"{k}={v}\n" for k, v in SERVER_PROPS.items()))
        (d / "fabric-server-launcher.properties").write_text(f"serverJar={Path(self.a.server_jar).resolve()}\n")
        shutil.rmtree(d / "world", ignore_errors=True)
        if world:
            shutil.copytree(world, d / "world")
        return d

    def ensure_world(self) -> Path:
        world = self.out / "world-vanilla-base"
        if world.exists():
            return world
        log("vanilla: generating base world (seed 1234, fabric-api only)...")
        d = self.prepare(["fabric-api"], None)
        res = self.launch(d, vb.PROFILES["default"], measure_mspt=False, timeout=self.a.timeout)
        if not res["done"]:
            sys.exit("vanilla worldgen failed:\n" + res["log"][-3000:])
        if not res["services_audit"]["ok"]:
            sys.exit(f"SERVICES AUDIT FAILED during worldgen: {res['services_audit']}")
        shutil.copytree(d / "world", world)
        return world

    def launch(self, d: Path, flags, measure_mspt=True, warmup_s=20, samples=10, interval_s=5, timeout=600):
        cmd = ["unshare", "-rn", "--", vb.JAVA, *flags, "-cp", self.cp, vb.MAIN, "nogui"]
        t0 = time.time()
        p = subprocess.Popen(
            cmd, cwd=d, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, errors="replace", bufsize=1,
        )
        lines = []
        lock = threading.Lock()
        done_ev = threading.Event()
        res = {
            "init": None,
            "done": None,
            "idle_60s": None,
            "phase_a": None,
            "phase_b": None,
            "forceload_chunks": None,
            "end_rss_mib": None,
            "end_hwm_mib": None,
            "paused_seen": False,
        }

        def count_lines():
            with lock:
                return len(lines)

        def lines_since(idx):
            with lock:
                return list(lines[idx:])

        def send_cmd(text):
            try:
                p.stdin.write(text + "\n")
                p.stdin.flush()
                return True
            except OSError:
                return False

        def query_tick(wait_s=5.0):
            start = count_lines()
            if not send_cmd("tick query"):
                return None
            deadline = time.time() + wait_s
            while time.time() < deadline and p.poll() is None:
                parsed = parse_tick_query(lines_since(start))
                if parsed is not None:
                    return parsed
                time.sleep(0.05)
            return parse_tick_query(lines_since(start))

        def reader():
            for line in p.stdout:
                now = time.time()
                with lock:
                    lines.append(line)
                if "Server empty for" in line and "pausing" in line:
                    res["paused_seen"] = True
                if "LASTINIT" in line and res["init"] is None:
                    m = dict(kv.split("=") for kv in line.split()[1:] if "=" in kv)
                    res["init"] = {
                        "ms": round(float(m["epoch_ms"]) - t0 * 1000, 1),
                        "uptime_ms": int(m["uptime_ms"]),
                        "rss_mib": round(int(m["rss_kb"]) / 1024, 2),
                        "hwm_mib": round(int(m["hwm_kb"]) / 1024, 2),
                    }
                if res["done"] is None:
                    m = DONE_RE.search(line)
                    if m:
                        rss, hwm = proc_rss_hwm(p.pid)
                        res["done"] = {
                            "ms": round((now - t0) * 1000, 1),
                            "rss_mib": rss,
                            "hwm_mib": hwm,
                            "server_s": float(m.group(1)),
                        }
                        done_ev.set()

        th = threading.Thread(target=reader, daemon=True)
        th.start()

        # Wait for Done or process exit/timeout
        boot_deadline = t0 + min(timeout, 300)
        while not done_ev.is_set() and p.poll() is None and time.time() < boot_deadline:
            time.sleep(0.05)

        if done_ev.is_set() and p.poll() is None:
            done_t = time.time()
            if measure_mspt:
                # Phase A: Idle spawn chunks
                # Track Done+60s RSS while running Phase A warmup + samples
                idle60_recorded = False

                def maybe_record_idle60():
                    nonlocal idle60_recorded
                    if not idle60_recorded and time.time() - done_t >= 60.0 and p.poll() is None:
                        rss, hwm = proc_rss_hwm(p.pid)
                        res["idle_60s"] = {"rss_mib": rss, "hwm_mib": hwm, "at_s": round(time.time() - done_t, 1)}
                        idle60_recorded = True

                # Warmup Phase A
                w_end = done_t + warmup_s
                while time.time() < w_end and p.poll() is None:
                    maybe_record_idle60()
                    time.sleep(0.2)

                # Sample Phase A: `samples` non-overlapping windows spaced `interval_s` apart
                phase_a_samples = []
                for i in range(samples):
                    target_t = w_end + (i + 1) * interval_s
                    while time.time() < target_t and p.poll() is None:
                        maybe_record_idle60()
                        time.sleep(0.1)
                    if p.poll() is not None:
                        break
                    maybe_record_idle60()
                    phase_a_samples.append(query_tick())
                # If warmup + samples*interval < 60 s (e.g. shortened verify), sample now if not recorded
                if not idle60_recorded and p.poll() is None:
                    rss, hwm = proc_rss_hwm(p.pid)
                    res["idle_60s"] = {"rss_mib": rss, "hwm_mib": hwm, "at_s": round(time.time() - done_t, 1)}
                res["phase_a"] = summarize_phase(phase_a_samples)

                # Phase B: 9x9 = 81 forceloaded chunks
                if p.poll() is None:
                    send_cmd(FORCELOAD_CMD)
                    fl_end = time.time() + warmup_s
                    while time.time() < fl_end and p.poll() is None:
                        time.sleep(0.2)
                    if p.poll() is None:
                        q_start = count_lines()
                        send_cmd("forceload query")
                        time.sleep(0.5)
                        res["forceload_chunks"] = parse_forceload_query(lines_since(q_start))
                    phase_b_samples = []
                    for i in range(samples):
                        target_t = fl_end + (i + 1) * interval_s
                        while time.time() < target_t and p.poll() is None:
                            time.sleep(0.1)
                        if p.poll() is not None:
                            break
                        phase_b_samples.append(query_tick())
                    res["phase_b"] = summarize_phase(phase_b_samples)
                    if p.poll() is None:
                        res["end_rss_mib"], res["end_hwm_mib"] = proc_rss_hwm(p.pid)

            terminate_process(p, "stop\n", graceful_s=15.0)
        elif p.poll() is None:
            res["timeout"] = True
            terminate_process(p, "stop\n", graceful_s=5.0)

        p.wait()
        th.join(5)
        res["exit"] = p.returncode
        res["wall_s"] = round(time.time() - t0, 2)
        full_log = "".join(lines)
        res["log"] = full_log
        m = re.search(r"Loading (\d+) mods", full_log)
        res["mods_loaded"] = int(m.group(1)) if m else None
        res["oom_lines"] = [l.strip() for l in full_log.splitlines() if "OutOfMemoryError" in l][:5]
        res["services_audit"] = audit_services(full_log, "vanilla")
        return res


def sunrise_once_in_netns(args):
    """Executed INSIDE `unshare -rn` with loopback `lo` brought up.

    Because both `sunrise-server run` and `sunrise-server status --json` run inside this
    same isolated network namespace, loopback 127.0.0.1 control queries work while zero
    external network interfaces exist.
    """
    srv_bin = Path(args.sunrise_dir) / "sunrise-server"
    run_dir = Path(args.run_dir).resolve()
    env = dict(os.environ)
    env["HOME"] = str(run_dir / "home")
    env["XDG_CONFIG_HOME"] = str(run_dir / "xdg-config")
    env["XDG_DATA_HOME"] = str(run_dir / "xdg-data")
    env["XDG_CACHE_HOME"] = str(run_dir / "xdg-cache")
    env["SUNRISE_HOME"] = str(run_dir / "sunrise-home")
    for k in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "SUNRISE_HOME"):
        Path(env[k]).mkdir(parents=True, exist_ok=True)
    for kv in args.extra_env or []:
        k, _, v = kv.partition("=")
        if k:
            env[k] = v

    t0 = time.time()
    p = subprocess.Popen(
        [str(srv_bin), "--dir", str(run_dir), "run"],
        cwd=run_dir,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
        bufsize=1,
        env=env,
    )
    lines = []
    lock = threading.Lock()
    done_ev = threading.Event()
    res = {
        "done": None,
        "done_1s": None,
        "idle_60s": None,
        "phase_a": None,
        "phase_b": None,
        "status_a": None,
        "status_b": None,
        "forceload_chunks": None,
        "end_engine": None,
        "paused_seen": False,
    }

    def count_lines():
        with lock:
            return len(lines)

    def lines_since(idx):
        with lock:
            return list(lines[idx:])

    def send_cmd(text):
        try:
            p.stdin.write(text + "\n")
            p.stdin.flush()
            return True
        except OSError:
            return False

    def engine_mem():
        ep = find_child_by_comm(p.pid, "sunrise-client")
        if ep is None:
            return None
        rss, hwm = proc_rss_hwm(ep)
        pss, pss_anon = proc_smaps_pss(ep)
        sup_rss, _ = proc_rss_hwm(p.pid)
        return {
            "engine_pid": ep,
            "rss_mib": rss,
            "hwm_mib": hwm,
            "pss_mib": round(pss / 1024, 2) if pss is not None else None,
            "pss_anon_mib": round(pss_anon / 1024, 2) if pss_anon is not None else None,
            "supervisor_rss_mib": sup_rss,
        }

    def status_json():
        try:
            cp = subprocess.run(
                [str(srv_bin), "--dir", str(run_dir), "status", "--json"],
                capture_output=True, text=True, timeout=10, env=env,
            )
            if cp.returncode == 0 and cp.stdout.strip():
                return json.loads(cp.stdout)
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
        return None

    def query_tick(wait_s=5.0):
        start = count_lines()
        if not send_cmd("tick query"):
            return None
        deadline = time.time() + wait_s
        while time.time() < deadline and p.poll() is None:
            parsed = parse_tick_query(lines_since(start))
            if parsed is not None:
                return parsed
            time.sleep(0.05)
        return parse_tick_query(lines_since(start))

    def reader():
        for line in p.stdout:
            now = time.time()
            with lock:
                lines.append(line)
            if "Server empty for" in line and "pausing" in line:
                res["paused_seen"] = True
            if res["done"] is None:
                m = DONE_RE.search(line)
                if m:
                    res["done"] = {
                        "ms": round((now - t0) * 1000, 1),
                        "server_s": float(m.group(1)),
                    }
                    done_ev.set()

    th = threading.Thread(target=reader, daemon=True)
    th.start()

    boot_deadline = t0 + min(args.timeout, 180)
    while not done_ev.is_set() and p.poll() is None and time.time() < boot_deadline:
        time.sleep(0.05)

    if done_ev.is_set() and p.poll() is None:
        done_t = time.time()
        time.sleep(1.0)
        res["done_1s"] = engine_mem()

        if args.measure_mspt:
            idle60_recorded = False

            def maybe_record_idle60():
                nonlocal idle60_recorded
                if not idle60_recorded and time.time() - done_t >= 60.0 and p.poll() is None:
                    m = engine_mem() or {}
                    m["at_s"] = round(time.time() - done_t, 1)
                    res["idle_60s"] = m
                    idle60_recorded = True

            w_end = done_t + args.warmup_s
            while time.time() < w_end and p.poll() is None:
                maybe_record_idle60()
                time.sleep(0.2)

            phase_a_samples = []
            for i in range(args.samples):
                target_t = w_end + (i + 1) * args.interval_s
                while time.time() < target_t and p.poll() is None:
                    maybe_record_idle60()
                    time.sleep(0.1)
                if p.poll() is not None:
                    break
                maybe_record_idle60()
                phase_a_samples.append(query_tick())
            if not idle60_recorded and p.poll() is None:
                m = engine_mem() or {}
                m["at_s"] = round(time.time() - done_t, 1)
                res["idle_60s"] = m
            res["phase_a"] = summarize_phase(phase_a_samples)
            st_a = status_json()
            if st_a:
                game = st_a.get("sample", {}).get("game", {})
                res["status_a"] = {
                    "tps": game.get("tps"),
                    "mspt": game.get("mspt"),
                    "chunks": game.get("chunks"),
                    "paused": game.get("paused"),
                    "levels": game.get("levels"),
                }
                if game.get("paused") is True:
                    res["paused_seen"] = True

            # Phase B: 9x9 = 81 forceloaded chunks
            if p.poll() is None:
                send_cmd(FORCELOAD_CMD)
                fl_end = time.time() + args.warmup_s
                while time.time() < fl_end and p.poll() is None:
                    time.sleep(0.2)
                if p.poll() is None:
                    q_start = count_lines()
                    send_cmd("forceload query")
                    time.sleep(0.5)
                    res["forceload_chunks"] = parse_forceload_query(lines_since(q_start))
                phase_b_samples = []
                for i in range(args.samples):
                    target_t = fl_end + (i + 1) * args.interval_s
                    while time.time() < target_t and p.poll() is None:
                        time.sleep(0.1)
                    if p.poll() is not None:
                        break
                    phase_b_samples.append(query_tick())
                res["phase_b"] = summarize_phase(phase_b_samples)
                st_b = status_json()
                if st_b:
                    game = st_b.get("sample", {}).get("game", {})
                    res["status_b"] = {
                        "tps": game.get("tps"),
                        "mspt": game.get("mspt"),
                        "chunks": game.get("chunks"),
                        "paused": game.get("paused"),
                        "levels": game.get("levels"),
                    }
                    if game.get("paused") is True:
                        res["paused_seen"] = True
                res["end_engine"] = engine_mem()

        terminate_process(p, "stop\n", graceful_s=15.0)
        # Ensure child engine is gone too
        ep = find_child_by_comm(p.pid, "sunrise-client")
        if ep is not None:
            try:
                os.kill(ep, signal.SIGKILL)
            except OSError:
                pass
    elif p.poll() is None:
        res["timeout"] = True
        terminate_process(p, "stop\n", graceful_s=5.0)

    p.wait()
    th.join(5)
    res["exit"] = p.returncode
    res["wall_s"] = round(time.time() - t0, 2)
    full_log = "".join(lines)
    res["services_audit"] = audit_services(full_log, args.label)
    Path(args.log_file).write_text(full_log)
    Path(args.result_file).write_text(json.dumps(res, indent=1))


class SunriseRunner:
    """Runs Sunrise dedicated server (unmodded, or optional integrated Sunrise+Decaf) inside `unshare -rn`."""

    def __init__(self, out: Path, sunrise_dir: Path, resources_dir: Path, label="sunrise",
                 mods_jars=None, extra_env=None, timeout=600):
        self.out = out.resolve()
        self.sunrise_dir = sunrise_dir.resolve()
        self.resources_dir = resources_dir.resolve()
        self.label = label
        self.mods_jars = list(mods_jars or [])
        self.extra_env = list(extra_env or [])
        self.timeout = timeout
        self.run_dir = self.out / f"srv-{label}"
        self.world_base = self.out / f"world-{label}-base"

    def _prepare_dir(self, world: Path | None):
        d = self.run_dir
        shutil.rmtree(d, ignore_errors=True)
        d.mkdir(parents=True)
        (d / "eula.txt").write_text("eula=true\n")
        props_path = d / "server.properties"
        props_path.write_text("".join(f"{k}={v}\n" for k, v in SERVER_PROPS.items()))
        # Import server.properties into server.toml under unshare -rn
        srv_bin = self.sunrise_dir / "sunrise-server"
        env = dict(os.environ, HOME=str(d / "home"), XDG_CONFIG_HOME=str(d / "xdg-config"),
                   XDG_DATA_HOME=str(d / "xdg-data"), XDG_CACHE_HOME=str(d / "xdg-cache"),
                   SUNRISE_HOME=str(d / "sunrise-home"))
        for k in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "SUNRISE_HOME"):
            Path(env[k]).mkdir(parents=True, exist_ok=True)
        subprocess.run(
            ["unshare", "-rn", "--", str(srv_bin), "--dir", str(d), "import", str(props_path)],
            check=True, capture_output=True, text=True, env=env,
        )
        toml_path = d / "server.toml"
        text = toml_path.read_text()
        # Disable web panel; point resources read-only at prepared-3d34; low_memory = false.
        text = re.sub(r'(?m)^bind = "127\.0\.0\.1:8130"', 'bind = ""', text)
        text = re.sub(r'(?m)^resources = ".*"', f'resources = "{self.resources_dir}"', text)
        text = re.sub(r'(?m)^low_memory = .*', 'low_memory = false', text)
        text = re.sub(r'(?m)^restart_on_crash = .*', 'restart_on_crash = false', text)
        # Ensure pause-when-empty-seconds = "0" is under [properties]
        if "pause-when-empty-seconds" not in text:
            text = re.sub(r'(?m)^\[properties\]\s*$', '[properties]\npause-when-empty-seconds = "0"', text)
        toml_path.write_text(text)

        if self.mods_jars:
            mods_dir = d / "mods"
            mods_dir.mkdir(exist_ok=True)
            for j in self.mods_jars:
                p = Path(j).resolve()
                (mods_dir / p.name).symlink_to(p)

        if world and world.exists():
            shutil.copytree(world, d / "world")
        return d

    def _run(self, measure_mspt, warmup_s, samples, interval_s, log_file: Path):
        result_file = self.run_dir / "once-result.json"
        cmd = [
            "unshare", "-rn", "--", "bash", "-c",
            'ip link set lo up && exec "$@"', "--",
            sys.executable, str(Path(__file__).resolve()), "_sunrise-once",
            "--sunrise-dir", str(self.sunrise_dir),
            "--run-dir", str(self.run_dir),
            "--label", self.label,
            "--warmup-s", str(warmup_s),
            "--samples", str(samples),
            "--interval-s", str(interval_s),
            "--timeout", str(self.timeout),
            "--log-file", str(log_file),
            "--result-file", str(result_file),
        ]
        if measure_mspt:
            cmd.append("--measure-mspt")
        for kv in self.extra_env:
            cmd.extend(["--extra-env", kv])
        subprocess.run(cmd, check=True)
        return json.loads(result_file.read_text())

    def ensure_world(self) -> Path:
        if self.world_base.exists():
            return self.world_base
        log(f"{self.label}: generating base world (seed 1234)...")
        self._prepare_dir(None)
        log_file = self.out / f"worldgen-{self.label}.log"
        res = self._run(measure_mspt=False, warmup_s=0, samples=0, interval_s=5, log_file=log_file)
        if not res["done"]:
            sys.exit(f"{self.label} worldgen failed:\n" + log_file.read_text()[-3000:])
        if not res["services_audit"]["ok"]:
            sys.exit(f"SERVICES AUDIT FAILED during {self.label} worldgen: {res['services_audit']}")
        shutil.copytree(self.run_dir / "world", self.world_base)
        return self.world_base

    def launch(self, measure_mspt=True, warmup_s=20, samples=10, interval_s=5, log_file: Path | None = None):
        world = self.ensure_world()
        self._prepare_dir(world)
        lf = log_file or (self.out / f"{self.label}-last.log")
        return self._run(measure_mspt=measure_mspt, warmup_s=warmup_s, samples=samples,
                         interval_s=interval_s, log_file=lf)


class DecafRunner:
    """Runs standalone `decaf-hotspot` under `unshare -rn` with private HOME & real resolver."""

    def __init__(self, args):
        import hotspot_pack_bench as hp  # noqa: E402
        self.hp = hp
        self.a = args
        self.out = Path(args.out).resolve()
        self.home = self.out / "decaf-home"
        self.home.mkdir(parents=True, exist_ok=True)
        self.manifest = json.loads(Path(args.manifest).read_text())
        self.jar = {m["slug"]: Path(args.jars).resolve() / m["filename"] for m in self.manifest["mods"]}
        self.env_patch = {
            "HOME": str(self.home),
            "JAVA_HOME": str(Path(vb.JAVA).parent.parent),
            "LD_LIBRARY_PATH": str(Path(vb.JAVA).parent.parent / "lib/server"),
            "DECAF_FABRIC_RESOLVER_CP": args.resolver_cp,
        }
        os.environ.update(self.env_patch)
        dargs = argparse.Namespace(bin=args.decaf_bin, cp=args.decaf_cp, facts=args.decaf_facts, timeout=args.timeout)
        self.hs = hp.HotSpot(dargs, self.out / "decaf-work")

    def clear_cache(self):
        self.hs.clear_cache()

    def launch_pack(self, slugs, label: str, gc_log: Path):
        os.environ.update(self.env_patch)
        jars = [str(self.jar[s]) for s in slugs]
        rep_json = self.hs.launch(jars, label=label, gc_log=gc_log)
        row = self.hp.hotspot_row(rep_json)
        row.update(self.hp.gc_row(gc_log))
        row["load1"] = os.getloadavg()[0]
        row["error"] = rep_json.get("error")
        row["stage"] = rep_json.get("stage")
        row["booted"] = bool(rep_json.get("booted"))
        return row, rep_json

    def tick_bench(self, listener="StartLevelTick", tick_loop="1000,1,0,0,0"):
        """Run decaf-hotspot's built-in --bench-listener microbenchmark on Collective + fabric-api."""
        os.environ.update(self.env_patch)
        report = self.out / "decaf-tick-bench.json"
        report.unlink(missing_ok=True)
        env = dict(
            os.environ,
            DECAF_JVM_PROFILE="lowmem",
            DECAF_SCALE_GC="1",
            LANG="C.UTF-8",
            TZ="UTC",
        )
        env.pop("DECAF_ARCHIVE_MODE", None)
        jars = [str(self.jar["fabric-api"]), str(self.jar["collective"])]
        cmd = [
            "unshare", "-rn", "--", self.a.decaf_bin, "run",
            "--kind", "fabric",
            "--facts", self.a.decaf_facts,
            "--cp", self.a.decaf_cp,
            "--bench-listener", listener,
            "--tick-loop", tick_loop,
            "--report-file", str(report),
            *jars,
        ]
        p = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=180)
        if not report.exists():
            return {"ok": False, "exit": p.returncode, "stderr": p.stderr[-1500:]}
        data = json.loads(report.read_text())
        return {
            "ok": "tick_bench" in data and isinstance(data["tick_bench"], dict),
            "status": data.get("status"),
            "verdict": data.get("verdict"),
            "tick_bench": data.get("tick_bench"),
            "stderr_tail": p.stderr[-400:],
        }


def load_mod_sets(args):
    settled_198 = json.loads(Path(args.settled_json).read_text())["accepted"]
    settled_186 = json.loads(Path(args.settled_greedy_json).read_text())["kept"]
    greedy_188 = json.loads(Path(args.greedy_json).read_text())["kept"]
    return {
        "fabric-api": ["fabric-api"],
        "settled-186": settled_186,
        "greedy-188": greedy_188,
        "settled-198": settled_198,
    }


def cmd_census(args):
    sets = load_mod_sets(args)
    decaf = DecafRunner(args)
    decaf.clear_cache()
    out = {}
    for name in ("fabric-api", "settled-186", "greedy-188", "settled-198"):
        gc_log = Path(args.out) / "census" / f"{name}.gc.log"
        gc_log.parent.mkdir(parents=True, exist_ok=True)
        row, raw = decaf.launch_pack(sets[name], label=f"census-{name}", gc_log=gc_log)
        out[name] = row
        log(
            f"census {name} ({len(sets[name])} jars): booted={row['booted']} status={row['status']} "
            f"total={row['total_ms'] and round(row['total_ms'])}ms rss={row['rss_after_entry_mib']:.1f}MiB "
            f"gc={row['rss_after_gc_mib']:.1f}MiB ep={row['entrypoints']}/{row['failed']}/{row['counted']}/{row['refusals']} "
            f"err={row.get('error')}"
        )
        (Path(args.out) / "census" / f"report-{name}.json").write_text(json.dumps(raw, indent=1))

    tb = decaf.tick_bench()
    out["tick_bench"] = tb
    if tb.get("ok"):
        t = tb["tick_bench"]
        log(
            f"tick_bench ({t.get('listener')}): warm={t.get('warm_ns_per_call_median'):.1f}ns "
            f"from_rust={t.get('fired_from_rust_ns_per_call_median'):.1f}ns "
            f"with_boundary={t.get('fired_from_rust_with_tick_boundary_ns_per_call'):.1f}ns"
        )
    else:
        log(f"tick_bench FAILED: {tb}")

    census_path = Path(args.out) / "census.json"
    census_path.write_text(json.dumps(out, indent=1))
    # Hard gate from coordinator: stop and report if 213e34230 does not boot greedy-188 or settled-186.
    for req in ("settled-186", "greedy-188"):
        if not out[req]["booted"]:
            sys.exit(f"CENSUS GATE FAILED: {req} did not boot on 213e34230 (status={out[req]['status']}, error={out[req].get('error')})")
    log("CENSUS GATE PASSED: both settled-186 and greedy-188 booted cleanly.")


def cmd_verify(args):
    out_dir = Path(args.out).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    # 1. Vanilla 0-mod dry run (shortened warmup=10s, 3 samples x 5s)
    vr = VanillaRunner(args)
    vworld = vr.ensure_world()
    vd = vr.prepare(["fabric-api"], vworld)
    vres = vr.launch(vd, vb.PROFILES["lowmem768"], measure_mspt=True, warmup_s=10, samples=3, interval_s=5)
    log(
        f"verify vanilla floor/lowmem768: done={vres['done']} paused={vres['paused_seen']} "
        f"phase_a={vres['phase_a'] and vres['phase_a']['average']}ms "
        f"phase_b={vres['phase_b'] and vres['phase_b']['average']}ms "
        f"forceload={vres['forceload_chunks']} services={vres['services_audit']}"
    )
    if not vres["services_audit"]["ok"]:
        sys.exit(f"SERVICES AUDIT FAILED (vanilla): {vres['services_audit']}")
    if vres["paused_seen"] or not vres["phase_a"] or not vres["phase_b"]:
        sys.exit("verify vanilla failed: missing phase_a/phase_b or server paused")

    # 2. Sunrise 0-mod dry run
    sr = SunriseRunner(out_dir, Path(args.sunrise_dir), Path(args.sunrise_resources), label="sunrise-0mod")
    sres = sr.launch(measure_mspt=True, warmup_s=10, samples=3, interval_s=5, log_file=out_dir / "verify-sunrise.log")
    log(
        f"verify sunrise 0-mod: done={sres['done']} paused={sres['paused_seen']} "
        f"phase_a={sres['phase_a'] and sres['phase_a']['average']}ms "
        f"phase_b={sres['phase_b'] and sres['phase_b']['average']}ms "
        f"forceload={sres['forceload_chunks']} status_b={sres['status_b']} "
        f"services={sres['services_audit']}"
    )
    if not sres["services_audit"]["ok"]:
        sys.exit(f"SERVICES AUDIT FAILED (sunrise): {sres['services_audit']}")
    if sres["paused_seen"] or not sres["phase_a"] or not sres["phase_b"]:
        sys.exit("verify sunrise failed: missing phase_a/phase_b or server paused")

    # 3. Disk check
    du = subprocess.run(["du", "-sm", str(out_dir)], capture_output=True, text=True, check=True).stdout.strip()
    log(f"verify disk usage: {du} MiB")


def cmd_bench(args):
    out_dir = Path(args.out).resolve()
    out_dir.mkdir(parents=True, exist_ok=True)
    logs_dir = out_dir / "logs"
    logs_dir.mkdir(exist_ok=True)
    sets = load_mod_sets(args)

    vr = VanillaRunner(args)
    vworld = vr.ensure_world()
    sr = SunriseRunner(out_dir, Path(args.sunrise_dir), Path(args.sunrise_resources), label="sunrise-0mod", timeout=args.timeout)
    sr.ensure_world()

    # Optional integrated Sunrise+Decaf runner (one-flag rerun when in-game HotSpot integration lands)
    integrated_sr = None
    if args.integrated_sunrise_dir:
        integrated_slugs = sets["settled-186"]
        integrated_jars = [vr.jar[s] for s in integrated_slugs]
        integrated_sr = SunriseRunner(
            out_dir,
            Path(args.integrated_sunrise_dir),
            Path(args.sunrise_resources),
            label="sunrise-decaf-186",
            mods_jars=integrated_jars,
            extra_env=args.integrated_env or [],
            timeout=args.timeout,
        )
        integrated_sr.ensure_world()

    decaf = DecafRunner(args)

    vanilla_cells = [
        ("floor", sets["fabric-api"], "lowmem768"),
        ("floor", sets["fabric-api"], "default"),
        ("settled-186", sets["settled-186"], "lowmem768"),
        ("settled-186", sets["settled-186"], "default"),
        ("settled-198", sets["settled-198"], "lowmem768"),
        ("settled-198", sets["settled-198"], "default"),
    ]
    decaf_packs = [
        ("fabric-api", sets["fabric-api"]),
        ("settled-186", sets["settled-186"]),
        ("greedy-188", sets["greedy-188"]),
        ("settled-198", sets["settled-198"]),
    ]

    result = {
        "machine": os.uname().nodename,
        "cpus": os.cpu_count(),
        "date_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "decaf_rev": args.decaf_rev,
        "sunrise_rev": args.sunrise_rev,
        "workload": {
            "players": 0,
            "seed": SERVER_PROPS["level-seed"],
            "view_distance": int(SERVER_PROPS["view-distance"]),
            "simulation_distance": int(SERVER_PROPS["simulation-distance"]),
            "pause_when_empty_seconds": 0,
            "warmup_s": args.warmup_s,
            "samples": args.samples,
            "interval_s": args.interval_s,
            "forceload_cmd": FORCELOAD_CMD,
            "forceload_expected_chunks": 81,
        },
        "reps": args.reps,
        "sets": {k: len(v) for k, v in sets.items()},
        "load": [],
        "vanilla": {f"{k}/{p}": [] for k, _, p in vanilla_cells},
        "sunrise_0mod": [],
        "integrated_sunrise_decaf": [] if integrated_sr else None,
        "decaf": {},
        "decaf_tick_bench": [],
        "services_audit_summary": {"total_runs_checked": 0, "all_ok": True, "blocked_examples": {}},
    }

    result_path = Path(args.result).resolve()
    result_path.parent.mkdir(parents=True, exist_ok=True)

    def record_audit(engine_key, audit):
        s = result["services_audit_summary"]
        s["total_runs_checked"] += 1
        if not audit["ok"]:
            s["all_ok"] = False
            result_path.write_text(json.dumps(result, indent=1))
            sys.exit(f"SERVICES AUDIT ABORT ({engine_key}): {audit}")
        if audit["blocked_lines"] and engine_key not in s["blocked_examples"]:
            s["blocked_examples"][engine_key] = audit["blocked_lines"][:3]

    # Interleaved repetitions: rep -1 primes caches (stops at Done); reps 0..reps-1 measure full Phase A + Phase B.
    for rep in range(-1, args.reps):
        is_measured = rep >= 0
        log(f"=== REP {rep} ({'measured' if is_measured else 'priming'}) load={os.getloadavg()} ===")

        # 1. Vanilla Fabric cells
        for pack_name, slugs, prof in vanilla_cells:
            d = vr.prepare(slugs, vworld)
            r = vr.launch(
                d, vb.PROFILES[prof],
                measure_mspt=is_measured,
                warmup_s=args.warmup_s,
                samples=args.samples,
                interval_s=args.interval_s,
                timeout=args.timeout,
            )
            record_audit(f"vanilla/{pack_name}/{prof}", r["services_audit"])
            if is_measured and rep == 0:
                (logs_dir / f"vanilla-{pack_name}-{prof}-rep0.log").write_text(r["log"])
            r.pop("log")
            r["load1"] = round(os.getloadavg()[0], 2)
            pa = r["phase_a"]["average"] if r["phase_a"] else None
            pb = r["phase_b"]["average"] if r["phase_b"] else None
            dn = r["done"]
            log(
                f"  vanilla {pack_name}/{prof} rep{rep}: done={dn and round(dn['ms'])}ms/"
                f"{dn and dn['rss_mib']}MiB idle60={r['idle_60s'] and r['idle_60s']['rss_mib']}MiB "
                f"msptA={pa} msptB={pb} fl={r['forceload_chunks']} paused={r['paused_seen']} load={r['load1']}"
            )
            if is_measured:
                result["vanilla"][f"{pack_name}/{prof}"].append(r)

        # 2. Sunrise 0-mod dedicated server (low_memory=false)
        slog = logs_dir / f"sunrise-0mod-rep{rep}.log"
        sres = sr.launch(
            measure_mspt=is_measured,
            warmup_s=args.warmup_s,
            samples=args.samples,
            interval_s=args.interval_s,
            log_file=slog,
        )
        record_audit("sunrise-0mod", sres["services_audit"])
        sres["load1"] = round(os.getloadavg()[0], 2)
        pa = sres["phase_a"]["average"] if sres["phase_a"] else None
        pb = sres["phase_b"]["average"] if sres["phase_b"] else None
        log(
            f"  sunrise 0-mod rep{rep}: done={sres['done'] and round(sres['done']['ms'])}ms "
            f"rss1s={sres['done_1s'] and sres['done_1s']['rss_mib']}MiB "
            f"idle60={sres['idle_60s'] and sres['idle_60s']['rss_mib']}MiB "
            f"msptA={pa} msptB={pb} fl={sres['forceload_chunks']} paused={sres['paused_seen']} load={sres['load1']}"
        )
        if is_measured:
            result["sunrise_0mod"].append(sres)

        # 2b. Optional integrated Sunrise+Decaf server
        if integrated_sr is not None:
            ilog = logs_dir / f"integrated-rep{rep}.log"
            ires = integrated_sr.launch(
                measure_mspt=is_measured,
                warmup_s=args.warmup_s,
                samples=args.samples,
                interval_s=args.interval_s,
                log_file=ilog,
            )
            record_audit("integrated-sunrise-decaf", ires["services_audit"])
            ires["load1"] = round(os.getloadavg()[0], 2)
            if is_measured:
                result["integrated_sunrise_decaf"].append(ires)

        # 3. Decaf-on-HotSpot standalone (213e34230)
        for pack_name, slugs in decaf_packs:
            for mode in ("cold", "warm"):
                if mode == "cold":
                    decaf.clear_cache()
                gc_log = out_dir / "gc" / f"decaf-{pack_name}-{mode}-rep{rep}.log"
                gc_log.parent.mkdir(parents=True, exist_ok=True)
                row, raw = decaf.launch_pack(slugs, label=f"{pack_name}-{mode}-rep{rep}", gc_log=gc_log)
                log(
                    f"  decaf {pack_name}/{mode} rep{rep}: {row['status']} "
                    f"total={row['total_ms'] and round(row['total_ms'])}ms "
                    f"rss={row['rss_after_entry_mib']:.1f}MiB gc={row['rss_after_gc_mib']:.1f}MiB "
                    f"ep={row['entrypoints']}/{row['failed']}/{row['counted']}/{row['refusals']}"
                )
                if is_measured:
                    result["decaf"].setdefault(f"{pack_name}/{mode}", []).append(row)
                    if rep == 0 and mode == "warm":
                        (out_dir / f"report-decaf-{pack_name}.json").write_text(json.dumps(raw, indent=1))

        # 4. Decaf --bench-listener microbenchmark (1 per measured rep)
        if is_measured:
            tb = decaf.tick_bench()
            result["decaf_tick_bench"].append(tb)
            if tb.get("ok"):
                t = tb["tick_bench"]
                log(
                    f"  decaf tick_bench rep{rep}: warm={t.get('warm_ns_per_call_median'):.1f}ns "
                    f"from_rust={t.get('fired_from_rust_ns_per_call_median'):.1f}ns "
                    f"with_boundary={t.get('fired_from_rust_with_tick_boundary_ns_per_call'):.1f}ns"
                )
            result["load"].append([round(x, 2) for x in os.getloadavg()])
            result_path.write_text(json.dumps(result, indent=1))

    result_path.write_text(json.dumps(result, indent=1))
    log(f"DONE. Wrote {result_path}")
    print(render_tables(result))


def _rng(xs, fmt="{:.2f}"):
    vals = [x for x in xs if x is not None]
    if not vals:
        return "–"
    return f"{fmt.format(st.median(vals))} ({fmt.format(min(vals))}–{fmt.format(max(vals))})"


def render_tables(d: dict) -> str:
    """Render Markdown tables with mandatory non-integration header banner and NO summed totals."""
    out = []
    # Table 1: In-game MSPT (Phase A idle + Phase B 9x9 forceload)
    out.append("### In-game tick speed (MSPT): Vanilla Fabric vs Sunrise (unmodded)\n")
    out.append(f"| **{TABLE_HEADER_BANNER}** | | | | | | | | | |")
    out.append("| Engine & pack | Phase A avg ms | Phase A P50 | Phase A P95 | Phase A P99 (worst) | Phase B avg ms | Phase B P50 | Phase B P95 | Phase B P99 (worst) | Chunks (B) |")
    out.append("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")

    def mspt_row(label, rows, chunk_fn):
        pa = [r["phase_a"] for r in rows if r.get("phase_a")]
        pb = [r["phase_b"] for r in rows if r.get("phase_b")]
        if not pa and not pb:
            if any(r.get("done") for r in rows):
                oom_n = sum(1 for r in rows if r.get("oom_lines"))
                note = f"stalled / Watchdog (0/{len(rows)} answered `/tick query`; {oom_n}/{len(rows)} OOM)"
                return f"| {label} | {note} | | | | | | | | – |"
            return f"| {label} | – | – | – | – | – | – | – | – | – |"
        a_p99 = f"{_rng([x['p99'] for x in pa])} ({max(x['worst_p99'] for x in pa):.2f})" if pa else "–"
        b_p99 = f"{_rng([x['p99'] for x in pb])} ({max(x['worst_p99'] for x in pb):.2f})" if pb else "–"
        ch = chunk_fn(rows)
        return (
            f"| {label} | {_rng([x['average'] for x in pa])} | {_rng([x['p50'] for x in pa])} | "
            f"{_rng([x['p95'] for x in pa])} | {a_p99} | "
            f"{_rng([x['average'] for x in pb])} | {_rng([x['p50'] for x in pb])} | "
            f"{_rng([x['p95'] for x in pb])} | {b_p99} | {ch} |"
        )

    for key, label in (
        ("floor/lowmem768", "Vanilla Fabric 0-mod (`lowmem768`)"),
        ("floor/default", "Vanilla Fabric 0-mod (`default`)"),
        ("settled-186/lowmem768", "Vanilla Fabric `settled-186` (`lowmem768`)"),
        ("settled-186/default", "Vanilla Fabric `settled-186` (`default`)"),
        ("settled-198/lowmem768", "Vanilla Fabric `settled-198` (`lowmem768`)"),
        ("settled-198/default", "Vanilla Fabric `settled-198` (`default`)"),
    ):
        rows = d.get("vanilla", {}).get(key, [])
        if rows:
            out.append(mspt_row(label, rows, lambda rs: str(rs[0].get("forceload_chunks") or "–")))

    srows = d.get("sunrise_0mod", [])
    if srows:
        def sr_chunks(rs):
            fl = rs[0].get("forceload_chunks")
            tot = (rs[0].get("status_b") or {}).get("chunks")
            return f"{fl} forced / {tot} loaded" if tot is not None else str(fl or "–")
        out.append(mspt_row(f"Sunrise 0-mod (`{d.get('sunrise_rev', '7a489357')}`, `low_memory=false`)", srows, sr_chunks))

    irows = d.get("integrated_sunrise_decaf") or []
    if irows:
        out.append(mspt_row("Sunrise + Decaf integrated (`settled-186`)", irows,
                            lambda rs: str(rs[0].get("forceload_chunks") or "–")))

    # Table 2: Refreshed startup time & memory (Vanilla Fabric, Sunrise 0-mod, Decaf standalone — side by side, NEVER summed)
    out.append("\n### Startup time & memory (side by side — Sunrise and Decaf are separate processes, NOT summed)\n")
    out.append(f"| **{TABLE_HEADER_BANNER}** | | | | | | |")
    out.append("| Engine & pack | Init ms | Ready / Done ms | RSS at ready MiB | RSS at Done+60 s / GC-RSS MiB | End / Peak RSS MiB | Mods / Census |")
    out.append("|---|---:|---:|---:|---:|---:|---|")

    for key, label in (
        ("floor/lowmem768", "Vanilla Fabric 0-mod (`lowmem768`)"),
        ("floor/default", "Vanilla Fabric 0-mod (`default`)"),
        ("settled-186/lowmem768", "Vanilla Fabric `settled-186` (`lowmem768`)"),
        ("settled-186/default", "Vanilla Fabric `settled-186` (`default`)"),
        ("settled-198/lowmem768", "Vanilla Fabric `settled-198` (`lowmem768`)"),
        ("settled-198/default", "Vanilla Fabric `settled-198` (`default`)"),
    ):
        rows = [r for r in d.get("vanilla", {}).get(key, []) if r.get("done")]
        if not rows:
            continue
        out.append(
            f"| {label} | {_rng([r['init']['ms'] for r in rows if r.get('init')], '{:.0f}')} | "
            f"{_rng([r['done']['ms'] for r in rows], '{:.0f}')} | "
            f"{_rng([r['done']['rss_mib'] for r in rows], '{:.1f}')} | "
            f"{_rng([r['idle_60s']['rss_mib'] for r in rows if r.get('idle_60s')], '{:.1f}')} | "
            f"{_rng([r.get('end_rss_mib') for r in rows], '{:.1f}')} / {_rng([r.get('end_hwm_mib') for r in rows], '{:.1f}')} | "
            f"{rows[0].get('mods_loaded')} Fabric mods loaded |"
        )

    if srows:
        out.append(
            f"| Sunrise 0-mod (`{d.get('sunrise_rev', '7a489357')}`, engine proc) | n/a | "
            f"{_rng([r['done']['ms'] for r in srows if r.get('done')], '{:.0f}')} | "
            f"{_rng([r['done_1s']['rss_mib'] for r in srows if r.get('done_1s')], '{:.1f}')} (Done+1s) | "
            f"{_rng([r['idle_60s']['rss_mib'] for r in srows if r.get('idle_60s')], '{:.1f}')} | "
            f"{_rng([r['end_engine']['rss_mib'] for r in srows if r.get('end_engine')], '{:.1f}')} / "
            f"{_rng([r['end_engine']['hwm_mib'] for r in srows if r.get('end_engine')], '{:.1f}')} | "
            f"0 mods (headless engine) |"
        )

    for pack_name, label in (
        ("fabric-api", "Decaf standalone (`fabric-api`)"),
        ("settled-186", "Decaf standalone (`settled-186`)"),
        ("greedy-188", "Decaf standalone (`greedy-188`)"),
        ("settled-198", "Decaf standalone (`settled-198`)"),
    ):
        for mode in ("cold", "warm"):
            allr = d.get("decaf", {}).get(f"{pack_name}/{mode}", [])
            if not allr:
                continue
            rows = [r for r in allr if r.get("booted") and r.get("total_ms")]
            if rows:
                x = rows[0]
                ep = x["entrypoints"] or 0
                fail = x["failed"] or 0
                pct = f"{(100.0 * fail / ep):.0f}%" if ep else "0%"
                out.append(
                    f"| {label}, `{mode}` | – | {_rng([r['total_ms'] for r in rows], '{:.0f}')} | "
                    f"{_rng([r['rss_after_entry_mib'] for r in rows], '{:.1f}')} | "
                    f"{_rng([r['rss_after_gc_mib'] for r in rows], '{:.1f}')} (GC-RSS) | "
                    f"{_rng([r['peak_rss_mib'] for r in rows], '{:.1f}')} (peak) | "
                    f"{ep} ep, {fail} failed ({pct}), {x['counted']} counted, {x['refusals']} refused |"
                )
            else:
                stage = allr[0].get("stage") or "Mixin selection"
                err = allr[0].get("error") or f"booted=false ({allr[0].get('entrypoints', 0)} ep declared, 0 ran)"
                out.append(
                    f"| {label}, `{mode}` | – | refused (`{stage}`) | – | – | – | "
                    f"{str(err)[:120]} |"
                )

    # Table 3: Decaf standalone --bench-listener microbenchmark
    tbs = [x["tick_bench"] for x in d.get("decaf_tick_bench", []) if x.get("ok") and x.get("tick_bench")]
    if tbs:
        out.append("\n### Decaf standalone `--bench-listener` bridge floor (microbenchmark, NOT in-game multi-mod ticking)\n")
        out.append(f"| **{TABLE_HEADER_BANNER}** | | | | |")
        out.append("| Listener | Java warm median (ns/call) | Fired from Rust JNI (ns/call) | Fired from Rust + `collection_point()` (ns/call) | `--tick-loop` P50 / P99 / max (ms) |")
        out.append("|---|---:|---:|---:|---:|")
        t0 = tbs[0]
        tl = [x["tick_loop"] for x in tbs if x.get("tick_loop")]
        tl_str = (
            f"{_rng([x['tick_ms_p50'] for x in tl], '{:.4f}')} / "
            f"{_rng([x['tick_ms_p99'] for x in tl], '{:.4f}')} / "
            f"{_rng([x['tick_ms_max'] for x in tl], '{:.4f}')}"
            if tl else "–"
        )
        out.append(
            f"| `{t0.get('listener')}` ({t0.get('level_clock')}) | "
            f"{_rng([x['warm_ns_per_call_median'] for x in tbs], '{:.1f}')} | "
            f"{_rng([x['fired_from_rust_ns_per_call_median'] for x in tbs], '{:.1f}')} | "
            f"{_rng([x['fired_from_rust_with_tick_boundary_ns_per_call'] for x in tbs], '{:.1f}')} | "
            f"{tl_str} |"
        )

    out.append(f"\nLoad averages (1/5/15 min) after each measured rep: `{d.get('load')}`")
    out.append(f"Services audit: `{d.get('services_audit_summary')}`")
    return "\n".join(out) + "\n"


def add_common_args(p):
    p.add_argument("--out", required=True)
    p.add_argument("--server-jar", required=True)
    p.add_argument("--lib", required=True)
    p.add_argument("--jars", required=True)
    p.add_argument("--manifest", required=True)
    p.add_argument("--settled-json", default="docs/hotspot/realpack-results/vanilla/settle.json")
    p.add_argument("--settled-greedy-json", default="docs/hotspot/realpack-results/vanilla/greedy-settled-r14.json")
    p.add_argument("--greedy-json", default="docs/hotspot/realpack-results/greedy-r14.json")
    p.add_argument("--sunrise-dir", required=True)
    p.add_argument("--sunrise-resources", required=True)
    p.add_argument("--decaf-bin", required=True)
    p.add_argument("--decaf-cp", required=True)
    p.add_argument("--decaf-facts", required=True)
    p.add_argument("--resolver-cp", required=True)
    p.add_argument("--decaf-rev", default="213e34230")
    p.add_argument("--sunrise-rev", default="7a489357")
    p.add_argument("--timeout", type=float, default=600)


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_cen = sub.add_parser("census")
    add_common_args(p_cen)

    p_ver = sub.add_parser("verify")
    add_common_args(p_ver)

    p_ben = sub.add_parser("bench")
    add_common_args(p_ben)
    p_ben.add_argument("--reps", type=int, default=3)
    p_ben.add_argument("--warmup-s", type=int, default=20)
    p_ben.add_argument("--samples", type=int, default=10)
    p_ben.add_argument("--interval-s", type=int, default=5)
    p_ben.add_argument("--result", required=True)
    p_ben.add_argument("--integrated-sunrise-dir", help="Optional integrated Sunrise+Decaf server dir (one-flag rerun)")
    p_ben.add_argument("--integrated-env", action="append", help="Extra KEY=VAL env for integrated Sunrise+Decaf")

    p_tab = sub.add_parser("table")
    p_tab.add_argument("file")

    p_sr = sub.add_parser("_sunrise-once")
    p_sr.add_argument("--sunrise-dir", required=True)
    p_sr.add_argument("--run-dir", required=True)
    p_sr.add_argument("--label", default="sunrise")
    p_sr.add_argument("--measure-mspt", action="store_true")
    p_sr.add_argument("--warmup-s", type=int, default=20)
    p_sr.add_argument("--samples", type=int, default=10)
    p_sr.add_argument("--interval-s", type=int, default=5)
    p_sr.add_argument("--timeout", type=float, default=600)
    p_sr.add_argument("--log-file", required=True)
    p_sr.add_argument("--result-file", required=True)
    p_sr.add_argument("--extra-env", action="append")

    args = ap.parse_args()
    if args.cmd == "table":
        print(render_tables(json.loads(Path(args.file).read_text())))
    elif args.cmd == "_sunrise-once":
        sunrise_once_in_netns(args)
    elif args.cmd == "census":
        cmd_census(args)
    elif args.cmd == "verify":
        cmd_verify(args)
    elif args.cmd == "bench":
        cmd_bench(args)


if __name__ == "__main__":
    main()
