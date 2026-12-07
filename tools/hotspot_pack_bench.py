#!/usr/bin/env python3
"""H9 pack-scale harness for Decaf-on-HotSpot (docs/hotspot/scale.md).

Loads N Fabric mods into ONE JVM through the real launcher path (H5a's resolver and
loader, H6's sandbox rewrite, H7's Mixin, H2's bridge, H4's model session):
``decaf-hotspot run --kind fabric JAR...``, dedicated-server side, under ``unshare -rn``.
It records wall time by phase, RSS, heap after GC, metaspace and code cache, for every
combination of pack size, application archive (none, CDS, AOT) and rewrite cache (cold,
warm), under H1's ``lowmem`` profile, and the interpreter's shared host
(``pack-memory-slope shared``) on exactly the same jars.

How the pack is built:

* **Base set.** Each of the corpus's Fabric jars is launched alone; a jar that is refused
  before an entrypoint runs (a missing dependency, client-only on the server, a failed
  Mixin selection) cannot be part of a pack that boots, because real Fabric would stop the
  whole launch. The rest are added greedily, in name order and in repeated passes so a
  dependency can come later, keeping a jar only if the pack still launches with it. Every
  prefix of the base set therefore launches.
* **Replicas.** To reach 100 and 200 mods the base set repeats, as the interpreter's
  ``tools/pack-memory-slope/prepare.py`` does, but each replica is a distinct mod:
  ``crates/decaf-hotspot/tools/scale/Relocate.java`` moves every class the jar defines
  under ``decaf_r<k>/`` (descriptors, signatures, frames, annotations and string constants
  that name an own class), and this script suffixes the mod id and ``provides`` with
  ``_r<k>`` and renames and rewrites the Mixin configs, refmaps, entrypoints and service
  files to match. A byte-identical copy would cost HotSpot nearly nothing (one class loader:
  the first jar wins every class name), which is not what a real 200-mod pack costs.
  Nested jars stay shared libraries, as in a real pack. Dependencies still name the
  originals, which are always in the pack first.

Modes:

    hotspot_pack_bench.py --agentbox [--sizes 10,50,100,200] [--reps 3]
        build in the agentbox sandbox ``decaf-hs-scale``, run everything there, pull
        scratch/results/scale.json, then print the tables.
    hotspot_pack_bench.py run --bin B --cp CP --facts F --corpus DIR --asm A:B --out DIR
        (inside the sandbox) the measurement itself.
    hotspot_pack_bench.py table scratch/results/scale.json
        Markdown tables from a result file.

The rewrite cache lives in one fixed directory, emptied before a cold run, because its path
is a JVM option and the archive key covers JVM options: a fresh path per run would retrain
the archive inside the timed run.

H1's heap-sizing comparison (docs/hotspot/vm.md, "Sizing lowmem's heap") adds two options:

    --variants 'name=-XX:Flag ...;name2=...'
        JVM flags appended to the lowmem profile (HotSpot keeps the last value of a flag). A word
        `NAME=value` (upper-case NAME) sets an environment variable of the launch instead:
        `before=DECAF_MIXIN_BOOTSTRAP=eager;after=DECAF_MIXIN_BOOTSTRAP=lazy`.
        Every run of every variant is interleaved inside one repetition, so drift on the box
        affects them all alike. The default is the profile alone.
    --tick
        One more launch per (size, variant, repetition): Collective's level-tick listener (swapped
        in for the last jar of a pack too small to hold it) in the spike's tick loop (3,000 ticks, 20 listener calls and 2 MiB of garbage per tick, every
        64th allocation retained in a 200,000-slot ring), with a GC log. Pauses are the
        completed stop-the-world pauses inside the loop's epoch window, as summarize.py does.

Every measured launch writes a GC log (``-Xlog:gc``), so a row also carries the collections
during the launch and the pause of the full collection ``DECAF_SCALE_GC`` makes at the end:
that collection is the heap trim H10 would call (``vm::trim_heap``).
"""
import argparse
import json
import math
import os
import re
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPIKE = ROOT / "crates/decaf-hotspot"
DEFAULT_OUTPUT = Path("scratch/results/scale.json")
ARCHIVES = ("none", "cds", "aot", "selective")
CACHES = ("cold", "warm")
# The spike's tick loop (docs/hotspot/vm.md): ticks, listener calls per tick, KiB of garbage per
# tick, retain every Nth 64-byte allocation, ring slots.
TICK_LOOP = "3000,20,2048,64,200000"
# Collective's level-tick lambda, the spike's listener. Matched by its implementation method and
# descriptor: CustomPlayerModels has a `lambda$onInitialize$4` too, and a `#` would ask for a
# static method instead. Collective is the base set's 12th jar, so a smaller pack swaps it in
# for its last jar (tick_jars).
TICK_LISTENER = "lambda$onInitialize$4(Lnet/minecraft/server/level/ServerLevel;)V"
# `-Xlog:gc` with `timemillis`: `[1733300000000ms][info][gc] GC(12) Pause Young (Allocation
# Failure) 45M->12M(60M) 3.456ms`. The figure in brackets is the heap committed after the pause.
GC_PAUSE = re.compile(r"^\[(\d+)ms\].* GC\(\d+\) (Pause [^(]*)\(([^)]*)\)\)? ?.*?(\d+)M->(\d+)M\((\d+)M\) ([\d.]+)ms$")


# --------------------------------------------------------------------------------------
# Replicas
# --------------------------------------------------------------------------------------

def class_name(entry: str):
    """The internal name of a class entry, as Relocate.className computes it."""
    if not entry.endswith(".class") or entry.endswith("module-info.class"):
        return None
    name = entry[: -len(".class")]
    if name.startswith("META-INF/versions/"):
        rest = name[len("META-INF/versions/"):]
        return rest.split("/", 1)[1] if "/" in rest else None
    return None if name.startswith("META-INF/") else name


def map_text(text: str, own: set, prefix: str) -> str:
    """Relocate.mapText: an own class's internal or binary name, or L<own>; inside a string."""
    if text in own:
        return prefix + text
    internal = text.replace(".", "/")
    if internal != text and internal in own:
        return (prefix + internal).replace("/", ".")
    out, at = [], 0
    while True:
        start = text.find("L", at)
        if start < 0:
            break
        end = text.find(";", start)
        if end < 0:
            break
        name = text[start + 1:end]
        if name in own:
            out.append(text[at:start + 1] + prefix + name)
            at = end
        else:
            out.append(text[at:start + 1])
            at = start + 1
    out.append(text[at:])
    return "".join(out)


def map_json(value, own, prefix):
    """Every string in a JSON value (keys too) through map_text."""
    if isinstance(value, str):
        return map_text(value, own, prefix)
    if isinstance(value, list):
        return [map_json(v, own, prefix) for v in value]
    if isinstance(value, dict):
        return {map_text(k, own, prefix): map_json(v, own, prefix) for k, v in value.items()}
    return value


