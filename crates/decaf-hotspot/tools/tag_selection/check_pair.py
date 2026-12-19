"""Check two selection-only logs and reports against the measured 198-root case."""
import argparse
import json
from pathlib import Path


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def read(report, log, originals):
    data = json.loads(report.read_text())
    require(data["verdict"] == "refused" and not data["booted"], f"Unexpected boot in {report}")
    require(data["mixin"]["selection_counted"], f"Revisit selection proof for {report}")
    rows = [s.split() for s in log.read_text().splitlines() if s.startswith("PROBE ")]
    require(rows and rows[-1][:5] == ["PROBE", "stop", "selection", "only,", "counted=true"],
            f"Missing selection stop in {log}")
    sources = {r[2] for r in rows if r[1] == "source"}
    lookups = {r[2].replace("/", ".") for r in rows if r[1] == "lookup"}
    candidates = {(r[2], r[3]) for r in rows if r[1] == "candidate"}
    selected = {(r[2], r[3]) for r in rows if r[1] == "selected"}
    require(sources == lookups == {t for _, t in selected}, f"Incomplete target set in {log}")
    if originals:
        require(len(sources) == 8 and len(candidates) == 14 and len(selected) == 12,
                f"Unexpected selection in {log}")
        veto = "com.ishland.c2me.opts.allocs.mixin.MixinNbtCompound"
        require({m for m, _ in candidates - selected} == {veto, veto + "1"},
                f"Unexpected plugin veto in {log}")
    else:
        require(not sources and not candidates, f"Control used originals in {log}")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("control_json", "control_log", "originals_json", "originals_log"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    left = read(args.control_json, args.control_log, False)
    right = read(args.originals_json, args.originals_log, True)
    for field in ("entrypoints", "failed", "unknown_host_calls", "bridge_refusals", "registrations"):
        require(left[field] == right[field], f"Changed {field}")
    print(right["failed"], "host call delta", right["host_calls"] - left["host_calls"])


if __name__ == "__main__":
    main()
