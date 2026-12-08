#!/usr/bin/env python3
"""Compare one interpreter census and one embedded-JVM run per jar. Linux/Python 3.9+."""
import argparse
from collections import Counter
import hashlib
import itertools
import json
import os
from pathlib import Path
import queue
import re
import resource
import select
import shlex
import signal
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fabric_api  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
SPIKE = ROOT / "crates/decaf-hotspot"
DEFAULT_OUTPUT = Path("scratch/results/parity.json")
SHIMS = ROOT / "scratch/parity-shims"
CLASSES = ("MATCH", "HOTSPOT_BETTER", "HOTSPOT_UNVERIFIED", "HOTSPOT_WORSE",
           "NOT_REACHED", "DIVERGENT", "INTERPRETER_CENSUS_BUG", "PROCESS_FAILURE", "UNSTABLE")
PROGRESS = {"refused": 0, "partial": 1, "hollow": 2, "ran-clean": 2}

PHASES = ("bootstrap_mixins", "entrypoints", "inject_event_subscribers",
          "lifecycle.Construct", "lifecycle.CommonSetup", "lifecycle.SidedSetup",
          "lifecycle.EnqueueImc", "lifecycle.ProcessImc", "lifecycle.LoadComplete",
          "lifecycle.NetworkSetup", "content_defaults")
STAGE_ORDER = ("load", "discover", "seed", *PHASES)
SHIM_RELEASE = "70d9b323f"
SHIM_ARCHIVES = {
    "fabric": "75bd864810f6c9b445185368ab89860cc04ed54cc5fd087025fd2171fcd7be1e",
    "neoforge": "580d9cd00b1f43c6c117185656a01aed0069539afb5a7efe560f891c80515bc1",
    "servux": "7f40f4080a9c5d006e77f044a39561a6ddcce6118970d01bbb86543faf330957",
}
# Pack-specific networking modules verified for this exact Servux artifact.
SERVUX = "192fbd8d87376c1602260fd094e738b3dcb211c3a81796b9fbd24e1104fd47a4"
COLLECTIVE_NEOFORGE = "1f3411cf7d70b9b6769b5352f5db397eb3cd421995f2740b2de7097fae0b7afc"

# Only a full JVM method descriptor unambiguously names a callable member.
IDENT = r"[A-Za-z_$][\w$]*"
OWNER = rf"{IDENT}(?:/{IDENT})*"
TYPE = rf"\[*(?:[BCDFIJSZ]|L{OWNER};)"
MEMBER = re.compile(rf"{OWNER}#(?:{IDENT}|<init>|<clinit>)\((?:{TYPE})*\)(?:V|{TYPE})")
# #705: using a counted placeholder's value is refused, naming the counted call.
# The interpreter reports it bare; the bridge prefixes the call site that tried
# to use the value. Both name the same member and the same refusal kind.
# A counted static field read names its field the same way, `Owner#NAMEType;`.
FIELD = re.compile(rf"{OWNER}#{IDENT}{TYPE}")
UNKNOWN_VALUE = re.compile(
    rf"unknown value from counted host call (?P<member>{MEMBER.pattern}|{FIELD.pattern}) was used")


def split_counts(histogram, bridge):
    paired, diagnostics = {}, Counter(bridge)
    for key, count in histogram.items():
        if type(count) is not int or count <= 0:
            raise ValueError(f"invalid count {key}={count}")
        if MEMBER.fullmatch(key) and not key.startswith(("decaf/rt/Bridge#refuse(", "Bridge#refuse(")):
            paired[key] = count
        else:
            diagnostics[key] += count
    return paired, dict(diagnostics)


def npe_message(message):
    message = message.partition(" because ")[0]
    # The H3 method-handle adapter reports a null receiver using the JVM
    # reference kind and simple type names. Only the zero-argument form can
    # map unambiguously to the interpreter's owner.method(parameter types).
    handle = re.fullmatch(r"Cannot invoke ([\w.$]+\(\))[\w.$\[\]]+/(?:invokeInterface|invokeVirtual) with null receiver", message)
    return f'Cannot invoke "{handle[1]}"' if handle else message


def stop(stage, detail):
    # Preserve bytecode offsets / Java line numbers in detail. Only owner and
    # method are portable between the interpreter and a HotSpot stack trace.
    at = re.search(r"\(at ([^ (;)]+)", detail)
    site = at[1] if at else None
    if site:
        if "#" in site:
            site = site.replace("/", ".").replace("#", ".")
        elif site.startswith("java.base/"):
            site = site.split("/", 1)[1]
    error = re.search(r"\b((?:[\w$]+[./])+[\w$]*(?:Exception|Error|Refused))\b", detail)
    prefix = re.match(r"(?:main|client|server|neoforge) ([\w.$]+): ", detail)
    entry = prefix[1] if prefix else None
    message = detail[error.end():].split(" (at ", 1)[0].strip(": ") if error else None
    if error and error[1].replace("/", ".") == "java.lang.NullPointerException" and message:
        message = npe_message(message)
    if message in ("null", ""):
        message = None
    # Keep nested causes as well as the top-level exception. Comparing only the
    # class/site would hide two missing methods or classes at the same site.
    causes = []
    for match in re.finditer(r"( <- caused by |; caused by )(.+?)(?= <- caused by |; caused by |$)", detail):
        cause = match[2].partition(" (at ")[0]
        if match[1].startswith(";") and " (at " not in match[2]:
            cause = cause.removesuffix(")")
        if cause.startswith(("java.lang.NullPointerException:", "java/lang/NullPointerException:")):
            prefix, _, message_text = cause.partition(": ")
            cause = prefix + ": " + npe_message(message_text)
        causes.append(cause)
    if detail == "no entrypoint":
        return {"stage": "discover", "site": "NativeJar::discover_entrypoints_on",
                "error_class": "NoEntrypoint", "detail": detail}
    locations = {"load": "NativeJar::from_path", "seed": "NativeJar::try_seed_host",
                 "resolve": "loader::fabric::prepare_staged"}
    error_class = error[1].replace("/", ".") if error else "OpaqueRefusal"
    native = re.search(r"(?:^|: )([A-Z]\w+)(?=\(| \{)", detail)
    if not error and native:
        error_class = "NativeError::" + native[1]
        message = detail[native.end():]
    return {"stage": stage, "site": site or entry or locations.get(stage), "entry": entry,
            "error_class": error_class,
            "message": message, "causes": causes, "detail": detail}


