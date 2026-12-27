"""Attribute live bytes in a heaptrack v3 raw gzip to their innermost Decaf source line.

Use the exact unstripped executable for addr2line. The recorded ELF can be its
objcopy --strip-debug copy. This streams allocation events without expanding
millions of individual allocation backtraces.
"""
import argparse
from array import array
from collections import Counter
import gzip
from pathlib import Path
import subprocess


def read_trace(path):
    ip = array("Q", [0])
    parent = array("I", [0])
    outstanding = {}
    mappings = set()
    records = Counter()
    with gzip.open(path, "rb") as stream:
        for line in stream:
            kind = line[:1]
            records[kind] += 1
            if kind == b"+":
                _, size, stack, addr = line.split()
                outstanding[int(addr, 16)] = (int(size, 16), int(stack, 16))
            elif kind == b"-":
                outstanding.pop(int(line[2:], 16), None)
            elif kind == b"t":
                _, addr, caller = line.split()
                ip.append(int(addr, 16))
                parent.append(int(caller, 16))
            elif kind == b"m":
                row = line.split()
                if row[2] == b"x":
                    base = int(row[3], 16)
                    mapped_bytes = max(int(start, 16) + int(size, 16)
                                       for start, size in zip(row[4::2], row[5::2]))
                    mappings.add((base, base + mapped_bytes))
            elif kind == b"v" and line.split()[-1] != b"3":
                raise ValueError("expected heaptrack raw format v3")
    if len(mappings) != 1:
        raise ValueError(f"expected one executable mapping, got {mappings}")
    if records[b"+"] - records[b"-"] != len(outstanding):
        raise ValueError("allocation and free record counts do not match the live address map")
    live = Counter()
    for size, stack in outstanding.values():
        live[stack] += size
    print("trace records", {k.decode(): v for k, v in records.items()})
    print("live allocations", len(outstanding), "requested bytes", sum(live.values()))
    return ip, parent, mappings.pop(), live


def source_lines(executable, offsets):
    # An instruction may have several inlined callers. Select the first one in
    # the runtime's own source tree, keeping std-only frames for the parent walk.
    result = subprocess.run(
        ["addr2line", "-a", "-f", "-C", "-i", "-e", str(executable)],
        input="".join(f"{addr:x}\n" for addr in sorted(offsets)),
        text=True, capture_output=True, check=True,
    )
    labels = {}
    addr = None
    function = ""
    for line in result.stdout.splitlines():
        if line.startswith("0x"):
            addr = int(line, 16)
        elif "/horizon-native-java/src/" in line and addr not in labels:
            source = line.split("/horizon-native-java/src/", 1)[1].split(" (discriminator")[0]
            labels[addr] = (source, function)
        else:
            function = line
    return labels


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("raw", type=Path)
    p.add_argument("executable", type=Path)
    p.add_argument("--callers", metavar="SITE",
                   help="instead, group the live bytes whose innermost site starts with SITE "
                        "(e.g. jar_bytes.rs:110) by the chain of Decaf frames that called it")
    p.add_argument("--depth", type=int, default=6, help="caller frames per chain (--callers)")
    args = p.parse_args()
    ip, parent, (base, end), live = read_trace(args.raw)
    ancestors = set()
    for stack in live:
        while stack and stack not in ancestors:
            ancestors.add(stack)
            stack = parent[stack]
    # Heaptrack stores the return address. Symbolize the preceding instruction.
    offsets = {ip[s] - base - 1 for s in ancestors if base < ip[s] <= end}
    labels = source_lines(args.executable, offsets)
    if args.callers:
        chains = Counter()
        for stack, size in live.items():
            frames = []
            while stack and len(frames) <= args.depth:
                label = labels.get(ip[stack] - base - 1)
                if label and (not frames or frames[-1] != label):
                    frames.append(label)
                stack = parent[stack]
            if frames and frames[0][0].startswith(args.callers):
                chains[tuple(f"{source} {function[:60]}" for source, function in frames[1:])] += size
        for chain, size in chains.most_common(25):
            print(size)
            for frame in chain:
                print("    ", frame)
        return
    sites = Counter()
    for stack, size in live.items():
        while stack:
            label = labels.get(ip[stack] - base - 1)
            if label:
                break
            stack = parent[stack]
        else:
            label = ("other", "no Decaf source frame")
        sites[label] += size
    for (source, function), size in sites.most_common():
        print(f"{size}\t{source}\t{function}")


if __name__ == "__main__":
    main()
