#!/usr/bin/env python3
"""Summarize one or more realmem runs (and compute medians for groups)."""
import os, re, sys, statistics

RUNS_DIR = os.path.expanduser('~/decaf-ssd/lane-real-opt-mem/runs')

def parse_kv(path, key):
    try:
        for line in open(path):
            if line.startswith(key + ':'):
                return int(line.split()[1]) / 1024.0
    except FileNotFoundError:
        pass
    return float('nan')

def parse_heap(path):
    try:
        t = open(path).read()
    except FileNotFoundError:
        return float('nan'), float('nan')
    # Handles SerialGC (DefNew + Tenured), ParallelGC (PSYoungGen + ParOldGen), G1 (garbage-first heap)
    m_g1 = re.search(r'garbage-first heap\s+total reserved \d+K,\s+committed (\d+)K,\s+used (\d+)K', t)
    if m_g1:
        return int(m_g1[2]) / 1024.0, int(m_g1[1]) / 1024.0
    m_g1_old = re.search(r'garbage-first heap\s+total\s+(\d+)K,\s+used\s+(\d+)K', t)
    if m_g1_old:
        return int(m_g1_old[2]) / 1024.0, int(m_g1_old[1]) / 1024.0
    u = c = 0
    found = False
    for m in re.finditer(r'(DefNew|Tenured|PSYoungGen|ParOldGen)\s+total\s+(\d+)K,\s+used\s+(\d+)K', t):
        c += int(m[2]); u += int(m[3]); found = True
    if found:
        return u / 1024.0, c / 1024.0
    # ZGC or Shenandoah fallback
    m_z = re.search(r'ZHeap\s+used\s+(\d+)M,\s+capacity\s+(\d+)M', t)
    if m_z:
        return float(m_z[1]), float(m_z[2])
    return float('nan'), float('nan')

def parse_meta(path):
    try:
        t = open(path).read()
    except FileNotFoundError:
        return float('nan'), float('nan')
    # Both:  ... MB capacity, ... MB (...%) committed, ... MB (...%) used
    m = re.search(r'Both:.*?([\d.]+)\s+MB capacity,\s+([\d.]+)\s+MB.*?committed,\s+([\d.]+)\s+MB.*?used', t)
    if m:
        return float(m[3]), float(m[2])
    return float('nan'), float('nan')

def parse_nmt(path):
    res = {}
    try:
        t = open(path).read()
    except FileNotFoundError:
        return res
    m = re.search(r'Total:\s+reserved=(\d+)KB,\s+committed=(\d+)KB', t)
    if m:
        res['total'] = int(m[2]) / 1024.0
    for cat in ['Java Heap', 'Class', 'Thread', 'Code', 'GC', 'Compiler', 'Internal', 'Symbol', 'Native Memory Tracking', 'Arena Chunk', 'Metaspace', 'Shared class space', 'Other']:
        mc = re.search(rf'-\s+{re.escape(cat)}\s+\(reserved=\d+KB,\s+committed=(\d+)KB', t)
        if mc:
            res[cat] = int(mc[1]) / 1024.0
    m_mal = re.search(r'malloc:\s+(\d+)KB', t)
    if m_mal:
        res['malloc'] = int(m_mal[1]) / 1024.0
    return res

def summarize_run(name, point='post-freeze'):
    rdir = os.path.join(RUNS_DIR, name)
    rc_txt = open(os.path.join(rdir, 'rc')).read().strip().replace('\n', ' ') if os.path.exists(os.path.join(rdir, 'rc')) else 'running'
    pts = {}
    if os.path.exists(os.path.join(rdir, 'points.tsv')):
        for line in open(os.path.join(rdir, 'points.tsv')):
            p = line.rstrip('\n').split('\t')
            pts[p[0]] = p
    mdir = os.path.join(rdir, 'm.' + point)
    if not os.path.exists(mdir):
        return {'name': name, 'rc': rc_txt, 'missing': True}
    perf = {}
    if os.path.exists(os.path.join(mdir, 'perf.s')):
        for line in open(os.path.join(mdir, 'perf.s')):
            if '=' in line:
                k, v = line.strip().split('=', 1)
                perf[k] = v
    raw_rss = parse_kv(os.path.join(mdir, 'raw.status'), 'VmRSS')
    raw_pss = parse_kv(os.path.join(mdir, 'raw.smaps'), 'Pss')
    raw_pd = parse_kv(os.path.join(mdir, 'raw.smaps'), 'Private_Dirty')
    raw_pc = parse_kv(os.path.join(mdir, 'raw.smaps'), 'Private_Clean')
    raw_sc = parse_kv(os.path.join(mdir, 'raw.smaps'), 'Shared_Clean')
    raw_anon = parse_kv(os.path.join(mdir, 'raw.smaps'), 'Anonymous')
    raw_swap = parse_kv(os.path.join(mdir, 'raw.status'), 'VmSwap')
    raw_hwm = parse_kv(os.path.join(mdir, 'raw.status'), 'VmHWM')
    raw_thr = int(round(parse_kv(os.path.join(mdir, 'raw.status'), 'Threads') * 1024))
    raw_hu, raw_hc = parse_heap(os.path.join(mdir, 'GC.heap_info'))
    meta_u, meta_c = parse_meta(os.path.join(mdir, 'VM.metaspace'))
    gc_rss = parse_kv(os.path.join(mdir, 'gc.status'), 'VmRSS')
    gc_pss = parse_kv(os.path.join(mdir, 'gc.smaps'), 'Pss')
    gc_pd = parse_kv(os.path.join(mdir, 'gc.smaps'), 'Private_Dirty')
    gc_anon = parse_kv(os.path.join(mdir, 'gc.smaps'), 'Anonymous')
    gc_hu, gc_hc = parse_heap(os.path.join(mdir, 'gc.heap_info'))
    gc_mu, gc_mc = parse_meta(os.path.join(mdir, 'gc.metaspace'))
    cls = int(perf.get('java.cls.loadedClasses', '0')) + int(perf.get('java.cls.sharedLoadedClasses', '0'))
    ms = int(pts[point][1]) if point in pts else -1
    ret = pts[point][4] if point in pts else '?'
    thr_err = pts[point][5] if point in pts else '?'
    nmt = parse_nmt(os.path.join(mdir, 'gc.nmt')) or parse_nmt(os.path.join(mdir, 'nmt'))
    return {
        'name': name, 'rc': rc_txt, 'ms': ms, 'raw_rss': raw_rss, 'raw_pss': raw_pss,
        'raw_pd': raw_pd, 'raw_pc': raw_pc, 'raw_sc': raw_sc, 'raw_anon': raw_anon,
        'raw_swap': raw_swap, 'raw_hwm': raw_hwm, 'raw_hu': raw_hu, 'raw_hc': raw_hc,
        'meta_u': meta_u, 'meta_c': meta_c, 'cls': cls, 'thr': raw_thr,
        'gc_rss': gc_rss, 'gc_pss': gc_pss, 'gc_pd': gc_pd, 'gc_anon': gc_anon,
        'gc_hu': gc_hu, 'gc_hc': gc_hc,
        'gc_mu': gc_mu, 'gc_mc': gc_mc, 'ret': ret, 'threw': thr_err, 'nmt': nmt,
    }

