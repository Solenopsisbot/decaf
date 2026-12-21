#!/bin/bash
# The island check on the 198-jar pack with its negative controls (tests/island/README.md).
#
#   tests/island/controls.sh <work dir>
#
# Runs run.sh for the real launch's inputs and for each control, then:
#  - none: compare.py against the pinned real-Fabric outputs for the run's launch key
#    (p198/expected/<first 16 hex of the key>/), the per-class Mixin table, and the pinned edge
#    scan answer and closing reasons;
#  - none, I2: the oracle replayed through the routing door (RouteReplay) must be EXACT, and the
#    door must count a member that is no open entry and an array for an entry that keeps it;
#    a line may count only where the real game threw or for toString;
#  - every control: the island must be CLOSED for that control's own reason, a reason line the
#    real inputs do not give (I1's real 198 run was itself CLOSED, so "closed" alone proved
#    nothing; since I2 it is OPEN with no reason at all), its key must differ from the real
#    inputs' key, and every line of the routing replay must count (a CLOSED island answers nothing).
#  - the uncertain controls: PARTIAL, and still no wrong answer.
#  - launch: the launch's own steps and caches (LaunchHarness).
# Prints one line per check and exits 0 only when all pass. Skips (exit 0) without the game jar,
# as run.sh does.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=${1:?usage: controls.sh <work dir>}
. "$here/workdir.sh"
outside_git "$work" || exit 2
out=$(bash "$here/run.sh" "$work" none 2>&1)
if grep -q "island check skipped" <<<"$out"; then echo "$out"; exit 0; fi
fail=0
base=$work/run-none/island
key=$(grep -o 'key=[0-9a-f]*' <<<"$out" | head -1 | cut -d= -f2)
exp=$here/p198/expected/${key:0:16}
if [ -z "$key" ]; then
  echo "FAIL none: the harness did not finish"; echo "$out" | tail -20; exit 1
elif [ -d "$exp" ]; then
  python3 "$here/compare.py" "$base.txt" "$exp" "$base.applied" "$here/p198/applied-real.tsv" || fail=1
  # The edge scan's answer (both passes, with reasons and paths) is pinned with the outputs.
  if diff <(grep '^edge \|^handler-edge ' "$base.island") "$exp/edges.txt" > "$work/edges.diff"; then
    echo "EXACT: edge scan, $(grep -c . "$exp/edges.txt") lines as pinned"
  else
    echo "DIFFERS: edge scan (see $work/edges.diff)"; fail=1
  fi
  # So are the reasons the real inputs close the island for (a rule change shows here even when
  # the status, and so the key, stays the same).
  if diff <(grep '^reason ' "$base.island") "$exp/reasons.txt" > "$work/reasons.diff"; then
    echo "EXACT: closing reasons, $(grep -c . "$exp/reasons.txt") as pinned"
  else
    echo "DIFFERS: closing reasons (see $work/reasons.diff)"; fail=1
  fi
else
  echo "FAIL none: no pinned outputs for launch key $key (p198/expected/${key:0:16})"; fail=1
fi
if grep -q 'ROUTE-REPLAY EXACT' <<<"$out" && grep -q 'ROUTE-PROBE not-an-entry .* => COUNTED' <<<"$out"; then
  echo "EXACT: $(grep -o 'ROUTE-REPLAY EXACT: [^;]*' <<<"$out"); door probe counted"
  # Every call the real game answers, the varargs joins included, is answered (toString aside),
  # and an array goes to no entry that keeps it.
  if grep -qx 'ROUTE-UNANSWERED 0' "$base.route" && grep -q 'ROUTE-PROBE array-kept .* => COUNTED array operand of' "$base.route"; then
    echo "EXACT: the route answers every line the real game answers; array probe counted"
  else
    echo "FAIL none: [$(grep 'ROUTE-UNANSWERED\|array-kept' "$base.route" | cut -c1-200)]"; fail=1
  fi
