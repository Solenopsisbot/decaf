#!/usr/bin/env python3
"""Verify a realmem run's entrypoint outcomes and registries against lane-reference."""
import os, sys, collections

REF_OUTCOMES = os.path.expanduser('~/decaf-ssd/parity-1228/reference-outcomes.tsv')
REF_REG = os.path.expanduser('~/decaf-ssd/lane-reference/runs/none1/registry.tsv')
RUNS_DIR = os.path.expanduser('~/decaf-ssd/lane-real-opt-mem/runs')

def check_outcomes(run_dir):
    ref = []
    with open(REF_OUTCOMES) as f:
        hdr = next(f)
        for line in f:
            p = line.rstrip('\n').split('\t')
            ref.append((p[0], p[1], p[3])) # stage, class, real_without_loadLate
    got = []
    opath = os.path.join(run_dir, 'outcomes.tsv')
    if not os.path.exists(opath):
        print('OUTCOMES: MISSING', opath)
        return False
    with open(opath) as f:
        for line in f:
            p = line.rstrip('\n').split('\t')
            cls = p[1].split('::', 1)[0]
            got.append((p[0], cls, p[2]))
    ok = (sorted(ref) == sorted(got))
    ret_cnt = sum(1 for _, _, s in got if s == 'returned')
    print(f'OUTCOMES: {ret_cnt}/{len(got)} returned (ref {len(ref)}), exact_multiset_match={ok}')
    if not ok:
        ref_set = set(ref); got_set = set(got)
        print('  missing:', sorted(ref_set - got_set)[:10])
        print('  extra:', sorted(got_set - ref_set)[:10])
        if ref_set == got_set:
            print('  (same set, order differs)')
    return ok

def check_registries(run_dir):
    rpath = os.path.join(run_dir, 'registry.tsv')
    if not os.path.exists(rpath):
        print('REGISTRIES: (not dumped)')
        return True
    def load(p):
        d = collections.defaultdict(set)
        for line in open(p):
            parts = line.rstrip('\n').split('\t')
            if parts[0] == 'all':
                d[parts[1]].add(parts[3])
        return d
    ref = load(REF_REG)
    got = load(rpath)
    same_keys = (set(ref.keys()) == set(got.keys()))
    diffs = 0
    for k in sorted(set(ref.keys()) | set(got.keys())):
        a = ref.get(k, set()); b = got.get(k, set())
        if a != b:
            diffs += 1
            print(f'  REG DIFF {k}: ref={len(a)} got={len(b)} only_ref={sorted(a-b)[:5]} only_got={sorted(b-a)[:5]}')
    total_rows = sum(len(v) for v in got.values())
    ref_rows = sum(len(v) for v in ref.values())
    print(f'REGISTRIES: {total_rows} rows (ref {ref_rows}), registries={len(got)} (ref {len(ref)}), exact_set_match={same_keys and diffs == 0}')
    return same_keys and diffs == 0

if __name__ == '__main__':
    rdir = sys.argv[1] if os.path.isdir(sys.argv[1]) else os.path.join(RUNS_DIR, sys.argv[1])
    ok1 = check_outcomes(rdir)
    ok2 = check_registries(rdir)
    sys.exit(0 if (ok1 and ok2) else 1)