def entry_class(text: str, own, prefix):
    """A fabric.mod.json entrypoint value: ``a.b.C``, ``a.b.C::member``."""
    cls, sep, member = text.partition("::")
    return map_text(cls, own, prefix) + sep + member


def renamed(path: str, k: int) -> str:
    head, _, tail = path.rpartition("/")
    return (head + "/" if head else "") + f"decaf_r{k}_" + tail


def finish_replica(relocated: Path, original: Path, out: Path, k: int):
    """Rewrite the metadata of a jar Relocate produced: ids, entrypoints, Mixin configs and
    refmaps (renamed, so two copies never name one config path), and service files."""
    prefix = f"decaf_r{k}/"
    with zipfile.ZipFile(original) as src:
        own = {n for n in map(class_name, src.namelist()) if n}
    with zipfile.ZipFile(relocated) as src:
        entries = {i.filename: src.read(i) for i in src.infolist()}
    meta = json.loads(entries["fabric.mod.json"].decode("utf-8-sig"), strict=False)
    meta["id"] = f"{meta['id']}_r{k}"
    if "provides" in meta:
        meta["provides"] = [f"{a}_r{k}" for a in meta["provides"]]
    for kind, values in meta.get("entrypoints", {}).items():
        meta["entrypoints"][kind] = [
            entry_class(v, own, prefix) if isinstance(v, str)
            else {**v, "value": entry_class(v["value"], own, prefix)} for v in values]
    configs = {}
    mixins = []
    for item in meta.get("mixins", []):
        path = item if isinstance(item, str) else item["config"]
        configs[path] = renamed(path, k)
        mixins.append(configs[path] if isinstance(item, str) else {**item, "config": configs[path]})
    if mixins:
        meta["mixins"] = mixins
    entries["fabric.mod.json"] = json.dumps(meta, ensure_ascii=False).encode()
    for path, new in configs.items():
        if path not in entries:
            continue
        config = json.loads(entries.pop(path).decode("utf-8-sig"), strict=False)
        if "package" in config:
            config["package"] = map_text(config["package"].replace(".", "/"), own_packages(own), prefix
                                         ).replace("/", ".")
        if "plugin" in config:
            config["plugin"] = map_text(config["plugin"], own, prefix)
        refmap = config.get("refmap")
        if refmap and refmap in entries:
            config["refmap"] = renamed(refmap, k)
            data = json.loads(entries.pop(refmap).decode("utf-8-sig"), strict=False)
            entries[config["refmap"]] = json.dumps(map_json(data, own, prefix)).encode()
        entries[new] = json.dumps(config).encode()
    for name in [n for n in entries if n.startswith("META-INF/services/") and not n.endswith("/")]:
        service = name[len("META-INF/services/"):]
        lines = entries.pop(name).decode("utf-8", "replace").splitlines()
        body = "\n".join(map_text(line.strip(), own, prefix) if line.strip() and not line.lstrip().startswith("#")
                         else line for line in lines) + "\n"
        entries["META-INF/services/" + map_text(service, own, prefix)] = body.encode()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as dest:
        for name, data in entries.items():
            dest.writestr(name, data)


def own_packages(own: set) -> set:
    """Every package (internal form) that holds an own class, for a Mixin config's package."""
    packages = set()
    for name in own:
        while "/" in name:
            name = name.rsplit("/", 1)[0]
            packages.add(name)
    return packages


def make_replicas(base: list, size: int, out: Path, asm: str) -> list:
    """The pack's slots: the base set, then relocated replicas of it, cycle 2, 3, ..."""
    slots = list(base)
    jobs = []
    k = 2
    while len(slots) + len(jobs) < size:
        for path in base:
            if len(slots) + len(jobs) >= size:
                break
            jobs.append((path, out / f"r{k}-{path.name}", k))
        k += 1
    if not jobs:
        return slots[:size]
    classes = out / "relocate-classes"
    classes.mkdir(parents=True, exist_ok=True)
    subprocess.run(["javac", "--release", "25", "-nowarn", "-cp", asm, "-d", str(classes),
                    str(SPIKE / "tools/scale/Relocate.java")], check=True)
    plan = out / "relocate-jobs.tsv"
    plan.write_text("".join(f"{src}\t{dst}.tmp\tdecaf_r{k}/\n" for src, dst, k in jobs))
    subprocess.run(["java", "-cp", f"{asm}{os.pathsep}{classes}", "Relocate", str(plan)], check=True)
    for src, dst, k in jobs:
        finish_replica(Path(f"{dst}.tmp"), src, dst, k)
        Path(f"{dst}.tmp").unlink()
        slots.append(dst)
    return slots


# --------------------------------------------------------------------------------------
# Processes
# --------------------------------------------------------------------------------------

def child(cmd, env, timeout, stdout=None):
    """Run one process and return (returncode, peak RSS KiB, wall seconds, stdout, stderr)."""
    start = time.monotonic()
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        proc = subprocess.Popen([str(c) for c in cmd], env=env, stdout=out, stderr=err)
        deadline = start + timeout
        status = rusage = None
        while True:
            pid, status, rusage = os.wait4(proc.pid, os.WNOHANG)
            if pid:
                break
            if time.monotonic() > deadline:
                proc.kill()
                pid, status, rusage = os.wait4(proc.pid, 0)
                status = -9
                break
            time.sleep(0.01)
        wall = time.monotonic() - start
        code = os.waitstatus_to_exitcode(status) if status != -9 else -9
        out.seek(0)
        err.seek(0)
        return code, rusage.ru_maxrss, wall, out.read().decode("utf-8", "replace"), err.read().decode(
            "utf-8", "replace")