else
  echo "FAIL none: routing replay [$(grep -o 'ROUTE-REPLAY [^;]*' <<<"$out")] probe [$(grep -o 'ROUTE-PROBE.*' <<<"$out")]"; fail=1
fi
# I2 round 3: the launch's own class of an island name (the parent shim) is no weave target and
# its loads do not count for the island copy's Mixins; another uncertain class's load still does.
probe=$(grep '^shim-probe ' "$base.island")
if [[ "$probe" =~ ^shim-probe\ kept\ 0\ of\ [1-9][0-9]*\ island-load\ 0\ other-load\ 1$ ]]; then
  echo "EXACT: $probe"
else
  echo "FAIL none: [$probe]"; fail=1
fi
# The launch weaves a mod class again after the island did: both weaves must be the same bytes.
if [[ "$(grep '^reweave ' "$base.island")" =~ ^reweave\ ([1-9][0-9]*)\ of\ ([0-9]+)\ same$ ]] && [ "${BASH_REMATCH[1]}" = "${BASH_REMATCH[2]}" ]; then
  echo "EXACT: ${BASH_REMATCH[0]}"
else
  echo "FAIL none: [$(grep '^reweave ' "$base.island")]"; fail=1
fi
# Every entry the declaration names is open under the launch's own class path.
if [ "$(grep -c '^entry open ' "$base.island")" = "$(grep -c '^entry ' "$base.island")" ] && grep -q '^entry open ' "$base.island"; then
  echo "EXACT: $(grep -c '^entry open ' "$base.island") of $(grep -c '^entry ' "$base.island") entries open"
else
  echo "FAIL none: $(grep -c '^entry open ' "$base.island") of $(grep -c '^entry ' "$base.island") entries open"; fail=1
fi
echo "none: $(grep -o 'status=[A-Z]*' <<<"$out") key ${key:0:16}, $(grep -c '^reason' "$base.island") reasons"

# I2 round 3: the entry cache on the real pack, through the launch's own files. A first run fills
# it and judges for itself; a second run takes the result from it and must decide the same (the
# island key covers status, entry count and open list) and answer the oracle the same; another
# launch key must judge again.
cache=$work/entry-cache; rm -rf "$cache"
entry_run() { # label, properties
  local o; o=$(ISLAND_PROPS="-Disland.entryCache=$cache $2" bash "$here/run.sh" "$work" none 2>&1)
  echo "$1 $(grep -o 'status=[A-Z]*' <<<"$o") $(grep -o 'key=[0-9a-f]*' <<<"$o" | head -1) route=$(grep -o 'ROUTE-REPLAY [A-Z-]*' <<<"$o" | cut -d' ' -f2) cached=[$(grep -o '^entries-from-cache .*' "$base.island")] files=$(ls "$cache" | wc -l)"
}
judged=$(grep -c '^entry ' "$base.island"); opened=$(grep -c '^entry open ' "$base.island")
fill=$(entry_run fill ""); hit=$(entry_run hit ""); miss=$(entry_run miss "-Disland.launchSalt=x")
if [ "$fill" = "fill status=OPEN key=$key route=EXACT cached=[] files=1" ] \
    && [ "$hit" = "hit status=OPEN key=$key route=EXACT cached=[entries-from-cache $judged open $opened] files=1" ] \
    && [[ "$miss" == "miss status=OPEN key="*" route=EXACT cached=[] files=2" ]] && [[ "$miss" != *"key=$key"* ]]; then
  echo "EXACT: entry cache: fill, hit ($judged entries, $opened open, same key) and miss on another launch key"
else
  printf 'FAIL entry cache: %s\n' "$fill" "$hit" "$miss"; fail=1
