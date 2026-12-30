"""compare.py <run a> <run b>: outcomes, registries, files and the class bytes Mixin handed the JVM, of two launches.

A run directory holds what launch.sh leaves (entries.jsonl and registry.tsv need the reference recorder, digests.tsv the letter d).
"""
import json
import sys
from collections import Counter, defaultdict


def lines(run, name):
    try:
        with open(f'{run}/{name}') as f:
            return [x.rstrip('\n') for x in f]
    except FileNotFoundError:
        return []


def outcomes(run):
    return [(e['stage'], e['definition'], 'returned' if e['returned'] else e.get('error', 'threw'))
            for e in map(json.loads, lines(run, 'entries.jsonl')) if e['ev'] == 'entry' and e['depth'] == 0]


a, b = sys.argv[1:3]
x, y = outcomes(a), outcomes(b)
print('entrypoints', len(x), len(y), 'equal with order:', x == y, Counter(o[2] for o in x), Counter(o[2] for o in y))
print('  only a', sorted(set(x) - set(y)), 'only b', sorted(set(y) - set(x)))

ra, rb = lines(a, 'registry.tsv'), lines(b, 'registry.tsv')
kinds = defaultdict(lambda: ([], []))
for i, rows in enumerate((ra, rb)):
    for r in rows:
        kinds[r.split('\t')[0]][i].append(r)
for k, (p, q) in kinds.items():
    print('registry rows', k, len(p), len(q), 'same rows:', Counter(p) == Counter(q), 'same order:', p == q,
          'differ', sum((Counter(p) - Counter(q)).values()), sum((Counter(q) - Counter(p)).values()))

fa, fb = (dict(reversed(r.split('  ', 1)) for r in lines(d, 'tree.sha256')) for d in (a, b))
print('files', len(fa), len(fb), 'only a', sorted(set(fa) - set(fb)), 'only b', sorted(set(fb) - set(fa)),
      'content differs', sorted(p for p in fa if p in fb and fa[p] != fb[p]))

da, db = (dict(r.split('\t') for r in lines(d, 'digests.tsv')) for d in (a, b))
both = set(da) & set(db)
print('classes', len(da), len(db), 'in both', len(both), 'bytes differ', sum(da[c] != db[c] for c in both))
for t, s, d in (('only a', set(da) - set(db), da), ('only b', set(db) - set(da), db), ('differ', {c for c in both if da[c] != db[c]}, da)):
    print(' ', t, len(s), sorted(s)[:25])
