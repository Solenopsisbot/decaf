#!/usr/bin/env python3
"""Print step-by-step deltas across all checkpoints of a ladder run."""
import os, sys
from summarize import summarize_run

POINTS = [
    'post-freeze',
    'after-r1-memreserve',
    'after-r2-jarclose',
    'after-r3-zipfs',
    'after-r4-mixin',
    'after-r5-blockcache',
    'after-r6-all',
    'after-hold30',
]

def main():
    name = sys.argv[1]
    print(f'=== LADDER: {name} ===')
    print(f'{"checkpoint":22} {"rawRSS":>6} {"gcRSS":>6} {"dRSS":>6} {"gcPSS":>6} {"live":>6} {"dLive":>6} {"gcC":>6} {"mU/mC":>9} {"thr":>4}')
    prev_rss = prev_live = None
    for pt in POINTS:
        d = summarize_run(name, pt)
        if d.get('missing'):
            continue
        dr = d['gc_rss'] - prev_rss if prev_rss is not None else 0.0
        dl = d['gc_hu'] - prev_live if prev_live is not None else 0.0
        print(f'{pt:22} {d["raw_rss"]:6.1f} {d["gc_rss"]:6.1f} {dr:+6.1f} {d["gc_pss"]:6.1f} {d["gc_hu"]:6.1f} {dl:+6.1f} {d["gc_hc"]:6.1f} {d["gc_mu"]:4.0f}/{d["gc_mc"]:<4.0f} {d["thr"]:4d}')
        prev_rss = d['gc_rss']
        prev_live = d['gc_hu']
    rdir = os.path.expanduser(f'~/decaf-ssd/lane-real-opt-mem/runs/{name}')
    for fn in ['release-stats.tsv', 'verify-zipfs.txt', 'memops-error.txt']:
        p = os.path.join(rdir, fn)
        if os.path.exists(p):
            print(f'\n--- {fn} ---')
            print(open(p).read().strip())

if __name__ == '__main__':
    main()
