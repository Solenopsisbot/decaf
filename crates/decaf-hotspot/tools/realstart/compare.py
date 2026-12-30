#!/usr/bin/env python3
"""Compare one `--fabric-real-startup` launch with launches of the real Fabric server.

    compare.py REPORT KEPT_FOLDER --reference RUN [--reference RUN ...] [--registry-reference RUN ...]
               [--started KEPT_FOLDER --reference-started RUN [--reference-started RUN ...]]
               [--keys REGISTRY_TSV] [--outcomes TABLE] [--json OUT]

REPORT is Decaf's report. KEPT_FOLDER is the game folder it left, without mods, libraries, versions
and .fabric; those are compared by digest when `left-out.sha256` lies beside it and beside a RUN's
`game`. A RUN is a folder of the reference rig (docs/hotspot/real-startup.md): `entries.jsonl`
(what each entrypoint did), `registry.tsv` (every key of every registry when the JVM ended) and
`game` (the folder it left, kept the same way). Runs that started from another folder, such as cold
ones for a warm launch, are references for the registries alone. For a warm launch, `--started` is the
folder the launch before it left, and each `--reference-started` the run before the reference in the
same place of the command: a file that neither Decaf nor any real launch changed keeps what the cold
launch wrote, which its own comparison covers. REGISTRY_TSV is what Decaf wrote
for `DECAF_REAL_REGISTRY_KEYS`. TABLE is a tab separated table of outcomes with the
columns `stage`, `class` and `real_without_loadLate`.

Nothing is excused by name. What two real launches write or order differently is found by
comparing the reference runs with each other, and Decaf's may then differ from a real one in the
same way and no other. Exit code 0 means every outcome, registry and file is equal in that sense.
"""

import argparse
import hashlib
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

# The real server goes on past the stop until it has read the EULA and ends. These it writes there.
AFTER_THE_STOP = ("eula.txt", "server.properties")
LEFT_OUT = ("mods", "libraries", "versions", ".fabric")
MASKS = (
    ("date", re.compile(r"^#\w{3} \w{3} \d\d? \d\d:\d\d:\d\d \w+ \d{4}$", re.M)),
    ("uuid", re.compile(r"\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b")),
)


def digest(keys):
    return hashlib.sha256("".join(key + "\n" for key in keys).encode()).hexdigest()


def outcome(returned, thrown):
    """An entrypoint's outcome as one comparable value: what it threw, not where."""
    return "returned" if returned else tuple((t["class"], t.get("message") or "") for t in thrown)


def reported_outcomes(report):
    return [
        ((r["stage"], r["class"]), outcome(r["returned"], r.get("thrown") or []))
        for r in report.get("entrypoint_results") or []
    ]


def reference_outcomes(run):
    rows = [json.loads(line) for line in (run / "entries.jsonl").read_text().splitlines()]
    return [
        ((r["stage"], r["definition"].split("::")[0]), outcome(r["returned"], r.get("throws") or []))
        for r in rows
        if r["ev"] == "entry" and r["depth"] == 0
    ]


def table_outcomes(path):
    lines = path.read_text().splitlines()
    names = lines[0].split("\t")
    at = [names.index(name) for name in ("stage", "class", "real_without_loadLate")]
    return [tuple(line.split("\t")[i] for i in at) for line in lines[1:]]


def compare_outcomes(ours, reference):
    """How many outcomes are equal, how many come before the first difference, and the differences."""
    differences, before = [], None
    for i in range(max(len(ours), len(reference))):
        a = ours[i] if i < len(ours) else None
        b = reference[i] if i < len(reference) else None
        if a != b:
            before = i if before is None else before
            differences.append({"index": i, "decaf": a, "reference": b})
    return {
        "reference": len(reference),
        "equal": len(reference) - sum(1 for d in differences if d["reference"] is not None),
        "equal_before_first_difference": len(reference) if before is None else before,
        "differences": differences,
    }


def registry_keys(path):
    """The keys of every registry in its own order, from rows `all`, registry, index, key."""
    found = defaultdict(list)
    with open(path) as rows:
        for row in rows:
            parts = row.rstrip("\n").split("\t")
            if parts[0] == "all":
                found[parts[1]].append(parts[3])
    return found


def moving_keys(orders):
    """Every key that is not in one and the same place in all of `orders`."""
    places = defaultdict(set)
    for order in orders:
        for i, key in enumerate(order):
            places[key].add(i)
    return {key for key, at in places.items() if len(at) > 1}


