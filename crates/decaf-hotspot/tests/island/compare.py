#!/usr/bin/env python3
"""Compare an island harness run with the pinned real-Fabric outputs (tests/island/README.md).

    compare.py <candidate.txt> <expected dir> [<candidate.applied> <applied-real.tsv>]

The expected directory holds `values.txt` (real Fabric 0.20.1 on the 198-jar pack: the value
oracle and the creativecore section) and `fingerprint.sha256` (SHA-256 and line count of the
`== fingerprint` section; the section itself lists game-class member signatures and is not
committed). A candidate line passes when it is identical, or when it is `<step> => COUNTED <name>`
for an expected value line with the same step: an aborted, counted call is never a wrong answer.
A line `SECTION <name> COUNTED <why>` stands for a whole
section whose operands were all counted: every expected line of that section counts.
Any other difference fails. With the two optional files it also compares, class by class, which
Mixins merged into each island class: the island's woven classes against the real launch's export,
both listed by tools/islandtools/ExportList.java (S2: values alone can miss a missing Mixin). Prints one
summary line per check and exits 0 only when nothing differs.
"""
import hashlib
import sys
from pathlib import Path


def whole_sections(values: list[str], expected: list[str]) -> list[str]:
    """`values` with each `SECTION <name> COUNTED <why>` as one counted line per expected line."""
    out = []
    for line in values:
        name, counted, why = line.removeprefix("SECTION ").partition(" COUNTED ")
        head = f"SECTION {name}"
        if not line.startswith("SECTION ") or not counted or head not in expected:
            out.append(line)
            continue
        for want in expected[expected.index(head) + 1 :]:
            if want.startswith("SECTION "):
                break
            out.append(f"{want.split(' => ')[0]} => COUNTED {why}")
    return out


def main() -> int:
    cand = Path(sys.argv[1]).read_text(encoding="utf-8").split("\n")
    exp_dir = Path(sys.argv[2])
    expected = (exp_dir / "values.txt").read_text(encoding="utf-8").split("\n")
    if expected and expected[-1] == "":
        expected.pop()
    try:
        fp_at = cand.index("== fingerprint")
    except ValueError:
        fp_at = len(cand)
    values, fingerprint = cand[:fp_at], cand[fp_at:]
    if values and values[-1] == "":
        values.pop()
    values = whole_sections(values, expected)
    identical = counted = different = 0
    first = None
    for i in range(max(len(values), len(expected))):
        c = values[i] if i < len(values) else "<missing>"
        e = expected[i] if i < len(expected) else "<missing>"
        if c == e:
            identical += 1
        elif " => COUNTED " in c and " => " in e and c.split(" => ")[0] == e.split(" => ")[0]:
            counted += 1
        else:
            different += 1
            if first is None:
                first = (i + 1, e, c)
    fp_ok = None
    fp_file = exp_dir / "fingerprint.sha256"
    if fp_file.exists() and fingerprint:
        want_sha, want_lines = fp_file.read_text().split()[:2]
        if fingerprint and fingerprint[-1] == "":
            fingerprint.pop()
        text = "\n".join(fingerprint) + "\n"
        got = hashlib.sha256(text.encode("utf-8")).hexdigest()
        fp_ok = got == want_sha and len(fingerprint) == int(want_lines)
        fp_note = f"fingerprint {len(fingerprint)} lines {'EXACT' if fp_ok else 'DIFFERS ' + got}"
    else:
        fp_note = "fingerprint not compared"
    verdict = "EXACT" if different == 0 and fp_ok is not False else "DIFFERS"
    print(f"{verdict}: {identical} identical, {counted} counted, {different} different of {len(expected)} expected lines; {fp_note}")
    if first:
        print(f"first difference at line {first[0]}:\n  expected {first[1][:300]}\n  island   {first[2][:300]}")
    if len(sys.argv) > 4:
        def table(path):
            rows = {}
            for line in Path(path).read_text(encoding="utf-8").splitlines():
                if line and not line.startswith("#"):
                    cls, _, mixins = line.partition("\t")
                    rows[cls] = mixins
            return rows
        got, want = table(sys.argv[3]), table(sys.argv[4])
        bad = [c for c in sorted(set(got) | set(want)) if got.get(c) != want.get(c)]
        print(f"{'EXACT' if not bad else 'DIFFERS'}: Mixins per island class, {len(want) - len(bad)} of {len(want)} classes as the real export")
        for c in bad[:10]:
            print(f"  {c}: island [{got.get(c)}] real [{want.get(c)}]")
        if bad:
            verdict = "DIFFERS"
    return 0 if verdict == "EXACT" else 1


if __name__ == "__main__":
    sys.exit(main())
