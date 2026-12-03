#!/usr/bin/env python3
"""Build and run the Decaf-vs-HotSpot performance baseline.

The Java sources are compiled into ``scratch`` at run time.  Nothing under
``tools/bench`` is a generated class or jar.  The default command is intended
to run inside the agentbox used for Decaf builds, for example::

    python3 tools/bench/run_perf_baseline.py \
        --decaf-bin target/fast/horizon-native-java

The output JSON is also written to ``scratch/perf-baseline-results.json`` so a
later run can be compared without copying terminal output.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import zipfile
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parents[2]
SOURCE_DIR = ROOT / "tools" / "bench" / "java"
DEFAULT_SCRATCH = ROOT / "scratch" / "perf-baseline"
WORKLOADS = {
    "hash-churn": ("bench.BenchHash", "registry/config HashMap + ArrayList churn with record keys"),
    "math-loop": ("bench.BenchMath", "tight integer/double energy-transfer loop"),
    "object-graph": ("bench.BenchGraph", "virtual/interface machine-network tick"),
    "strings": ("bench.BenchStrings", "StringBuilder, formatting, and parsing"),
    "streams": ("bench.BenchStreams", "lambda stream filter/map/collect"),
    "exceptions": ("bench.BenchExceptions", "cold malformed-config exception path"),
    "recursion": ("bench.BenchRecursion", "deep recursive tree walk"),
}


def java_tool(name: str) -> str:
    java_home = os.environ.get("JAVA_HOME")
    if java_home:
        candidate = Path(java_home) / "bin" / name
        if candidate.exists():
            return str(candidate)
    candidate = Path("/opt/jdk25/bin") / name
    if candidate.exists():
        return str(candidate)
    return name


def parse_elapsed(value: str) -> float | None:
    match = re.search(r"(?:(\d+):)?(\d+):(\d+)(?:\.(\d+))?$", value.strip())
    if not match:
        return None
    hours = int(match.group(1) or 0)
    minutes = int(match.group(2))
    seconds = int(match.group(3))
    fraction = float("0." + (match.group(4) or "0"))
    return hours * 3600 + minutes * 60 + seconds + fraction


def timed(command: list[str], timeout: float) -> dict[str, Any]:
    """Run one fresh process under GNU time and extract wall time and RSS."""
    if not Path("/usr/bin/time").exists():
        raise RuntimeError("/usr/bin/time is missing; install the GNU time package in the sandbox")
    started = time.monotonic()
    try:
        completed = subprocess.run(
            ["/usr/bin/time", "-v", *command],
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
            check=False,
        )
        timed_out = False
    except subprocess.TimeoutExpired as error:
        timed_out = True
        completed = None
        stdout = error.stdout or ""
        stderr = error.stderr or ""
    else:
        stdout = completed.stdout
        stderr = completed.stderr
    elapsed = None
    rss = None
    for line in stderr.splitlines():
        line = line.strip()
        if line.startswith("Elapsed (wall clock) time:"):
            elapsed = parse_elapsed(line.split(":", 1)[1].strip())
        elif line.startswith("Maximum resident set size (kbytes):"):
            try:
                rss = int(line.rsplit(":", 1)[1].strip())
            except ValueError:
                pass
    return {
        "seconds": elapsed if elapsed is not None else time.monotonic() - started,
        "rss_kib": rss,
        "returncode": None if completed is None else completed.returncode,
        "timed_out": timed_out,
        "stdout_tail": stdout[-800:].strip(),
        "stderr_tail": stderr[-800:].strip(),
    }


def median_spread(rows: list[dict[str, Any]]) -> dict[str, Any]:
    successful = [row for row in rows if row["returncode"] == 0 and not row["timed_out"]]
    if not successful:
        return {"runs": rows, "median_seconds": None, "spread_seconds": None, "median_rss_kib": None}
    seconds = [float(row["seconds"]) for row in successful]
    rss = [row["rss_kib"] for row in successful if row["rss_kib"] is not None]
    return {
        "runs": rows,
        "median_seconds": statistics.median(seconds),
        "spread_seconds": max(seconds) - min(seconds),
        "median_rss_kib": statistics.median(rss) if rss else None,
    }


def compile_workloads(scratch: Path) -> Path:
    classes = scratch / "classes"
    classes.mkdir(parents=True, exist_ok=True)
    sources = sorted(SOURCE_DIR.glob("*.java"))
    if not sources:
        raise RuntimeError(f"no benchmark sources under {SOURCE_DIR}")
    command = [java_tool("javac"), "--release", "21", "-g:none", "-d", str(classes)]
    command.extend(str(source) for source in sources)
    subprocess.run(command, cwd=ROOT, check=True)
    jar = scratch / "perf-workloads.jar"
    subprocess.run([java_tool("jar"), "--create", "--file", str(jar), "-C", str(classes), "."], cwd=ROOT, check=True)
    return jar


def parse_real_spec(spec: str) -> tuple[str, Path, str, str | None]:
    try:
        name, rest = spec.split("=", 1)
    except ValueError as error:
        raise argparse.ArgumentTypeError("real mod must be NAME=JAR[:KIND[:CLASS]]") from error
    fields = rest.split(":", 2)
    jar = Path(fields[0]).expanduser()
    kind = fields[1] if len(fields) > 1 and fields[1] else "main"
    explicit_class = fields[2] if len(fields) > 2 and fields[2] else None
    return name, jar, kind, explicit_class


def fabric_entrypoint(jar: Path, kind: str) -> str | None:
    try:
        with zipfile.ZipFile(jar) as archive:
            metadata = json.loads(archive.read("fabric.mod.json"))
    except (OSError, KeyError, zipfile.BadZipFile, json.JSONDecodeError):
        return None
    values = metadata.get("entrypoints", {}).get(kind, [])
    if isinstance(values, (str, dict)):
        values = [values]
    if not isinstance(values, list) or not values:
        return None
    first = values[0]
    if isinstance(first, str):
        return first
    if isinstance(first, dict) and isinstance(first.get("value"), str):
        value = first["value"]
        return value.split("::", 1)[0]
    return None


def write_launcher(scratch: Path) -> Path:
    source = scratch / "PerfEntrypointLauncher.java"
    source.write_text(
        """public final class PerfEntrypointLauncher {
    public static void main(String[] args) throws Exception {
        Class<?> type = Class.forName(args[0]);
        String method = args.length > 1 ? args[1] : "onInitialize";
        Object instance = type.getDeclaredConstructor().newInstance();
        type.getMethod(method).invoke(instance);
    }
}
""",
        encoding="utf-8",
    )
    subprocess.run([java_tool("javac"), "--release", "21", "-d", str(scratch), str(source)], cwd=ROOT, check=True)
    return scratch


def run_workloads(args: argparse.Namespace, scratch: Path, jar: Path) -> dict[str, Any]:
    decaf = Path(args.decaf_bin)
    if not decaf.exists():
        raise RuntimeError(f"Decaf binary does not exist: {decaf}")
    results: dict[str, Any] = {}
    selected = WORKLOADS
    if args.only:
        selected = {name: WORKLOADS[name] for name in args.only}
    for name, (class_name, description) in selected.items():
        commands = {
            "HotSpot JIT": [java_tool("java"), "-cp", str(jar), class_name],
            "HotSpot -Xint": [java_tool("java"), "-Xint", "-cp", str(jar), class_name],
            "Decaf": [str(decaf), "--json", str(jar), "main", class_name],
        }
        modes = {}
        for mode, command in commands.items():
            rows = [timed(command, args.timeout) for _ in range(args.repetitions)]
            modes[mode] = median_spread(rows)
        jit = modes["HotSpot JIT"]["median_seconds"]
        for mode, value in modes.items():
            value["ratio_to_jit"] = (value["median_seconds"] / jit) if jit and value["median_seconds"] else None
        results[name] = {"description": description, "class": class_name, "modes": modes}
    return results


def run_real_mods(args: argparse.Namespace, scratch: Path) -> list[dict[str, Any]]:
    if not args.real_mod:
        return []
    launcher = write_launcher(scratch)
    rows = []
    for spec in args.real_mod:
        name, jar, kind, explicit_class = parse_real_spec(spec)
        row: dict[str, Any] = {"name": name, "jar": str(jar), "kind": kind}
        if not jar.exists():
            row["status"] = "unavailable"
            row["reason"] = "jar path does not exist"
            rows.append(row)
            continue
        class_name = explicit_class or fabric_entrypoint(jar, kind)
        if not class_name:
            row["status"] = "unavailable"
            row["reason"] = "no Fabric entrypoint class found, pass NAME=JAR:KIND:CLASS"
            rows.append(row)
            continue
        method = {"main": "onInitialize", "server": "onInitializeServer", "client": "onInitializeClient"}.get(kind, "onInitialize")
        commands = {
            "HotSpot JIT": [java_tool("java"), "-cp", f"{jar}{os.pathsep}{launcher}", "PerfEntrypointLauncher", class_name, method],
            "HotSpot -Xint": [java_tool("java"), "-Xint", "-cp", f"{jar}{os.pathsep}{launcher}", "PerfEntrypointLauncher", class_name, method],
            "Decaf": [str(args.decaf_bin), "--json", str(jar), kind, class_name],
        }
        modes = {}
        for mode, command in commands.items():
            modes[mode] = median_spread([timed(command, args.timeout) for _ in range(args.repetitions)])
        jit = modes["HotSpot JIT"]["median_seconds"]
        for value in modes.values():
            value["ratio_to_jit"] = (value["median_seconds"] / jit) if jit and value["median_seconds"] else None
        row.update({"status": "measured", "class": class_name, "method": method, "modes": modes})
        rows.append(row)
    return rows


def profile(args: argparse.Namespace, scratch: Path, jar: Path, results: dict[str, Any]) -> dict[str, Any]:
    if not args.profile:
        return {"status": "disabled"}
    perf = shutil.which("perf")
    if perf is None:
        return {"status": "unavailable", "reason": "perf is not installed"}
    ranked = []
    for name, result in results.items():
        ratio = result["modes"]["Decaf"].get("ratio_to_jit")
        if ratio is not None:
            ranked.append((ratio, name, result["class"]))
    ranked.sort(reverse=True)
    profiles = {}
    decaf = Path(args.decaf_bin)
    for _, name, class_name in ranked[:2]:
        data = scratch / f"perf-{name}.data"
        report = scratch / f"perf-{name}.report.txt"
        command = [perf, "record", "-o", str(data), "-F", "99", "--call-graph", "dwarf", "--", str(decaf), "--json", str(jar), "main", class_name]
        recorded = subprocess.run(command, cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
        if recorded.returncode != 0:
            profiles[name] = {"status": "failed", "stderr": recorded.stderr[-1000:]}
            continue
        rendered = subprocess.run([perf, "report", "--stdio", "--no-children", "-i", str(data)], cwd=ROOT, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False)
        report.write_text(rendered.stdout, encoding="utf-8")
        profiles[name] = {"status": "ok", "report": str(report.relative_to(ROOT)), "stderr": rendered.stderr[-1000:]}
    return {"status": "ok" if profiles else "no-rankable-workloads", "workloads": profiles}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--decaf-bin", default="target/fast/horizon-native-java")
    parser.add_argument("--repetitions", type=int, default=5)
    parser.add_argument("--timeout", type=float, default=300.0)
    parser.add_argument("--scratch", type=Path, default=DEFAULT_SCRATCH)
    parser.add_argument("--profile", action=argparse.BooleanOptionalAction, default=True)
    parser.add_argument("--only", action="append", choices=sorted(WORKLOADS), help="run selected workload(s)")
    parser.add_argument("--real-mod", action="append", help="NAME=JAR[:KIND[:CLASS]], repeatable")
    args = parser.parse_args()
    if args.repetitions < 3:
        parser.error("--repetitions must be at least 3")
    args.scratch.mkdir(parents=True, exist_ok=True)
    scratch = args.scratch.resolve()
    jar = compile_workloads(scratch)
    results = run_workloads(args, scratch, jar)
    real_mods = run_real_mods(args, scratch)
    profiles = profile(args, scratch, jar, results)
    try:
        commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    except (OSError, subprocess.CalledProcessError):
        # agentbox syncs the working tree without the checkout's .git directory.
        commit = os.environ.get("DECAF_PERF_COMMIT", "unknown")
    report = {
        "commit": commit,
        "repetitions": args.repetitions,
        "java": java_tool("java"),
        "decaf": str(Path(args.decaf_bin)),
        "jar": str(jar.relative_to(ROOT)),
        "workloads": results,
        "real_mods": real_mods,
        "profiles": profiles,
    }
    output = scratch / "results.json"
    output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report, indent=2))
    print("\nSUMMARY workload mode median_s spread_s rss_kib ratio_to_jit")
    for workload, result in results.items():
        for mode, value in result["modes"].items():
            print(
                f"SUMMARY {workload} {mode.replace(' ', '_')} "
                f"{value['median_seconds']} {value['spread_seconds']} "
                f"{value['median_rss_kib']} {value['ratio_to_jit']}"
            )
            if value["median_seconds"] is None and value["runs"]:
                run = value["runs"][0]
                print(
                    f"SUMMARY_FAILURE {workload} {mode.replace(' ', '_')} "
                    f"returncode={run['returncode']} timed_out={run['timed_out']} "
                    f"seconds={run['seconds']} rss_kib={run['rss_kib']} "
                    f"stderr={run['stderr_tail'][-240:].replace(chr(10), ' ')}"
                )
    print(f"\nSaved {output}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"perf baseline failed: {error}", file=sys.stderr)
        raise SystemExit(2)
