#!/bin/bash
# Interleaved 3-run medians (best safe transparent combined at post-freeze + NMT + post-datapack-load).
set -euo pipefail
D=$(dirname "$(realpath "$0")")
GO="$D/go.sh"
RBASE=/home/solenopsisbot/decaf-ssd/lane-real-opt-mem/runs

# Winning transparent flags (zero mod-visible change):
OPT_FLAGS=(-XX:MinHeapFreeRatio=1 -XX:MaxHeapFreeRatio=5 -XX:ReservedCodeCacheSize=24m -XX:TrimNativeHeapInterval=1 -XX:SoftRefLRUPolicyMSPerMB=0)

# 1. Best safe combined at post-freeze (3 runs + NMT + 1 baseline control for 30/30 SHA-256 late-load diff)
MALLOC_ARENA_MAX=2 "$GO" opt-s0-1 gt "all+cardclean+late-check+dump-reg" "${OPT_FLAGS[@]}"
python3 "$D/verify_parity.py" opt-s0-1
rm -f "$RBASE/opt-s0-1/registry.tsv"

"$GO" base4-sha g "late-check"
python3 "$D/verify_parity.py" base4-sha
diff -u "$RBASE/base4-sha/late-digests.tsv" "$RBASE/opt-s0-1/late-digests.tsv" && echo "LATE_30_OF_30_SHA256_IDENTICAL=TRUE" || echo "LATE_SHA256_DIFFER"

MALLOC_ARENA_MAX=2 "$GO" opt-s0-2 gt "all+cardclean+late-check" "${OPT_FLAGS[@]}"
python3 "$D/verify_parity.py" opt-s0-2

MALLOC_ARENA_MAX=2 "$GO" opt-s0-3 gt "all+cardclean+late-check" "${OPT_FLAGS[@]}"
python3 "$D/verify_parity.py" opt-s0-3

MALLOC_ARENA_MAX=2 "$GO" opt-s0-nmt gt "all+cardclean" "${OPT_FLAGS[@]}" -XX:NativeMemoryTracking=summary

# 2. Best safe combined AFTER real data-pack load (WorldLoader.load, -Xmx768m, 3 runs + 1 StringDedup A/B)
MALLOC_ARENA_MAX=2 "$GO" dp-opt1 gt "dp-opt+late-check" "${OPT_FLAGS[@]}" -Xmx768m
python3 "$D/verify_parity.py" dp-opt1

MALLOC_ARENA_MAX=2 "$GO" dp-opt2 gt "dp-opt" "${OPT_FLAGS[@]}" -Xmx768m
python3 "$D/verify_parity.py" dp-opt2

MALLOC_ARENA_MAX=2 "$GO" dp-opt3 gt "dp-opt" "${OPT_FLAGS[@]}" -Xmx768m
python3 "$D/verify_parity.py" dp-opt3

MALLOC_ARENA_MAX=2 "$GO" dp-opt-dedup gt "dp-opt" "${OPT_FLAGS[@]}" -XX:+UseStringDeduplication -Xmx768m
python3 "$D/verify_parity.py" dp-opt-dedup

echo "=== BASELINE (3 runs) ==="
python3 "$D/summarize.py" base1 base2 base3
echo "=== OPT-S0 after-release (3 runs + nmt) ==="
python3 "$D/summarize.py" --point=after-release opt-s0-1 opt-s0-2 opt-s0-3 opt-s0-nmt
echo "=== OPT-S0 after-cardclean (3 runs + nmt) ==="
python3 "$D/summarize.py" --point=after-cardclean opt-s0-1 opt-s0-2 opt-s0-3 opt-s0-nmt
echo "=== DATAPACKS after-datapacks-raw ==="
python3 "$D/summarize.py" --point=after-datapacks-raw dp1 dp-opt1 dp-opt2 dp-opt3 dp-opt-dedup
echo "=== DATAPACKS after-datapacks-opt ==="
python3 "$D/summarize.py" --point=after-datapacks-opt dp1 dp-opt1 dp-opt2 dp-opt3 dp-opt-dedup
echo "=== DATAPACKS after-datapacks-cardclean ==="
python3 "$D/summarize.py" --point=after-datapacks-cardclean dp1 dp-opt1 dp-opt2 dp-opt3 dp-opt-dedup