def stop_identity(failure):
    if failure is None:
        return None
    # #705: a counted placeholder's value is unusable, and both runtimes refuse.
    # The interpreter names the counted member directly; the bridge prefixes the
    # call site whose receiver or argument was that value. Only the stage, the
    # counted member and the refusal kind identify the stop.
    if refusal := unknown_value_refusal(failure):
        return refusal
    identity = tuple(failure.get(k) for k in ("stage", "site", "error_class", "entry", "message", "causes"))
    opaque = not failure["site"] or failure["error_class"] == "OpaqueRefusal"
    return identity + (failure["detail"] if opaque else None,)


def unknown_value_refusal(failure):
    """`(stage, kind, member)` for a counted-placeholder refusal, else None.

    The interpreter names the counted call and nothing else; the bridge prefixes
    the call site whose receiver or argument was the placeholder. Neither prefix
    is portable, so the identity is the stage, the refusal kind and the member.
    """
    match = UNKNOWN_VALUE.search(failure.get("detail") or "")
    if not match:
        return None
    return (failure.get("stage"), "Refused", "UnknownValueUsed", match[1])


def output_delta(a, b):
    for i, (left, right) in enumerate(itertools.zip_longest(a["registrations"], b["registrations"])):
        if left != right:
            return {"fact": f"registrations[{i}]", "decaf": left, "hotspot": right}
    for group in ("events", "unsupported"):
        left, right = a["events"][group], b["events"][group]
        for key in sorted(left.keys() | right.keys()):
            if left.get(key, 0) != right.get(key, 0):
                return {"fact": f"events.{group}.{key}", "decaf": left.get(key, 0),
                        "hotspot": right.get(key, 0)}
    return None


def subset_outputs(less, more):
    regs = less["registrations"]
    return (regs == more["registrations"][:len(regs)]
            and all(n <= more["events"][group].get(key, 0) for group in ("events", "unsupported")
                    for key, n in less["events"][group].items()))


def not_reached(less, more):
    if not subset_outputs(less, more):
        return None
    # Find the first checkpoint producing a row or multiplicity beyond the
    # shorter trace. A later missing phase cannot explain an earlier delta.
    first = next((p["stage"] for p in more["phases"] if not subset_outputs(p, less)), None)
    other_stops = {f["stage"] for f in more["stops"]}
    checkpoints = {p["stage"] for p in more["phases"]}
    later_stops = [STAGE_ORDER.index(stage) for stage in other_stops if stage in STAGE_ORDER]
    for failure in less["stops"]:
        stage = failure["stage"]
        if stage not in STAGE_ORDER or stage in other_stops:
            continue
        rank = STAGE_ORDER.index(stage)
        if first in STAGE_ORDER and rank > STAGE_ORDER.index(first):
            continue
        if not other_stops or stage in checkpoints or any(other > rank for other in later_stops):
            return {"stage": stage, "reason": "earlier stop", "stop": failure}
    if first in less["missing_phases"]:
        return {"stage": first, "reason": "missing phase"}
    return None


def residual_counts(a, b):
    result = {}
    left, right = Counter(a["counted_calls"] or {}), Counter(b["counted_calls"] or {})
    if left != right:
        result["counted_calls"] = {"decaf_excess": dict(left - right), "hotspot_excess": dict(right - left)}
    if a["unpaired_counts"] or b["unpaired_counts"]:
        result["unpaired_counts"] = {"decaf_diagnostics": a["unpaired_counts"],
                                     "hotspot_diagnostics": b["unpaired_counts"]}
    return result


def diff(a, b, digest=None):
    grade = classify(a, b, digest)
    residual = residual_counts(a, b)
    if residual:
        grade["residual_counts"] = residual
    return grade


def classify(a, b, digest):
    def result(label, key, x, y):
        return {"class": label, "first_difference": {"fact": key, "decaf": x, "hotspot": y}}

    if any("sample_variants" in run for run in (a, b)):
        return result("UNSTABLE", "sample_variants", a.get("sample_variants"), b.get("sample_variants"))
    av, bv = a["verdict"], b["verdict"]
    if av in ("timeout", "crash") or bv in ("timeout", "crash"):
        failure = result("PROCESS_FAILURE", "stops", a["stops"], b["stops"])
        if a["events"] is not None and b["events"] is not None:
            failure["observed_output_difference"] = output_delta(a, b)
        return failure
    delta = output_delta(a, b)
    # Verified multi-loader jar: the shared scanner selected this old Forge-only
    # entry for both NeoForge runs. Require actual execution evidence on both.
    wrong_entry = "com.natamus.collective.CollectiveForge"
    if digest == COLLECTIVE_NEOFORGE and a["kind"].startswith("neoforge") and all(
            any(f.get("entry") == wrong_entry for f in run["stops"]) for run in (a, b)):
        return {"class": "INTERPRETER_CENSUS_BUG", "first_difference": delta,
                "evidence": {"site": wrong_entry, "annotation": "net.minecraftforge.fml.common.Mod"}}
    if delta:
        # Attribute a subscriber-phase delta only when *every* concrete output
        # agreed beforehand and that phase produced the entire final difference.
        phases = {p["stage"]: p for p in a["phases"]}
        before, after = phases.get("entrypoints"), phases.get("inject_event_subscribers")
        if (not a["kind"].startswith("neoforge") and before and after and not a["stops"] and not b["stops"]
                and "inject_event_subscribers" in b["missing_phases"]
                and not output_delta(before, b) and not output_delta(after, a)):
            return {"class": "INTERPRETER_CENSUS_BUG",
                    "first_difference": delta,
                    "evidence": {"stage": "inject_event_subscribers",
                                 "site": "NativeJar::inject_event_subscribers",
                                 "error_class": "UnexpectedLoaderPhase"}}
        for side, less, more in (("hotspot", b, a), ("decaf", a, b)):
            evidence = not_reached(less, more)
            if evidence:
                return {"class": "NOT_REACHED", "first_difference": delta,
                        "evidence": {"side": side, **evidence}}
        return {"class": "DIVERGENT", "first_difference": delta}

    for i, (left, right) in enumerate(itertools.zip_longest(a["stops"], b["stops"])):
        if stop_identity(left) != stop_identity(right):
            label = ("HOTSPOT_WORSE" if PROGRESS[bv] < PROGRESS[av] else
                     "HOTSPOT_UNVERIFIED" if PROGRESS[bv] > PROGRESS[av] else "DIVERGENT")
            return result(label, f"stops[{i}]", left, right)
    if av == bv == "refused" and a["stops"]:
        return {"class": "MATCH", "first_difference": None, "matched": "refusal"}
    ac, bc = Counter(a["counted_calls"]), Counter(b["counted_calls"])
    if a["unpaired_counts"] or b["unpaired_counts"]:
        return result("HOTSPOT_UNVERIFIED", "unpaired_counts", a["unpaired_counts"], b["unpaired_counts"])
    if ac != bc:
        return result("HOTSPOT_WORSE" if bc - ac else "HOTSPOT_UNVERIFIED", "counted_calls", ac, bc)
    if av != bv:
        return result("HOTSPOT_UNVERIFIED", "verdict", av, bv)
    return {"class": "MATCH", "first_difference": None}


