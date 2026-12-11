#!/usr/bin/env python3
"""
SPIKE CODE ONLY — reproducible JVM classfile constant-pool scanner for docs/hotspot/threads.md.

Parses the binary JVM constant pool (JVMS §4.4) of every .class entry inside the 200 Modrinth
realpack jars (and any nested META-INF/jars/*.jar archives, recursively). Reports distinct-mod
counts over realpack-200 and settled-198 (excluding settle.json's refused mods: krypton and
justenoughbreeding).

Counting definitions:
  - Method rows (e.g. `java/lang/Thread#start`): distinct mods containing at least one
    CONSTANT_Methodref (tag 10) or CONSTANT_InterfaceMethodref (tag 11) with exact
    `(owner, name)` (or prefix/substring match where explicitly labeled, e.g. `*Async`).
  - For `Thread` methods where mod subclasses inherit and invoke the method on their own
    symbolic owner (e.g. `com/ishland/flowsched/executor/WorkerThread#start`), a companion
    subclass-receiver column also includes Methodrefs whose owner's direct superclass is
    `java/lang/Thread` (or transitively within the same jar).
  - Class rows (e.g. `java/lang/ThreadLocal`): distinct mods containing at least one
    CONSTANT_Class (tag 7) referencing that exact internal class name.

Usage:
  python3 crates/decaf-hotspot/spikes/threads/scan_realpack_threads.py \
      --manifest crates/decaf-hotspot/scripts/realpack.manifest.json \
      --settle docs/hotspot/realpack-results/vanilla/settle.json \
      --jars /tmp/realpack-jars
"""

import argparse
import io
import json
import pathlib
import struct
import zipfile


def parse_class_refs(data: bytes):
    """Return (this_class, super_class, class_refs: set[str], method_refs: set[tuple[str, str]])."""
    if len(data) < 10 or data[:4] != b"\xCA\xFE\xBA\xBE":
        return None, None, set(), set()
    cp_count = struct.unpack_from(">H", data, 8)[0]
    pos = 10
    cp = [None] * cp_count
    i = 1
    while i < cp_count:
        if pos >= len(data):
            break
        tag = data[pos]
        pos += 1
        if tag == 1:  # Utf8
            length = struct.unpack_from(">H", data, pos)[0]
            pos += 2
            cp[i] = ("utf8", data[pos : pos + length].decode("utf-8", errors="replace"))
            pos += length
        elif tag in (3, 4):  # Integer, Float
            pos += 4
        elif tag in (5, 6):  # Long, Double (2 slots)
            pos += 8
            i += 1
        elif tag in (7, 8, 16, 19, 20):  # Class, String, MethodType, Module, Package
            idx = struct.unpack_from(">H", data, pos)[0]
            pos += 2
            if tag == 7:
                cp[i] = ("class", idx)
        elif tag in (9, 10, 11, 12, 17, 18):  # Fieldref, Methodref, InterfaceMethodref, NameAndType, Dynamic, InvokeDynamic
            a, b = struct.unpack_from(">HH", data, pos)
            pos += 4
            if tag in (10, 11):
                cp[i] = ("mref", a, b)
            elif tag == 12:
                cp[i] = ("nat", a, b)
        elif tag == 15:  # MethodHandle
            pos += 3
        else:
            break
        i += 1

    def utf8(idx):
        entry = cp[idx] if 0 < idx < cp_count else None
        return entry[1] if entry and entry[0] == "utf8" else None

    def cls_name(idx):
        entry = cp[idx] if 0 < idx < cp_count else None
        if entry and entry[0] == "class":
            return utf8(entry[1])
        return None

    this_cls = None
    super_cls = None
    if pos + 6 <= len(data):
        _acc, this_idx, super_idx = struct.unpack_from(">HHH", data, pos)
        this_cls = cls_name(this_idx)
        super_cls = cls_name(super_idx)

    class_refs = set()
    method_refs = set()
    for entry in cp:
        if not entry:
            continue
        if entry[0] == "class":
            name = utf8(entry[1])
            if name:
                class_refs.add(name)
        elif entry[0] == "mref":
            owner = cls_name(entry[1])
            nat = cp[entry[2]] if 0 < entry[2] < cp_count else None
            if owner and nat and nat[0] == "nat":
                mname = utf8(nat[1])
                if mname:
                    method_refs.add((owner, mname))
    return this_cls, super_cls, class_refs, method_refs


def scan_zip(zf: zipfile.ZipFile, super_map: dict, class_refs: set, method_refs: set):
    for info in zf.infolist():
        name = info.filename
        if name.endswith(".class"):
            this_c, super_c, crefs, mrefs = parse_class_refs(zf.read(info))
            if this_c and super_c:
                super_map[this_c] = super_c
            class_refs.update(crefs)
            method_refs.update(mrefs)
        elif name.endswith(".jar") and "META-INF/jars/" in name:
            with zipfile.ZipFile(io.BytesIO(zf.read(info))) as nzf:
                scan_zip(nzf, super_map, class_refs, method_refs)