class HotSpot:
    def __init__(self, args, out: Path):
        self.args = args
        self.out = out
        self.rewrite = out / "rewrite-cache"
        self.archives = {mode: out / f"archive-{mode}" for mode in ARCHIVES}
        for directory in self.archives.values():
            # A sandbox keeps its workspace between runs: start with no archives, so the first launch
            # of a mode trains (and is timed as such) and the archive's size on disk is its own.
            shutil.rmtree(directory, ignore_errors=True)
        # The rewrite cache's directory is the JDK-visible default, ~/.cache/decaf/hotspot/rewrites,
        # pointed at the one fixed directory above by a symlink. `-Ddecaf.rewrite.cache=DIR` is a JVM
        # option, and `archive::cacheable` refuses it: with it set every cds/aot launch silently ran
        # without an archive (vm.md, "Archives were silently off"). The default path needs no option.
        default = Path(os.path.expanduser("~/.cache/decaf/hotspot/rewrites"))
        default.parent.mkdir(parents=True, exist_ok=True)
        if default.is_symlink() or default.is_file():
            default.unlink()
        elif default.exists():
            shutil.rmtree(default)
        self.rewrite.mkdir(parents=True, exist_ok=True)
        default.symlink_to(self.rewrite)

    def env(self, archive: str, extra="", variant=""):
        env = dict(os.environ)
        env["DECAF_JVM_PROFILE"] = "lowmem"
        env["DECAF_SCALE_GC"] = "1"
        # A variant word `NAME=value` with an upper-case NAME is an environment variable of the
        # launch (DECAF_MIXIN_BOOTSTRAP=eager is the pre-skip Mixin boot); every other word is a JVM
        # option, as before.
        words = variant.split()
        for word in words:
            if re.match(r"^[A-Z][A-Z0-9_]*=", word):
                key, _, value = word.partition("=")
                env[key] = value
        variant = " ".join(w for w in words if not re.match(r"^[A-Z][A-Z0-9_]*=", w))
        env["DECAF_JVM_OPTS"] = f"{variant} {extra}".strip()
        env.pop("DECAF_ARCHIVE_MODE", None)
        if archive != "none":
            env["DECAF_ARCHIVE_MODE"] = archive
            env["DECAF_ARCHIVE_DIR"] = str(self.archives[archive])
            self.archives[archive].mkdir(parents=True, exist_ok=True)
        env["LANG"] = "C.UTF-8"
        env["TZ"] = "UTC"
        return env

    def clear_cache(self):
        shutil.rmtree(self.rewrite, ignore_errors=True)
        self.rewrite.mkdir(parents=True)

    def launch(self, jars, archive="none", label="", extra="", wrap=(), variant="", gc_log=None, args=()):
        report = self.out / "report.json"
        report.unlink(missing_ok=True)
        # The GC log goes to one fixed path in every launch (the priming ones too) and is moved to
        # its per-run name afterwards: the log path is a JVM option, so a different path per run
        # would give every launch its own archive key and retrain it inside the timed run.
        current = self.out / "gc-current.log"
        current.unlink(missing_ok=True)
        extra = f"{extra} -Xlog:gc:file={current}:timemillis,level,tags".strip()
        cmd = ["unshare", "-rn", "--", *wrap, self.args.bin, "run", "--kind", "fabric", "--facts", self.args.facts,
               "--cp", self.args.cp, "--report-file", report, *args, *jars]
        code, maxrss, wall, out, err = child(cmd, self.env(archive, extra, variant), self.args.timeout)
        self.last_stdout = out
        if gc_log is not None:
            gc_log.parent.mkdir(parents=True, exist_ok=True)
            gc_log.unlink(missing_ok=True)
            if current.exists():
                shutil.move(current, gc_log)
        try:
            data = json.loads(report.read_text())
        except (OSError, ValueError) as e:
            data = {"status": "unparsable", "error": str(e)}
        data["_process"] = {"exit": code, "maxrss_kib": maxrss, "wall_s": wall, "stderr_tail": err[-2000:],
                            "label": label, "archive": archive_evidence(archive, err)}
        return data


def archive_evidence(mode: str, stderr: str) -> dict:
    """What this launch's own stderr says about its application archive: Decaf's "requesting"
    line (the archive was selected and handed to HotSpot), any "proceeding without" line (it
    was not), and every line HotSpot itself logged about the archive (`-Xlog:...aot=info` on
    stderr, plus warnings: a rejected or mismatched archive says so there)."""
    lines = stderr.splitlines()
    hotspot = [l for l in lines if not l.startswith("Decaf:") and re.search(r"(?i)\b(aot|cds|archive|shared)", l)]
    return {"mode": mode,
            "requested": sum(1 for l in lines if l.startswith("Decaf: requesting")),
            "without": [l for l in lines if "without application archive" in l],
            "hotspot": hotspot[:12]}


def archive_ok(mode: str, ev: dict) -> bool:
    """A cds/aot launch used its archive: Decaf asked for it once, never gave up on it, and
    HotSpot logged no warning about it (HotSpot's own `[warning]` lines name a rejection)."""
    if mode == "none":
        return not ev["requested"] and not ev["without"]
    return ev["requested"] == 1 and not ev["without"] and not any("warning" in l.lower() for l in ev["hotspot"])


def archive_bytes(root: Path) -> int:
    """Bytes of the trained archives under one archive directory (not the shared file digests)."""
    return sum(f.stat().st_size for f in root.rglob("cache") if f.is_file())


def booted(report) -> bool:
    """The launch reached its entrypoints: no resolution refusal, no bootstrap or Mixin
    selection failure. A mod whose own entrypoint fails still counts: Decaf records the
    failure and the rest of the pack runs."""
    return report.get("status") == "ok" and report.get("booted") is True


def select_base(hs: HotSpot, corpus: Path, log):
    jars = sorted((corpus / "fabric").glob("*.jar"))
    single = {}
    hs.clear_cache()
    for jar in jars:
        r = hs.launch([jar], label=f"single {jar.name}")
        single[jar.name] = {"booted": booted(r), "verdict": r.get("verdict"), "status": r.get("status"),
                            "mixin_bootstrap": (r.get("mixin") or {}).get("bootstrap") if isinstance(r.get("mixin"), dict) else None,
                            "mixin_woven": (r.get("mixin") or {}).get("woven_classes") if isinstance(r.get("mixin"), dict) else None,
                            "mixin_blockers": (r.get("mixin") or {}).get("bootstrap_blockers") if isinstance(r.get("mixin"), dict) else None,
                            "error": r.get("error"), "failed": r.get("failed", [])[:3]}
        log(f"single {jar.name}: {single[jar.name]['status']} {single[jar.name]['verdict']} "
            f"{'booted' if single[jar.name]['booted'] else 'REFUSED'} {r.get('error') or ''}")
    candidates = [j for j in jars if single[j.name]["booted"]]
    base = []
    changed = True
    while changed:
        changed = False
        for jar in list(candidates):
            r = hs.launch(base + [jar], label=f"greedy {jar.name}")
            if booted(r):
                base.append(jar)
                candidates.remove(jar)
                changed = True
            log(f"greedy +{jar.name}: {'kept' if jar in base else 'dropped'} ({r.get('verdict')}, "
                f"{(r.get('error') or '; '.join(r.get('failed', [])[:1]))[:160]})")
    return base, single, [j.name for j in candidates]


# --------------------------------------------------------------------------------------
# Measurements
# --------------------------------------------------------------------------------------

