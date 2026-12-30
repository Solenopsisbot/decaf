#!/bin/bash
# Run offline unit tests for decaf.realstart (needs no game jar and no mod jars).
set -euo pipefail
DIR=$(dirname "$(realpath "$0")")
OUT=${1:-/dev/shm/real-opt-start/realstart-build}
JDK=${DECAF_JAVA_HOME:-${JAVA_HOME:-/home/solenopsisbot/jdks/jdk-25}}
bash "$DIR/build.sh" "$OUT"
unshare -rn "$JDK/bin/java" -cp "$OUT/classes" decaf.realstart.RealStartTests