def compare_registries(report, references, keys=None):
    """Compare by the report's digests. A registry in an order no reference has needs `keys`, every key
    in Decaf's order: it passes only when real launches order it differently too, and every key they
    all keep in one place is in that place."""
    ours = {
        r["registry"]: (r["size"], r["sha256_ordered"], r["sha256_sorted"])
        for r in report.get("registries") or []
    }
    names = set(ours).union(*references)
    result = {"registries": len(names), "keys": sum(r[0] for r in ours.values()), "equal": 0}
    moved, different = {}, []
    for name in sorted(names):
        # The rig writes a row per key, so an empty registry has none there.
        real = [reference.get(name, []) for reference in references]
        mine = ours.get(name)
        if mine in [(len(r), digest(r), digest(sorted(r))) for r in real]:
            result["equal"] += 1
            continue
        order, moving = (keys or {}).get(name, []), moving_keys(real)
        fixed = [[(i, key) for i, key in enumerate(o) if key not in moving] for o in (order, real[0])]
        if (
            mine
            and moving
            and mine[1] == digest(order)
            and all(sorted(order) == sorted(r) for r in real)
            and fixed[0] == fixed[1]
        ):
            moved[name] = len(moving)
        else:
            different.append({"registry": name, "decaf": mine and mine[0], "reference": [len(r) for r in real]})
    result["same_keys_in_an_order_real_launches_vary"] = moved
    result["order_varies_between_real_launches"] = sorted(
        name for name in names if moving_keys([r.get(name, []) for r in references])
    )
    result["different"] = different
    return result


def folder(root):
    found = {}
    for path in sorted(root.rglob("*")):
        name = path.relative_to(root)
        if path.is_file() and name.parts[0] not in LEFT_OUT:
            found[name.as_posix()] = path.read_bytes()
    return found


def kinds(a, b):
    """In what ways two texts differ: a set of `date`, `uuid` and `order`, or `content`."""
    if a == b:
        return frozenset()
    try:
        a, b = a.decode(), b.decode()
    except UnicodeDecodeError:
        return frozenset(["content"])
    found = set()
    for kind, mask in MASKS:
        if mask.findall(a) != mask.findall(b):
            found.add(kind)
        a, b = mask.sub(kind, a), mask.sub(kind, b)
    if a != b:
        words = [Counter(re.findall(r"[^\s,\[\]]+", text)) for text in (a, b)]
        found.add("order" if words[0] == words[1] else "content")
    return frozenset(found)


def compare_files(ours, references, started=None, references_started=()):
    names = set(ours).union(*references)
    result = {"equal": 0, "varies_between_real_launches": {}, "kept": [], "logs": [], "after_the_stop": [], "different": []}
    for name in sorted(names):
        real = [reference.get(name) for reference in references]
        mine = ours.get(name)
        if name in AFTER_THE_STOP and mine is None:
            result["after_the_stop"].append(name)
        elif mine is None or None in real:
            result["different"].append(
                {"file": name, "decaf": mine is not None, "reference": [r is not None for r in real]}
            )
        elif name.split("/")[0] == "logs":
            result["logs"].append(name)
        elif mine in real:
            result["equal"] += 1
        elif (
            started
            and started.get(name) == mine
            and len(references_started) == len(real)
            and all(before.get(name) == r for before, r in zip(references_started, real))
        ):
            result["kept"].append(name)
        else:
            seen = frozenset().union(*(kinds(a, b) for a in real for b in real))
            differs = min((kinds(mine, r) for r in real), key=lambda k: ("content" in k, len(k)))
            # Free text that no rule reads never passes, however much real launches vary in it.
            if differs <= seen - {"content"}:
                result["varies_between_real_launches"][name] = sorted(differs)
            else:
                result["different"].append({"file": name, "how": sorted(differs), "real_vary_in": sorted(seen)})
    result["files"] = len(names)
    return result


def compare_left_out(ours, references):
    """The folders that are too large to keep, by digest: `left-out.sha256` as `sha256sum` writes it."""

    def rows(path):
        return {line[66:].removeprefix("./"): line[:64] for line in path.read_text().splitlines()}

    mine, real = rows(ours), [rows(path) for path in references]
    names = set(mine).union(*real)
    different = sorted(n for n in names if mine.get(n) not in [r.get(n) for r in real] or n not in mine)
    return {"files": len(names), "different": different}