def normalize(report, runtime, kind):
    phases = report.get("phases", [])
    if report.get("status") == "error":
        stage = report.get("stage")
        reason = report["error"]
        if runtime == "hotspot":
            stage = reason.partition(":")[0]
        if stage not in ("load", "discover", "seed"):
            failed = process_outcome(1, reason, kind)
            failed["stops"] = [stop("driver", reason)]
            return failed
        report = {"verdict": "refused", "registrations": [], "counted_calls": {},
                  "events": {"events": {}, "unsupported": {}}}
        stops = [stop(stage, reason)]
    else:
        if runtime == "hotspot" and report["schema_version"] != 2:
            raise ValueError("incompatible HotSpot facts contract")
        stops = [stop(p["stage"], f) for p in phases for f in p["failures"]]
        if report["verdict"] == "refused" and not stops:
            # A refusal that ran no phase. HotSpot names the loader step and the rule in `stage`
            # and `reason` (a missing `depends`, a duplicate id, no mod for this side). Only a
            # report that names neither is the bare "no entrypoint" discovery refusal; labelling
            # a dependency refusal that way hid why nine Fabric jars stopped (7 December board).
            named = report.get("reason")
            # `discover` is the bare refusal on both runtimes ("no main entrypoint" is the same
            # fact as the interpreter's "no entrypoint"), so it keeps its portable identity.
            if runtime == "hotspot" and report.get("stage") not in (None, "discover") and named:
                stops = [stop(report["stage"], named)]
            else:
                stops = [stop("discover", "no entrypoint")]
        reason = "\n".join(s["detail"] for s in stops) or None
    label = {"ran-hollow": "hollow", "ran-partial": "partial"}.get(report["verdict"], report["verdict"])
    if label not in PROGRESS:
        raise ValueError(f"unknown verdict {label}")
    calls, diag = split_counts(report["counted_calls"], report.get("bridge_diagnostics", []))
    if outside := report.get("outside_context_refusals", 0):
        diag["bridge outside Decaf context"] = outside
    if reason is None and label == "hollow":
        reason = f"{sum(calls.values()) + sum(diag.values())} counted calls"
    events = report.get("game_listeners", report.get("events"))
    if events is None or any(not isinstance(events[k], dict) for k in ("events","unsupported")):
        raise ValueError("missing event histograms")
    return {"schema_version": 2, "kind": kind, "verdict": label, "reason": reason, "stops": stops,
            "phases": phases,
            "missing_phases": ([stage for stage in PHASES if stage not in {p["stage"] for p in phases}]
                               if runtime == "decaf" else report.get("missing_phases", [])),
            "counted_calls": calls,
            "unpaired_counts": diag, "registrations": report["registrations"], "events": events}


def process_outcome(code, detail, kind, timed_out=False):
    label = "timeout" if timed_out else "crash"
    error = "Timeout" if timed_out else signal.Signals(-code).name if code < 0 else f"exit({code})"
    return {"schema_version": 2, "kind": kind, "verdict": label, "reason": detail,
            "stops": [{"stage": "process", "site": None, "error_class": error, "detail": detail}],
            "phases": [], "missing_phases": [], "counted_calls": None, "unpaired_counts": None,
            "registrations": None, "events": None}


def measure(stdout, timeout, cmd):
    # Invoked in a fresh parent so RUSAGE_CHILDREN belongs to exactly one run.
    # A process group covers descendants which inherit the runner's descriptors.
    start = time.monotonic()
    timed_out = False
    with open(stdout, "wb") as output, tempfile.TemporaryFile() as errors:
        proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=output, stderr=errors,
                                start_new_session=True)
        fd = os.pidfd_open(proc.pid)
        try:
            if not select.select([fd], [], [], timeout)[0]:
                timed_out = True
                os.killpg(proc.pid, signal.SIGKILL)
        finally:
            os.close(fd)
        proc.wait()
        elapsed = time.monotonic() - start
        errors.seek(max(0, errors.tell() - 2048))
        print(json.dumps({"exit": proc.returncode, "timed_out": timed_out, "wall_s": elapsed,
                          "peak_rss_kib": resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
                          "stderr_tail": errors.read().decode(errors="replace")}))


def parity_env(runtime, work):
    env = {k: os.environ[k] for k in ("JAVA_HOME", "PATH", "LD_LIBRARY_PATH") if k in os.environ}
    env.update(TMPDIR=work, HOME=work, LANG="C.UTF-8", TZ="UTC")
    # Review round 5 (crates/horizon-native-java/src/io_epoch.rs): with DECAF_EPOCH_TRACE set
    # for the board, each sample writes the first counted call that set the file model's epoch
    # to its own work dir, and `sample` reports it as `epoch_first`.
    if os.environ.get("DECAF_EPOCH_TRACE"):
        env["DECAF_EPOCH_TRACE"] = str(Path(work) / "epoch-trace")
    if runtime == "hotspot":
        # HotSpot uses the last -D for a property. Keep tuning flags from the caller.
        opts = os.environ.get("DECAF_JVM_OPTS", "")
        env["DECAF_JVM_OPTS"] = f"{opts} -Duser.language=en -Duser.country=US -Duser.timezone=UTC".strip()
        # An application archive (docs/hotspot/scale.md, "Archives") must not change an answer: the
        # board can be run once per mode and compared with `hotspot_pack_bench.py parity-diff`.
        for key in ("DECAF_ARCHIVE_MODE", "DECAF_ARCHIVE_DIR"):
            if key in os.environ:
                env[key] = os.environ[key]
        # The pinned Fabric Loader that selects every Fabric launch (scripts/fetch_loader.sh).
        # Without it HotSpot refuses every Fabric jar at `resolve`; `run` checks it is set.
        if "DECAF_FABRIC_RESOLVER_CP" in os.environ:
            env["DECAF_FABRIC_RESOLVER_CP"] = os.environ["DECAF_FABRIC_RESOLVER_CP"]
    return env


