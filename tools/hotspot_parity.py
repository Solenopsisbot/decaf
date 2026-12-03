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

ROOT = Path(__file__).resolve().parents[1]
SPIKE = ROOT / "crates/decaf-hotspot"
DEFAULT_OUTPUT = Path("scratch/results/parity.json")
SHIMS = ROOT / "scratch/parity-shims"
CLASSES = ("MATCH", "HOTSPOT_BETTER", "HOTSPOT_UNVERIFIED", "HOTSPOT_WORSE",
           "DIVERGENT", "INTERPRETER_CENSUS_BUG", "PROCESS_FAILURE", "UNSTABLE")
PROGRESS = {"refused": 0, "partial": 1, "hollow": 2, "ran-clean": 2}

# Only a full JVM method descriptor unambiguously names a callable member.
IDENT = r"[A-Za-z_$][\w$]*"
OWNER = rf"{IDENT}(?:/{IDENT})*"
TYPE = rf"\[*(?:[BCDFIJSZ]|L{OWNER};)"
MEMBER = re.compile(rf"{OWNER}#(?:{IDENT}|<init>|<clinit>)\((?:{TYPE})*\)(?:V|{TYPE})")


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
    if message in ("null", ""):
        message = None
    # Keep nested causes as well as the top-level exception. Comparing only the
    # class/site would hide two missing methods or classes at the same site.
    causes = re.findall(r"caused by ([^()]+?)(?= \(at |\)|$)", detail)
    if detail == "no entrypoint":
        return {"stage": "discover", "site": "NativeJar::discover_entrypoints_on",
                "error_class": "NoEntrypoint", "detail": detail}
    locations = {"load": "NativeJar::from_path", "seed": "NativeJar::try_seed_host"}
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
    identity = tuple(failure.get(k) for k in ("stage", "site", "error_class", "entry", "message", "causes"))
    opaque = not failure["site"] or failure["error_class"] == "OpaqueRefusal"
    return identity + (failure["detail"] if opaque else None,)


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


def diff(a, b):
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
    if delta:
        # Attribute a subscriber-phase delta only when *every* concrete output
        # agreed beforehand and that phase produced the entire final difference.
        phases = {p["stage"]: p for p in a["phases"]}
        before, after = phases.get("entrypoints"), phases.get("inject_event_subscribers")
        if (before and after and not a["stops"] and not b["stops"]
                and "inject_event_subscribers" in b["missing_phases"]
                and not output_delta(before, b) and not output_delta(after, a)):
            neoforge = a["kind"].startswith("neoforge")
            return {"class": "HOTSPOT_WORSE" if neoforge else "INTERPRETER_CENSUS_BUG",
                    "first_difference": delta,
                    "evidence": {"stage": "inject_event_subscribers",
                                 "site": "NativeJar::inject_event_subscribers",
                                 "error_class": "PhaseNotImplemented" if neoforge else "UnexpectedLoaderPhase"}}
        return {"class": "DIVERGENT", "first_difference": delta}

    for i, (left, right) in enumerate(itertools.zip_longest(a["stops"], b["stops"])):
        if stop_identity(left) != stop_identity(right):
            label = ("HOTSPOT_WORSE" if PROGRESS[bv] < PROGRESS[av] else
                     "HOTSPOT_UNVERIFIED" if PROGRESS[bv] > PROGRESS[av] else "DIVERGENT")
            return result(label, f"stops[{i}]", left, right)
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
            "missing_phases": report.get("missing_phases", []), "counted_calls": calls,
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


def sample(cmd, runtime, kind, timeout, tmp):
    with tempfile.TemporaryDirectory(dir=tmp) as work:
        stdout = Path(work) / "stdout"
        report_path = stdout
        if runtime == "hotspot":
            report_path = Path(work) / "facts.json"
            cmd = [*cmd, "--report-file", report_path]
        env = {k: os.environ[k] for k in ("JAVA_HOME", "PATH", "LD_LIBRARY_PATH", "DECAF_JVM_OPTS")
               if k in os.environ}
        env.update(TMPDIR=work, HOME=work, LANG="C.UTF-8")
        measured = subprocess.run(
            [sys.executable, __file__, "--measure", stdout, str(timeout), "unshare", "-rn", "--", *cmd],
            cwd=work, env=env, capture_output=True, text=True, check=True)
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
    if any(s != snapshots[0] for s in snapshots[1:]):
        first["sample_variants"] = snapshots
    first["peak_rss_kib"] = int(statistics.median(f["peak_rss_kib"] for f in samples))
    first["timings_ms"] = {"wall": statistics.median(f["timings_ms"]["wall"] for f in samples)}
    return first


