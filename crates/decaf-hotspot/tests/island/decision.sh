#!/bin/bash
# A config plugin that changes its mind between two launches with nothing in the launch key
# changing (tests/island/README.md). Real launches of the Decaf binary, one tiny mod.
#
#   tests/island/decision.sh <work dir>
#
# For an island class (Shapes, a listed Mixin the plugin starts to apply) and for a slice (Block, a
# Mixin the plugin starts to add): a cold start before the change builds the island and answers; a
# warm start before it uses the stored one; a start after it must close the island, count the
# mod's calls and leave no stored file.
#
# HOST_DECISIONS=1 expects all of that. It needs the plugins' real decisions in the host (M1). Without
# them an island with a Mixin that a plugin decides is not stored at all (Selections.decidedByPlugin),
# so the first case's warm start builds again; and the host does not know that the Mixin applies,
# so its own model still answers after the change, uncounted, with an island or without. The
# default run expects the first and names the second. Drop both, and the switch, with that rule.
#
# Needs a linked decaf-hotspot (DECAF_ISLAND_BIN), its runtime jar (DECAF_ISLAND_RT) and shims with
# facts.txt (DECAF_ISLAND_SHIMS), the player's game jar, and what run.sh needs. Skips (exit 0)
# without the binary or the game jar. Runs without a network.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=${1:?usage: decision.sh <work dir>}
. "$here/workdir.sh"
outside_git "$work" || exit 2
JDK=${DECAF_ISLAND_JDK:-$HOME/coding/hj-scratch/jdk25/jdk-25.0.5+8/bin}
GAME=${DECAF_ISLAND_GAME_JAR:-$HOME/.cache/server-26.3.jar}
LIBDIR=${DECAF_ISLAND_LIBS:-$HOME/scratch-realpack/lib}
LAUNCH=${DECAF_ISLAND_LAUNCH:-$HOME/scratch-realpack/launch}
GAMELIBS=${DECAF_ISLAND_GAMELIBS:-$HOME/scratch-realpack/run/srv-common/libraries}
BIN=${DECAF_ISLAND_BIN:-} RT=${DECAF_ISLAND_RT:-} SHIMS=${DECAF_ISLAND_SHIMS:-}
if [ ! -f "$GAME" ] || [ ! -x "$BIN" ] || [ ! -f "$RT" ] || [ ! -f "$SHIMS/facts.txt" ]; then
  echo "decision check skipped: needs the game jar and DECAF_ISLAND_BIN, DECAF_ISLAND_RT, DECAF_ISLAND_SHIMS"
  exit 0
fi
mkdir -p "$work"; work=$(cd "$work" && pwd); dir=$work/decision; rm -rf "$dir"; mkdir -p "$dir/jtmp" "$dir/gamejar"
trap 'rm -rf "$dir/gamejar" "$dir"/*/cache "$dir/jtmp"' EXIT   # game code: the inner jar, stored islands
inner=$GAME
if unzip -l "$GAME" META-INF/versions.list >/dev/null 2>&1; then
  inner=$dir/gamejar/server.jar; unzip -p "$GAME" META-INF/versions/26.3/server-26.3.jar > "$inner"