def main():
    point = 'post-freeze'
    show_smaps = False
    args = sys.argv[1:]
    while args and args[0].startswith('--'):
        if args[0].startswith('--point='):
            point = args[0].split('=', 1)[1]
        elif args[0] == '--smaps':
            show_smaps = True
        args = args[1:]
    if show_smaps:
        print(f'{"run":24} {"Rss":>6} {"Pss":>6} {"PrvDrt":>6} {"PrvCln":>6} {"ShrCln":>6} {"Anon":>6} {"Swap":>5}  rc')
        for name in args:
            d = summarize_run(name, point)
            if d.get('missing'):
                print(f'{name:24} MISSING {point} ({d["rc"]})')
                continue
            print(f'{name:24} {d["raw_rss"]:6.1f} {d["raw_pss"]:6.1f} {d["raw_pd"]:6.1f} {d["raw_pc"]:6.1f} {d["raw_sc"]:6.1f} {d["raw_anon"]:6.1f} {d["raw_swap"]:5.1f}  {d["rc"]}')
        return
    print(f'{"run":24} {"s":>5} {"RSS":>5} {"PSS":>5} {"swp":>4} {"hU/hC":>9} {"mU/mC":>9} {"cls":>6} {"thr":>3} | {"gcRSS":>5} {"gcPSS":>5} {"live/gcC":>9}  ret/threw  nmt(total/heap/meta/code/sym/mal)')
    rows = []
    for name in args:
        d = summarize_run(name, point)
        if d.get('missing'):
            print(f'{name:24} MISSING checkpoint {point} ({d["rc"]})')
            continue
        rows.append(d)
        nmt = d['nmt']
        nmt_s = f'{nmt.get("total",0):.0f}/{nmt.get("Java Heap",0):.0f}/{nmt.get("Metaspace",0):.0f}/{nmt.get("Code",0):.0f}/{nmt.get("Symbol",0):.0f}/{nmt.get("malloc",0):.0f}' if nmt else '-'
        print(f'{name:24} {d["ms"]/1000:5.1f} {d["raw_rss"]:5.0f} {d["raw_pss"]:5.0f} {d["raw_swap"]:4.0f} {d["raw_hu"]:4.0f}/{d["raw_hc"]:<4.0f} {d["meta_u"]:4.0f}/{d["meta_c"]:<4.0f} {d["cls"]:6d} {d["thr"]:3d} | {d["gc_rss"]:5.0f} {d["gc_pss"]:5.0f} {d["gc_hu"]:4.0f}/{d["gc_hc"]:<4.0f}  {d["ret"]} {d["threw"]}  {nmt_s}')
    if len(rows) >= 2:
        med = lambda k: statistics.median([r[k] for r in rows])
        print('-' * 140)
        print(f'{"MEDIAN(" + str(len(rows)) + ")":24} {med("ms")/1000:5.1f} {med("raw_rss"):5.0f} {med("raw_pss"):5.0f} {med("raw_swap"):4.0f} {med("raw_hu"):4.0f}/{med("raw_hc"):<4.0f} {med("meta_u"):4.0f}/{med("meta_c"):<4.0f} {int(med("cls")):6d} {int(med("thr")):3d} | {med("gc_rss"):5.0f} {med("gc_pss"):5.0f} {med("gc_hu"):4.0f}/{med("gc_hc"):<4.0f}')

if __name__ == '__main__':
    main()