def hotspot_row(r):
    """One run's measurements, flattened."""
    t = r.get("timing", {})
    rss = r.get("rss_kib", {})
    sc = r.get("scale", {})
    phases = {k: v["ms"] for k, v in sc.get("phases", {}).items()}
    counts = {k: v["count"] for k, v in sc.get("phases", {}).items()}
    entry = t.get("load_and_entry_ms", 0) - t.get("open_ms", 0)
    inside = sum(v for k, v in phases.items() if k not in ("loader", "mixin_open", "mixin_select"))
    return {
        "status": r.get("status"), "verdict": r.get("verdict"),
        "entrypoints": len(r.get("entrypoints", [])), "failed": len(r.get("failed", [])),
        "counted": r.get("unknown_host_call_count"), "refusals": len(r.get("bridge_refusals", [])),
        "registrations": len(r.get("registrations", [])),
        # Whether Mixin booted: "skipped" (nothing woven, no plugin), "lazy" (booted when a mod asked)
        # or "eager"; and how many classes it wove. Both are the report's `mixin` summary.
        "mixin_bootstrap": (r.get("mixin") or {}).get("bootstrap") if isinstance(r.get("mixin"), dict) else None,
        "mixin_woven": (r.get("mixin") or {}).get("woven_classes") if isinstance(r.get("mixin"), dict) else None,
        "total_ms": t.get("total_ms"), "resolve_ms": t.get("seed_ms"), "jvm_create_ms": t.get("jvm_create_ms"),
        "open_ms": t.get("open_ms"), "entry_ms": entry,
        "loader_ms": phases.get("loader"), "mixin_select_ms": (phases.get("mixin_open") or 0)
        + (phases.get("mixin_select") or 0),
        "shim_parent_ms": phases.get("parent"), "missing_ms": phases.get("missing"),
        "lookup_ms": (phases.get("lookup") or 0) + (phases.get("read") or 0),
        "weave_ms": phases.get("weave"), "rewrite_ms": phases.get("rewrite"), "define_ms": phases.get("define"),
        # Entrypoint wall time not inside a class-loading hook: mod code, linking,
        # verification, class initialization, host calls.
        "run_ms": entry - inside,
        "parent_loads": counts.get("parent"), "mod_defines": counts.get("define"),
        "classes_loaded": sc.get("classes_loaded"), "cache_hits": sc.get("rewrite_cache_hits"), "classes_transformed": t.get("classes_transformed"),
        "rss_after_vm_mib": rss.get("after_vm", 0) / 1024, "rss_after_entry_mib": rss.get("after_entry", 0) / 1024,
        "peak_rss_mib": r.get("_process", {}).get("maxrss_kib", 0) / 1024,
        "rss_before_vm_mib": rss.get("before_vm", 0) / 1024,
        "heap_after_gc_mib": sc.get("heap_after_gc_bytes", 0) / 2**20,
        "heap_committed_mib": sc.get("heap_committed_bytes", 0) / 2**20,
        "malloc_mib": sc.get("malloc_in_use_bytes", 0) / 2**20,
        "rss_after_gc_mib": sc.get("rss_after_gc_kib", 0) / 1024,
        "metaspace_mib": sc.get("metaspace_used_bytes", 0) / 2**20,
        "class_space_mib": sc.get("class_space_used_bytes", 0) / 2**20,
        "code_cache_mib": sc.get("code_cache_used_bytes", 0) / 2**20,
        "wall_s": r.get("_process", {}).get("wall_s"),
        "archive_ok": archive_ok(r.get("_process", {}).get("archive", {}).get("mode", "none"),
                                 r.get("_process", {}).get("archive", {"requested": 0, "without": [], "hotspot": []})),
    }


def gc_pauses(log: Path, window=None):
    """Completed stop-the-world pauses from a `-Xlog:gc` file: (epoch ms, kind, cause, MiB
    committed after, ms). `window` keeps only pauses whose end falls inside [start, end]."""
    out = []
    try:
        lines = log.read_text().splitlines()
    except OSError:
        return out
    for line in lines:
        m = GC_PAUSE.match(line)
        if not m:
            continue
        at = int(m[1])
        if window and not window[0] <= at <= window[1]:
            continue
        out.append((at, m[2].strip(), m[3], int(m[6]), float(m[7])))
    return out


def gc_row(log: Path):
    """The launch's collections: how many and how long before the final DECAF_SCALE_GC
    collection, and that collection itself (the heap trim: its pause and the committed heap it
    leaves)."""
    pauses = gc_pauses(log)
    trim = next((p for p in reversed(pauses) if p[2].startswith("System.gc")), None)
    before = [p for p in pauses if p is not trim]
    return {
        "gc_count": len(before), "gc_full_count": sum(1 for p in before if p[1].startswith("Pause Full")),
        "gc_total_ms": sum(p[4] for p in before), "gc_max_ms": max((p[4] for p in before), default=0.0),
        "trim_ms": trim[4] if trim else None, "committed_after_trim_mib": trim[3] if trim else None,
    }


def tick_row(r, log: Path):
    """The tick loop's pauses (nearest-rank p99 within the loop, as summarize.py) and the
    process's RSS once the loop is done."""
    loop = (r.get("tick_bench") or {}).get("tick_loop") or {}
    window = loop.get("epoch_ms")
    pauses = sorted(p[4] for p in gc_pauses(log, window)) if window else []
    last = gc_pauses(log, window)[-1:] if window else []
    return {
        "status": r.get("status"), "error": (r.get("tick_bench") or {}).get("error"),
        "unknown_calls_during_bench": (r.get("tick_bench") or {}).get("unknown_calls_during_bench"),
        "pauses": len(pauses),
        "full_pauses": sum(1 for p in gc_pauses(log, window) if p[1].startswith("Pause Full")) if window else None,
        "gc_p99_ms": pauses[math.ceil(.99 * len(pauses)) - 1] if pauses else None,
        "gc_max_ms": pauses[-1] if pauses else None,
        "gc_total_ms": sum(pauses),
        "tick_p99_ms": loop.get("tick_ms_p99"), "tick_max_ms": loop.get("tick_ms_max"),
        "committed_end_mib": last[0][3] if last else None,
        "rss_end_mib": (r.get("rss_kib") or {}).get("end", 0) / 1024,
        "peak_rss_mib": r.get("_process", {}).get("maxrss_kib", 0) / 1024,
    }


def tick_jars(jars, base):
    """The pack for a tick run: `jars`, holding Collective (whose listener the loop fires)."""
    if any(Path(j).name.startswith("collective") for j in jars):
        return jars
    return jars[:-1] + [next(b for b in base if Path(b).name.startswith("collective"))]


def parse_variants(text: str) -> dict:
    """`name=flags;name2=flags`, in order. An empty list is the profile alone."""
    out = {}
    for item in filter(None, (part.strip() for part in (text or "").split(";"))):
        name, _, flags = item.partition("=")
        out[name.strip()] = flags.strip()
    return out or {"lowmem": ""}


