#!/usr/bin/env python3
"""
Fast HPROF 1.0.2 live-heap attribution tool for real-opt-mem.
Produces:
  1. Top 40 classes by shallow bytes (count, total MiB, avg bytes).
  2. Complete byte[] attribution: every byte[] mapped to its immediate referrer
     (owner class + field name, or array element owner), plus 2-hop / static root summary,
     plus content classification (String.value, 0xCAFEBABE classfile, zip/other).
  3. Top 10 classes by bytes: immediate referrers (class.field -> count & MiB) and
     sample shortest paths from static fields / GC roots.
"""
import sys, struct, collections, time, gzip

PRIM_SIZES = {
    2: 0,  # object (uses id_size)
    4: 1,  # boolean
    5: 2,  # char
    6: 4,  # float
    7: 8,  # double
    8: 1,  # byte
    9: 2,  # short
    10: 4, # int
    11: 8, # long
}
PRIM_NAMES = {
    4: 'boolean[]', 5: 'char[]', 6: 'float[]', 7: 'double[]',
    8: 'byte[]', 9: 'short[]', 10: 'int[]', 11: 'long[]',
}

def read_all(path):
    t0 = time.time()
    opener = gzip.open if path.endswith('.gz') else open
    with opener(path, 'rb') as f:
        data = memoryview(f.read())
    n = len(data)
    nul = bytes(data[:64]).index(b'\x00')
    hdr = bytes(data[:nul]).decode('ascii')
    id_size, hi, lo = struct.unpack_from('>III', data, nul + 1)
    assert id_size in (4, 8), f'unexpected id_size={id_size}'
    id_fmt = '>Q' if id_size == 8 else '>I'
    unpack_id = struct.Struct(id_fmt).unpack_from
    pos = nul + 13

    utf8 = {}            # id -> str
    cls_name_id = {}     # cls_obj_id -> name_utf8_id
    # Pass 1: parse top-level records, collect UTF8, LOAD_CLASS, and locate HEAP_DUMP segments
    heap_segs = []
    while pos < n:
        tag, _ts, length = struct.unpack_from('>BII', data, pos)
        pos += 9
        end = pos + length
        if tag == 0x01: # UTF8
            sid = unpack_id(data, pos)[0]
            utf8[sid] = bytes(data[pos + id_size:end]).decode('utf-8', 'replace')
        elif tag == 0x02: # LOAD_CLASS
            _serial, obj_id, _stack, name_id = struct.unpack_from(f'>I{id_fmt[1]}I{id_fmt[1]}', data, pos)
            cls_name_id[obj_id] = name_id
        elif tag in (0x0C, 0x1C): # HEAP_DUMP / HEAP_DUMP_SEGMENT
            heap_segs.append((pos, end))
        pos = end

    def cname(cid):
        nid = cls_name_id.get(cid)
        return utf8.get(nid, f'cls#{cid:x}') if nid is not None else f'cls#{cid:x}'

    # Pass 2a: parse CLASS_DUMP first so we know full instance field layouts (with superclass inheritance)
    cls_super = {}       # cid -> super_cid
    cls_inst_size = {}   # cid -> raw field bytes
    cls_own_fields = {}  # cid -> list of (field_name, field_type)
    static_refs = []     # (cls_name, field_name, target_obj_id)
    roots = {}           # obj_id -> root_kind

    for seg_start, seg_end in heap_segs:
        p = seg_start
        while p < seg_end:
            sub = data[p]; p += 1
            if sub == 0xFF: # ROOT_UNKNOWN
                oid = unpack_id(data, p)[0]; p += id_size
                roots.setdefault(oid, 'ROOT_UNKNOWN')
            elif sub == 0x01: # ROOT_JNI_GLOBAL
                oid = unpack_id(data, p)[0]; p += 2 * id_size
                roots.setdefault(oid, 'ROOT_JNI_GLOBAL')
            elif sub == 0x02: # ROOT_JNI_LOCAL
                oid = unpack_id(data, p)[0]; p += id_size + 8
                roots.setdefault(oid, 'ROOT_JNI_LOCAL')
            elif sub == 0x03: # ROOT_JAVA_FRAME
                oid = unpack_id(data, p)[0]; p += id_size + 8
                roots.setdefault(oid, 'ROOT_JAVA_FRAME')
            elif sub == 0x04: # ROOT_NATIVE_STACK
                oid = unpack_id(data, p)[0]; p += id_size + 4
                roots.setdefault(oid, 'ROOT_NATIVE_STACK')
            elif sub == 0x05: # ROOT_STICKY_CLASS
                oid = unpack_id(data, p)[0]; p += id_size
                roots.setdefault(oid, 'ROOT_STICKY_CLASS')
            elif sub == 0x06: # ROOT_THREAD_BLOCK
                oid = unpack_id(data, p)[0]; p += id_size + 4
                roots.setdefault(oid, 'ROOT_THREAD_BLOCK')
            elif sub == 0x07: # ROOT_MONITOR_USED
                oid = unpack_id(data, p)[0]; p += id_size
                roots.setdefault(oid, 'ROOT_MONITOR_USED')
            elif sub == 0x08: # ROOT_THREAD_OBJ
                oid = unpack_id(data, p)[0]; p += id_size + 8
                roots.setdefault(oid, 'ROOT_THREAD_OBJ')
            elif sub == 0x20: # CLASS_DUMP
                cid = unpack_id(data, p)[0]; p += id_size
                p += 4 # stack serial
                sup = unpack_id(data, p)[0]; p += id_size
                p += 5 * id_size # loader, signers, pd, r1, r2
                inst_sz = struct.unpack_from('>I', data, p)[0]; p += 4
                cls_super[cid] = sup
                cls_inst_size[cid] = inst_sz
                cp_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                for _ in range(cp_cnt):
                    p += 2 # index
                    ty = data[p]; p += 1
                    p += id_size if ty == 2 else PRIM_SIZES[ty]
                st_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                cn = cname(cid)
                for _ in range(st_cnt):
                    fname_id = unpack_id(data, p)[0]; p += id_size
                    ty = data[p]; p += 1
                    if ty == 2:
                        val = unpack_id(data, p)[0]; p += id_size
                        if val != 0:
                            static_refs.append((cn, utf8.get(fname_id, '?'), val))
                    else:
                        p += PRIM_SIZES[ty]
                if_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                flds = []
                for _ in range(if_cnt):
                    fname_id = unpack_id(data, p)[0]; p += id_size
                    ty = data[p]; p += 1
                    flds.append((utf8.get(fname_id, '?'), ty))
                cls_own_fields[cid] = flds
            elif sub == 0x21: # INSTANCE_DUMP
                p += id_size + 4 + id_size
                nb = struct.unpack_from('>I', data, p)[0]
                p += 4 + nb
            elif sub == 0x22: # OBJ_ARRAY_DUMP
                p += id_size + 4
                cnt = struct.unpack_from('>I', data, p)[0]
                p += 4 + id_size + cnt * id_size
            elif sub == 0x23: # PRIM_ARRAY_DUMP
                p += id_size + 4
                cnt, ty = struct.unpack_from('>IB', data, p)
                p += 5 + cnt * PRIM_SIZES[ty]
            else:
                raise ValueError(f'Unknown subtag 0x{sub:02x} at {p-1}')

    # Precompute field offset plans for each class (only ref fields needed!)
    # HPROF INSTANCE_DUMP stores fields of this class first, then superclass, up to Object.
    cls_ref_offsets = {} # cid -> list of (offset_in_inst_bytes, field_name)
    def get_ref_plan(cid):
        plan = cls_ref_offsets.get(cid)
        if plan is not None:
            return plan
        plan = []
        off = 0
        cur = cid
        seen = set()
        while cur and cur not in seen:
            seen.add(cur)
            for fname, ty in cls_own_fields.get(cur, ()):
                if ty == 2:
                    plan.append((off, fname))
                    off += id_size
                else:
                    off += PRIM_SIZES[ty]
            cur = cls_super.get(cur, 0)
        cls_ref_offsets[cid] = plan
        return plan

    # Compact header approximation (JDK 25 +UseCompactObjectHeaders: 8-byte header, 8-byte aligned;
    # arrays: 12-byte header + elements, 8-byte aligned). Exact shallow bytes in histogram may differ slightly,
    # so we compute both exact HPROF payload and estimated HotSpot compact-header size.
    def align8(x): return (x + 7) & ~7

    # Pass 2b: collect all object headers (type & size) so we know class counts and top-10 targets
    cls_counts = collections.Counter()
    cls_bytes = collections.Counter()
    obj_cls = {}         # oid -> class_name_str (or prim array name)
    obj_sz = {}          # oid -> estimated shallow bytes
    byte_arr_info = {}   # oid -> (len, is_cafebabe)

    for seg_start, seg_end in heap_segs:
        p = seg_start
        while p < seg_end:
            sub = data[p]; p += 1
            if sub in (0xFF, 0x05, 0x07): p += id_size
            elif sub == 0x01: p += 2 * id_size
            elif sub in (0x02, 0x03, 0x08): p += id_size + 8
            elif sub in (0x04, 0x06): p += id_size + 4
            elif sub == 0x20:
                p += id_size + 4 + id_size + 5 * id_size + 4
                cp_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                for _ in range(cp_cnt):
                    p += 2; ty = data[p]; p += 1
                    p += id_size if ty == 2 else PRIM_SIZES[ty]
                st_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                for _ in range(st_cnt):
                    p += id_size; ty = data[p]; p += 1
                    p += id_size if ty == 2 else PRIM_SIZES[ty]
                if_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                p += if_cnt * (id_size + 1)
            elif sub == 0x21: # INSTANCE_DUMP
                oid = unpack_id(data, p)[0]; p += id_size + 4
                cid = unpack_id(data, p)[0]; p += id_size
                nb = struct.unpack_from('>I', data, p)[0]; p += 4 + nb
                cn = cname(cid)
                # Under compressed oops (4B) + compact headers (8B), instance size ~= align8(8 + field_bytes_with_4B_refs)
                # HPROF writes 8B per ref, so approximate HotSpot size using count of ref fields:
                nrefs = len(get_ref_plan(cid))
                sz = align8(8 + nb - nrefs * (id_size - 4))
                cls_counts[cn] += 1
                cls_bytes[cn] += sz
                obj_cls[oid] = cn
                obj_sz[oid] = sz
            elif sub == 0x22: # OBJ_ARRAY_DUMP
                oid = unpack_id(data, p)[0]; p += id_size + 4
                cnt = struct.unpack_from('>I', data, p)[0]; p += 4
                cid = unpack_id(data, p)[0]; p += id_size + cnt * id_size
                cn = cname(cid)
                sz = align8(12 + cnt * 4)
                cls_counts[cn] += 1
                cls_bytes[cn] += sz
                obj_cls[oid] = cn
                obj_sz[oid] = sz
            elif sub == 0x23: # PRIM_ARRAY_DUMP
                oid = unpack_id(data, p)[0]; p += id_size + 4
                cnt, ty = struct.unpack_from('>IB', data, p); p += 5
                eb = cnt * PRIM_SIZES[ty]
                cn = PRIM_NAMES[ty]
                sz = align8(12 + eb)
                cls_counts[cn] += 1
                cls_bytes[cn] += sz
                obj_cls[oid] = cn
                obj_sz[oid] = sz
                if ty == 8: # byte[]
                    is_cf = (cnt >= 4 and data[p] == 0xCA and data[p+1] == 0xFE and data[p+2] == 0xBA and data[p+3] == 0xBE)
                    byte_arr_info[oid] = (cnt, is_cf)
                p += eb

    top40 = cls_bytes.most_common(40)
    top10_set = {c for c, _ in top40[:10]}

    # Pass 2c: build single-parent map for EVERY object (first referrer wins, preferring non-array/named fields),
    # and exact immediate-referrer stats for top-10 classes (especially byte[]).
    parent = {}          # child_oid -> (parent_oid, field_label)
    # Seed static roots first so root paths terminate at static fields!
    static_root = {}     # oid -> "STATIC ClassName.fieldName"
    for cn, fn, val in static_refs:
        if val not in static_root:
            static_root[val] = f'STATIC {cn}.{fn}'

    top10_owners = {c: collections.Counter() for c in top10_set}      # cls -> Counter[(owner_cls, field)] of bytes
    top10_owner_cnt = {c: collections.Counter() for c in top10_set}
    byte_arr_claimed = set()
    byte_arr_owner_oids = collections.defaultdict(list) # (owner_cls, field) -> sample owner oids

    for seg_start, seg_end in heap_segs:
        p = seg_start
        while p < seg_end:
            sub = data[p]; p += 1
            if sub in (0xFF, 0x05, 0x07): p += id_size
            elif sub == 0x01: p += 2 * id_size
            elif sub in (0x02, 0x03, 0x08): p += id_size + 8
            elif sub in (0x04, 0x06): p += id_size + 4
            elif sub == 0x20:
                p += id_size + 4 + id_size + 5 * id_size + 4
                cp_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                for _ in range(cp_cnt):
                    p += 2; ty = data[p]; p += 1
                    p += id_size if ty == 2 else PRIM_SIZES[ty]
                st_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                for _ in range(st_cnt):
                    p += id_size; ty = data[p]; p += 1
                    p += id_size if ty == 2 else PRIM_SIZES[ty]
                if_cnt = struct.unpack_from('>H', data, p)[0]; p += 2
                p += if_cnt * (id_size + 1)
            elif sub == 0x21: # INSTANCE_DUMP
                oid = unpack_id(data, p)[0]; p += id_size + 4
                cid = unpack_id(data, p)[0]; p += id_size
                nb = struct.unpack_from('>I', data, p)[0]; p += 4
                cn = cname(cid)
                for off, fname in get_ref_plan(cid):
                    ref = unpack_id(data, p + off)[0]
                    if ref == 0: continue
                    if ref not in parent:
                        parent[ref] = (oid, fname)
                    tc = obj_cls.get(ref)
                    if tc in top10_set:
                        key = (cn, fname)
                        if tc == 'byte[]':
                            if ref not in byte_arr_claimed:
                                byte_arr_claimed.add(ref)
                                top10_owners[tc][key] += obj_sz[ref]
                                top10_owner_cnt[tc][key] += 1
                                if len(byte_arr_owner_oids[key]) < 8:
                                    byte_arr_owner_oids[key].append(oid)
                        else:
                            # Count first referrer via parent check
                            if parent[ref][0] == oid and parent[ref][1] == fname:
                                top10_owners[tc][key] += obj_sz[ref]
                                top10_owner_cnt[tc][key] += 1
                p += nb
            elif sub == 0x22: # OBJ_ARRAY_DUMP
                oid = unpack_id(data, p)[0]; p += id_size + 4
                cnt = struct.unpack_from('>I', data, p)[0]; p += 4
                cid = unpack_id(data, p)[0]; p += id_size
                cn = cname(cid)
                for i in range(cnt):
                    ref = unpack_id(data, p + i * id_size)[0]
                    if ref == 0: continue
                    if ref not in parent:
                        parent[ref] = (oid, '[]')
                    tc = obj_cls.get(ref)
                    if tc in top10_set:
                        key = (cn, '[]')
                        if tc == 'byte[]':
                            if ref not in byte_arr_claimed:
                                byte_arr_claimed.add(ref)
                                top10_owners[tc][key] += obj_sz[ref]
                                top10_owner_cnt[tc][key] += 1
                                if len(byte_arr_owner_oids[key]) < 8:
                                    byte_arr_owner_oids[key].append(oid)
                        else:
                            if parent[ref][0] == oid and parent[ref][1] == '[]':
                                top10_owners[tc][key] += obj_sz[ref]
                                top10_owner_cnt[tc][key] += 1
                p += cnt * id_size
            elif sub == 0x23:
                p += id_size + 4
                cnt, ty = struct.unpack_from('>IB', data, p)
                p += 5 + cnt * PRIM_SIZES[ty]

    # Also check static fields directly referencing top10 (e.g., static byte[])
    for cn, fn, val in static_refs:
        tc = obj_cls.get(val)
        if tc in top10_set:
            key = (f'STATIC:{cn}', fn)
            if tc == 'byte[]':
                if val not in byte_arr_claimed:
                    byte_arr_claimed.add(val)
                    top10_owners[tc][key] += obj_sz[val]
                    top10_owner_cnt[tc][key] += 1
            elif val not in parent:
                top10_owners[tc][key] += obj_sz[val]
                top10_owner_cnt[tc][key] += 1

    def trace_root(oid, max_hops=16):
        chain = []
        cur = oid
        seen = set()
        for _ in range(max_hops):
            if cur in static_root:
                chain.append(static_root[cur])
                return ' <- '.join(chain)
            if cur in roots:
                chain.append(f'{roots[cur]}({obj_cls.get(cur, "?")})')
                return ' <- '.join(chain)
            par = parent.get(cur)
            if par is None or cur in seen:
                chain.append(f'END({obj_cls.get(cur, "?")})')
                return ' <- '.join(chain)
            seen.add(cur)
            poid, fn = par
            chain.append(f'{obj_cls.get(poid, "?")}.{fn}')
            cur = poid
        chain.append('...')
        return ' <- '.join(chain)

    # Also compute 2nd-hop owner of java.lang.String (who holds the Strings that hold byte[]!)
    string_2hop_bytes = collections.Counter()
    string_2hop_cnt = collections.Counter()
    cafebabe_bytes = 0
    cafebabe_cnt = 0
    cafebabe_owners = collections.Counter()
    for oid, (blen, is_cf) in byte_arr_info.items():
        sz = obj_sz[oid]
        if is_cf:
            cafebabe_bytes += sz
            cafebabe_cnt += 1
            par = parent.get(oid)
            if par:
                cafebabe_owners[(obj_cls.get(par[0], '?'), par[1])] += sz
            else:
                cafebabe_owners[(static_root.get(oid, 'UNREF'), '')] += sz
        par = parent.get(oid)
        if par and obj_cls.get(par[0]) == 'java/lang/String':
            gp = parent.get(par[0])
            if gp:
                gkey = (obj_cls.get(gp[0], '?'), gp[1])
                string_2hop_bytes[gkey] += sz
                string_2hop_cnt[gkey] += 1
            else:
                gkey = (static_root.get(par[0], roots.get(par[0], 'STRING_TABLE_OR_ROOT')), '')
                string_2hop_bytes[gkey] += sz
                string_2hop_cnt[gkey] += 1

    # Output report
    total_objs = sum(cls_counts.values())
    total_bytes = sum(cls_bytes.values())
    print(f'HPROF: {hdr}  id_size={id_size}  file_mb={n/2**20:.1f}  parsed_s={time.time()-t0:.1f}')
    print(f'Total objects: {total_objs:,}  Estimated live heap (compact headers): {total_bytes/2**20:.1f} MiB')
    print()
    print('=== TOP 40 CLASSES BY SHALLOW BYTES ===')
    print(f'{"rank":>4}  {"count":>10}  {"MiB":>8}  {"avgB":>7}  class')
    for rank, (c, b) in enumerate(top40, 1):
        cnt = cls_counts[c]
        print(f'{rank:4d}  {cnt:10,d}  {b/2**20:8.2f}  {b/cnt:7.1f}  {c}')

    print()
    print('=== BYTE[] DEEP ATTRIBUTION ===')
    print(f'Total byte[]: {cls_counts["byte[]"]:,} objects, {cls_bytes["byte[]"]/2**20:.2f} MiB')
    print(f'0xCAFEBABE (classfile) byte[]: {cafebabe_cnt:,} objects, {cafebabe_bytes/2**20:.2f} MiB')
    for (oc, fn), b in cafebabe_owners.most_common(15):
        print(f'  CAFEBABE owner: {b/2**20:7.2f} MiB  {oc}.{fn}')
    print('Immediate owners of byte[] (top 30):')
    for (oc, fn), b in top10_owners['byte[]'].most_common(30):
        cnt = top10_owner_cnt['byte[]'][(oc, fn)]
        sample = ''
        if byte_arr_owner_oids[(oc, fn)]:
            sample = ' | root: ' + trace_root(byte_arr_owner_oids[(oc, fn)][0], 10)
        print(f'  {b/2**20:7.2f} MiB ({cnt:8,d} arrs, avg {b/cnt:7.0f}B)  {oc}.{fn}{sample}')

    print()
    print('2-hop owners of byte[] inside java/lang/String (top 25):')
    for (oc, fn), b in string_2hop_bytes.most_common(25):
        cnt = string_2hop_cnt[(oc, fn)]
        print(f'  {b/2**20:7.2f} MiB ({cnt:8,d} strs)  {oc}.{fn}')

    print()
    print('=== TOP 10 CLASSES: IMMEDIATE OWNERS ===')
    for rank, (c, b) in enumerate(top40[:10], 1):
        print(f'\n#{rank} {c} ({cls_counts[c]:,} objs, {b/2**20:.2f} MiB):')
        for (oc, fn), ob in top10_owners[c].most_common(12):
            cnt = top10_owner_cnt[c][(oc, fn)]
            print(f'  {ob/2**20:7.2f} MiB ({cnt:8,d})  <- {oc}.{fn}')

if __name__ == '__main__':
    read_all(sys.argv[1])
