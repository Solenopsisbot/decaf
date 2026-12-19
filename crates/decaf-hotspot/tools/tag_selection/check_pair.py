"""Check two selection-only logs and reports against the measured 198-root case."""
import argparse
import json
from pathlib import Path


def require(condition, message):
    if not condition:
        raise SystemExit(message)


VETO = "com.ishland.c2me.opts.allocs.mixin.MixinNbtCompound"
FAMILIES = {
    "tags": (8, 14, {VETO, VETO + "1"}),
    "vectors": (3, 3, set()),
    "keys": (3, 8, {
        "com.ishland.c2me.rewrites.chunk_serializer.mixin.IdentifierMixin",
        "org.embeddedt.modernfix.common.mixin.perf.deduplicate_location.MixinIdentifier",
        "org.embeddedt.modernfix.common.mixin.perf.mojang_registry_size.ResourceKeyInvoker",
        "org.embeddedt.modernfix.common.mixin.perf.mojang_registry_size.ResourceKeyMixin",
    }),
}


def read(report, log, family):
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
    if family:
        count, declarations, vetoes = FAMILIES[family]
        require(len(sources) == count and len(candidates) == declarations and selected <= candidates,
                f"Unexpected selection in {log}")
        require({m for m, _ in candidates - selected} == vetoes and len(candidates - selected) == len(vetoes),
                f"Unexpected plugin veto in {log}")
        artifact = data["mixin"].get("selection_artifact")
        if artifact is not None:
            actual = {(e["mixin"].replace("/", "."), e["target"].replace("/", ".")): e
                      for e in artifact["data"]["entries"] if e["target"].replace("/", ".") in sources}
            require(actual.keys() == candidates, f"Missing or extra decisions in {report}")
            for key, entry in actual.items():
                require(entry["state"] == ("prepared" if key in selected else "vetoed"),
                        f"Decision disagrees with Sponge for {key}")
            print(f"{family}: {sum(e['exact'] for e in actual.values())}/{len(actual)} exact decisions")
    else:
        require(not sources and not candidates, f"Control used originals in {log}")
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--family", choices=FAMILIES, default="tags")
    for name in ("control_json", "control_log", "originals_json", "originals_log"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    left = read(args.control_json, args.control_log, None)
    right = read(args.originals_json, args.originals_log, args.family)
    for field in ("entrypoints", "failed", "unknown_host_calls", "bridge_refusals", "registrations"):
        require(left[field] == right[field], f"Changed {field}")
    print(right["failed"], "host call delta", right["host_calls"] - left["host_calls"])


if __name__ == "__main__":
    main()