def interpreter_run(binary, manifest, timeout):
    code, maxrss, wall, out, err = child([binary, "shared", manifest], dict(os.environ), timeout)
    samples = {}
    counts = None
    for line in out.splitlines():
        part = line.split("\t")
        if part[0] == "sample":
            samples[part[1]] = (int(part[3]) / 1024, int(part[4]) / 1e3)
        elif part[0] == "counts":
            counts = [int(x) for x in part[1:]]
    return {"exit": code, "peak_rss_mib": maxrss / 1024, "wall_s": wall,
            "loaded_rss_mib": samples.get("loaded", (None, None))[0],
            "final_rss_mib": samples.get("done", (None, None))[0],
            "loaded_ms": samples.get("loaded", (None, None))[1], "total_ms": samples.get("done", (None, None))[1],
            "counts": counts, "stderr_tail": err[-1000:]}


def median_row(rows):
    out = {}
    for key in rows[0]:
        values = [r[key] for r in rows if isinstance(r.get(key), (int, float)) and r.get(key) is not None]
        if values and all(isinstance(r.get(key), (int, float)) for r in rows):
            out[key] = statistics.median(values)
            out[key + "_spread"] = [min(values), max(values)]
        else:
            out[key] = sorted({json.dumps(r.get(key)) for r in rows})
    return out


def measure(args):
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    log_file = (out / "log.txt").open("a")

    def log(text):
        print(text, file=sys.stderr, flush=True)
        log_file.write(text + "\n")
        log_file.flush()

    hs = HotSpot(args, out)
    if args.base:
        # A known base set (docs/hotspot/scale.md lists H9's), skipping the selection launches.
        fabric = Path(args.corpus) / "fabric"
        base = [next(fabric.glob(f"{name}*.jar")) if not (fabric / name).exists() else fabric / name
                for name in args.base.split(",")]
        single, rejected = {}, []
    else:
        base, single, rejected = select_base(hs, Path(args.corpus), log)
    log(f"base set: {len(base)} jars: {[p.name for p in base]}")
    sizes = [int(s) for s in args.sizes.split(",")]
    slots = make_replicas(base, max(sizes), out / "replicas", args.asm)
    manifests = {}
    for n in sizes:
        manifests[n] = out / f"pack{n}.txt"
        manifests[n].write_text("".join(f"{p}\n" for p in slots[:n]))
    result = {"base": [p.name for p in base], "single": single, "rejected": rejected,
              "sizes": sizes, "reps": args.reps, "machine": os.uname().nodename, "cpus": os.cpu_count(),
              "hotspot": {}, "interpreter": {}, "load": []}
    modes = args.archives.split(",")
    variants = parse_variants(args.variants)
    result["variants"] = variants
    result["tick"] = {}
    gc_dir = out / "gc"
    for n in sizes:
        jars = slots[:n]
        runs = {(v, a, c): [] for v in variants for a in modes for c in CACHES}
        ticks = {v: [] for v in variants}
        for v, flags in variants.items():
            for a in modes:
                # Prime: trains the archive for this mode (unmeasured), warms the page cache.
                hs.clear_cache()
                r = hs.launch(jars, a, label=f"prime {n} {v} {a}", variant=flags)
                log(f"prime n={n} {v} {a}: {r.get('status')} {r.get('verdict')} {r['_process']['exit']} "
                    f"{r['_process']['stderr_tail'][-300:] if r['_process']['exit'] else ''}")
                # First-launch cost: the wall time of a launch that trains (the first prime of a mode)
                # against one that does not, and what the archive occupies on disk afterwards.
                result.setdefault("prime", {})[f"{n}/{v}/{a}"] = {
                    "wall_s": r["_process"]["wall_s"], "total_ms": (r.get("timing") or {}).get("total_ms"),
                    "jvm_create_ms": (r.get("timing") or {}).get("jvm_create_ms"),
                    "archive": r["_process"]["archive"], "archive_bytes": archive_bytes(hs.archives[a]) if a != "none" else 0}
        for rep in range(args.reps):
            for (v, flags), a in ((vf, a) for vf in variants.items() for a in modes):
                hs.clear_cache()
                for c in CACHES:
                    gc_log = gc_dir / f"{n}-{v}-{a}-{c}-{rep}.log"
                    r = hs.launch(jars, a, label=f"{n} {v} {a} {c} {rep}", variant=flags, gc_log=gc_log)
                    row = hotspot_row(r)
                    row.update(gc_row(gc_log))
                    runs[(v, a, c)].append(row)
                    cached = sum(1 for _ in hs.rewrite.iterdir()) if hs.rewrite.exists() else 0
                    if not row["archive_ok"]:
                        log(f"ARCHIVE NOT USED n={n} {v} {a} {c} rep{rep}: {r['_process']['archive']}")
                    log(f"n={n} {v} {a} {c} rep{rep}: cache files {cached}, hits {row['cache_hits']}, "
                        f"malloc {row['malloc_mib']:.1f} MiB, heap committed {row['heap_committed_mib']:.1f}, "
                        f"after GC {row['heap_after_gc_mib']:.1f}, gcs {row['gc_count']} ({row['gc_total_ms']:.0f} ms), "
                        f"trim {row['trim_ms']} ms -> {row['committed_after_trim_mib']} MiB, "
                        f"rss after trim {row['rss_after_gc_mib']:.1f}")
                    log(f"n={n} {v} {a} {c} rep{rep}: total {row['total_ms'] or 0:.0f} ms, "
                        f"rss {row['rss_after_entry_mib']:.1f} MiB, peak {row['peak_rss_mib']:.1f}, "
                        f"verdict {row['verdict']}, counted {row['counted']}, failed {row['failed']}")
                    if rep == 0 and c == "warm" and a == modes[0] and v == next(iter(variants)):
                        # Keep one full report per size for the doc.
                        (out / f"report-{n}-{a}-{c}.json").write_text(json.dumps(r, indent=1))
            if args.tick:
                for v, flags in variants.items():
                    gc_log = gc_dir / f"{n}-{v}-tick-{rep}.log"
                    r = hs.launch(tick_jars(jars, base), "none", label=f"tick {n} {v} {rep}", variant=flags,
                                  gc_log=gc_log,
                                  args=("--bench-listener", TICK_LISTENER, "--tick-loop", TICK_LOOP))
                    row = tick_row(r, gc_log)
                    ticks[v].append(row)
                    log(f"tick n={n} {v} rep{rep}: {row}")
            result["load"].append(os.getloadavg())
        single_variant = list(variants) == ["lowmem"] and not variants["lowmem"]
        result["hotspot"][str(n)] = {(f"{a}/{c}" if single_variant else f"{v}/{a}/{c}"):
                                     {"median": median_row(rows), "runs": rows}
                                     for (v, a, c), rows in runs.items()}
        if args.tick:
            result["tick"][str(n)] = {v: {"median": median_row(rows), "runs": rows} for v, rows in ticks.items()}
        if args.interpreter:
            rows = [interpreter_run(args.interpreter, manifests[n], args.timeout) for _ in range(args.reps)]
            for r in rows:
                log(f"interpreter n={n}: final {r['final_rss_mib']} MiB, peak {r['peak_rss_mib']:.1f}, "
                    f"total {r['total_ms']} ms, counts {r['counts']}")
            result["interpreter"][str(n)] = {"median": median_row(
                [{k: v for k, v in r.items() if k not in ("counts", "stderr_tail")} for r in rows]),
                "counts": [r["counts"] for r in rows], "runs": rows}
    # Verification launches (unmeasured): the smallest pack once per archive mode with HotSpot's
    # class-load log, counting the classes read from the archive. `-Xlog:` is cacheable but part
    # of the archive key, so this retrains once per mode.
    result["shared_loads"] = {}
    for a in modes:
        if a == "none":
            continue
        log_file2 = out / f"classload-{a}.log"
        hs.clear_cache()
        r = hs.launch(slots[:sizes[0]], a, label=f"verify {a}", variant=next(iter(variants.values())),
                      extra=f"-Xlog:class+load=info:file={log_file2}")
        r = hs.launch(slots[:sizes[0]], a, label=f"verify {a}", variant=next(iter(variants.values())),
                      extra=f"-Xlog:class+load=info:file={log_file2}")
        text = log_file2.read_text(errors="replace") if log_file2.exists() else ""
        loads = [l for l in text.splitlines() if " source: " in l]
        shared = sum(1 for l in loads if "shared objects file" in l)
        result["shared_loads"][a] = {"loaded": len(loads), "shared": shared, "archive": r["_process"]["archive"],
                                     "ok": archive_ok(a, r["_process"]["archive"])}
        log(f"verify {a}: {shared} of {len(loads)} classes from the archive; {r['_process']['archive']}")
    Path(args.result).parent.mkdir(parents=True, exist_ok=True)
    Path(args.result).write_text(json.dumps(result, indent=1))
    print(tables(result))
    if args.variants or args.tick:
        print(variant_tables(result))


