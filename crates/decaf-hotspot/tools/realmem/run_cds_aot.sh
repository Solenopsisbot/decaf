#!/bin/bash
# Measure Dynamic CDS and JDK 25 AOT Cache on the full 198-jar pack with NOAGENT=1 (so sharing is NOT disabled).
# Archives are stored transiently in /dev/shm and deleted immediately on exit.
set -euo pipefail
D=$(dirname "$(realpath "$0")")
GO="$D/go.sh"
RBASE=/home/solenopsisbot/decaf-ssd/lane-real-opt-mem/runs
TMP=$(mktemp -d /dev/shm/realmem-cds-XXXXXX)
trap 'rm -rf "${TMP:?}"' EXIT

# 1. Control run (NOAGENT=1, default JDK CDS only)
NOAGENT=1 "$GO" na-base poll none -Xlog:class+load=info:file="$TMP/base-cls.log"
awk '/source: shared objects file/{s++} /\[class,load\]/{t++} END{printf "na-base: loaded=%d shared=%d\n", t, s}' "$TMP/base-cls.log" | tee "$RBASE/na-base/cds-counts.txt"
rm -f "$TMP/base-cls.log"

# 2. Dynamic CDS: dump -> use
NOAGENT=1 "$GO" na-cds-dump poll none "-XX:ArchiveClassesAtExit=$TMP/pack.jsa"
ls -lh "$TMP/pack.jsa" | tee "$RBASE/na-cds-dump/archive-size.txt"
NOAGENT=1 "$GO" na-cds-use poll none "-XX:SharedArchiveFile=$TMP/pack.jsa" "-Xlog:cds=info:file=$RBASE/na-cds-use/cds.log" "-Xlog:class+load=info:file=$TMP/cds-cls.log"
awk '/source: shared objects file/{s++; if(/net\.minecraft\./) mc++; if(/net\.fabricmc\./) fb++} /\[class,load\]/{t++} END{printf "na-cds-use: loaded=%d shared=%d shared_mc=%d shared_fabric=%d\n", t, s, mc, fb}' "$TMP/cds-cls.log" | tee "$RBASE/na-cds-use/cds-counts.txt"
rm -f "$TMP/pack.jsa" "$TMP/cds-cls.log"

# 3. JDK 25 AOT Cache: record+create -> use
NOAGENT=1 "$GO" na-aot-dump poll none "-XX:AOTCacheOutput=$TMP/pack.aot"
ls -lh "$TMP/pack.aot" | tee "$RBASE/na-aot-dump/archive-size.txt"
NOAGENT=1 "$GO" na-aot-use poll none "-XX:AOTCache=$TMP/pack.aot" "-Xlog:aot=info:file=$RBASE/na-aot-use/aot.log" "-Xlog:class+load=info:file=$TMP/aot-cls.log"
awk '/source: shared objects file/{s++; if(/net\.minecraft\./) mc++; if(/net\.fabricmc\./) fb++} /\[class,load\]/{t++} END{printf "na-aot-use: loaded=%d shared=%d shared_mc=%d shared_fabric=%d\n", t, s, mc, fb}' "$TMP/aot-cls.log" | tee "$RBASE/na-aot-use/cds-counts.txt"
rm -f "$TMP/pack.aot" "$TMP/aot-cls.log"

python3 "$D/summarize.py" --point=poll --smaps na-base na-cds-use na-aot-use
