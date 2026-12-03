# All measurements for docs/spikes/decaf-on-hotspot.md, on agentbox standard-4.
# Every line of scratch/results/measure/all.jsonl is one process: {"label", "config", "run", ...report}.
. crates/decaf-hotspot-spike/scripts/build.sh
curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-spike/corpus.tgz" | tar xz -C scratch
R=scratch/results/measure; rm -rf $R; mkdir -p $R/gc $R/aot
ALL=$R/all.jsonl
FF=$SPIKE/facts/fabric.txt; NF=$SPIKE/facts/neoforge.txt
TUNED="-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m"
declare -A CONF=(
  [default]=""
  [noCDS]="-Xshare:off"
  [tuned]="$TUNED"
  [tuned_xss]="$TUNED -Xss512k"
  [tuned_codecache]="$TUNED -XX:ReservedCodeCacheSize=32m"
  [tuned_metaspace]="$TUNED -XX:MaxMetaspaceSize=128m"
  [tuned_c1]="$TUNED -XX:TieredStopAtLevel=1"
  [tuned_all]="$TUNED -Xss512k -XX:ReservedCodeCacheSize=32m -XX:MaxMetaspaceSize=128m -XX:TieredStopAtLevel=1"
)
ORDER="default noCDS tuned tuned_xss tuned_codecache tuned_metaspace tuned_c1 tuned_all"
emit() { # label config run file
  python3 - "$@" <<'PY'
import json, sys
label, config, run, path = sys.argv[1:5]
try: d = json.load(open(path))
except Exception as e: d = {"status": "unparsable", "error": str(e), "raw": open(path).read()[-500:]}
d.update(label=label, config=config, run=int(run)); print(json.dumps(d))
PY
}
jar_args() { case $1 in
  runes) echo "--facts $FF --cp $CP_FABRIC --kind main scratch/jars/runes-fabric-1.3.2+26.3.jar";;
  collective) echo "--facts $FF --cp $CP_FABRIC --kind main scratch/jars/collective-26.3.0-8.88.jar";;
  naturescompass) echo "--facts $NF --cp $CP_NEOFORGE --kind neoforge scratch/jars/NaturesCompass-26.3-3.3.1-neoforge.jar";;
  carryon) echo "--facts $NF --cp $CP_NEOFORGE --kind neoforge scratch/jars/carryon-neoforge-26.3-2.12.1.jar";;
esac; }

echo "== bare JVM"
for c in $ORDER; do for i in 1 2 3; do
  DECAF_JVM_OPTS="${CONF[$c]}" $BIN bare --cp $CP_FABRIC > $R/t.json 2>/dev/null; emit bare $c $i $R/t.json >> $ALL
done; done

echo "== per jar"
for c in $ORDER; do for j in runes collective naturescompass carryon; do for i in 1 2 3; do
  DECAF_JVM_OPTS="${CONF[$c]}" $BIN run $(jar_args $j) > $R/t.json 2>$R/$j.$c.err; emit $j $c $i $R/t.json >> $ALL
done; done; done

echo "== AOT cache (two-step: record, create with the launcher, then use)"
for j in runes collective naturescompass; do
  side=$([ $j = naturescompass ] && echo neoforge || echo fabric); CPV=$([ $side = neoforge ] && echo $CP_NEOFORGE || echo $CP_FABRIC)
  DECAF_JAVA_EXIT=1 DECAF_JVM_OPTS="$TUNED -XX:AOTMode=record -XX:AOTConfiguration=$R/aot/$j.conf" $BIN run $(jar_args $j) > $R/aot/$j.record.json 2>$R/aot/$j.record.err
  java $TUNED -XX:AOTMode=create -XX:AOTConfiguration=$R/aot/$j.conf -XX:AOTCache=$R/aot/$j.aot -cp $CPV > $R/aot/$j.create.log 2>&1
  ls -la $R/aot/$j.aot 2>&1 | tail -1
  for i in 1 2 3; do
    DECAF_JVM_OPTS="$TUNED -XX:AOTCache=$R/aot/$j.aot" $BIN run $(jar_args $j) > $R/t.json 2>$R/aot/$j.use.err; emit $j tuned_aot $i $R/t.json >> $ALL
  done
done

echo "== many mods: N loaders, every class of the jar loaded + linked"
CORPUS=$(ls scratch/corpus/*.jar)
# Shims for the corpus facts are a different jar: rebuild them for that run set.
java -cp $OUT/classes:$LIBS decaf.rt.ShimGen scratch/corpus/corpus-fabric.txt $OUT/shims-corpus >/dev/null
(cd $OUT/shims-corpus && jar cf ../shims-corpus.jar .)
CP_CORPUS=$OUT/classes:$OUT/shims-corpus.jar:$LIBS
for c in default tuned tuned_c1; do for n in 0 10 50 200; do for i in 1 2 3; do
  DECAF_JVM_OPTS="${CONF[$c]}" $BIN copies --facts scratch/corpus/corpus-fabric.txt --cp $CP_CORPUS --n $n $CORPUS > $R/t.json 2>/dev/null
  emit x $c $i $R/t.json | python3 -c "import json,sys; d=json.loads(sys.stdin.read()); d['label']='copies_n%d'%d.get('n',-1); print(json.dumps(d))" >> $ALL
done; done; done

echo "== tick listener + crossings"
for c in default tuned tuned_c1; do for i in 1 2 3; do
  DECAF_JVM_OPTS="${CONF[$c]}" $BIN run $(jar_args collective) --bench-listener 'lambda$onInitialize$4' --crossings > $R/t.json 2>$R/tick.$c.err; emit tick $c $i $R/t.json >> $ALL
done; done

echo "== the same with StdHost's doors only (no runtime-side models)"
for i in 1 2 3; do
  DECAF_HOST_ONLY=1 DECAF_JVM_OPTS="$TUNED" $BIN run $(jar_args collective) --bench-listener 'lambda$onInitialize$4' > $R/t.json 2>/dev/null; emit tick_hostonly tuned $i $R/t.json >> $ALL
done
for j in runes collective naturescompass carryon; do
  DECAF_HOST_ONLY=1 DECAF_JVM_OPTS="$TUNED" $BIN run $(jar_args $j) > $R/t.json 2>/dev/null; emit $j tuned_hostonly 1 $R/t.json >> $ALL
done

echo "== GC pauses on a tick loop (synthetic: 20 listener calls + 2 MiB garbage per tick, 1/64 kept in a 200k ring)"
for g in serial g1 zgc; do
  case $g in serial) GO="-XX:+UseSerialGC";; g1) GO="-XX:+UseG1GC";; zgc) GO="-XX:+UseZGC";; esac
  for i in 1 2 3; do
    DECAF_JVM_OPTS="$GO -XX:+UseCompactObjectHeaders -Xmx512m -Xlog:gc*,safepoint:file=$R/gc/$g.$i.log:uptime,level,tags" \
      $BIN run $(jar_args collective) --bench-listener 'lambda$onInitialize$4' --tick-loop 3000,20,2048,64,200000 > $R/t.json 2>/dev/null
    emit gc $g $i $R/t.json >> $ALL
  done
done
wc -l $ALL
