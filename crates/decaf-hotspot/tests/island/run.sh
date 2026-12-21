#!/bin/bash
# The island on the 198-jar pack, Java only (tests/island/README.md).
#
#   tests/island/run.sh <work dir> [control]
#
# control: none (default), nomixin, nolithium, nocreativecore, notweaker, badjar, noconfig,
# brokenmixin, failedweave, badinject, singleton, edgeinit, noshims,
# innerjar (after a run with the bundler), pluginwrite, uncertaingame, uncertainmod, uncertainbox, unsuregame, unsureall
# (controls.sh says what each must show). launch: the launch's own steps and caches instead
# (LaunchHarness), kept in <work dir>/launch-cache.
#
# Needs the player's game jar (DECAF_ISLAND_GAME_JAR, default ~/.cache/server-26.3.jar: the
# vanilla bundler or its inner jar), the pack (DECAF_ISLAND_PACK, its jars directory), the Mixin
# and ASM jars plus fabric-loader-0.20.1.jar (DECAF_ISLAND_LIBS), the server's libraries to
# compile against (DECAF_ISLAND_GAMELIBS), the real launch's parent class path
# (DECAF_ISLAND_LAUNCH: shims.jar and libs/*.jar, pinned by p198/launch-parent.txt) and JDK 25.0.5 (DECAF_ISLAND_JDK). Without the game jar it says so and
# exits 0: the jar never leaves the player's machine, so runners without it skip this check.
# The JVM runs under `unshare -rn` with an empty environment, Decaf's lowmem flags and a tmpdir
# inside the work dir. Nothing here downloads anything or contacts any service.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
crate=$(cd "$here/../.." && pwd)
work=${1:?usage: run.sh <work dir> [control]}
control=${2:-none}
. "$here/workdir.sh"
outside_git "$work" || exit 2
JDK=${DECAF_ISLAND_JDK:-$HOME/coding/hj-scratch/jdk25/jdk-25.0.5+8/bin}
GAME=${DECAF_ISLAND_GAME_JAR:-$HOME/.cache/server-26.3.jar}
PACK=${DECAF_ISLAND_PACK:-$HOME/scratch-realpack/jars}
LIBDIR=${DECAF_ISLAND_LIBS:-$HOME/scratch-realpack/lib}
LAUNCH=${DECAF_ISLAND_LAUNCH:-$HOME/scratch-realpack/launch}
GAMELIBS=${DECAF_ISLAND_GAMELIBS:-$HOME/scratch-realpack/run/srv-common/libraries}
if [ ! -f "$GAME" ] || [ ! -d "$PACK" ]; then
  echo "island check skipped: no game jar ($GAME) or pack ($PACK) on this machine"
  exit 0