def sample(cmd, runtime, kind, timeout, tmp):
    with tempfile.TemporaryDirectory(dir=tmp) as work:
        stdout = Path(work) / "stdout"
        report_path = stdout
        if runtime == "hotspot":
            report_path = Path(work) / "facts.json"
            cmd = [*cmd, "--report-file", report_path]
        measured = subprocess.run(
            [sys.executable, __file__, "--measure", stdout, str(timeout), "unshare", "-rn", "--", *cmd],
            cwd=work, env=parity_env(runtime, work), capture_output=True, text=True, check=True)
        usage = json.loads(measured.stdout)
        code = usage["exit"]
        if usage["stderr_tail"].startswith("unshare:"):
            raise RuntimeError(usage["stderr_tail"])
        # H1 flushes a dedicated file before bounded shutdown. Guest logs and
        # shutdown hooks can write to stdout after that checkpoint.
        lines = report_path.read_bytes().splitlines() if report_path.exists() else []
        try:
            report = json.loads(lines[-1]) if lines else None
        except ValueError:
            report = None
        timed_out = usage["timed_out"]
        detail = usage["stderr_tail"] or "process exited without facts"
        if isinstance(report, dict) and (code == 0 or (code == 1 and report.get("status") == "error")):
            facts = normalize(report, runtime, kind)
        elif isinstance(report, dict) and runtime == "hotspot":
            facts = normalize(report, runtime, kind)
            facts["verdict_before_shutdown"] = facts["verdict"]
            deadline = timed_out or code == 124
            facts["verdict"] = "timeout" if deadline else "crash"
            facts["reason"] = usage["stderr_tail"] or f"VM shutdown exited with status {code}"
            facts["stops"].append({"stage": "shutdown", "site": "Vm::destroy",
                                   "error_class": "ShutdownTimeout" if deadline else f"exit({code})",
                                   "detail": facts["reason"]})
        else:
            facts = process_outcome(code, detail, kind, timed_out)
        facts["timings_ms"] = {"wall": round(1000 * usage["wall_s"], 2)}
        facts["peak_rss_kib"] = usage["peak_rss_kib"]
        trace = Path(work) / "epoch-trace"
        if trace.exists():
            facts["epoch_first"] = trace.read_text(errors="replace").splitlines()[:1] or None
        return facts


def stages(jar, loader):
    if loader == "neoforge":
        return ["neoforge", "neoforge-client"]
    try:
        with zipfile.ZipFile(jar) as zf:
            # Some shipped metadata contains literal control characters in its description.
            meta = json.loads(zf.read("fabric.mod.json").decode("utf-8-sig"), strict=False)
    except (zipfile.BadZipFile, KeyError, ValueError):
        # Let the CLI report the actual discovery or load error.
        meta = {}
    if meta.get("environment") == "client":
        return ["main-client", "client"]
    return ["main", "server", "client"]


def summarize(samples):
    first = samples[0].copy()
    snapshots = [{k: v for k, v in sample.items() if k not in ("peak_rss_kib", "timings_ms")}
                 for sample in samples]
    def identity(snapshot):
        if not snapshot["stops"]:
            return snapshot
        # Raw details repeat in reason and the phase failure strings. Preserve
        # them for triage, but compare the same normalized stops on every axis.
        return dict(snapshot, reason=None, stops=[stop_identity(s) for s in snapshot["stops"]],
                    phases=[{k: v for k, v in p.items() if k != "failures"} for p in snapshot["phases"]])
    if any(identity(s) != identity(snapshots[0]) for s in snapshots[1:]):
        first["sample_variants"] = snapshots
    first["peak_rss_kib"] = int(statistics.median(f["peak_rss_kib"] for f in samples))
    first["timings_ms"] = {"wall": statistics.median(f["timings_ms"]["wall"] for f in samples)}
    return first


def summarize_warm(samples):
    result = {"samples": samples}
    for key in ("load_ms", "native_allocated_delta_bytes", "heap_after_gc_delta_bytes", "metaspace_delta_bytes"):
        result[key] = statistics.median(s[key] for s in samples) if all(key in s for s in samples) else None
    return result


def warm_process(cmd, env, work, timeout):
    # Keep one worker for the corpus. Its start/end markers bound the timeout
    # for each mod, including warmups, and identify a process-level failure.
    records = queue.Queue()
    active = samples = None
    with tempfile.TemporaryFile() as errors:
        proc = subprocess.Popen(cmd, env=env, cwd=work, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=errors, start_new_session=True)

        def read():
            try:
                for line in proc.stdout:
                    records.put(line)
            finally:
                records.put(None)

        reader = threading.Thread(target=read, daemon=True)
        reader.start()
        try:
            while (line := records.get(timeout=timeout)) is not None:
                record = json.loads(line)
                if isinstance(record, list):
                    samples = record
                elif "warm_start" in record:
                    active = record["warm_start"]
                elif "warm_end" in record:
                    active = None
                else:
                    return None, active, f"warm driver: {record}"
            if proc.wait(timeout=timeout) or samples is None:
                errors.seek(max(0, errors.tell() - 2048))
                return None, active, f"exit {proc.returncode}: {errors.read().decode(errors='replace')}"
            return samples, None, None
        except (queue.Empty, subprocess.TimeoutExpired):
            return None, active, f"warm deadline ({timeout}s)"
        except ValueError as exc:
            return None, active, f"malformed warm record: {exc}"
        finally:
            if proc.poll() is None or reader.is_alive():
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                proc.wait()
            reader.join(timeout=1)
            proc.stdout.close()


def warm_measurements(rows, root, args, tmp, libs):
    manifest = []
    for row in rows:
        loader = row["shim_artifact"]
        manifest.append({"jar": row["jar"], "path": str(root / row["jar"]), "kind": row["kind"],
                         "facts": str(SHIMS / loader / "facts.txt"),
                         "shims": str(SHIMS / loader / "shims.jar")})
    cp = os.pathsep.join(map(str, [ROOT / "scratch/build/classes", *libs]))
    with tempfile.TemporaryDirectory(dir=tmp) as work:
        path = Path(work) / "manifest.json"
        for side in ("decaf", "hotspot"):
            cmd = ["unshare", "-rn", "--", SPIKE / "target/release/decaf-hotspot",
                   "run" if side == "decaf" else "bare", "--facts-json", "--kind", side, "--cp", cp, "--n", str(args.runs), path]
            env = parity_env(side, work)
            pending = dict(zip((r["jar"] for r in rows), rows))
            while pending:
                path.write_text(json.dumps([m for m in manifest if m["jar"] in pending]))
                samples, active, error = warm_process(cmd, env, work, args.timeout)
                if error is None and [s.get("jar") if isinstance(s, dict) else None for s in samples] != list(pending) * args.runs:
                    error = "incomplete or reordered warm samples"
                if error:
                    # Restart with the remaining jars after an identified crash.
                    # A worker startup or shutdown failure has no responsible mod.
                    for jar in [active] if active in pending else list(pending):
                        pending.pop(jar).setdefault("warm_load", {})[side] = {"error": error}
                    continue
                for i, row in enumerate(pending.values()):
                    row.setdefault("warm_load", {})[side] = summarize_warm(samples[i::len(pending)])
                break