# --------------------------------------------------------------------------------------
# Profiles
# --------------------------------------------------------------------------------------

def jfr_summary(jfr: Path, out: Path):
    """Self and inclusive sample counts per method from a JFR recording's execution samples."""
    from collections import Counter
    data = subprocess.run(["jfr", "print", "--json", "--stack-depth", "128", "--events", "jdk.ExecutionSample",
                           str(jfr)], capture_output=True, text=True, check=True).stdout
    events = json.loads(data)["recording"]["events"]
    self_counts, inclusive = Counter(), Counter()
    for e in events:
        frames = e["values"]["stackTrace"]["frames"] if e["values"].get("stackTrace") else []
        names = [f"{f['method']['type']['name']}.{f['method']['name']}" for f in frames]
        if not names:
            continue
        self_counts[names[0]] += 1
        for n in set(names):
            inclusive[n] += 1
    total = len(events)
    lines = [f"{total} execution samples"]
    lines.append("## self")
    lines += [f"{c:6d} {100 * c / total:5.1f}% {n}" for n, c in self_counts.most_common(40)]
    lines.append("## inclusive")
    lines += [f"{c:6d} {100 * c / total:5.1f}% {n}" for n, c in inclusive.most_common(120)]
    out.write_text("\n".join(lines) + "\n")


def profile(args):
    """One pack of the largest size, warm rewrite cache, no archive: NMT, JFR and heaptrack."""
    out = Path(args.out).resolve()
    hs = HotSpot(args, out)
    n = max(int(s) for s in args.sizes.split(","))
    jars = Path(out / f"pack{n}.txt").read_text().split()
    prof = out / "profile"
    prof.mkdir(exist_ok=True)
    hs.clear_cache()
    hs.launch(jars, label="profile prime")
    nmt = "-XX:NativeMemoryTracking=summary -XX:+UnlockDiagnosticVMOptions -XX:+PrintNMTStatistics"
    r = hs.launch(jars, label="profile nmt", extra=nmt)
    (prof / "nmt.txt").write_text(hs.last_stdout)
    (prof / "nmt-report.json").write_text(json.dumps(r, indent=1))
    jfc = prof / "max.jfc"
    subprocess.run(["jfr", "configure", "method-profiling=max", "--output", str(jfc)], check=True)
    jfr = prof / "pack.jfr"
    hs.launch(jars, label="profile jfr", extra=f"-XX:StartFlightRecording=filename={jfr},settings={jfc}")
    if jfr.exists():
        jfr_summary(jfr, prof / "jfr.txt")
    if shutil.which("heaptrack") is None:
        subprocess.run("apt-get update -qq >/dev/null && apt-get install -y -qq heaptrack >/dev/null 2>&1",
                       shell=True)
    if shutil.which("heaptrack"):
        trace = prof / "heaptrack"
        r = hs.launch(jars, label="profile heaptrack", wrap=("heaptrack", "-o", str(trace)))
        (prof / "heaptrack-report.json").write_text(json.dumps(r, indent=1))
        files = sorted(prof.glob("heaptrack*.zst")) or sorted(prof.glob("heaptrack*.gz"))
        if files:
            text = subprocess.run(["heaptrack_print", "--print-leaks", "1", "--print-peaks", "1",
                                   "--print-allocators", "0", "--print-temporary", "0", "--print-histogram", "0",
                                   "--print-massif", "0", "--print-flamegraph", "0", "-n", "40", str(files[-1])],
                                  capture_output=True, text=True).stdout
            (prof / "heaptrack.txt").write_text(text)
    print(f"profile written to {prof}", file=sys.stderr)


# --------------------------------------------------------------------------------------
# Parity identity
# --------------------------------------------------------------------------------------

def parity_answers(path):
    """H8's board without what a performance change may move: wall times, peak RSS, the
    warm-load samples. Everything else (grade, verdicts, stops, phases, counted calls,
    registrations, events, first difference, root causes) is an answer or a count."""
    data = json.loads(Path(path).read_text())
    jars = {}
    for row in data["jars"]:
        row = {k: v for k, v in row.items() if k != "warm_load"}
        for side in ("decaf", "hotspot"):
            row[side] = {k: v for k, v in row[side].items() if k not in ("timings_ms", "peak_rss_kib")}
        jars[row["jar"]] = row
    return {"counts": data["counts"], "root_causes": data["root_causes"], "shim_sha256": data["shim_sha256"]}, jars