def summarize_warm(samples):
    result = {"samples": samples}
    for key in ("load_ms", "baseline_kib", "incremental_kib", "retained_kib"):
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
        loader = "neoforge" if row["kind"].startswith("neoforge") else "fabric"
        manifest.append({"jar": row["jar"], "path": str(root / row["jar"]), "kind": row["kind"],
                         "facts": str(SHIMS / loader / "facts.txt"),
                         "shims": str(SHIMS / loader / "shims.jar")})
    cp = os.pathsep.join(map(str, [ROOT / "scratch/build/classes", *libs]))
    with tempfile.TemporaryDirectory(dir=tmp) as work:
        path = Path(work) / "manifest.json"
        for side in ("decaf", "hotspot"):
            cmd = ["unshare", "-rn", "--", SPIKE / "target/release/decaf-hotspot",
                   "run" if side == "decaf" else "bare", "--facts-json", "--kind", side, "--cp", cp, "--n", str(args.runs), path]
            env = {k: os.environ[k] for k in ("JAVA_HOME", "PATH", "LD_LIBRARY_PATH", "DECAF_JVM_OPTS")
                   if k in os.environ}
            env.update(TMPDIR=work, HOME=work, LANG="C.UTF-8")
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
    shim_artifacts = {side: {f: hashlib.sha256((SHIMS / side / f).read_bytes()).hexdigest()
                            for f in ("shims.jar", "facts.txt")} for side in ("fabric", "neoforge")}
    for jar in jars:
        rel = jar.relative_to(root)
        # The corpus directory wins for dual-loader jars.
        loader = {"fabric": "fabric", "neoforge": "neoforge", "oracle": "neoforge"}[rel.parts[0]]
        cp = os.pathsep.join(map(str, [build / "classes", SHIMS / loader / "shims.jar", *libs]))
        for kind in stages(jar, loader):
            cmd = [ROOT / "target/fast/horizon-native-java", "--parity-facts"]
            if kind == "main-client":
                cmd += ["--client-role", jar, "main"]
            else:
                cmd += [jar, kind]
            first = sample(cmd, "decaf", kind, args.timeout, tmp)
            if (first["verdict"], first["reason"]) != ("refused", "no entrypoint"):
                break
        hcmd = [SPIKE / "target/release/decaf-hotspot", "run", "--facts-json", "--facts",
                SHIMS / loader / "facts.txt", "--cp", cp, "--kind", kind, jar]
        decaf = summarize([first] + [sample(cmd, "decaf", kind, args.timeout, tmp)
                                     for _ in range(args.runs - 1)])
        hotspot = summarize([sample(hcmd, "hotspot", kind, args.timeout, tmp)
                             for _ in range(args.runs)])
        row = {"jar": str(rel), "sha256": hashlib.sha256(jar.read_bytes()).hexdigest(),
               "kind": kind, "decaf": decaf, "hotspot": hotspot, **diff(decaf, hotspot)}
        print(row["class"], rel, flush=True)
        if row["class"] == "DIVERGENT":
            print("  " + json.dumps(row["first_difference"], ensure_ascii=False), flush=True)
        results.append(row)
    warm_measurements(results, root, args, tmp, libs)
    counts = Counter(r["class"] for r in results)
    data = {"schema_version": 2, "repetitions": args.runs,
            "shim_sha256": shim_artifacts, "counts": {k: counts[k] for k in CLASSES}, "jars": results}
    with tempfile.NamedTemporaryFile("w", dir=args.output.parent, delete=False) as pending:
        json.dump(data, pending, indent=2, ensure_ascii=False)
        pending.write("\n")
    Path(pending.name).replace(args.output)
    print(json.dumps(data["counts"]))