def root_causes(rows):
    """Rank observed blockers. A jar contributes at most once per cause."""
    groups = {}

    def record(cause, owner):
        groups.setdefault((cause, owner), set()).add(row["jar"])

    for row in rows:
        side = "H5b" if row["kind"].startswith("neoforge") else "H5a"
        if row["class"] == "INTERPRETER_CENSUS_BUG":
            evidence = row["evidence"]
            record(evidence["site"], "Interpreter census")
        if row["class"] == "NOT_REACHED" and row["evidence"]["reason"] == "missing phase":
            owner = "Interpreter census" if row["evidence"]["side"] == "decaf" else side
            record("Missing " + row["evidence"]["stage"], owner)
        hs = row["hotspot"]
        for text in (hs["unpaired_counts"] or {}):
            if "no shim class" in text:
                record(text.partition(":")[0] + " — no shim class", "H2")
            elif "target is not a jar class or object" in text or "no game event fires" in text:
                record(text, "H5b")
        for failure in hs["stops"]:
            if row["class"] in ("MATCH", "INTERPRETER_CENSUS_BUG"):
                continue
            error, msg = failure["error_class"], failure.get("message")
            if error == "java.lang.NoClassDefFoundError" and msg:
                record(f"Unavailable class {msg}", side)
            elif error == "java.lang.NoSuchMethodError" and msg:
                record(f"Missing member {msg}", "H3")
            elif error == "java.lang.NullPointerException" and msg:
                record(f"{msg} at {failure['site']}", side)
    return [{"cause": cause, "owner": owner, "count": len(jars), "jars": sorted(jars)}
            for (cause, owner), jars in sorted(groups.items(), key=lambda g: (-len(g[1]), g[0]))]


def run(args):
    root = args.corpus.resolve()
    jars = sorted(root.rglob("*.jar"))
    if not jars:
        raise ValueError(f"empty corpus: {root}")
    subprocess.run(["unshare", "-rn", "--", "true"], check=True)
    results = []
    build = ROOT / "scratch/build"
    libs = sorted((ROOT / "scratch/libs").glob("*.jar"))
    if not libs:
        raise ValueError("missing runtime libraries in scratch/libs")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    tmp = args.output.parent.resolve()
    # Fabric Loader 0.20.1 selects every HotSpot launch, and Decaf no longer stands in for Fabric
    # API: a Fabric jar that depends on one of the pinned Fabric API jar's ids runs with that
    # jar, as it would under real Fabric (tools/fabric_api.py). The interpreter keeps its own
    # stand-in and runs the jar alone.
    if "DECAF_FABRIC_RESOLVER_CP" not in os.environ:
        raise ValueError("DECAF_FABRIC_RESOLVER_CP is unset: source crates/decaf-hotspot/scripts/build.sh")
    if not fabric_api.verified(args.fabric_api):
        raise ValueError(f"--fabric-api is not the pinned jar: {args.fabric_api}")
    api_ids = fabric_api.api_ids(args.fabric_api)
    shim_artifacts = {side: {f: hashlib.sha256((SHIMS / side / f).read_bytes()).hexdigest()
                            for f in ("shims.jar", "facts.txt")} for side in SHIM_ARCHIVES}
    for jar in jars:
        rel = jar.relative_to(root)
        # The corpus directory wins for dual-loader jars.
        loader = {"fabric": "fabric", "neoforge": "neoforge", "oracle": "neoforge"}[rel.parts[0]]
        digest = hashlib.sha256(jar.read_bytes()).hexdigest()
        artifact = "servux" if loader == "fabric" and digest == SERVUX else loader
        # The archive selector needs jars: with DECAF_ARCHIVE_MODE the runtime is `rt.jar`.
        runtime = build / "rt.jar" if os.environ.get("DECAF_ARCHIVE_MODE") else build / "classes"
        cp = os.pathsep.join(map(str, [runtime, SHIMS / artifact / "shims.jar", *libs]))
        for kind in stages(jar, loader):
            cmd = [ROOT / "target/fast/horizon-native-java", "--parity-facts"]
            if kind == "main-client":
                cmd += ["--client-role", jar, "main"]
            else:
                cmd += [jar, kind]
            first = sample(cmd, "decaf", kind, args.timeout, tmp)
            if (first["verdict"], first["reason"]) != ("refused", "no entrypoint"):
                break
        with_api = loader == "fabric" and fabric_api.needs([jar], api_ids)
        hcmd = [SPIKE / "target/release/decaf-hotspot", "run", "--facts-json", "--facts",
                SHIMS / artifact / "facts.txt", "--cp", cp, "--kind", kind, jar]
        if with_api:
            hcmd.append(args.fabric_api.resolve())
        decaf = summarize([first] + [sample(cmd, "decaf", kind, args.timeout, tmp)
                                     for _ in range(args.runs - 1)])
        hotspot = summarize([sample(hcmd, "hotspot", kind, args.timeout, tmp)
                             for _ in range(args.runs)])
        row = {"jar": str(rel), "sha256": digest, "shim_artifact": artifact,
               "kind": kind, "with_fabric_api": with_api,
               "decaf": decaf, "hotspot": hotspot, **diff(decaf, hotspot, digest)}
        print(row["class"], rel, flush=True)
        if row["class"] == "DIVERGENT":
            print("  " + json.dumps(row["first_difference"], ensure_ascii=False), flush=True)
        results.append(row)
    warm_measurements(results, root, args, tmp, libs)
    counts = Counter(r["class"] for r in results)
    data = {"schema_version": 2, "repetitions": args.runs,
            "root_causes": root_causes(results), "fabric_api": fabric_api.pin()["filename"],
            "shim_release": SHIM_RELEASE, "shim_sha256": shim_artifacts,
            "counts": {k: counts[k] for k in CLASSES}, "jars": results}
    with tempfile.NamedTemporaryFile("w", dir=args.output.parent, delete=False) as pending:
        json.dump(data, pending, indent=2, ensure_ascii=False)
        pending.write("\n")
    Path(pending.name).replace(args.output)
    for cause in data["root_causes"][:5]:
        print(f"{cause['count']} jars · {cause['owner']} · {cause['cause']}")
    print(json.dumps(data["counts"]))