def parity_diff(before, after) -> int:
    """Print every difference between two boards' answers; exit status 1 if there is one."""
    head_a, jars_a = parity_answers(before)
    head_b, jars_b = parity_answers(after)
    differences = 0
    for key in head_a:
        if head_a[key] != head_b.get(key):
            differences += 1
            print(f"board {key}: {json.dumps(head_a[key])[:300]} -> {json.dumps(head_b.get(key))[:300]}")
    for jar in sorted(set(jars_a) | set(jars_b)):
        if jars_a.get(jar) != jars_b.get(jar):
            differences += 1
            print(f"{jar}: {jars_a.get(jar, {}).get('class')} -> {jars_b.get(jar, {}).get('class')}")
    print(f"{len(jars_a)} / {len(jars_b)} jars, {differences} differences; counts {json.dumps(head_b['counts'])}")
    return 1 if differences else 0


# --------------------------------------------------------------------------------------
# Tables
# --------------------------------------------------------------------------------------

def variant_tables(result) -> str:
    """H1's heap-sizing comparison: per size and variant, memory, time and GC (medians)."""
    lines = ["| N | Variant / cache | RSS after entry MiB | Heap committed MiB | Heap after GC MiB "
             "| GCs (full) | GC ms | Total ms | Trim ms | Committed after trim MiB | RSS after trim MiB |",
             "|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"]

    def f(m, key, fmt="{:.1f}"):
        v = m.get(key)
        return fmt.format(v) if isinstance(v, (int, float)) else "–"

    for n in result["sizes"]:
        for mode, cell in result["hotspot"].get(str(n), {}).items():
            m = cell["median"]
            lines.append(f"| {n} | {mode} | {f(m, 'rss_after_entry_mib')} | {f(m, 'heap_committed_mib')} "
                         f"| {f(m, 'heap_after_gc_mib')} | {f(m, 'gc_count', '{:.0f}')} ({f(m, 'gc_full_count', '{:.0f}')}) "
                         f"| {f(m, 'gc_total_ms', '{:.0f}')} | {f(m, 'total_ms', '{:.0f}')} | {f(m, 'trim_ms')} "
                         f"| {f(m, 'committed_after_trim_mib', '{:.0f}')} | {f(m, 'rss_after_gc_mib')} |")
    if result.get("tick"):
        lines += ["", "| N | Variant | Pauses (full) | GC p99 ms | GC max ms | GC total ms | Tick p99 ms "
                  "| Committed at end MiB | RSS at end MiB |", "|---:|---|---:|---:|---:|---:|---:|---:|---:|"]
        for n in result["sizes"]:
            for v, cell in result["tick"].get(str(n), {}).items():
                m = cell["median"]
                lines.append(f"| {n} | {v} | {f(m, 'pauses', '{:.0f}')} ({f(m, 'full_pauses', '{:.0f}')}) "
                             f"| {f(m, 'gc_p99_ms', '{:.2f}')} | {f(m, 'gc_max_ms', '{:.2f}')} "
                             f"| {f(m, 'gc_total_ms', '{:.0f}')} | {f(m, 'tick_p99_ms', '{:.2f}')} "
                             f"| {f(m, 'committed_end_mib', '{:.0f}')} | {f(m, 'rss_end_mib')} |")
    return "\n".join(lines)


