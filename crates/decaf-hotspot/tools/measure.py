#!/usr/bin/env python3
"""Run a command, write its stdout to OUT, and print one JSON line: wall seconds and peak RSS.

Usage: measure.py OUT -- cmd args...
Peak RSS is the child's ru_maxrss (kernel VmHWM at exit), in KiB.
"""
import json, os, resource, subprocess, sys, time

out = sys.argv[1]
cmd = sys.argv[sys.argv.index("--") + 1:]
t0 = time.monotonic()
with open(out, "wb") as f:
    p = subprocess.run(cmd, stdout=f, stderr=subprocess.PIPE)
wall = time.monotonic() - t0
ru = resource.getrusage(resource.RUSAGE_CHILDREN)
print(json.dumps({"out": os.path.basename(out), "exit": p.returncode, "wall_s": round(wall, 4),
                  "peak_rss_kib": ru.ru_maxrss, "stderr_tail": p.stderr.decode(errors="replace")[-300:]}))