def agentbox(args):
    suffix = f"-{args.archive}" if args.archive != "none" else ""
    # These keys are the existing read-only batch inputs. Only the result leaves the VM.
    payload = '''export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
set -eo pipefail
. crates/decaf-hotspot/scripts/build.sh
set -e
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java
python3 tools/hotspot_parity.py --self-test
corpus=$(mktemp -d scratch/parity-corpus.XXXXXX)
trap 'rm -rf -- "$corpus"' EXIT
'''
    for group, checksum in SHIM_ARCHIVES.items():
        payload += f'''archive="$corpus/{group}.tgz"
curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-shims/{SHIM_RELEASE}/{group}.tgz" -o "$archive"
echo "{checksum}  $archive" | sha256sum -c -
mkdir -p "scratch/parity-shims/{group}"
tar xf "$archive" -C "scratch/parity-shims/{group}"
'''
    payload += '''for group in fabric neoforge oracle; do
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/pack-memory/$group.tar" |
    tar xf - -C "$corpus"
done
api=$(python3 tools/fabric_api.py fetch scratch/fabric-api)
export DECAF_JVM_OPTS="-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m"
'''
    if args.archive != "none":
        # The same board with an application archive (trained on first use, one per shim jar).
        payload += f'''crates/decaf-hotspot/scripts/runtime/package-rt.sh scratch/build/classes scratch/build/rt.jar
export DECAF_ARCHIVE_MODE={args.archive} DECAF_ARCHIVE_DIR="$PWD/scratch/results/archive-{args.archive}"
mkdir -p "$DECAF_ARCHIVE_DIR"
'''
    for group, count in (("fabric", 40), ("neoforge", 20), ("oracle", 10)):
        payload += f'test "$(find "$corpus/{group}" -name \'*.jar\' | wc -l)" -eq {count}\n'
    payload += shlex.join(["python3", "tools/hotspot_parity.py", "--runs", str(args.runs),
                           "--timeout", str(args.timeout)]) + ' --corpus "$corpus" --fabric-api "$api"'
    if args.archive != "none":
        payload += f'''
cp scratch/results/parity.json scratch/results/parity{suffix}.json
echo "archives: $(find "$DECAF_ARCHIVE_DIR" -name cache | wc -l) trained, $(du -sh "$DECAF_ARCHIVE_DIR" | cut -f1)"
'''
    subprocess.run(["agentbox", "run", "--id", args.id, "--snapshot", "decaf-dev",
                    "--timeout", "90m", "-e", "JAVA_HOME=/opt/jdk25", "-e",
                    "PATH=/opt/jdk25/bin:/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin",
                    "-e", "RUSTC_WRAPPER=sccache", "-e", "CARGO_INCREMENTAL=0",
                    "-e", "CARGO_BUILD_JOBS=4", "-e", "CARGO_PROFILE_DEV_DEBUG=0",
                    "-e", "CARGO_PROFILE_TEST_DEBUG=0",
                    "--cache", "cargo-reg-decaf-{{hash:Cargo.lock}}=/root/.cargo/registry,/root/.cargo/git",
                    "--pull", f"scratch/results/parity{suffix}.json", "--", payload], cwd=ROOT, check=True)


