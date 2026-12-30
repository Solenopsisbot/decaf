#!/bin/bash
# Build realstart-boot.jar and realstart-agent.jar using JDK 25 (no game or mod jars needed).
set -euo pipefail
DIR=$(dirname "$(realpath "$0")")
OUT=${1:-"$DIR/build"}
JDK=${DECAF_JAVA_HOME:-${JAVA_HOME:-/home/solenopsisbot/jdks/jdk-25}}
JAVAC="$JDK/bin/javac"
JAR="$JDK/bin/jar"

rm -rf "${OUT:?}/classes"
mkdir -p "$OUT/classes"
"$JAVAC" --release 25 -Xlint:unchecked -Werror -d "$OUT/classes" \
  "$DIR/src/decaf/realstart/EnvKey.java" \
  "$DIR/src/decaf/realstart/WovenCacheStore.java" \
  "$DIR/src/decaf/realstart/PluginInspector.java" \
  "$DIR/src/decaf/realstart/JarUrlIndex.java" \
  "$DIR/src/decaf/realstart/RealStartRuntime.java" \
  "$DIR/src/decaf/realstart/RealStartAgent.java" \
  "$DIR/src/decaf/realstart/RealStartTests.java"

(cd "$OUT/classes" && "$JAR" cf ../realstart-boot.jar \
  decaf/realstart/EnvKey*.class \
  decaf/realstart/WovenCacheStore*.class \
  decaf/realstart/PluginInspector*.class \
  decaf/realstart/JarUrlIndex*.class \
  decaf/realstart/RealStartRuntime*.class)

printf 'Premain-Class: decaf.realstart.RealStartAgent\nCan-Redefine-Classes: true\nCan-Retransform-Classes: true\n' > "$OUT/MANIFEST.MF"
(cd "$OUT/classes" && "$JAR" cfm ../realstart-agent.jar ../MANIFEST.MF \
  decaf/realstart/RealStartAgent*.class)

echo "Built: $OUT/realstart-boot.jar and $OUT/realstart-agent.jar"
