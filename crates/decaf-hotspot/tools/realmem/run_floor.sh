#!/bin/bash
# Find the smallest -Xmx at which the 198-jar pack reaches post-freeze cleanly (238/238 outcomes,
# 29,847/29,847 registries), both cold and warm, with the best safe combined settings.
set -euo pipefail
D=$(dirname "$(realpath "$0")")
GO="$D/go.sh"
RBASE=/home/solenopsisbot/decaf-ssd/lane-real-opt-mem/runs
WARM_DIR=/home/solenopsisbot/decaf-ssd/lane-real-opt-mem/warm-seed

# Pass candidate -Xmx values as args, e.g.: run_floor.sh 448m 416m 384m 352m
CANDS=("$@")
(( ${#CANDS[@]} )) || CANDS=(448m 416m 384m 352m)

OPT_FLAGS=(-XX:+UseStringDeduplication -XX:MinHeapFreeRatio=1 -XX:MaxHeapFreeRatio=5 -XX:ReservedCodeCacheSize=24m -XX:TrimNativeHeapInterval=1 -XX:SoftRefLRUPolicyMSPerMB=0)

for mx in "${CANDS[@]}"; do
  echo "=== Testing floor -Xmx$mx (cold) ==="
  rc=0
  SAVE_CONFIG_TO="$WARM_DIR" MALLOC_ARENA_MAX=2 "$GO" "floor-${mx}-cold" gt "all+cardclean+dump-reg" "${OPT_FLAGS[@]}" "-Xmx${mx}" || rc=$?
  if (( rc != 0 )); then
    echo "floor-${mx}-cold FAILED rc=$rc"
    continue
  fi
  if ! python3 "$D/verify_parity.py" "floor-${mx}-cold"; then
    echo "floor-${mx}-cold PARITY FAILED"
    rm -f "$RBASE/floor-${mx}-cold/registry.tsv"
    continue
  fi
  rm -f "$RBASE/floor-${mx}-cold/registry.tsv"

  echo "=== Testing floor -Xmx$mx (warm) ==="
  rc=0
  WARM_FROM="$WARM_DIR" MALLOC_ARENA_MAX=2 "$GO" "floor-${mx}-warm" gt "all+cardclean+dump-reg" "${OPT_FLAGS[@]}" "-Xmx${mx}" || rc=$?
  if (( rc != 0 )); then
    echo "floor-${mx}-warm FAILED rc=$rc"
    continue
  fi
  python3 "$D/verify_parity.py" "floor-${mx}-warm" || echo "floor-${mx}-warm PARITY FAILED"
  rm -f "$RBASE/floor-${mx}-warm/registry.tsv"
done
rm -rf "${WARM_DIR:?}"
python3 "$D/summarize.py" --point=after-release $(for mx in "${CANDS[@]}"; do echo "floor-${mx}-cold floor-${mx}-warm"; done)
