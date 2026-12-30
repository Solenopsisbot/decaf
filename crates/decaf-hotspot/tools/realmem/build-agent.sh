#!/bin/bash
set -euo pipefail
D=$(dirname "$(realpath "$0")")
J=/home/solenopsisbot/jdks/jdk-25/bin
OUT=${1:-/home/solenopsisbot/decaf-ssd/lane-real-opt-mem/agent-build}
mkdir -p "$OUT/cls-boot" "$OUT/cls-agent"
"$J/javac" --release 25 -d "$OUT/cls-boot" "$D/agent/src/realmem/Hook.java"
"$J/javac" --release 25 -cp "$OUT/cls-boot" -d "$OUT/cls-agent" \
  "$D/agent/src/realmem/RealMemHelper.java" \
  "$D/agent/src/realmem/DataPackRunner.java" \
  "$D/agent/src/realmem/MemOps.java" \
  "$D/agent/src/realmem/RealMemAgent.java"
"$J/jar" cf "$OUT/boot.jar" -C "$OUT/cls-boot" .
printf 'Premain-Class: realmem.RealMemAgent\nCan-Redefine-Classes: true\nCan-Retransform-Classes: true\n' > "$OUT/MANIFEST.MF"
"$J/jar" cfm "$OUT/agent.jar" "$OUT/MANIFEST.MF" -C "$OUT/cls-agent" .
echo "Built $OUT/boot.jar and $OUT/agent.jar"
