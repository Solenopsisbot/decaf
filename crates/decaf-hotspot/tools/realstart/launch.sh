#!/bin/bash
# launch.sh decaf|fabric <game folder> <output prefix>: one offline launch of the 26.3 dedicated server in a game folder
# that already has its mods folder, either through `decaf-hotspot run --fabric-real-startup` or as the real Fabric server
# with the same JVM options, environment, working directory and class path (docs/hotspot/real-startup.md).
#
# Needs: DRIVER and RT (Decaf's driver and runtime jar; decaf only), SERVER_JAR (your own server.jar), LOADER_CP (the pinned
# Fabric Loader, ASM and sponge-mixin jars, colon separated), JAVA_HOME. Optional: HEAP (default 512m), AGENT (a
# -javaagent argument, fabric only), REGISTRY_KEYS (a file for every registry key; decaf only), DATA (1 or owners: the data
# pack measurement; decaf only), PRIVATE (a folder for /tmp), CPUS, LIMIT (seconds).
# Writes <prefix>.out, <prefix>.rc and, for decaf, <prefix>.json. Never give it a network: it takes the launch into
# `unshare -rnm` itself.
set -euo pipefail
kind=${1:?decaf or fabric}; game=$(realpath "${2:?game folder}"); out=$(realpath -m "${3:?output prefix}")
: "${SERVER_JAR:?}" "${LOADER_CP:?}" "${JAVA_HOME:?}"
test -d "$game/mods"
here=$(dirname "$(realpath "$0")")
private=${PRIVATE:-$(mktemp -d "$out.tmp.XXXX")}; mkdir -p "$private" "$out.home"
env=(HOME="$out.home" LANG=C.UTF-8 JAVA_HOME="$JAVA_HOME" PATH="$JAVA_HOME/bin:/usr/bin:/bin" LD_LIBRARY_PATH="$JAVA_HOME/lib/server")
extra=("-Xmx${HEAP:-512m}" -Xss2m "-XX:ErrorFile=$out.hs_err.log" "-XX:ActiveProcessorCount=${CPUS:-2}")
case $kind in
  decaf)
    env+=(DECAF_JVM_PROFILE=lowmem DECAF_JVM_OPTS="${extra[*]}")
    [[ -z ${REGISTRY_KEYS:-} ]] || env+=(DECAF_REAL_REGISTRY_KEYS="$REGISTRY_KEYS")
    [[ -z ${DATA:-} ]] || env+=(DECAF_REAL_DATA_PACKS="$DATA")
    cmd=("${DRIVER:?}" run --kind preLaunch,main,server --fabric-real-startup --fabric-server-game-jar "$SERVER_JAR"
      --cp "${RT:?}:$LOADER_CP" --report-file "$out.json") ;;
  fabric)
    mapfile -t profile < "$here/../../scripts/runtime/lowmem.opts"
    cmd=("$JAVA_HOME/bin/java" -Djava.io.tmpdir=/tmp "${profile[@]}" "${extra[@]}" ${AGENT:+"$AGENT"}
      "-Dfabric.gameJarPath=$SERVER_JAR" -cp "$LOADER_CP" net.fabricmc.loader.impl.launch.knot.KnotServer) ;;
  *) exit 2 ;;
esac
cd "$game"; rc=0; begun=$(date +%s%N)
env -i "${env[@]}" unshare -rnm bash -c 'mount --bind "$1" /tmp; shift; cat /proc/net/dev; exec "$@"' launch "$private" \
  timeout -k 10 "${LIMIT:-1500}" "${cmd[@]}" > "$out.out" 2>&1 < /dev/null || rc=$?
echo "rc=$rc wall_ms=$(( ($(date +%s%N) - begun) / 1000000 ))" > "$out.rc"
rm -rf -- "${private:?}" "$out.home"
cat "$out.rc"
