"""Summarize three fresh processes per cell; use nearest rank within each tick window."""
import json
import math
from pathlib import Path
import re
from statistics import median
import sys

results = Path(sys.argv[1])


def read(name):
    # Only read the dedicated --report-file. Java and shutdown hooks own stdout.
    with (results / name).open() as report:
        data = json.load(report)
    if data["status"] != "ok":
        raise ValueError(data)
    return data


def behavior(run):
    return run["verdict"], run["registrations"], run["unknown_host_calls"], run["failed"]


baseline = behavior(read("lowmem.default.1.run.json"))
print("Collective verdict, unknown calls:", baseline[0], read("lowmem.default.1.run.json")["unknown_host_call_count"])
print("carryon verdict:", read("neoforge.json")["verdict"])
for profile in ("lowmem", "throughput"):
    for mode in ("default", "cds", "aot"):
        rows = []
        for i in range(1, 4):
            prefix = f"{profile}.{mode}.{i}"
            bare, run = read(prefix + ".bare.json"), read(prefix + ".run.json")
            if behavior(run) != baseline:
                raise ValueError(f"behavior changed in {prefix}")
            rows.append([bare["jvm_create_ms"], bare["rss_after_create_kib"] / 1024,
                         run["timing"]["total_ms"], run["rss_kib"]["hwm"] / 1024])
        print(profile, mode, "create ms, empty MiB, entry-done ms, entry HWM MiB:",
              *(round(median(col), 2) for col in zip(*rows)))
    rows = []
    for i in range(1, 4):
        prefix = f"{profile}.tick.{i}"
        run = read(prefix + ".json")
        tick = run["tick_bench"]["tick_loop"]
        start, end = tick["epoch_ms"]
        pauses = []
        for line in (results / (prefix + ".gc")).read_text().splitlines():
            pause = re.search(r"^\[(\d+)ms\].* GC\(\d+\) Pause .* ([\d.]+)ms$", line)
            if pause and start <= int(pause[1]) <= end:
                pauses.append(float(pause[2]))
        if not pauses:
            raise ValueError(f"no completed pauses in {prefix} tick window")
        pauses.sort()
        rows.append([len(pauses), pauses[math.ceil(.99 * len(pauses)) - 1], pauses[-1],
                     tick["tick_ms_p99"], run["rss_kib"]["hwm_end"] / 1024])
    print(profile, "tick pauses, GC p99 ms, GC max ms, tick p99 ms, process HWM MiB:",
          *(round(median(col), 3) for col in zip(*rows)))
    print("individual tick runs:", rows)
print("raw results:", results)
