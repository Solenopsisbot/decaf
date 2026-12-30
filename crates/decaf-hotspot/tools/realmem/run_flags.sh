#!/bin/bash
# Screen individual JVM flags (1 run each, on top of baseline) for real-opt-mem.
# Runs sequentially via go.sh (respecting locks, disk >= 4 GB, mem >= 4.5 GB).
set -euo pipefail
D=$(dirname "$(realpath "$0")")
GO="$D/go.sh"

# Baseline flags (for NOBASE overrides):
# -XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m
# -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps
# -Xss512k -XX:ReservedCodeCacheSize=48m -XX:TieredStopAtLevel=1 -Xss2m

# 1. Measure +UseCompactObjectHeaders value by turning it OFF
"$GO" f-nocoh g none -XX:-UseCompactObjectHeaders

# 2. SerialGC + StringDeduplication
"$GO" f-strdedup g none -XX:+UseStringDeduplication

# 3. Tighter heap free ratios (1/5 vs 5/20)
"$GO" f-ratio15 g none -XX:MinHeapFreeRatio=1 -XX:MaxHeapFreeRatio=5

# 4. Smaller ReservedCodeCacheSize (24m vs 48m)
"$GO" f-code24 g none -XX:ReservedCodeCacheSize=24m

# 5. Native heap trim + MALLOC_ARENA_MAX=2
MALLOC_ARENA_MAX=2 "$GO" f-trim-arena gt none -XX:TrimNativeHeapInterval=1

# 6. Thread stack size: -Xss512k (declared-launch) and -Xss256k (declared-launch)
"$GO" f-xss512 g none -Xss512k
"$GO" f-xss256 g none -Xss256k

# 7. GC alternatives (declared-launch): ParallelGC, G1GC, G1GC+StringDedup
NOBASE=1 "$GO" f-par g none -XX:+UseParallelGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps -XX:ReservedCodeCacheSize=48m -XX:TieredStopAtLevel=1 -Xss2m
NOBASE=1 "$GO" f-g1 g none -XX:+UseG1GC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps -XX:ReservedCodeCacheSize=48m -XX:TieredStopAtLevel=1 -Xss2m
NOBASE=1 "$GO" f-g1-dedup g none -XX:+UseG1GC -XX:+UseStringDeduplication -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps -XX:ReservedCodeCacheSize=48m -XX:TieredStopAtLevel=1 -Xss2m

# 8. Tiered compilation: full C2 vs C1-only (TieredStopAtLevel=1)
NOBASE=1 "$GO" f-c2 g none -XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps -XX:ReservedCodeCacheSize=48m -Xss2m

# 9. String/Symbol table sizes + Log4j threadlocals/direct encoders off
"$GO" f-tables-log4j g none -XX:+UnlockExperimentalVMOptions -XX:StringTableSize=16384 -XX:SymbolTableSize=16384 -Dlog4j2.enableThreadlocals=false -Dlog4j2.enableDirectEncoders=false

python3 "$D/summarize.py" base1 f-nocoh f-strdedup f-ratio15 f-code24 f-trim-arena f-xss512 f-xss256 f-par f-g1 f-g1-dedup f-c2 f-tables-log4j