fi
# I2 round 5: the oracle and the door on the stored island, its classes written to the launch's own
# file and read back as a warm start does. Nothing may differ from the built island's run.
if [ -d "$exp" ]; then
  plain_route=$(sha256sum < "$base.route"); plain_hits=$(grep '^edge-hits ' "$base.island")
  sout=$(ISLAND_PROPS="-Disland.stored=$work/stored" bash "$here/run.sh" "$work" none 2>&1)
  if grep -q '^stored used' "$base.island" && [ "$(sha256sum < "$base.route")" = "$plain_route" ] \
      && [ "$(grep '^edge-hits ' "$base.island")" = "$plain_hits" ] && grep -q "key=$key" <<<"$sout" \
      && scmp=$(python3 "$here/compare.py" "$base.txt" "$exp" "$base.applied" "$here/p198/applied-real.tsv"); then
    echo "EXACT: the stored island answers as the built one: $(head -1 <<<"$scmp")"
  else
    echo "FAIL stored island: [$(grep '^stored ' "$base.island")] $(grep -o 'ROUTE-REPLAY [^;]*' <<<"$sout") ${scmp:-}"; fail=1
  fi
fi
# The per-entry rule judges all entries on one shared graph. Walking each entry by itself as well
# must give the same verdict and reach (EntryReach throws otherwise, which closes the island).
gout=$(ISLAND_PROPS="-Ddecaf.island.checkReach=true" bash "$here/run.sh" "$work" none 2>&1)
if grep -q "status=OPEN key=$key" <<<"$gout"; then
  echo "EXACT: every entry judged alone as on the shared graph"
else
  echo "FAIL shared graph: $(grep '^reason' "$base.island" | head -1 | cut -c1-300)"; fail=1
fi
# Optional (ISLAND_CHECK_FILTER=1): read every file the pack pass's raw filter skips as well. None may matter.
if [ -n "${ISLAND_CHECK_FILTER:-}" ]; then
  gout=$(ISLAND_PROPS="-Ddecaf.island.checkFilter=true" bash "$here/run.sh" "$work" none 2>&1)
  gsaid=$(grep '^pack filter ' "$base.island")
  if grep -q "status=OPEN key=$key" <<<"$gout" && [[ "$gsaid" =~ skipped\ [1-9][0-9]*,\ 0\ missed$ ]]; then
    echo "EXACT: $gsaid"
  else
    echo "FAIL pack filter: [$gsaid] $(grep '^reason' "$base.island" | head -1 | cut -c1-300)"; fail=1
  fi
fi

# The launch's own steps and caches (LaunchHarness; I2 round 5's review): a cold start stores the
# island and a warm one uses it, with the plain run's answers, though the two weavers run in
# different modes.
cache=$work/launch-cache; rm -rf "$cache"
plain_route=$(ISLAND_PROPS="" bash "$here/run.sh" "$work" none >/dev/null 2>&1; sha256sum < "$base.route")
summary=$work/run-launch/island.summary
launch() { # properties; prints: reported status, answers as the plain run's (same) or all counted, stored files
  local o route
  o=$(ISLAND_PROPS="$1" bash "$here/run.sh" "$work" launch 2>&1)
  route=$(grep -o 'ROUTE-REPLAY [A-Z-]*' <<<"$o" | cut -d' ' -f2)
  [ "$(sha256sum < "$work/run-launch/island.route")" = "$plain_route" ] && route=same
  echo "$(python3 -c 'import json,sys; s=json.load(open(sys.argv[1])); print(s["status"], "cached" if s.get("cached") else "built", s.get("stored_classes", 0) > 0)' "$summary") $route files=$(ls "$cache/classes" 2>/dev/null | wc -l)"
}
expect() { # what, wanted, got, a regular expression the summary's reasons must match
  if [ "$2" = "$3" ] && grep -qE "${4:-.}" "$summary"; then
    echo "ok launch $1: $3${4:+; $(grep -oE "$4" "$summary" | head -1)}" | cut -c1-260
  else
    echo "FAIL launch $1: [$3], want [$2${4:+ and $4}]: $(cut -c1-300 "$summary")"; fail=1
  fi
}
expect cold "OPEN built True same files=1" "$(launch "")"
expect warm "OPEN cached True same files=1" "$(launch "")"
cp -r "$cache/classes" "$work/launch-stored"
again() { rm -rf "$cache/classes"; cp -r "$work/launch-stored" "$cache/classes"; }
# A plugin decided otherwise under the same key (here, the host's answer; decision.sh has a real
# plugin): an island class, a slice, a guard field's class and a mod class the island reaches. The
# island closes for that launch, every call counts, and the file goes.
for c in 'net.minecraft.world.phys.shapes.Shapes' 'net.minecraft.world.level.block.Block' 'net.minecraft.util.Util' \
    'net.minecraft.SharedConstants' 'net.caffeinemc.mods.lithium.common.shapes.VoxelShapeSimpleCube'; do
  again
  expect "decides $c" "CLOSED built False ALL-COUNTED files=0" "$(launch "-Dlaunch.decides=$c=control.Mixin")" \
      "Mixin selected otherwise than when the stored island was built: now .host ${c//./\\.} [^]]*control\.Mixin"
