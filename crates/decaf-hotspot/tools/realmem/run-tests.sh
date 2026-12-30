#!/bin/bash
set -euo pipefail
D=$(dirname "$(realpath "$0")")
J=/home/solenopsisbot/jdks/jdk-25/bin
OUT=${1:-/home/solenopsisbot/decaf-ssd/lane-real-opt-mem/agent-build}
bash "$D/build-agent.sh" "$OUT"
mkdir -p "$OUT/cls-tests"
"$J/javac" --release 25 -cp "$OUT/boot.jar:$OUT/agent.jar" -d "$OUT/cls-tests" "$D/tests/RealMemTests.java"
TMP=$(mktemp -d /dev/shm/realmem-test-XXXXXX)
trap 'rm -rf "${TMP:?}"' EXIT
"$J/java" "-javaagent:$OUT/agent.jar=$OUT/boot.jar,$TMP,zipfs" \
  -cp "$OUT/agent.jar:$OUT/cls-tests" realmem.tests.RealMemTests
