#!/bin/bash
# launch.sh <run directory> <pack directory | file with jar names> <letters> [JVM options]
# Real Fabric with the swap's rig, offline, up to the game's own EULA check. Letters: see Rig. "-" starts no agent of ours.
# Environment: PACK (mod jars), LIBS (ASM and Mixin jars), LOADER (Fabric Loader jar), GAME (the user's server.jar),
# JAVA_HOME (JDK 25), OUT (built classes and the table cache), ORACLE (optional: the reference recorder, "agent.jar=boot.jar").
set -euo pipefail; umask 022
here=$(cd "$(dirname "$0")" && pwd); R=$1 mods=$2 letters=$3; shift 3; g=$R/game
: "${PACK:?}" "${LIBS:?}" "${LOADER:?}" "${GAME:?}" "${JAVA_HOME:?}" "${OUT:?}"
test ! -e "$R"; mkdir -p "$g/mods" "$g/config" "$R/home" "$R/tmp"
if [[ -d $mods ]]; then ln "$mods"/*.jar "$g/mods/"; else while read -r m; do ln "$PACK"/$m "$g/mods/"; done < "$mods"; fi
# The two files the reference launch starts with.
printf 'use_async_logging=false\n' > "$g/config/vmp.properties"
printf 'version = 3\n[vanillaWorldGenOptimizations.nativeAcceleration]\nenabled = false\n' > "$g/config/c2me.toml"
cp=$LOADER:$(ls "$LIBS"/asm*.jar "$LIBS"/sponge-mixin*.jar | paste -sd:)
agents=(); [[ ${ORACLE:-} ]] && agents+=("-javaagent:$ORACLE,$R/files.log,$g,$R/entries.jsonl,$R/net.tsv,$R/registry.tsv")
[[ $letters == - ]] || agents+=("-javaagent:$OUT/rig.jar=$R,$here/26.3.txt,$GAME,$OUT/table.txt,$letters")
cmd=("$JAVA_HOME/bin/java" -Djava.io.tmpdir=/tmp -XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m
 -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps -Xss512k -XX:ReservedCodeCacheSize=48m
 -XX:TieredStopAtLevel=1 -Xss2m "-XX:ErrorFile=$R/hs_err_pid%p.log" -XX:-CreateCoredumpOnCrash -XX:ActiveProcessorCount=2 "$@"
 "${agents[@]}" "-Dfabric.gameJarPath=$GAME" -cp "$cp" net.fabricmc.loader.impl.launch.knot.KnotServer)
printf '%q ' "${cmd[@]}" > "$R/cmd"; cat /proc/loadavg > "$R/load"; free -m >> "$R/load"
cd "$g"; r=0; s=$(date +%s%N)
env -i HOME="$R/home" LANG=C.UTF-8 JAVA_HOME="$JAVA_HOME" PATH="$JAVA_HOME/bin:/usr/bin:/bin" LD_LIBRARY_PATH="$JAVA_HOME/lib/server" \
 unshare -rnm bash -c 'mount --bind "$1" /tmp; shift; cat /proc/net/dev; exec timeout -k 10 1500 "$@"' x "$R/tmp" "${cmd[@]}" \
 > "$R/out" 2>&1 < /dev/null || r=$?
echo "rc=$r wall_ms=$(( ($(date +%s%N) - s) / 1000000 ))" | tee "$R/rc"; cat /proc/loadavg >> "$R/load"
cd "$R"
echo "services: $(grep -ic services out || true) lines, mod id only: $(grep -i services out | grep -vic 'common-utils_services' || true) others"
grep -qs eula=true game/eula.txt && { echo "eula=true: never"; exit 1; }
find game \( -path game/mods -o -path game/libraries -o -path game/versions -o -path game/.fabric \) -prune -o -type f -print0 | xargs -0 sha256sum | sort -k2 > tree.sha256
rm -rf "${R:?}"/{game,tmp,home}
