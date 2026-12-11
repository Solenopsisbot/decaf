#!/bin/bash
# Usage (inside agentbox /workspace): bash tools/pack-memory-slope/bench.sh LABEL [census]
# Builds release, measures the shared host on the byte-identical (bootable) and
# distinct-class-bytes (distinct) series at 10/50/200 slots, three fresh
# processes each, and optionally runs the CLI census over the 60 real jars
# (`--json` all stages, `--json --game-version 26.3 server`, `--mixin-plans`).
# SERIES overrides the measured series, e.g. SERIES="bootable" or SERIES="" .
set -u
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
unset RUST_MIN_STACK
LABEL=$1; CENSUS=${2:-}
cd /workspace
mkdir -p /root/corpus/corpus /root/corpus/oracle
for f in fabric neoforge oracle; do
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/pack-memory/$f.tar" -o /root/corpus/$f.tar
done
tar xf /root/corpus/fabric.tar -C /root/corpus/corpus; tar xf /root/corpus/neoforge.tar -C /root/corpus/corpus
tar xf /root/corpus/oracle.tar -C /root/corpus; mv /root/corpus/oracle/oracle/* /root/corpus/oracle/ 2>/dev/null
ls /root/corpus/corpus/fabric | wc -l; ls /root/corpus/corpus/neoforge | wc -l; ls /root/corpus/oracle/*.jar | wc -l
python3 tools/pack-memory-slope/prepare.py /root/corpus/corpus /root/corpus/oracle /root/inputs || exit 1
cargo build --locked --release -p horizon-native-java --example pack-memory-slope --bin horizon-native-java 2>&1 | tail -3
bin=target/release/examples/pack-memory-slope
OUT=scratch/out/$LABEL; rm -rf $OUT; mkdir -p $OUT
for point in $(for s in ${SERIES-bootable distinct}; do echo ${s}10 ${s}50 ${s}200; done); do
  for rep in 1 2 3; do
    "$bin" shared "/root/inputs/$point.txt" > $OUT/$point-$rep.tsv 2> $OUT/$point-$rep.err
  done
  grep -E '^(sample\t(loaded|done)|counts)' $OUT/$point-*.tsv
done
if [ -n "$CENSUS" ]; then
  cli=target/release/horizon-native-java
  mkdir -p $OUT/census
  for jar in /root/corpus/corpus/fabric/*.jar /root/corpus/corpus/neoforge/*.jar; do
    n=$(basename "$jar" .jar)
    timeout 300 $cli --json "$jar" > "$OUT/census/$n.all.json" 2>"$OUT/census/$n.all.err"; echo "exit $?" >> "$OUT/census/$n.all.err"
    timeout 300 $cli --json --game-version 26.3 "$jar" server > "$OUT/census/$n.server.json" 2>"$OUT/census/$n.server.err"; echo "exit $?" >> "$OUT/census/$n.server.err"
    timeout 300 $cli --mixin-plans "$jar" > "$OUT/census/$n.plans.json" 2>"$OUT/census/$n.plans.err"; echo "exit $?" >> "$OUT/census/$n.plans.err"
  done
  ls $OUT/census | wc -l
fi