def is_thread_subclass(owner: str, super_map: dict) -> bool:
    cur = owner
    for _ in range(16):
        sup = super_map.get(cur)
        if sup is None:
            return False
        if sup == "java/lang/Thread":
            return True
        cur = sup
    return False


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--manifest", required=True)
    ap.add_argument("--settle", required=True)
    ap.add_argument("--jars", required=True)
    args = ap.parse_args()

    manifest = json.loads(pathlib.Path(args.manifest).read_text())
    settled = set(json.loads(pathlib.Path(args.settle).read_text())["accepted"])
    jars_dir = pathlib.Path(args.jars)

    # Row specs: (label, kind, predicate)
    # kind == "method" matches exact (owner, name); "method_thread_sub" also matches Thread subclasses;
    # kind == "class" matches CONSTANT_Class exact internal name.
    ROWS = [
        ("java/lang/Thread#start (exact owner)", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "start"),
        ("java/lang/Thread#start (+ Thread subclasses)", "m_sub", lambda o, n, sm: (o == "java/lang/Thread" or is_thread_subclass(o, sm)) and n == "start"),
        ("java/lang/Thread#sleep", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "sleep"),
        ("java/lang/Thread#join", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "join"),
        ("java/lang/Thread#interrupt (exact)", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "interrupt"),
        ("java/lang/Thread#interrupt (+ interrupted/isInterrupted)", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n in ("interrupt", "interrupted", "isInterrupted")),
        ("java/lang/Thread#getName", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "getName"),
        ("java/lang/Thread#getId / threadId", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n in ("getId", "threadId")),
        ("java/lang/Thread#setPriority / getPriority", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n in ("setPriority", "getPriority")),
        ("java/lang/Thread#getState", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "getState"),
        ("java/lang/Thread#setContextClassLoader", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "setContextClassLoader"),
        ("java/lang/Thread#setUncaughtExceptionHandler", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "setUncaughtExceptionHandler"),
        ("java/lang/Thread#setDefaultUncaughtExceptionHandler", "m_exact", lambda o, n, sm: o == "java/lang/Thread" and n == "setDefaultUncaughtExceptionHandler"),
        ("java/lang/ThreadLocal (class ref)", "class", lambda c: c == "java/lang/ThreadLocal"),
        ("java/lang/InheritableThreadLocal (class ref)", "class", lambda c: c == "java/lang/InheritableThreadLocal"),
        ("java/util/concurrent/CompletableFuture#*Async", "m_exact", lambda o, n, sm: o == "java/util/concurrent/CompletableFuture" and "Async" in n),
        ("java/util/concurrent/Executors (class ref)", "class", lambda c: c == "java/util/concurrent/Executors"),
        ("java/util/concurrent/ThreadPoolExecutor (class ref)", "class", lambda c: c == "java/util/concurrent/ThreadPoolExecutor"),
        ("java/util/concurrent/ScheduledThreadPoolExecutor (class ref)", "class", lambda c: c == "java/util/concurrent/ScheduledThreadPoolExecutor"),
        ("java/util/concurrent/ForkJoinPool (class ref)", "class", lambda c: c == "java/util/concurrent/ForkJoinPool"),
        ("java/util/concurrent/locks/LockSupport (class ref)", "class", lambda c: c == "java/util/concurrent/locks/LockSupport"),
        ("java/lang/Runtime#addShutdownHook", "m_exact", lambda o, n, sm: o == "java/lang/Runtime" and n == "addShutdownHook"),
        ("java/util/Timer (class ref)", "class", lambda c: c == "java/util/Timer"),
        ("java/lang/ref/Cleaner (class ref)", "class", lambda c: c == "java/lang/ref/Cleaner"),
    ]

    counts_200 = {label: set() for label, _, _ in ROWS}
    counts_198 = {label: set() for label, _, _ in ROWS}

    for mod in manifest["mods"]:
        slug = mod["slug"]
        jpath = jars_dir / mod["filename"]
        super_map = {}
        crefs = set()
        mrefs = set()
        with zipfile.ZipFile(jpath) as zf:
            scan_zip(zf, super_map, crefs, mrefs)
        for label, kind, pred in ROWS:
            hit = False
            if kind == "class":
                hit = any(pred(c) for c in crefs)
            else:
                hit = any(pred(o, n, super_map) for (o, n) in mrefs)
            if hit:
                counts_200[label].add(slug)
                if slug in settled:
                    counts_198[label].add(slug)

    print(f"{'Symbol':62s} | {'realpack/200':>12s} | {'settled/198':>11s}")
    print("-" * 92)
    for label, _, _ in ROWS:
        print(f"{label:62s} | {len(counts_200[label]):12d} | {len(counts_198[label]):11d}")


if __name__ == "__main__":
    main()
