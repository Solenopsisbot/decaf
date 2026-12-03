#!/usr/bin/env bash
# The classpath must be the exact ordered list of jars used by the embedded VM.
set -euo pipefail
if (( $# != 4 )); then
  echo "usage: $0 aot|cds lowmem|throughput 'RT.jar:SHIMS.jar[:LIB.jar...]' OUTPUT" >&2
  exit 2
fi
mode=$1 profile=$2 cp=$3 output=$4
case $profile in lowmem|throughput) ;; *) echo "unknown profile $profile" >&2; exit 2;; esac
case $mode in aot|cds) ;; *) echo "unknown archive type $mode" >&2; exit 2;; esac
IFS=: read -r -a jars <<< "$cp"
if (( ${#jars[@]} < 2 )) || [[ $cp = *: ]]; then echo 'expected rt and shim jars' >&2; exit 2; fi
for f in "${jars[@]}"; do test -f "$f" || { echo "classpath entry is not a jar file: $f" >&2; exit 2; }; done
mapfile -t flags < "$(dirname "$0")/$profile.opts"
read -r -d '' -a extra <<< "${DECAF_JVM_OPTS:-}" || true
java=("${DECAF_JAVA_HOME:-$JAVA_HOME}/bin/java" "${flags[@]}" "${extra[@]}" -cp "$cp")
train=(decaf.tools.CacheTrainer "${jars[0]}" "${jars[1]}")
work=$(mktemp -d "$(dirname "$output")/.decaf-archive.XXXXXXXX")
trap 'find "$work" -depth -delete' EXIT
if [[ $mode = aot ]]; then
  "${java[@]}" "-XX:AOTCacheOutput=$work/archive" "${train[@]}"
else
  "${java[@]}" -Xshare:off "-XX:DumpLoadedClassList=$work/classes" "${train[@]}"
  "${java[@]}" -Xshare:dump "-XX:SharedClassListFile=$work/classes" "-XX:SharedArchiveFile=$work/archive"
fi
test -s "$work/archive"
mv -fT -- "$work/archive" "$output"
