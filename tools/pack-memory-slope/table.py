"""Tabulate bench.sh output: median RSS/time per point and the 50->200 marginal.

    python3 tools/pack-memory-slope/table.py scratch/out/<label> [series...]
"""
import statistics
import sys
from pathlib import Path


def point(directory, name):
    rows = []
    for tsv in sorted(Path(directory).glob(f"{name}-*.tsv")):
        sample = {}
        counts = None
        for line in tsv.read_text().splitlines():
            cells = line.split("\t")
            if cells[0] == "sample" and cells[1] in ("loaded", "done"):
                sample[cells[1]] = (int(cells[3]) / 1024, int(cells[4]) / 1e6)
            elif cells[0] == "counts":
                counts = "\t".join(cells[1:])
        if "done" in sample:
            rows.append((sample, counts))
    if not rows:
        return None
    med = lambda f: statistics.median(f(s) for s, _ in rows)
    return {
        "loaded": med(lambda s: s["loaded"][0]),
        "done": med(lambda s: s["done"][0]),
        "load_s": med(lambda s: s["loaded"][1]),
        "total_s": med(lambda s: s["done"][1]),
        "counts": sorted({c for _, c in rows}),
        "n": len(rows),
    }


def main():
    directory = sys.argv[1]
    for series in sys.argv[2:] or ["bootable", "distinct"]:
        points = {n: point(directory, f"{series}{n}") for n in (10, 50, 200)}
        if not any(points.values()):
            continue
        print(f"## {series} ({directory})")
        print("| Slots | Loaded MiB | After entrypoints MiB | Load s | Total s | counts |")
        print("|---:|---:|---:|---:|---:|---|")
        for n, p in points.items():
            if p:
                print(f"| {n} | {p['loaded']:.1f} | {p['done']:.1f} | {p['load_s']:.3f} | "
                      f"{p['total_s']:.3f} | {' / '.join(p['counts'])} |")
        a, b = points[50], points[200]
        if a and b:
            print(f"50->200 marginal: loaded {(b['loaded'] - a['loaded']) / 150:.2f} MiB/slot, "
                  f"final {(b['done'] - a['done']) / 150:.2f} MiB/slot, "
                  f"total {(b['total_s'] - a['total_s']) / 150 * 1000:.1f} ms/slot")
        print()


if __name__ == "__main__":
    main()
