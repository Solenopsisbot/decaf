# Build the spike in the sandbox: Java bridge classes, shim classes from the facts files,
# and the Rust harness (release). Sourced by the measurement payloads; sets $SPIKE, $BIN,
# $CP_FABRIC, $CP_NEOFORGE, and exports DECAF_FABRIC_CP (absolute) for the tests.
set -e
. crates/decaf-hotspot/scripts/fetch_inputs.sh
SPIKE=crates/decaf-hotspot
OUT=scratch/build; rm -rf $OUT; mkdir -p $OUT/classes
LIBS=$(ls scratch/libs/*.jar | tr '\n' ':')
# H7: decaf.rt.mixin.impl compiles against the Mixin jars fetch_mixin.sh put in scratch/libs.
find "$SPIKE/java" -name '*.java' -not -path '*/fixtures/*' -print0 | xargs -0 javac --release 25 -cp "$LIBS" -d "$OUT/classes" "$SPIKE"/tools/shimgen/*.java
for side in fabric neoforge; do
  java -cp $OUT/classes:$LIBS decaf.rt.ShimGen $SPIKE/facts/$side.txt $OUT/shims-$side
  (cd $OUT/shims-$side && jar cf ../shims-$side.jar .)
done
du -sh $OUT/shims-*.jar
(cd $SPIKE && env -u RUST_MIN_STACK cargo build --release 2>&1 | grep -E '^(warning|error)|Finished|-->' | head -60)
BIN=$SPIKE/target/release/decaf-hotspot
export LD_LIBRARY_PATH=$JAVA_HOME/lib/server
CP_FABRIC=$OUT/classes:$OUT/shims-fabric.jar:$LIBS
CP_NEOFORGE=$OUT/classes:$OUT/shims-neoforge.jar:$LIBS
# Tests that launch the real Fabric shims (tests/lazy_parse_report.rs, tests/fabric_runes.rs) read
# DECAF_FABRIC_CP. cargo runs tests from the crate directory, so it holds absolute paths.
ROOT=$(pwd)
export DECAF_FABRIC_CP=$ROOT/$OUT/classes:$ROOT/$OUT/shims-fabric.jar:$(ls "$ROOT"/scratch/libs/*.jar | tr '\n' ':')
set +e