fi
"$JDK/java" -version 2>&1 | grep -q '"25.0.5' || { echo "need JDK 25.0.5 at $JDK" >&2; exit 2; }
mkdir -p "$work"
work=$(cd "$work" && pwd)
LIBS=$(ls "$LIBDIR"/*.jar | grep -v fabric-loader | tr '\n' ':')
RESOLVER_CP=$LIBDIR/fabric-loader-0.20.1.jar:$(ls "$LIBDIR"/asm-*9.10.1.jar | tr '\n' ':' | sed 's/:$//')
# As the launcher builds it: Decaf's runtime, the shims, then the launch's libraries. The harness
# refuses any other (IslandHarness.parentKey), and the island closes under a parent with no shims.
PARENT=$LAUNCH/shims.jar:$(LC_ALL=C; ls "$LAUNCH"/libs/*.jar | paste -sd:)
case $control in
  noshims) PARENT=$(ls "$LAUNCH"/libs/*.jar | paste -sd:) ;;
esac
GLIBS=$(find "$GAMELIBS" -name '*.jar' | sort | tr '\n' ':')

# Compile once per work dir: Decaf's runtime (as scripts/build.sh does), the harness, the oracle.
if [ ! -f "$work/build/ok" ]; then
  rm -rf "$work/build"; mkdir -p "$work/build"/{rt,stub,audit,harness,oracle,gamejar}
  find "$crate/java" -name '*.java' -not -path '*/fixtures/*' > "$work/build/srcs"
  "$JDK/javac" --release 25 -nowarn -cp "$LIBS$GLIBS" -d "$work/build/rt" @"$work/build/srcs" 2>&1 | grep -v '^Note:' || true
  # No Rust host here: rewrite the runtime's natives (four answer 0 or null, four go to HostStub, the two refusal logs
  # and the console print to stderr, every other one throws).
  "$JDK/java" "$here/harness/tools/Denative.java" "$work/build/rt" "$work/build/stub" \
    decaf/rt/mixin/Counted#total host:decaf/rt/mixin/Counted#changed decaf/rt/sandbox/Boundary#refusalCount \
    decaf/rt/sandbox/Boundary#model decaf/rt/sandbox/Boundary#refusalAt \
    log:decaf/rt/sandbox/Boundary#logRefusal log:decaf/rt/sandbox/Boundary#logRaised \
    console:decaf/rt/sandbox/Boundary#writeConsole \
    host:decaf/rt/Bridge#islandSelection host:decaf/rt/Bridge#fileSha256s host:decaf/rt/Bridge#islandReport
  "$JDK/javac" --release 25 -cp "$work/build/rt:$LIBS" -d "$work/build/audit" "$here"/harness/audit/decaf/rt/mixin/impl/AuditRows.java "$here"/harness/audit/decaf/rt/island/{LaunchEntryCache,HostStub}.java
  "$JDK/javac" --release 25 -cp "$work/build/audit:$work/build/rt:$LIBS$GLIBS" -d "$work/build/harness" "$here"/harness/islandharness/*.java "$here/tools/islandtools/ExportList.java"
  # The launch harness needs Decaf in jars: LaunchIsland caches nothing without its runtime jar.
  mkdir -p "$work/build/jars"
  "$JDK/jar" -cf "$work/build/jars/rt.jar" -C "$work/build/rt" .
  "$JDK/jar" -uf "$work/build/jars/rt.jar" -C "$work/build/stub" .
  "$JDK/jar" -cf "$work/build/jars/harness.jar" -C "$work/build/audit" . -C "$work/build/harness" .
  # The oracle compiles against the game's API (the inner jar, read in place; nothing is copied out).
  inner=$GAME
  if unzip -l "$GAME" META-INF/versions.list >/dev/null 2>&1; then
    unzip -p "$GAME" META-INF/versions/26.3/server-26.3.jar > "$work/build/gamejar/server-26.3.jar"
    inner=$work/build/gamejar/server-26.3.jar
  fi
  "$JDK/javac" --release 25 -cp "$inner:$GLIBS" -d "$work/build/oracle" \
    "$here"/oracle/islandoracle/{OracleCore,Extras,Fingerprint,Main}.java
  rm -rf "$work/build/gamejar"
  touch "$work/build/ok"
fi

props=()
# Extra JVM properties for diagnosis, e.g. ISLAND_PROPS="-Ddecaf.island.explain=<entry key>".
if [ -n "${ISLAND_PROPS:-}" ]; then read -ra extra <<< "$ISLAND_PROPS"; props+=("${extra[@]}"); fi
case $control in
  none) ;;
  nomixin) props+=("-Disland.dropMixins=*") ;;
  nolithium) props+=("-Disland.dropMixins=shapes.specialized_shapes.ShapesMixin,shapes.specialized_shapes.VoxelShapeMixin") ;;
  nocreativecore) props+=("-Disland.dropMixins=ShapesMixin") ;;
  notweaker) props+=("-Disland.dropTweakers=RoughlyEnoughItems-26.3.824.jar/roughlyenoughitems.accessWidener") ;;
  badjar) GAME=$LIBDIR/fabric-loader-0.20.1.jar ;;
  noconfig) props+=("-Disland.undeclaredConfig=true") ;;
  brokenmixin) props+=("-Disland.breakShadow=net.caffeinemc.mods.lithium.mixin.shapes.precompute_shape_arrays.CubePointRangeMixin:parts") ;;
  failedweave) props+=("-Disland.breakShadow=net.caffeinemc.mods.lithium.mixin.shapes.precompute_shape_arrays.CubePointRangeMixin:parts" -Disland.breakKeepRequired=true) ;;
  badinject) props+=("-Disland.breakInject=net.caffeinemc.mods.lithium.mixin.shapes.precompute_shape_arrays.CubeVoxelShapeMixin:onConstructed") ;;
  noshims) props+=("-Disland.foreignParent=true") ;;
  innerjar) GAME=$work/cache/server-$(awk '$1=="game-jar-sha256"{print $2}' "$crate/data/island/shapes-26.3.txt").jar ;;
  pluginwrite) props+=("-Disland.pluginWrites=net.caffeinemc.mods.lithium.mixin.IslandControlPlugin:net.minecraft.SharedConstants:IS_RUNNING_IN_IDE") ;;
  uncertaingame) props+=("-Disland.uncertain=net.minecraft.nbt.CompoundTag,net.minecraft.nbt.NbtAccounter,net.minecraft.util.ExtraCodecs\$TagOrElementLocation") ;;
  uncertainmod) props+=("-Disland.uncertain=net.caffeinemc.mods.lithium.common.shapes.VoxelShapeSimpleCube") ;;
  # What the weaver could not decide (M1): the Mixins may be there or not, so here they are not.
  unsuregame) props+=("-Disland.selectionUncertain=net.minecraft.nbt.CompoundTag,net.minecraft.util.ExtraCodecs\$TagOrElementLocation" \
    "-Disland.dropMixins=access.INbtCompound,perf.tag_id_caching.TagOrElementLocationMixin") ;;
  unsureall) props+=("-Disland.selectionUncertain=?") ;;
  uncertainbox) props+=("-Disland.uncertain=net.minecraft.world.phys.AABB") ;;
  singleton|edgeinit) ;;
  launch) props+=("-Disland.cache=$work/launch-cache") ;;
  *) echo "unknown control $control" >&2; exit 2 ;;
esac

run=$work/run-$control
rm -rf "$run"; mkdir -p "$run/jtmp" "$run/home"
# Declaration controls change a copy of the declaration: a singleton class, or a class an island
# initializer needs turned into a game edge.
DECL=$crate/data/island/shapes-26.3.txt
case $control in
  singleton) DECL=$run/declaration.txt; { cat "$crate/data/island/shapes-26.3.txt"; echo "singleton net.minecraft.core.Direction"; } > "$DECL" ;;
  # (An edge is no entry, so its entry line goes too.)
  edgeinit) DECL=$run/declaration.txt; sed -e 's/^class net\.minecraft\.core\.Direction\$Axis$/edge net.minecraft.core.Direction$Axis/' \
      -e '/^entry net\.minecraft\.core\.Direction\$Axis$/d' \
      "$crate/data/island/shapes-26.3.txt" > "$DECL" ;;
esac
# The fingerprint covers every island class (S2: it caught the Mixin the values missed).
awk '$1=="class"{print $2}' "$DECL" > "$run/fingerprint-classes.txt"
# I2: the value lines RouteReplay replays through the routing door. The values are real Fabric's
# answers to the oracle program; ISLAND_EXPECTED picks the pinned directory (default: the newest
# pin, which holds the same values whatever the key), and the run says whether the key matched it.
EXPECTED_DIR=${ISLAND_EXPECTED:-$(ls -td "$here"/p198/expected/*/ | head -1)}
FLAGS=$(grep -v '^$' "$crate/scripts/runtime/lowmem.opts" | tr '\n' ' ')
main=islandharness.IslandHarness
classes=$work/build/stub:$work/build/audit:$work/build/harness:$work/build/rt
if [ "$control" = launch ]; then
  main=islandharness.LaunchHarness
  classes=$work/build/jars/rt.jar:$work/build/jars/harness.jar${LAUNCH_EXTRA_CP:+:$LAUNCH_EXTRA_CP}