done
expect "after a refusal" "OPEN built True same files=1" "$(launch "")"
# A jar replaced after it was hashed: the stored island is not used, and keeps its file.
expect "changed jar, warm" "CLOSED built False ALL-COUNTED files=1" "$(launch "-Dlaunch.touch=true")" 'a file of the launch changed after it was hashed'
# Cold: the island answers, and nothing is kept.
rm -rf "$cache"
expect "changed jar, cold" "OPEN built False same files=0" "$(launch "-Dlaunch.touch=true")"
[ -z "$(ls "$cache/outcomes" "$cache/entries" 2>/dev/null)" ] || { echo "FAIL launch changed jar, cold: an outcome or entry was kept"; fail=1; }
# An OutOfMemoryError while storing costs the file, not the launch or the island.
rm -rf "$cache"
expect "storing fails" "OPEN built False same files=0" "$(launch "-Dlaunch.storing=oom")"
# A class path directory no key covers: nothing is cached.
rm -rf "$cache"; mkdir -p "$work/foreign-classes"
expect "class path directory" "OPEN built False same files=0" "$(LAUNCH_EXTRA_CP=$work/foreign-classes launch "")"
[ -z "$(ls "$cache/outcomes" "$cache/entries" 2>/dev/null)" ] || { echo "FAIL launch class path directory: something was cached"; fail=1; }
rm -rf "$cache" "$work/launch-stored" "$work/foreign-classes"

# The controls compare their reasons with the plain run's report.
bash "$here/run.sh" "$work" none >/dev/null 2>&1

