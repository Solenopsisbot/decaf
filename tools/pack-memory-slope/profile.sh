#!/bin/bash
# Usage (inside agentbox /workspace): bash tools/pack-memory-slope/profile.sh LABEL MANIFEST
# Heaptrack's raw trace of one shared-host run, attributed to Decaf source
# lines by sites.py (live bytes at exit, i.e. at the final checkpoint).
set -u
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
unset RUST_MIN_STACK
LABEL=$1; MANIFEST=$2
cd /workspace
command -v heaptrack >/dev/null || { apt-get update -qq >/dev/null; apt-get install -y -qq heaptrack >/dev/null 2>&1; }
SERIES="" bash tools/pack-memory-slope/bench.sh "$LABEL-build" >/dev/null 2>&1
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --locked --release -p horizon-native-java --example pack-memory-slope 2>&1 | tail -1
bin=target/release/examples/pack-memory-slope
OUT=scratch/out/$LABEL; mkdir -p $OUT
objcopy --strip-debug "$bin" /root/pack-symbols
heaptrack --raw -o /root/trace /root/pack-symbols shared "/root/inputs/$MANIFEST.txt" > $OUT/run.tsv 2>$OUT/run.err
ls -la /root/trace*
python3 tools/pack-memory-slope/sites.py /root/trace.raw.gz "$bin" > $OUT/sites.txt 2>&1
head -40 $OUT/sites.txt