def agentbox(args):
    # These keys are the existing read-only batch inputs. Only the result leaves the VM.
    payload = '''export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
set -eo pipefail
. crates/decaf-hotspot/scripts/build.sh
set -e
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java
python3 tools/hotspot_parity.py --self-test
corpus=$(mktemp -d scratch/parity-corpus.XXXXXX)
trap 'rm -rf -- "$corpus"' EXIT
# Published full 26.3 artifacts and checksums from docs/hotspot/shims.md.
# The H2 and compatibility bridges have different native calling conventions.
javap -classpath scratch/build/classes decaf.rt.Bridge > "$corpus/bridge-api"
if grep -q 'native long invoke0(' "$corpus/bridge-api"; then
  fabric_key=977250daa-h2/fabric
  fabric_sha=f941fe299f14bd2a790540980c1e668f736f9516b3b662739c531af8a03fa652
  neoforge_key=977250daa-h2/neoforge
  neoforge_sha=e94fcb81e473f5b5a6c0751d4c73d1c8e1a6501fbd658c522f8cabe862053f0f
else
  fabric_key=57c40b4f3/fabric
  fabric_sha=5b481d33d8e80c65c63444c6ade7582ae4a5fed70eee448e7f2bb91767dcf547
  neoforge_key=977250daa-compatibility/neoforge
  neoforge_sha=fbff01f039543bd9050b5fcaf489a0e52a1cc05aa7b65d76495d56c90096209f
fi
for group in fabric neoforge; do
  key="${group}_key"
  sha="${group}_sha"
  archive="$corpus/$group.tgz"
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-shims/${!key}.tgz" -o "$archive"
  echo "${!sha}  $archive" | sha256sum -c -
  mkdir -p "scratch/parity-shims/$group"
  tar xf "$archive" -C "scratch/parity-shims/$group"
done
for group in fabric neoforge oracle; do
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/pack-memory/$group.tar" |
    tar xf - -C "$corpus"
done
export DECAF_JVM_OPTS="-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m"
'''
    for group, count in (("fabric", 40), ("neoforge", 20), ("oracle", 10)):
        payload += f'test "$(find "$corpus/{group}" -name \'*.jar\' | wc -l)" -eq {count}\n'
    payload += shlex.join(["python3", "tools/hotspot_parity.py", "--runs", str(args.runs),
                           "--timeout", str(args.timeout)]) + ' --corpus "$corpus"'
    subprocess.run(["agentbox", "run", "--id", "decaf-hs-parity", "--snapshot", "decaf-dev",
                    "--timeout", "90m", "-e", "JAVA_HOME=/opt/jdk25", "-e",
                    "PATH=/opt/jdk25/bin:/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin",
                    "-e", "RUSTC_WRAPPER=sccache", "-e", "CARGO_INCREMENTAL=0",
                    "-e", "CARGO_BUILD_JOBS=4", "-e", "CARGO_PROFILE_DEV_DEBUG=0",
                    "-e", "CARGO_PROFILE_TEST_DEBUG=0",
                    "--cache", "cargo-reg-decaf-{{hash:Cargo.lock}}=/root/.cargo/registry,/root/.cargo/git",
                    "--pull", str(DEFAULT_OUTPUT), "--", payload], cwd=ROOT, check=True)


def self_test():
    with tempfile.TemporaryDirectory() as tmp:
        cli = ROOT / "target/fast/horizon-native-java"
        if cli.is_file():
            # Golden stdout from the legacy release CLI. This refused entrypoint
            # acquired three extra fields before the census became opt-in.
            jar = Path(tmp) / "mod.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                archive.writestr("fabric.mod.json", json.dumps(
                    {"id": "demo", "version": "1", "entrypoints": {"main": ["demo.Missing"]}}))
            old = subprocess.run([cli, "--json", jar, "main"], capture_output=True)
            expected = (br'{"status":"error","stage":"execute","error":"main demo.Missing: MissingMethod(\"class demo.Missing\")",'
                        b'"unknown_host_call_count":0,"unknown_host_calls":[],"parked_threads":[]}\n')
            assert (old.returncode, old.stdout, old.stderr) == (1, expected, b"")
            opt_in = subprocess.check_output([cli, "--parity-facts", jar, "main"])
            failure = normalize(json.loads(opt_in), "decaf", "main")["stops"][0]
            assert (failure["stage"], failure["site"], failure["error_class"]) == (
                "entrypoints", "demo.Missing", "NativeError::MissingMethod")
        for program, expected in (("import time; time.sleep(2)", "timeout"),
                                  ("import os, signal; os.kill(os.getpid(), signal.SIGKILL)", "crash")):
            facts = sample([sys.executable, "-c", program], "decaf", "main", 0.2, tmp)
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
        for end in ("import time; time.sleep(2)", "raise SystemExit(9)"):
            cmd = [sys.executable, "-c", 'import json; print(json.dumps(dict(warm_start="bad.jar")), flush=True); ' + end]
            samples, active, error = warm_process(cmd, os.environ, tmp, 0.2)
            assert samples is None and active == "bad.jar" and error
    usage = {"load_ms": 1, "baseline_kib": 40, "incremental_kib": 9, "retained_kib": -1}
    assert summarize_warm([usage, dict(usage, retained_kib=-2), dict(usage, retained_kib=0)])["retained_kib"] == -1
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
    assert grade(dict(left, unpaired_counts=other)) == "HOTSPOT_UNVERIFIED"
    after = dict(left, events={"events": {"tick": 2}, "unsupported": {}})
    after["phases"] = [dict(left, stage="entrypoints"), dict(after, stage="inject_event_subscribers")]
    missing = dict(left, missing_phases=["inject_event_subscribers"])
    assert diff(after, missing)["class"] == "INTERPRETER_CENSUS_BUG"
    assert diff(dict(after, kind="neoforge"), missing)["class"] == "HOTSPOT_WORSE"
    assert diff(dict(after, registrations=[]), missing)["class"] == "DIVERGENT"
    assert diff(after, dict(missing, stops=early["stops"]))["class"] == "DIVERGENT"
    assert diff(after, dict(missing, missing_phases=[]))["class"] == "DIVERGENT"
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
    p.add_argument("--timeout", type=int, default=90, help="seconds per process")
    p.add_argument("--corpus", type=Path, default=Path("scratch/parity/corpus"))
    p.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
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