check() { # control, a regular expression its own reason must match
  local control=$1 want=$2 cout ckey
  cout=$(bash "$here/run.sh" "$work" "$control" 2>&1)
  ckey=$(grep -o 'key=[0-9a-f]*' <<<"$cout" | head -1 | cut -d= -f2)
  local own
  own=$(grep '^reason' "$work/run-$control/island.island" 2>/dev/null | grep -vxF -f <(grep '^reason' "$base.island") | grep -E "$want" | head -1)
  if grep -q 'status=CLOSED' <<<"$cout" && [ -n "$own" ] && [ -n "$ckey" ] && [ "$ckey" != "$key" ] \
      && grep -q 'ROUTE-REPLAY ALL-COUNTED' <<<"$cout"; then
    echo "ok $control: CLOSED, key ${ckey:0:16}, own reason: ${own#reason }" | cut -c1-260
  else
    echo "FAIL $control: $(grep -o 'status=[A-Z]*' <<<"$cout") key ${ckey:0:16} own reason [${own}] $(grep -o 'ROUTE-REPLAY [A-Z-]*' <<<"$cout")"; fail=1
  fi
}
check nomixin 'which the weaver did not apply'
check nolithium 'Decaf selects Mixin net\.caffeinemc\.mods\.lithium\.mixin\.shapes\.specialized_shapes\..* which the weaver did not apply'
check nocreativecore 'Decaf selects Mixin team\.creative\.creativecore\.mixin\.ShapesMixin .* which the weaver did not apply'
check notweaker 'class tweakers not the full declared set: unread .*roughlyenoughitems'
check badjar 'game jar SHA-256 [0-9a-f]+ is not the pinned'
check noconfig 'has plugin .* whose config inputs are not declared'
check brokenmixin 'selected Mixin net\.caffeinemc\.mods\.lithium\.mixin\.shapes\.precompute_shape_arrays\.CubePointRangeMixin was not applied'
check failedweave 'island class net\.minecraft\.world\.phys\.shapes\.CubePointRange did not weave: decaf\.rt\.Refused: Mixin transformation'
check badinject 'selected Mixin net\.caffeinemc\.mods\.lithium\.mixin\.shapes\.precompute_shape_arrays\.CubeVoxelShapeMixin was not applied'
check singleton 'must be the JVM.s one copy'
check edgeinit 'cannot initialize: its initializer reaches .*edge net\.minecraft\.core\.Direction\$Axis'
check noshims 'the island.s parent is no launch.s class path: it has no shim of'
check innerjar 'neither the launch.s class path nor the declared game jar has library classes the game names: .*com/mojang/authlib/properties/PropertyMap'
check pluginwrite 'mod class net\.caffeinemc\.mods\.lithium\.mixin\.IslandControlPlugin writes guard field net\.minecraft\.SharedConstants\.IS_RUNNING_IN_IDE'
check uncertainbox 'the host converts values into net\.minecraft\.world\.phys\.AABB, whose weave is uncertain'

check unsureall 'selection is uncertain for every island class'

# Classes with an uncertain weave leave the island PARTIAL: a call that runs one counts, every other
# answer is still the real one.
partial() { # control, what the replay must say, a regular expression one reason must match
  local control=$1 route=$2 want=$3 pout pkey
  pout=$(bash "$here/run.sh" "$work" "$control" 2>&1)
  pkey=$(grep -o 'key=[0-9a-f]*' <<<"$pout" | head -1 | cut -d= -f2)
  if grep -q 'status=PARTIAL' <<<"$pout" && [ -n "$pkey" ] && [ "$pkey" != "$key" ] && grep -q "ROUTE-REPLAY $route" <<<"$pout" \
      && grep '^reason' "$work/run-$control/island.island" | grep -qE "$want"; then
    echo "ok $control: PARTIAL, key ${pkey:0:16}, $(grep -o 'ROUTE-REPLAY [^;]*' <<<"$pout")"
  else
    echo "FAIL $control: $(grep -o 'status=[A-Z]*' <<<"$pout") key ${pkey:0:16} $(grep -o 'ROUTE-REPLAY [^;]*' <<<"$pout")"; fail=1
  fi
}
# No shape call runs these three (the 198's own uncertain island classes under M1's per-plugin rule).
partial uncertaingame "$(grep -o 'EXACT: [^;]*' <<<"$(grep -o 'ROUTE-REPLAY EXACT[^;]*' <<<"$out")")" 'the weave of net\.minecraft\.nbt\.CompoundTag is uncertain'
# Two of them again, by what M1 really reports: which Mixins they have is not known, and the weaver
# has fewer than the declared selection. That excludes the classes; it is no disagreement.
partial unsuregame "$(grep -o 'EXACT: [^;]*' <<<"$(grep -o 'ROUTE-REPLAY EXACT[^;]*' <<<"$out")")" 'the weave of net\.minecraft\.nbt\.CompoundTag is uncertain .a config plugin'
# Shapes' own initializer makes a VoxelShapeSimpleCube, so everything counts.
partial uncertainmod 'ALL-COUNTED: 0 identical' 'the weave of net\.caffeinemc\.mods\.lithium\.common\.shapes\.VoxelShapeSimpleCube is uncertain'
exit $fail