fi
CP=$RT:$SHIMS/shims.jar:$(LC_ALL=C; ls "$LAUNCH"/libs/*.jar | paste -sd:)
RESOLVER=$LIBDIR/fabric-loader-0.20.1.jar:$(ls "$LIBDIR"/asm-*9.10.1.jar | paste -sd:)

# The mod, built to change its mind SECONDS from now.
build() { # name, listed Mixins (JSON), added Mixin, seconds
  local src=$dir/$1/src out=$dir/$1/classes
  mkdir -p "$out"; cp -r "$here/decision" "$src"
  DEADLINE=$(( $(date +%s%3N) + $4 * 1000 ))
  sed -i "s/@DEADLINE@/$DEADLINE/g; s/@ADDED@/$3/g" "$src/decisionmod/Plugin.java"
  sed -i "s/LISTED/$2/" "$src/decision.mixins.json"
  "$JDK/javac" --release 25 -nowarn -proc:none -cp "$inner:$(ls "$LIBDIR"/*.jar | paste -sd:):$(find "$GAMELIBS" -name '*.jar' | paste -sd:)" \
    -d "$out" $(find "$src" -name '*.java') || return 1
  cp "$src"/*.json "$out"; "$JDK/jar" -cf "$dir/$1/decision.jar" -C "$out" .
}
start() { # name, label; prints: status cached|built, the mod's line, counted calls, stored files
  local report=$dir/$1/$2.json log=$dir/$1/$2.out
  timeout 300 env -i PATH="$JDK:/usr/bin:/bin" HOME="$dir" JAVA_HOME="$(dirname "$JDK")" LD_LIBRARY_PATH="$(dirname "$JDK")/lib/server" \
    TMPDIR="$dir/jtmp" DECAF_JVM_PROFILE=lowmem DECAF_CACHE_DIR="$dir/$1/cache" DECAF_FABRIC_RESOLVER_CP="$RESOLVER" \
    ${DECAF_NIGHTCONFIG_JAR:+DECAF_NIGHTCONFIG_JAR="$DECAF_NIGHTCONFIG_JAR"} \
    unshare -rn "$BIN" run --kind fabric --cp "$CP" --facts "$SHIMS/facts.txt" --report-file "$report" \
    --fabric-game-jar "$GAME" "$dir/$1/decision.jar" > "$log" 2>&1 < /dev/null
  python3 - "$report" <<'P'
import json, re, sys
try:
    a = json.load(open(sys.argv[1]))
except OSError as e:
    print('no report'); sys.exit()
isl = a.get('island') or {}
said = re.findall(r'DECISION max=\S+ empty=\w+', json.dumps(a.get('failed')))
print(isl.get('status'), 'cached' if isl.get('cached') else 'built', said[0] if said else 'no-line', 'counted=%d' % a.get('unknown_host_call_count', -1), end=' ')
P
  echo "files=$(find "$dir/$1/cache" -path '*/classes/*.bin' | wc -l)"
}
fail=0
for case in 'island "ShapesMixin" -' 'slice - BlockMixin'; do
  read -r name listed added <<<"$case"
  [ "$listed" = - ] && listed=; [ "$added" = - ] && added=
  build "$name" "$listed" "$added" "${DECISION_SECONDS:-60}" || { echo "FAIL $name: the mod does not compile"; fail=1; continue; }
  cold=$(start "$name" cold); warm=$(start "$name" warm)
  [ "$(date +%s%3N)" -lt "$DEADLINE" ] || { echo "FAIL $name: the change came too early (raise DECISION_SECONDS)"; fail=1; continue; }
  while [ "$(date +%s%3N)" -lt "$DEADLINE" ]; do sleep 1; done
  changed=$(start "$name" changed)
  answer='DECISION max=0.5 empty=false counted=0'
  want="OPEN built $answer files=1" again="OPEN cached $answer files=1" why='Mixin selected otherwise than when the stored island was built'
  if [ "$name" = island ] && [ -z "${HOST_DECISIONS:-}" ]; then
    want="OPEN built $answer files=0" again=$want why="the weaver applied Mixin decisionmod.mixin.ShapesMixin"
  fi
  if [ "$cold" = "$want" ] && [ "$warm" = "$again" ] \
      && [[ "$changed" =~ ^CLOSED\ built\ .*counted=${HOST_DECISIONS:+[1-9]}[0-9]*\ files=0$ ]] \
      && grep -q "$why" "$dir/$name/changed.json"; then
    echo "ok $name: cold [$cold] warm [$warm] after the change [$changed]"
    if [ -z "${HOST_DECISIONS:-}" ] && [[ "$changed" == *"counted=0 "* ]]; then
      echo "KNOWN $name: the host answers after the change without knowing the Mixin applies (needs M1's decisions)"
    fi
  else
    printf 'FAIL %s: %s\n' "$name" "cold [$cold]" "$name" "warm [$warm]" "$name" "after the change [$changed]"; fail=1
  fi
  echo "services hits $name: $(cat "$dir/$name"/*.out | grep -ci services)"
done
exit $fail