def reported_files_agree(report, ours):
    """Whether the report's own digests are those of the folder that was kept."""
    return [
        row["file"]
        for row in (report.get("files") or {}).get("files", [])
        if row["file"].split("/")[0] not in LEFT_OUT
        and row["sha256"]
        and row["sha256"] != hashlib.sha256(ours.get(row["file"], b"")).hexdigest()
    ]


def compare(report, kept, runs, table=None, more=(), keys=None, started=None, runs_started=()):
    result = {"verdict": report.get("verdict"), "error": report.get("error")}
    reference = reference_outcomes(runs[0])
    result["reference_outcomes_agree"] = all(reference_outcomes(run) == reference for run in runs)
    ours = reported_outcomes(report)
    result["outcomes"] = compare_outcomes(ours, reference)
    if table:
        rows = table_outcomes(table)
        found = {key: "returned" if what == "returned" else "threw" for key, what in ours}
        equal = sum(1 for stage, name, what in rows if found.get((stage, name)) == what.split(" ")[0])
        result["table"] = {"rows": len(rows), "equal": equal}
    result["registries"] = compare_registries(
        report, [registry_keys(run / "registry.tsv") for run in [*runs, *more]], keys and registry_keys(keys)
    )
    files = folder(kept)
    result["files"] = compare_files(
        files,
        [folder(run / "game") for run in runs],
        started and folder(started),
        [folder(run / "game") for run in runs_started],
    )
    left_out = [path.with_name("left-out.sha256") for path in (kept, *(run / "game" for run in runs))]
    recorded = [path for path in left_out[1:] if path.exists()]
    if left_out[0].exists() and recorded:
        result["left_out"] = compare_left_out(left_out[0], recorded)
    result["reported_digests_wrong"] = reported_files_agree(report, files)
    result["eula_untouched"] = report.get("eula_untouched")
    result["equal"] = (
        report.get("verdict") == "real-startup-stopped"
        and result["reference_outcomes_agree"]
        and not result["outcomes"]["differences"]
        and ("table" not in result or result["table"]["equal"] == result["table"]["rows"])
        and not result["registries"]["different"]
        and not result["files"]["different"]
        and not result["reported_digests_wrong"]
        and not result.get("left_out", {}).get("different")
        and result["eula_untouched"] is True
    )
    return result


def summary(result):
    o, r, f = result["outcomes"], result["registries"], result["files"]
    moved = r["same_keys_in_an_order_real_launches_vary"]
    varied = f["varies_between_real_launches"]
    return (
        f"{'EQUAL' if result['equal'] else 'DIFFERENT'}: outcomes {o['equal']} of {o['reference']}, "
        f"{o['equal_before_first_difference']} before the first difference; registries "
        f"{r['equal']} of {r['registries']} equal in order ({r['keys']} keys), {len(moved)} in an order real "
        f"launches vary, {len(r['different'])} different; files {f['equal']} of {f['files']} equal, "
        f"{len(varied)} differ as real launches do, {len(f['kept'])} kept from the launch before, {len(f['logs'])} logs not compared, "
        f"{len(f['after_the_stop'])} written after the stop, {len(f['different'])} different"
        + (f"; {result['left_out']['files']} files of .fabric, libraries, versions and mods, "
           f"{len(result['left_out']['different'])} different" if "left_out" in result
           else "; .fabric, libraries, versions and mods not compared")
    )


def main(words):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("report", type=Path)
    parser.add_argument("kept", type=Path)
    parser.add_argument("--reference", type=Path, action="append", required=True)
    parser.add_argument("--registry-reference", type=Path, action="append", default=[])
    parser.add_argument("--started", type=Path)
    parser.add_argument("--reference-started", type=Path, action="append", default=[])
    parser.add_argument("--keys", type=Path)
    parser.add_argument("--outcomes", type=Path)
    parser.add_argument("--json", type=Path)
    args = parser.parse_args(words)
    report = json.loads(args.report.read_text())
    result = compare(
        report,
        args.kept,
        args.reference,
        args.outcomes,
        args.registry_reference,
        args.keys,
        args.started,
        args.reference_started,
    )
    if args.json:
        args.json.write_text(json.dumps(result, indent=1) + "\n")
    print(summary(result))
    for part in ("outcomes", "registries", "files"):
        for one in result[part].get("differences", result[part].get("different"))[:20]:
            print(f"  {part}: {json.dumps(one)[:600]}")
    for one in result.get("left_out", {}).get("different", [])[:20]:
        print("  left out:", one)
    if result["reported_digests_wrong"]:
        print("  the report's digests are not the folder's:", result["reported_digests_wrong"][:10])
    return 0 if result["equal"] else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
