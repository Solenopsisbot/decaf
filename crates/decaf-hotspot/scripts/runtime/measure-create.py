#!/usr/bin/env python3
"""Benchmark verified warm archive selection with the spike classpath and 200 distinct jars."""
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import tempfile

spike = Path("crates/decaf-hotspot")
binary = spike / "target/release/decaf-hotspot"
build = Path("scratch/build")
libs = sorted(Path("scratch/libs").glob("*.jar"))
assert libs
jars = [build / "rt.jar", build / "shims-fabric.jar", *libs]
with tempfile.TemporaryDirectory(dir="scratch") as tmp:
    work = Path(tmp)
    extended = jars.copy()
    while len(extended) < 200:
        extra = work / f"{len(extended)}.jar"
        shutil.copyfile(libs[(len(extended) - len(jars)) % len(libs)], extra)
        extended.append(extra)
    for cp in (jars, extended):
        cmd = [binary, "bare", "--cp", os.pathsep.join(map(str, cp)), "--report-file", work / "bare.json"]
        for mode in ("none", "cds"):
            env = {**os.environ, "DECAF_JVM_PROFILE": "lowmem", "DECAF_ARCHIVE_DIR": str(work / "cache")}
            env.pop("DECAF_ARCHIVE_MODE", None)
            if mode == "cds":
                env["DECAF_ARCHIVE_MODE"] = mode
            times = []
            for i in range(4):
                p = subprocess.run(cmd, env=env, capture_output=True, check=True, text=True)
                if mode == "cds" and ("requesting cds archive" not in p.stderr or
                                      "static archive: no aot-linked classes" not in p.stderr):
                    raise ValueError(p.stderr)
                if i:
                    times.append(json.loads((work / "bare.json").read_text())["jvm_create_ms"])
            print(len(cp), sum(p.stat().st_size for p in cp), mode, times, median(times), flush=True)
