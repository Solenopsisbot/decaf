#!/usr/bin/env bash
# Prewarm through exactly the same key/validation path as normal embedded startup.
set -euo pipefail
if (( $# != 4 )); then echo "usage: $0 cds|aot PROFILE CLASSPATH CACHE_DIRECTORY" >&2; exit 2; fi
export DECAF_ARCHIVE_MODE=$1 DECAF_JVM_PROFILE=$2 DECAF_ARCHIVE_DIR=$4
exec "${DECAF_HOTSPOT_BIN:-crates/decaf-hotspot/target/release/decaf-hotspot}" bare --cp "$3"