def self_test():
    from unittest.mock import patch

    with tempfile.TemporaryDirectory() as tmp:
        with patch.dict(os.environ, LANG="de_DE.UTF-8", LC_ALL="de_DE.UTF-8", TZ="Europe/Berlin",
                        DECAF_JVM_OPTS="-Xmx128m -Duser.timezone=Europe/Berlin"):
            for side in ("decaf", "hotspot"):
                env = parity_env(side, tmp)
                assert (env["LANG"], env["TZ"], env.get("LC_ALL")) == ("C.UTF-8", "UTC", None)
            assert parity_env("hotspot", tmp)["DECAF_JVM_OPTS"].split() == [
                "-Xmx128m", "-Duser.timezone=Europe/Berlin", "-Duser.language=en", "-Duser.country=US", "-Duser.timezone=UTC"]
        cli = ROOT / "target/fast/horizon-native-java"
        if cli.is_file():
            # Golden stdout from the legacy release CLI. This refused entrypoint
            # acquired three extra fields before the census became opt-in. H5b
            # (9c6ecb628) deliberately added `registrations` to the error report,
            # as the success report already had it; re-pinned in the main merge.
            jar = Path(tmp) / "mod.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", json.dumps(
                    {"schemaVersion": 1, "id": "demo", "version": "1", "entrypoints": {"main": ["demo.Missing"]}}))
            env = parity_env("decaf", tmp)
            old = subprocess.run([cli, "--json", jar, "main"], env=env, capture_output=True)
            expected = (br'{"status":"error","stage":"execute","registrations":[],"error":"main demo.Missing: MissingMethod(\"class demo.Missing\")",'
                        b'"unknown_host_call_count":0,"unknown_host_calls":[],"parked_threads":[]}\n')
            assert (old.returncode, old.stdout, old.stderr) == (1, expected, b"")
            opt_in = subprocess.check_output([cli, "--parity-facts", jar, "main"], env=env)
            failure = normalize(json.loads(opt_in), "decaf", "main")["stops"][0]
            assert (failure["stage"], failure["site"], failure["error_class"]) == (
                "entrypoints", "demo.Missing", "NativeError::MissingMethod")
        for program, expected in (("import time; time.sleep(2)", "timeout"),
                                  ("import os, signal; os.kill(os.getpid(), signal.SIGKILL)", "crash")):
            facts = sample([sys.executable, "-c", program], "decaf", "main", 0.2 if expected == "timeout" else 5, tmp)
            assert facts["verdict"] == expected and facts["registrations"] is None
        published = {"schema_version": 2, "verdict": "hollow", "phases": [], "counted_calls": {},
                     "registrations": [], "events": {"events": {}, "unsupported": {}},
                     "outside_context_refusals": 2}
        program = ("import pathlib,sys; pathlib.Path(sys.argv[-1]).write_text("
                   + repr(json.dumps(published)) + "); print('shutdown hook'); raise SystemExit(124)")
        facts = sample([sys.executable, "-c", program], "hotspot", "main", 2, tmp)
        assert (facts["verdict"], facts["stops"][0]["stage"], facts["verdict_before_shutdown"]) == (
            "timeout", "shutdown", "hollow")
        assert facts["unpaired_counts"] == {"bridge outside Decaf context": 2}
        for end in ("import time; time.sleep(8)", "raise SystemExit(9)"):
            cmd = [sys.executable, "-c", 'import json; print(json.dumps(dict(warm_start="bad.jar")), flush=True); ' + end]
            samples, active, error = warm_process(cmd, os.environ, tmp, 2)
            assert samples is None and active == "bad.jar" and error
    usage = {"load_ms": 1, "heap_after_gc_delta_bytes": -1}
    assert summarize_warm([usage, dict(usage, heap_after_gc_delta_bytes=-2), dict(usage, heap_after_gc_delta_bytes=0)])["heap_after_gc_delta_bytes"] == -1
    assert summarize_warm([usage, {"error": "bad archive"}])["load_ms"] is None
    left = {"kind": "main", "verdict": "hollow", "reason": "1 counted call", "stops": [],
            "phases": [], "missing_phases": [], "unpaired_counts": {},
            "registrations": [{"registry": "item", "id": "m:a", "type": "item"}],
            "counted_calls": {"O#method()I": 1}, "events": {"events": {"tick": 1}, "unsupported": {}},
            "timings_ms": {"wall": 1}, "peak_rss_kib": 10}
    def grade(a, **updates):
        return diff(a, dict(a, **updates))["class"]
    assert grade(left) == "MATCH"
    assert grade(left, counted_calls={}, verdict="ran-clean") == "HOTSPOT_UNVERIFIED"
    effects = {"java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;": 1}
    assert grade(dict(left, counted_calls=effects), counted_calls={}, verdict="ran-clean") == "HOTSPOT_UNVERIFIED"
    assert grade(left, registrations=left["registrations"] * 2, counted_calls={}) == "DIVERGENT"
    assert grade(left, registrations=[], counted_calls={"O#other()I": 2}) == "DIVERGENT"
    assert grade(left, events={"events": {}, "unsupported": {}}, counted_calls={"O#other()I": 2}) == "DIVERGENT"
    early = dict(left, verdict="refused", stops=[stop("entrypoints","main X: java.lang.NoSuchMethodError: f")])
    later = dict(early, stops=[stop("entrypoints","main X: java.lang.NoClassDefFoundError: T")])
    same_frame = dict(early, stops=[stop("entrypoints", "main X: java.lang.NoSuchMethodError: g")])
    assert diff(early, same_frame)["class"] == "DIVERGENT"
    assert diff(early, later)["class"] == "DIVERGENT"
    second_failure = diff(dict(early, stops=early["stops"] * 2),
                          dict(early, stops=early["stops"] + later["stops"]))
    assert second_failure["first_difference"]["fact"] == "stops[1]"
    assert diff(left, summarize([early, later]))["class"] == "UNSTABLE"
    for code in (124, -6, 139):
        assert diff(left, process_outcome(code, "stopped", "main"))["class"] == "PROCESS_FAILURE"
    paired, other = split_counts({"a/B#f([I)V": 2, "Language#loadDefault": 1, "a/B#f()V [subscriber]": 1, "Bridge#refuse()V": 1,
                                  "decaf/rt/Bridge#refuse(Ljava/lang/String;)Ljava/lang/RuntimeException;": 1}, ["int answer null"])
    assert paired == {"a/B#f([I)V": 2} and sum(other.values()) == 5
    ctor = {"net/minecraft/shimtest/Surface$ExternalThread#<init>()V": 1}
    assert split_counts(ctor, []) == (ctor, {})
    assert grade(dict(left, unpaired_counts=other)) == "HOTSPOT_UNVERIFIED"
    diagnostic = dict(left, unpaired_counts=other)
    assert residual_counts(diagnostic, diagnostic)["unpaired_counts"]["hotspot_diagnostics"] == other
    after = dict(left, events={"events": {"tick": 2}, "unsupported": {}})
    after["phases"] = [dict(left, stage="entrypoints"), dict(after, stage="inject_event_subscribers")]
    missing = dict(left, missing_phases=["inject_event_subscribers"])
    assert diff(after, missing)["class"] == "INTERPRETER_CENSUS_BUG"
    assert diff(dict(after, kind="neoforge"), missing)["class"] == "NOT_REACHED"
    assert diff(dict(after, registrations=[]), missing)["class"] == "DIVERGENT"
    assert diff(after, dict(missing, stops=early["stops"]))["class"] == "NOT_REACHED"
    assert diff(after, dict(missing, missing_phases=[]))["class"] == "DIVERGENT"
    assert diff(left, early)["class"] == "HOTSPOT_WORSE"  # No output delta.
    more = dict(after, kind="neoforge", phases=[
        dict(left, stage="entrypoints"), dict(after, stage="lifecycle.CommonSetup")])
    for shorter in (early, dict(left, missing_phases=["lifecycle.CommonSetup"])):
        assert diff(shorter, more)["evidence"]["side"] == "decaf"
        assert diff(more, shorter)["evidence"]["side"] == "hotspot"
    assert diff(early, dict(more, stops=[stop("lifecycle.CommonSetup", "main X: java.lang.AssertionError")]))["class"] == "NOT_REACHED"
    assert diff(more, left)["class"] == "DIVERGENT"
    assert diff(more, dict(left, missing_phases=["content_defaults"]))["class"] == "DIVERGENT"
    late_stop = dict(early, stops=[stop("content_defaults", "main X: java.lang.AssertionError")])
    assert diff(more, late_stop)["class"] == "DIVERGENT"  # Output already differed at CommonSetup.
    npe = "main X: java.lang.NullPointerException: Cannot invoke f"
    assert stop_identity(stop("entrypoints", npe)) == stop_identity(stop("entrypoints", npe + " because x is null"))
    samples = [dict(early, reason=detail, stops=[stop("entrypoints", detail)],
                    phases=[{"stage": "entrypoints", "failures": [detail]}])
               for detail in (npe, npe + " because x is null")]
    assert "sample_variants" not in summarize(samples)
    handle = "Cannot invoke p.Registry.key()ResourceKey/invokeInterface with null receiver"
    assert npe_message(handle) == 'Cannot invoke "p.Registry.key()"'
    assert npe_message(handle.replace("key()", "key(T)")) != npe_message(handle)
    assert diff(dict(early, counted_calls={}), early)["matched"] == "refusal"
    forged = stop("entrypoints", "neoforge com.natamus.collective.CollectiveForge: java.lang.AssertionError")
    wrong = dict(left, kind="neoforge", verdict="refused", stops=[forged])
    bug = diff(wrong, dict(wrong, counted_calls={}), COLLECTIVE_NEOFORGE)
    assert bug["class"] == "INTERPRETER_CENSUS_BUG"
    assert bug["residual_counts"]["counted_calls"]["decaf_excess"] == left["counted_calls"]
    assert diff(wrong, wrong)["class"] == "MATCH"  # No audited jar identity.
    crossed = dict(early, events={"events": {"other": 1}, "unsupported": {}})
    assert diff(crossed, more)["class"] == "DIVERGENT"  # Neither side is a subset.
    # A HotSpot launch refused before any phase: the stage and reason it names are the stop,
    # not a made-up "no entrypoint". Only a bare or discover-stage refusal is that.
    refused = {"schema_version": 2, "verdict": "refused", "phases": [], "registrations": [],
               "counted_calls": {}, "events": {"events": {}, "unsupported": {}}}
    dep = normalize(dict(refused, stage="resolve", reason="midnightlib requires fabric-resource-loader-v0"),
                    "hotspot", "server")
    assert [(f["stage"], f["detail"]) for f in dep["stops"]] == [
        ("resolve", "midnightlib requires fabric-resource-loader-v0")]
    assert dep["reason"] == "midnightlib requires fabric-resource-loader-v0"
    for bare in (refused, dict(refused, stage="discover", reason="no main entrypoint"),
                 dict(refused, reason="no entrypoint")):
        assert normalize(bare, "hotspot", "main")["stops"] == [stop("discover", "no entrypoint")]
    # The interpreter's own bare refusal keeps matching HotSpot's discover-stage one.
    assert normalize(refused, "decaf", "main")["stops"] == [stop("discover", "no entrypoint")]
    assert diff(normalize(refused, "decaf", "main"), normalize(dict(refused, stage="discover",
                reason="no main entrypoint"), "hotspot", "main"))["class"] == "MATCH"
    assert diff(normalize(refused, "decaf", "main"), dep)["class"] == "DIVERGENT"
    run = normalize(dict(left, phases=[dict(left, stage="entrypoints", failures=[])]), "decaf", "main")
    assert "entrypoints" not in run["missing_phases"] and "lifecycle.CommonSetup" in run["missing_phases"]
    hs = dict(early, stops=[stop("entrypoints", "main X: java.lang.NoClassDefFoundError: T")] * 2)
    rows = [{"class": "DIVERGENT", "kind": "main", "jar": jar, "hotspot": hs} for jar in ("b.jar", "a.jar")]
    assert root_causes(rows) == [{"cause": "Unavailable class T", "owner": "H5a", "count": 2,
                                  "jars": ["a.jar", "b.jar"]}]
    # #705: both sides refuse the same counted placeholder, and only the stop text
    # differs (shogi's shape). The bridge names the call site that tried to use
    # the value; the interpreter names the counted call and nothing else.
    codec = "net/minecraft/network/codec/ByteBufCodecs#lenientJson(I)Lnet/minecraft/network/codec/StreamCodec;"
    native_stop = stop("entrypoints",
                       f"main demo.Mod: unknown value from counted host call {codec} was used")
    bridge_stop = stop("entrypoints",
                       f"main demo.Mod: net/minecraft/network/codec/StreamCodec#cast()Lnet/minecraft/network/codec/StreamCodec;"
                       f": host: unknown value from counted host call {codec} was used")
    assert (native_stop["site"], bridge_stop["site"]) == ("demo.Mod", "demo.Mod")
    assert stop_identity(native_stop) == stop_identity(bridge_stop)
    assert stop_identity(native_stop)[-1] == codec
    # A different counted member or a different stage is still a different stop.
    other_codec = codec.replace("lenientJson(I)", "registry(Lnet/minecraft/resources/ResourceKey;)")
    assert stop_identity(stop("entrypoints",
                              f"main demo.Mod: unknown value from counted host call {other_codec} was used")
                          ) != stop_identity(native_stop)
    assert stop_identity(stop("lifecycle.Construct",
                              f"main demo.Mod: unknown value from counted host call {codec} was used")
                          ) != stop_identity(native_stop)
    # A counted static field's placeholder is the same stop on both sides: the
    # bridge refuses it at the read, the interpreter at its first use.
    field = "net/minecraft/world/level/block/Blocks#COPPER_LANTERNLnet/minecraft/world/level/block/WeatheringCopperCollection;"
    native_field = stop("entrypoints", f"main demo.Mod: unknown value from counted host call {field} was used")
    bridge_field = stop("entrypoints", f"main demo.Mod: {field}: unknown value from counted host call {field} was used")
    assert stop_identity(native_field) == stop_identity(bridge_field)
    assert stop_identity(native_field)[-1] == field
    # A refusal that is not a counted-placeholder one keeps its raw detail.
    assert unknown_value_refusal(stop("entrypoints", "main X: java.lang.AssertionError: boom")) is None
    assert stop_identity(early["stops"][0]) != stop_identity(native_stop)
    # Two repetitions whose only difference is the call-site prefix are not unstable.
    variants = [dict(early, reason=detail, stops=[stop("entrypoints", detail)],
                     phases=[{"stage": "entrypoints", "failures": [detail]}])
                for detail in (native_stop["detail"], bridge_stop["detail"])]
    assert "sample_variants" not in summarize(variants)
    # Refused on both sides at the same member, with equal concrete output: MATCH.
    both = dict(left, verdict="refused", stops=[native_stop], counted_calls={codec: 1})
    graded = diff(both, dict(both, stops=[bridge_stop]))
    assert graded["class"] == "MATCH", graded
    assert graded["matched"] == "refusal"
    # A count the other side never made stays visible on a refused match, never dropped.
    residual = diff(both, dict(both, stops=[bridge_stop], unpaired_counts={"x: host: nope": 1}))
    assert residual["class"] == "MATCH", residual
    assert residual["residual_counts"]["unpaired_counts"]["hotspot_diagnostics"] == {"x: host: nope": 1}
    print("parity self-test passed")


