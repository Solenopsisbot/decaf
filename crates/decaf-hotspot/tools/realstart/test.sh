#!/bin/bash
# test.sh <folder of mod jars> <empty work folder>: the offline test of --fabric-real-startup (docs/hotspot/real-startup.md).
# It needs your own server.jar, so no CI runs it. Beside launch.sh's variables: RIG, the reference rig's agent.jar and
# boot.jar (they record what the real server did). Every launch is offline.
#  1. Refusals: no game jar, a missing one, another file, a client. None may start a JVM.
#  2. The mods, cold and warm, through the flag and twice as the real server: compare.py must find them equal.
#  3. A probe mod: what it sees of the launch must differ only where the document says so, and each way it ends the
#     launch early must be reported as a failure, with the files the real server also leaves.
set -uo pipefail
mods=$(realpath "${1:?mods folder}"); work=$(realpath "${2:?work folder}"); here=$(dirname "$(realpath "$0")")
: "${DRIVER:?}" "${RT:?}" "${SERVER_JAR:?}" "${LOADER_CP:?}" "${JAVA_HOME:?}" "${RIG:?}"
bad=0; check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; bad=1; fi; }
json() { python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "$1" "$2"; }

echo "== refusals"
mkdir -p "$work/refuse/mods"; cp "$here/launch.sh" "$work/refuse/other.jar"
refused() { # <what> <expected words> <arguments...>
  local what=$1 words=$2 said; shift 2
  said=$(cd "$work/refuse" && env -i LD_LIBRARY_PATH="$JAVA_HOME/lib/server" JAVA_HOME="$JAVA_HOME" PATH=/usr/bin unshare -rn \
    "$DRIVER" run --fabric-real-startup --cp "$RT:$LOADER_CP" "$@" 2>&1); local rc=$?
  check "$what" '(( rc != 0 )) && [[ $said == *"$words"* && $said != *"Loading Minecraft"* ]]'
  [[ $said == *"$words"* ]] || echo "     said: ${said:0:300}"
}
three=(--kind preLaunch,main,server)
refused "no game jar named" "requires --fabric-server-game-jar" "${three[@]}"
refused "a missing game jar" "none.jar" "${three[@]}" --fabric-server-game-jar none.jar
refused "another file as the game jar" "other.jar" "${three[@]}" --fabric-server-game-jar other.jar
refused "a client launch" "a client is not supported" --kind preLaunch,main,client --fabric-server-game-jar "$SERVER_JAR"
refused "the client options" "client" "${three[@]}" --fabric-production-client --fabric-server-game-jar "$SERVER_JAR"

keep() { mkdir -p "$2" && (cd "$1" && tar c --exclude=./mods --exclude=./libraries --exclude=./versions --exclude=./.fabric .) | tar x -C "$2"; }
folder() { # <name> <mod jars...>
  mkdir -p "$work/$1/run/mods"; local to=$work/$1/run/mods; shift; cp -l "$@" "$to/" 2>/dev/null || cp "$@" "$to/"
}
echo "== the mods, against the real server"
for name in decaf fabric1 fabric2; do
  folder "$name" "$mods"/*.jar
  for i in 1 2; do
    out=$work/$name/$i; mkdir -p "$out"
    export AGENT="-javaagent:$RIG/agent.jar=$RIG/boot.jar,$out/files.log,$work/$name/run,$out/entries.jsonl,$out/net.tsv,$out/registry.tsv"
    REGISTRY_KEYS=$out/registry.tsv "$here/launch.sh" "${name%[12]}" "$work/$name/run" "$out/launch" > /dev/null
    keep "$work/$name/run" "$out/game"
    (cd "$work/$name/run" && find .fabric libraries versions mods -type f -print0 | sort -z | xargs -0 sha256sum) > "$out/left-out.sha256"
    check "$name launch $i does not name a service" '! grep -v org_redlance_common-utils_services "$out/launch.out" | grep -qi services'
  done
  rm -rf "${work:?}/$name/run"
done
unset AGENT
warm=(--started "$work/decaf/1/game" --reference-started "$work/fabric1/1" --reference-started "$work/fabric2/1")
for i in 1 2; do
  started=(); (( i == 1 )) || started=("${warm[@]}")
  check "launch $i is equal" 'python3 -I "$here/compare.py" "$work/decaf/$i/launch.json" "$work/decaf/$i/game" --keys "$work/decaf/$i/registry.tsv" \
    --reference "$work/fabric1/$i" --reference "$work/fabric2/$i" --registry-reference "$work/fabric1/$((3 - i))" --registry-reference "$work/fabric2/$((3 - i))" "${started[@]}"'
done

echo "== the probe"
mkdir -p "$work/probe-build"
"$JAVA_HOME/bin/javac" --release 25 -cp "$LOADER_CP" -d "$work/probe-build" "$here/probe/Probe.java" &&
  cp "$here/probe/fabric.mod.json" "$work/probe-build/" && "$JAVA_HOME/bin/jar" cf "$work/probe.jar" -C "$work/probe-build" .
for mode in plain throw-prelaunch throw-main throw-server exit exit-zero halt worker-exit; do
  for kind in decaf fabric; do
    folder "probe-$mode/$kind" "$work/probe.jar"; run=$work/probe-$mode/$kind/run; echo "$mode" > "$run/probe-mode.txt"
    "$here/launch.sh" "$kind" "$run" "$work/probe-$mode/$kind/launch" > /dev/null; keep "$run" "$work/probe-$mode/$kind/game"; rm -rf "${run:?}"
  done
  d=$work/probe-$mode/decaf; f=$work/probe-$mode/fabric
  names() { (cd "$1/game" && find . -type f ! -name eula.txt ! -name server.properties ! -name probe-stack.txt | sort); }
  check "$mode leaves the files the real server leaves" 'diff <(names "$d") <(names "$f")'
  case $mode in
    plain)
      check "$mode stops" '[[ $(json "$d/launch.json" "d[\"verdict\"]") == real-startup-stopped ]] && grep -q rc=0 "$d/launch.rc"'
      # Paths of the two folders, a random file name and the four rows the document lists.
      strip() { sed -E "s#$1#RUN#g; s#jna[0-9]+#jna#" "$1/game/probe.txt" | grep -vE '^(argument exit|process command|class Gate)'; }
      check "a mod sees nothing else of Decaf" 'diff <(strip "$d") <(strip "$f")'
      check "the main thread stays below the game's main" 'grep -q "Gate.stop" "$d/game/probe-stack.txt" && grep -q "server.Main.main" "$d/game/probe-stack.txt"' ;;
    exit) want=7 ;;& exit-zero) want=0 ;;& halt) want=8 ;;& worker-exit) want=9 ;;& throw-prelaunch) want=1 ;;&
    exit|exit-zero|halt|worker-exit|throw-prelaunch)
      check "$mode is reported with its code $want" '[[ $(json "$d/launch.json" "d[\"verdict\"], d[\"ended\"][\"how\"], d[\"ended\"][\"exit_code\"]") == "('"'real-startup-failed', 'exited', $want"')" ]] && grep -q rc=1 "$d/launch.rc" && grep -q "rc=$want " "$f/launch.rc"' ;;
    *) check "$mode is reported and never reaches the stop" '[[ $(json "$d/launch.json" "d[\"verdict\"], d[\"ended\"][\"how\"], len(d[\"failed\"]), \"at_stop\" in d") == "('"'real-startup-failed', 'returned', 1, False"')" ]] && grep -q rc=1 "$d/launch.rc"' ;;
  esac
done
(( bad )) && echo "FAILED" || echo "passed"
exit $bad