def tables(result) -> str:
    sizes = result["sizes"]
    hs = result["hotspot"]
    lines = []

    def cell(n, mode, key, fmt="{:.1f}"):
        m = hs.get(str(n), {}).get(mode, {}).get("median", {})
        v = m.get(key)
        return fmt.format(v) if isinstance(v, (int, float)) else "–"

    modes = sorted({m for n in hs.values() for m in n})
    lines.append("| N | Archive / cache | Total ms | Resolve | JVM create | Loader + Mixin select | Entrypoints "
                 "| RSS after entry MiB | Peak RSS MiB | Heap after GC MiB | Metaspace MiB | Code cache MiB |")
    lines.append("|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for n in sizes:
        for mode in modes:
            lines.append(f"| {n} | {mode} | {cell(n, mode, 'total_ms', '{:.0f}')} | {cell(n, mode, 'resolve_ms', '{:.0f}')} "
                         f"| {cell(n, mode, 'jvm_create_ms', '{:.0f}')} | {cell(n, mode, 'open_ms', '{:.0f}')} "
                         f"| {cell(n, mode, 'entry_ms', '{:.0f}')} | {cell(n, mode, 'rss_after_entry_mib')} "
                         f"| {cell(n, mode, 'peak_rss_mib')} | {cell(n, mode, 'heap_after_gc_mib')} "
                         f"| {cell(n, mode, 'metaspace_mib')} | {cell(n, mode, 'code_cache_mib')} |")
    lines.append("")
    lines.append("| N | Archive / cache | Shim + parent loads | Lookup + read | Weave | Rewrite | Define | Mixin select "
                 "| Loader | Mod code, link, init |")
    lines.append("|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|")
    for n in sizes:
        for mode in modes:
            lines.append(f"| {n} | {mode} | " + " | ".join(cell(n, mode, k, "{:.0f}") for k in (
                "shim_parent_ms", "lookup_ms", "weave_ms", "rewrite_ms", "define_ms", "mixin_select_ms",
                "loader_ms", "run_ms")) + " |")
    lines.append("")
    if len(sizes) >= 2:
        hi = sizes[-1]
        lo = 50 if 50 in sizes and hi != 50 else sizes[0]
        lines.append(f"Marginal per mod, {lo} → {hi}:")
        lines.append("")
        lines.append("| Engine / mode | RSS after entry MiB/mod | Peak RSS MiB/mod | Total ms/mod | Metaspace MiB/mod | Heap after GC MiB/mod |")
        lines.append("|---|---:|---:|---:|---:|---:|")

        def slope(mode, key, engine="hotspot"):
            src = hs if engine == "hotspot" else result["interpreter"]
            try:
                a = (src[str(lo)][mode] if engine == "hotspot" else src[str(lo)])["median"][key]
                b = (src[str(hi)][mode] if engine == "hotspot" else src[str(hi)])["median"][key]
                return (b - a) / (hi - lo)
            except (KeyError, TypeError):
                return None

        def f(v, fmt="{:.2f}"):
            return fmt.format(v) if isinstance(v, (int, float)) else "–"

        for mode in modes:
            lines.append(f"| HotSpot {mode} | {f(slope(mode, 'rss_after_entry_mib'))} | {f(slope(mode, 'peak_rss_mib'))} "
                         f"| {f(slope(mode, 'total_ms'), '{:.1f}')} | {f(slope(mode, 'metaspace_mib'))} "
                         f"| {f(slope(mode, 'heap_after_gc_mib'))} |")
        if result.get("interpreter"):
            lines.append(f"| Interpreter (shared host) | {f(slope(None, 'final_rss_mib', 'interp'))} "
                         f"| {f(slope(None, 'peak_rss_mib', 'interp'))} | {f(slope(None, 'total_ms', 'interp'), '{:.1f}')} | – | – |")
        lines.append("")
    if result.get("interpreter"):
        lines.append("| N | Interpreter final RSS MiB | Peak RSS MiB | Total ms | counts |")
        lines.append("|---:|---:|---:|---:|---|")
        for n in sizes:
            m = result["interpreter"].get(str(n), {}).get("median", {})
            c = result["interpreter"].get(str(n), {}).get("counts", [])
            lines.append(f"| {n} | {m.get('final_rss_mib', 0):.1f} | {m.get('peak_rss_mib', 0):.1f} "
                         f"| {m.get('total_ms', 0):.0f} | {c[0] if c else '–'} |")
    return "\n".join(lines)


# --------------------------------------------------------------------------------------
# Sandbox
# --------------------------------------------------------------------------------------

PAYLOAD = r'''export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
set -eo pipefail
. crates/decaf-hotspot/scripts/build.sh
set -e
if [ -n "$DECAF_BENCH_INTERPRETER" ]; then
  env -u RUST_MIN_STACK cargo build --locked --release -p horizon-native-java --example pack-memory-slope 2>&1 | tail -2
fi
corpus=$(mktemp -d scratch/scale-corpus.XXXXXX)
for group in fabric; do
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/pack-memory/$group.tar" |
    tar xf - -C "$corpus"
done
test "$(find "$corpus/fabric" -name '*.jar' | wc -l)" -eq 40
# H3's pinned full Fabric surface, the one H8's parity board runs (tools/hotspot_parity.py).
shims=scratch/scale-shims
mkdir -p $shims
curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-shims/70d9b323f/fabric.tgz" -o $shims/fabric.tgz
echo "75bd864810f6c9b445185368ab89860cc04ed54cc5fd087025fd2171fcd7be1e  $shims/fabric.tgz" | sha256sum -c -
tar xf $shims/fabric.tgz -C $shims
# The archive selector needs jars on the class path (a classes directory makes every cds/aot launch
# run without an archive): package rt.jar, with the archive trainer, as the launcher does.
crates/decaf-hotspot/scripts/runtime/package-rt.sh "$OUT/classes" "$OUT/rt.jar"
CP_H3="$OUT/rt.jar:$shims/shims.jar:$(ls scratch/libs/*.jar | tr '\n' ':')"
asm=$(ls scratch/libs/asm-9*.jar scratch/libs/asm-commons-9*.jar | tr '\n' ':')
python3 tools/hotspot_pack_bench.py run --bin "$BIN" --cp "${CP_H3%:}" --facts "$shims/facts.txt" \
  --corpus "$corpus" --asm "${asm%:}" --out scratch/scale-run \
  ${DECAF_BENCH_INTERPRETER:+--interpreter target/release/examples/pack-memory-slope} \
  --result scratch/results/scale.json '''


def agentbox(args):
    options = ["--sizes", args.sizes, "--reps", str(args.reps), "--archives", args.archives]
    options += ["--variants", args.variants] if args.variants else []
    options += ["--base", args.base] if args.base else []
    options += ["--tick"] if args.tick else []
    payload = PAYLOAD + shlex.join(options)
    if args.profile:
        # The same inputs, then the largest pack profiled; tarred for --pull.
        payload += "\n"
        payload += ('python3 tools/hotspot_pack_bench.py profile --bin "$BIN" --cp "${CP_H3%:}" '
                    '--facts "$shims/facts.txt" --out scratch/scale-run ' + shlex.join(["--sizes", args.sizes]) +
                    "\nrm -f scratch/scale-run/profile/*.jfr scratch/scale-run/profile/heaptrack*.zst"
                    "\ntar czf scratch/results/scale-profile.tgz -C scratch/scale-run profile")
    subprocess.run(["agentbox", "run", "--id", args.id, "--snapshot", "decaf-dev",
                    "--timeout", args.sandbox_timeout, "-e", "JAVA_HOME=/opt/jdk25",
                    *(["-e", "DECAF_BENCH_INTERPRETER=1"] if not args.no_interpreter else []), "-e",
                    "PATH=/opt/jdk25/bin:/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin",
                    "-e", "RUSTC_WRAPPER=sccache", "-e", "CARGO_INCREMENTAL=0",
                    "-e", "CARGO_BUILD_JOBS=4", "-e", "CARGO_PROFILE_DEV_DEBUG=0",
                    "-e", "CARGO_PROFILE_TEST_DEBUG=0",
                    "--cache", "cargo-reg-decaf-{{hash:Cargo.lock}}=/root/.cargo/registry,/root/.cargo/git",
                    "--pull", str(DEFAULT_OUTPUT), *(["--pull", "scratch/results/scale-profile.tgz"] if args.profile else []),
                    "--", payload], cwd=ROOT, check=True)
    result = json.loads((ROOT / DEFAULT_OUTPUT).read_text())
    print(tables(result))
    if result.get("variants"):
        print(variant_tables(result))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode", nargs="?", choices=("run", "profile", "table", "parity-diff"),
                   help="run or profile inside the sandbox (profile after run), or print tables")
    p.add_argument("file", nargs="*", help="table: the result JSON; parity-diff: two parity.json boards")
    p.add_argument("--agentbox", action="store_true")
    p.add_argument("--id", default="decaf-hs-scale")
    p.add_argument("--profile", action="store_true", help="with --agentbox: also profile the largest pack")
    p.add_argument("--bin")
    p.add_argument("--cp")
    p.add_argument("--facts")
    p.add_argument("--corpus")
    p.add_argument("--asm")
    p.add_argument("--out", default="scratch/scale-run")
    p.add_argument("--result", default=str(DEFAULT_OUTPUT))
    p.add_argument("--interpreter")
    p.add_argument("--sizes", default="10,50,100,200")
    p.add_argument("--reps", type=int, default=3)
    p.add_argument("--archives", default=",".join(ARCHIVES))
    p.add_argument("--timeout", type=float, default=600)
    p.add_argument("--variants", default="", help="'name=JVM flags;...' appended to lowmem (H1's sizing runs)")
    p.add_argument("--base", default="", help="comma-separated base jar names: skip the base-set selection")
    p.add_argument("--tick", action="store_true", help="also run the tick loop per size, variant and repetition")
    p.add_argument("--no-interpreter", action="store_true", help="with --agentbox: skip the interpreter comparison")
    p.add_argument("--sandbox-timeout", default="120m", help="with --agentbox: the sandbox command's time limit")
    args = p.parse_args()
    if args.agentbox:
        agentbox(args)
    elif args.mode == "run":
        measure(args)
    elif args.mode == "profile":
        profile(args)
    elif args.mode == "table":
        result = json.loads(Path(args.file[0]).read_text())
        print(tables(result))
        if result.get("variants"):
            print(variant_tables(result))
    elif args.mode == "parity-diff":
        sys.exit(parity_diff(*args.file))
    else:
        p.error("give --agentbox, run or table")


if __name__ == "__main__":
    main()