def main():
    if sys.argv[1:2] == ["--measure"]:
        measure(sys.argv[2], float(sys.argv[3]), sys.argv[4:])
        return
    p = argparse.ArgumentParser(description=__doc__)
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--agentbox", action="store_true", help="build and run the 70 stored jars")
    mode.add_argument("--self-test", action="store_true")
    p.add_argument("--runs", type=int, default=3)
    p.add_argument("--id", default="decaf-hs-parity", help="with --agentbox: the sandbox id")
    p.add_argument("--archive", choices=("none", "cds", "aot", "selective"), default="none",
                   help="with --agentbox: run the HotSpot side with an application archive (parity-NN.json)")
    p.add_argument("--timeout", type=int, default=90, help="seconds per process")
    p.add_argument("--corpus", type=Path, default=Path("scratch/parity/corpus"))
    p.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    p.add_argument("--fabric-api", type=Path, default=Path("scratch/fabric-api") / fabric_api.pin()["filename"],
                   help="the pinned Fabric API jar (tools/fabric_api.py fetch scratch/fabric-api)")
    args = p.parse_args()
    if args.runs < 1 or args.timeout < 1:
        p.error("--runs and --timeout must be positive")
    if args.agentbox and (args.output != DEFAULT_OUTPUT or args.corpus != Path("scratch/parity/corpus")):
        p.error("--agentbox uses the stored corpus and scratch/results/parity.json")
    if args.self_test:
        self_test()
    elif args.agentbox:
        agentbox(args)
    else:
        run(args)


if __name__ == "__main__":
    main()
