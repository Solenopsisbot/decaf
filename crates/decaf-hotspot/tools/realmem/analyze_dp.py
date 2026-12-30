#!/usr/bin/env python3
"""Summarize a post-datapack-load run (post-freeze -> after-datapacks-raw -> after-datapacks-opt -> cardclean)."""
import os, sys
from summarize import summarize_run

POINTS = [
    'post-freeze',
    'after-datapacks-raw',
    'after-datapacks-opt',
    'after-datapacks-cardclean',
]

def main():
    name = sys.argv[1]
    print(f'=== DATAPACKS: {name} ===')
    print(f'{"checkpoint":26} {"rawRSS":>6} {"gcRSS":>6} {"gcPSS":>6} {"live":>6} {"gcC":>6} {"mU/mC":>9} {"cls":>6} {"thr":>4}')
    for pt in POINTS:
        d = summarize_run(name, pt)
        if d.get('missing'):
            continue
        print(f'{pt:26} {d["raw_rss"]:6.1f} {d["gc_rss"]:6.1f} {d["gc_pss"]:6.1f} {d["gc_hu"]:6.1f} {d["gc_hc"]:6.1f} {d["gc_mu"]:4.0f}/{d["gc_mc"]:<4.0f} {d["cls"]:6d} {d["thr"]:4d}')
    rdir = os.path.expanduser(f'~/decaf-ssd/lane-real-opt-mem/runs/{name}')
    for fn in ['datapacks.txt', 'release-stats.tsv', 'verify-zipfs.txt', 'memops-error.txt']:
        p = os.path.join(rdir, fn)
        if os.path.exists(p):
            print(f'\n--- {fn} ---')
            print(open(p).read().strip())

if __name__ == '__main__':
    main()
