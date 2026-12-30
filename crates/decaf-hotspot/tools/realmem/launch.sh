#!/bin/bash
# launch.sh <name> <mode: n|g|gH|gh> <ops> [extra JVM options...]
# Real Fabric Loader 0.20.1 + dedicated server 26.3 over the 198 pack jars, offline (unshare -rnm).
set -euo pipefail
umask 022

D=$(dirname "$(realpath "$0")")
S=/home/solenopsisbot/decaf-ssd
L=$S/lane-real-opt-mem
AGENT_DIR=$L/agent-build

name=$1; mode=$2; ops=$3; shift 3
R="$L/runs/$name"
g="$R/game"
HPROF="none"
if [[ "$mode" == *h* ]] || [[ "$mode" == *D* ]]; then
  HPROF="/dev/shm/realmem-${name}-$$.hprof.gz"
fi

cleanup() {
  if [ "$HPROF" != "none" ] && [ -e "$HPROF" ]; then
    rm -f "$HPROF"
  fi
}
trap cleanup EXIT

# Disk rule: under 4 GB free, abort.
avail_mb=$(df -Pm / | awk 'END{print $4}')
if (( avail_mb < 4096 )); then
  echo "ABORT: only ${avail_mb} MiB free on / (< 4096 MiB limit)" >&2
  exit 99
fi

test ! -e "$R"
mkdir -p "$g/mods" "$g/config" "$R/home" "$R/tmp"

if [[ -n "${WARM_FROM:-}" ]] && [[ -d "$WARM_FROM" ]]; then
  cp -a "$WARM_FROM"/. "$g/"
fi

ln "$S"/inputs/game/pack/*.jar "$g/mods/"
[[ $(ls "$g/mods" | wc -l) == 198 ]]
printf 'use_async_logging=false\n' > "$g/config/vmp.properties"
printf 'version = 3\n[vanillaWorldGenOptimizations.nativeAcceleration]\nenabled = false\n' > "$g/config/c2me.toml"

B=$S/inputs/neon/libs
cp="$S/inputs/neon/loader/fabric-loader-0.20.1.jar:$(ls $B/asm*.jar $B/sponge-mixin*.jar | paste -sd:)"
J=/home/solenopsisbot/jdks/jdk-25

agent=()
if [[ -z "${NOAGENT:-}" ]]; then
  agent=("-javaagent:$AGENT_DIR/agent.jar=$AGENT_DIR/boot.jar,$R,$ops")
fi

# Baseline flags matching study-real-startup.md (lowmem.opts + -Xss2m as in lane-real-startup/launch).
# Set NOBASE=1 to override completely via extra JVM options.
base=(-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m
      -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=20 -XX:-ShrinkHeapInSteps
      -Xss512k -XX:ReservedCodeCacheSize=48m -XX:TieredStopAtLevel=1 -Xss2m)
[[ -n "${NOBASE:-}" ]] && base=()

extra_env=()
if [[ -n "${MALLOC_ARENA_MAX:-}" ]]; then
  extra_env+=("MALLOC_ARENA_MAX=$MALLOC_ARENA_MAX")
fi

cmd=("$J/bin/java" -Djava.io.tmpdir=/tmp "${base[@]}" "-XX:ErrorFile=$R/hs_err_pid%p.log"
     -XX:ActiveProcessorCount="${CPUS:-2}" "$@"
     "${agent[@]}"
     -Dfabric.gameJarPath=/home/solenopsisbot/sunrise/.local/minecraft/26.3/server.jar
     -cp "$cp" net.fabricmc.loader.impl.launch.knot.KnotServer)

printf '%q ' "${cmd[@]}" > "$R/cmd"
cat /proc/loadavg > "$R/load"
free -m >> "$R/load"

cd "$g"
r=0
s=$(date +%s%N)
env -i HOME="$R/home" LANG=C.UTF-8 JAVA_HOME="$J" PATH="$J/bin:/usr/bin:/bin" LD_LIBRARY_PATH="$J/lib/server" "${extra_env[@]}" \
  unshare -rnm bash -c '
    R=$1; D=$2; mode=$3; hprof=$4; shift 4
    mount --bind "$R/tmp" /tmp
    cat /proc/net/dev
    timeout -k 10 1500 "$@" &
    t=$!
    p=""
    for _ in $(seq 1 200); do
      p=$(pgrep -P "$t" 2>/dev/null || true)
      [ -n "$p" ] && break
      sleep 0.02
    done
    if [ -n "$p" ]; then
      "$D/sidecar.sh" "$R" "$p" "$mode" "$hprof" &
      sc=$!
      wait "$t"; rc=$?
      wait "$sc" 2>/dev/null || true
      exit $rc
    else
      wait "$t"
    fi
  ' x "$R" "$D" "$mode" "$HPROF" "${cmd[@]}" > "$R/out" 2>&1 < /dev/null || r=$?
wall_ms=$(( ($(date +%s%N) - s) / 1000000 ))
if (( r == 143 )) && [ -f "$R/eula.stopped" ]; then
  r=0
fi
echo "rc=$r wall_ms=$wall_ms" | tee "$R/rc"
cat /proc/loadavg >> "$R/load"

# Services check (mandatory)
svc_hits=$(grep -ic services "$R/out" || true)
echo "services_lines=$svc_hits" >> "$R/rc"
if (( svc_hits > 0 )); then
  grep -i services "$R/out" > "$R/services-hits.txt" || true
fi

# Analyze HPROF immediately after Java exits and delete from /dev/shm at once.
if [ "$HPROF" != "none" ] && [ -f "$HPROF" ]; then
  python3 "$D/hprof_attr.py" "$HPROF" > "$R/hprof-attr.txt" 2>&1 || true
  rm -f "$HPROF"
fi

if [[ -n "${SAVE_CONFIG_TO:-}" ]]; then
  rm -rf "${SAVE_CONFIG_TO:?}"
  mkdir -p "$SAVE_CONFIG_TO"
  rm -rf "${g:?}/mods" "${g:?}/libraries" "${g:?}/versions" "${g:?}/.fabric"
  cp -a "$g"/. "$SAVE_CONFIG_TO/"
fi

# Clean up game dir and large raw stdout (keep only tail/services check if needed) to preserve disk.
rm -rf "${g:?}" "${R:?}/tmp" "${R:?}/home"
if [[ -z "${KEEP_OUT:-}" ]]; then
  # Keep error lines / summary, drop huge normal log
  grep -Ei 'error|exception|outofmemory|services|warn|failed|crashed' "$R/out" | head -n 200 > "$R/out.filtered" || true
  rm -f "$R/out"
fi
exit "$r"