fi
cd "$run"
set +e
timeout 900 env -i PATH=/usr/bin:/bin HOME="$run/home" unshare -rn "$JDK/java" $FLAGS -Djava.awt.headless=true \
  -Djava.io.tmpdir="$run/jtmp" \
  -Disland.declaration="$DECL" -Disland.gameJar="$GAME" -Disland.cache="$work/cache" \
  -Disland.resolverCp="$RESOLVER_CP" -Disland.pack="$PACK" -Disland.inputs="$here/p198" -Disland.nested="$work/nested" \
  -Disland.oracle="$work/build/oracle" -Disland.out="$run/island" -Disland.configInputs="$here/p198/config" \
  -Disland.expected="${EXPECTED_DIR%/}/values.txt" -Doracle.creativecore=true -Doracle.fingerprint="$run/fingerprint-classes.txt" "${props[@]}" \
  -cp "$classes:$PARENT" $main \
  >"$run/out.log" 2>"$run/err.log" </dev/null
rc=$?
set -e
echo "control=$control exit=$rc"
grep -hE '(ISLAND|LAUNCH)-HARNESS-DONE' "$run/err.log" || tail -20 "$run/err.log"
grep -h "ROUTE-REPLAY" "$run/err.log" || true
grep -h "ROUTE-PROBE" "$run/island.route" 2>/dev/null || true
[ -f "$run/island.key" ] && echo "route expected dir $(basename "$EXPECTED_DIR") island key16 $(sha256sum "$run/island.key" | cut -c1-16)"
echo "services hits: $(grep -ci services "$run/out.log" "$run/err.log" | paste -sd' ')"
[ -f "$run/island.island" ] && grep -E '^(island|reason|edge |tweakers|reached)' "$run/island.island" | cut -c1-400
