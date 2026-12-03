# First light: each prototype jar once on HotSpot, plus Rust unit tests.
. crates/decaf-hotspot-spike/scripts/build.sh
(cd $SPIKE && env -u RUST_MIN_STACK cargo test --release 2>&1 | grep -E 'test result|FAILED|panicked' | head)
R=scratch/results/smoke; mkdir -p $R
$BIN bare --cp $CP_FABRIC > $R/bare.json; cat $R/bare.json
$BIN run --facts $SPIKE/facts/fabric.txt --cp $CP_FABRIC --kind main scratch/jars/runes-fabric-1.3.2+26.3.jar > $R/runes.json 2> $R/runes.err; head -c 3000 $R/runes.json; echo; tail -5 $R/runes.err
$BIN run --facts $SPIKE/facts/fabric.txt --cp $CP_FABRIC --kind main --bench-listener 'lambda$onInitialize$4' --crossings scratch/jars/collective-26.3.0-8.88.jar > $R/collective.json 2> $R/collective.err; head -c 4000 $R/collective.json; echo; tail -5 $R/collective.err
$BIN run --facts $SPIKE/facts/neoforge.txt --cp $CP_NEOFORGE --kind neoforge scratch/jars/NaturesCompass-26.3-3.3.1-neoforge.jar > $R/naturescompass.json 2> $R/naturescompass.err; head -c 3000 $R/naturescompass.json; echo; tail -5 $R/naturescompass.err
# Parity without the runtime-side models (StdHost's doors only), and the second NeoForge jar.
DECAF_HOST_ONLY=1 $BIN run --facts $SPIKE/facts/fabric.txt --cp $CP_FABRIC --kind main scratch/jars/runes-fabric-1.3.2+26.3.jar > $R/runes-hostonly.json 2> $R/runes-hostonly.err
DECAF_HOST_ONLY=1 $BIN run --facts $SPIKE/facts/fabric.txt --cp $CP_FABRIC --kind main scratch/jars/collective-26.3.0-8.88.jar > $R/collective-hostonly.json 2> $R/collective-hostonly.err
DECAF_HOST_ONLY=1 $BIN run --facts $SPIKE/facts/neoforge.txt --cp $CP_NEOFORGE --kind neoforge scratch/jars/NaturesCompass-26.3-3.3.1-neoforge.jar > $R/naturescompass-hostonly.json 2> $R/naturescompass-hostonly.err
$BIN run --facts $SPIKE/facts/neoforge.txt --cp $CP_NEOFORGE --kind neoforge scratch/jars/carryon-neoforge-26.3-2.12.1.jar > $R/carryon.json 2> $R/carryon.err
