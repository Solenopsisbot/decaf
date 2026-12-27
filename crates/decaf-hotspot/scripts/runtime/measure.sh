#!/usr/bin/env bash
# Run from the checkout root on standard-4. CORPUS contains the fabric/ and neoforge/ jars.
set -eo pipefail
: "${CORPUS:?set CORPUS to the directory of 40 Fabric and 20 NeoForge jars}"
. crates/decaf-hotspot/scripts/build.sh
# The spike's facts files (facts/*.txt) have no shim-release header: opt in to spike mode (realpack-r13).
export DECAF_SPIKE_FACTS=1
set -euo pipefail
test -x "$BIN"
rt="$SPIKE/scripts/runtime"
results=$(mktemp -d scratch/vm-results.XXXXXXXX)
"$rt/package-rt.sh" "$OUT/classes" "$results/rt.jar"
libs=(scratch/libs/*.jar)
# No trailing ':' (working directory); archives require file-backed classpath entries.
cp="$results/rt.jar:$OUT/shims-fabric.jar:$(IFS=:; echo "${libs[*]}")"
"$rt/link.py" "$results/image" "$CORPUS"/{fabric,neoforge}/*.jar \
    "$results/rt.jar" "$OUT"/shims-{fabric,neoforge}.jar "${libs[@]}"
export DECAF_JAVA_HOME="$results/image" LD_LIBRARY_PATH="$results/image/lib/server"
collective=(run --facts "$SPIKE/facts/fabric.txt" --cp "$cp" --kind main scratch/jars/collective-26.3.0-8.88.jar)
carryon=(run --facts "$SPIKE/facts/neoforge.txt" --cp "${cp/shims-fabric.jar/shims-neoforge.jar}" \
    --kind neoforge scratch/jars/carryon-neoforge-26.3-2.12.1.jar)
unshare -rn "$BIN" "${carryon[@]}" --report-file "$results/neoforge.json" >"$results/neoforge.json.stdout"
for profile in lowmem throughput; do
  export DECAF_JVM_PROFILE=$profile
  export DECAF_ARCHIVE_DIR="$results/cache"
  for mode in cds aot; do
    "$rt/archive.sh" "$mode" "$profile" "$cp" "$DECAF_ARCHIVE_DIR" >"$results/$profile.$mode.train" 2>&1 || {
      tail -30 "$results/$profile.$mode.train" >&2; exit 1;
    }
  done
  for i in 1 2 3; do
    for mode in default cds aot; do
      unset DECAF_ARCHIVE_MODE
      if [[ $mode != default ]]; then export DECAF_ARCHIVE_MODE=$mode; fi
      prefix="$results/$profile.$mode.$i"
      unshare -rn "$BIN" bare --cp "$cp" --report-file "$prefix.bare.json" >"$prefix.bare.json.stdout"
      unshare -rn "$BIN" "${collective[@]}" --report-file "$prefix.run.json" >"$prefix.run.json.stdout"
      if [[ $i = 1 && $mode != default ]]; then
        DECAF_JVM_OPTS="-Xlog:class+load=info,aot=info:file=$prefix.load" \
          unshare -rn "$BIN" "${collective[@]}" --report-file "$prefix.verify.json" >"$prefix.verify.json.stdout"
        if [[ $mode = aot ]]; then grep -q 'Using AOT-linked classes: true' "$prefix.load"; fi
        for cls in 'decaf\.rt\.Driver' 'net\.minecraft\.'; do
          grep -Eq "\\] $cls.* source: shared objects file" "$prefix.load" || {
            echo "$profile $mode: missing archived class matching $cls" >&2; exit 1;
          }
        done
      fi
    done
    unset DECAF_ARCHIVE_MODE
    prefix="$results/$profile.tick.$i"
    DECAF_JVM_OPTS="-Xlog:gc:file=$prefix.gc:timemillis,level,tags" \
      unshare -rn "$BIN" "${collective[@]}" --bench-listener 'lambda$onInitialize$4' \
      --tick-loop 3000,20,2048,64,200000 --report-file "$prefix.json" >"$prefix.json.stdout"
  done
done
python3 "$rt/summarize.py" "$results"
