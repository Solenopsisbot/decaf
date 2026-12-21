#!/bin/bash
# The reference side of the island check (tests/island/README.md): the same oracle inside a real
# Fabric Loader 0.20.1 server launch of the 198-jar pack, on the same JDK, flags, environment and
# tmpdir as run.sh (the declared-launch principle), with Decaf's declared config files
# (p198/config/, the 198 launch's --fabric-config set).
#
#   tests/island/ref.sh <work dir> <name>
#
# Writes <work>/ref-<name>/{oracle.txt,out.log,err.log,applied.tsv}. The oracle runs from the main
# entrypoint (after every mod's preLaunch and Mixin's selection), then halts the JVM before the
# server's own main: no world, no network, no Mojang services. Mixin's debug export dumps every
# woven class; tools/islandtools/ExportList.java reads from it which Mixins merged into each island class
# (applied.tsv), and the export is deleted at once (it holds woven game classes).
#
# Needs what run.sh needs, plus fabric-loader-0.20.1.jar in DECAF_ISLAND_LIBS (Knot itself). The
# game jar must be the inner server jar: run.sh's cache (<work>/cache/server-<sha>.jar) is used,
# so run run.sh once first.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
crate=$(cd "$here/../.." && pwd)
work=$(cd "${1:?usage: ref.sh <work dir> <name>}" && pwd)
name=${2:?usage: ref.sh <work dir> <name>}
. "$here/workdir.sh"
outside_git "$work" || exit 2
JDK=${DECAF_ISLAND_JDK:-$HOME/coding/hj-scratch/jdk25/jdk-25.0.5+8/bin}
PACK=${DECAF_ISLAND_PACK:-$HOME/scratch-realpack/jars}
LIBDIR=${DECAF_ISLAND_LIBS:-$HOME/scratch-realpack/lib}
GAMELIBS=${DECAF_ISLAND_GAMELIBS:-$HOME/scratch-realpack/run/srv-common/libraries}
SHA=$(awk '$1=="game-jar-sha256"{print $2}' "$crate/data/island/shapes-26.3.txt")
SJ=$work/cache/server-$SHA.jar
echo "$SHA  $SJ" | sha256sum -c --quiet
"$JDK/java" -version 2>&1 | grep -q '"25.0.5' || { echo "need JDK 25.0.5 at $JDK" >&2; exit 2; }
CP=$(find "$GAMELIBS" -name '*.jar' | sort | tr '\n' ':')$(ls "$LIBDIR"/*.jar | tr '\n' ':')

# The oracle mod: run.sh's compiled oracle plus the Fabric entry, compiled against Fabric's API.
mod=$work/build/islandoracle.jar
if [ ! -f "$mod" ]; then
  rm -rf "$work/build/oraclemod"; mkdir -p "$work/build/oraclemod"
  cp -r "$work/build/oracle/." "$work/build/oraclemod/"
  "$JDK/javac" --release 25 -cp "$work/build/oracle:$LIBDIR/fabric-loader-0.20.1.jar" -d "$work/build/oraclemod" \
    "$here/oracle/islandoracle/FabricEntry.java"
  cp "$here/oracle/fabric.mod.json" "$work/build/oraclemod/"
  (cd "$work/build/oraclemod" && "$JDK/jar" cf "$mod" .)
  rm -rf "$work/build/oraclemod"
fi

run=$work/ref-$name
rm -rf "$run"; mkdir -p "$run/mods" "$run/config" "$run/jtmp"
grep -v '^#' "$here/p198/mods.txt" | while read -r j; do [ -n "$j" ] && ln -s "$PACK/$j" "$run/mods/"; done
ln -s "$mod" "$run/mods/"
cp "$here"/p198/config/* "$run/config/"
echo eula=true > "$run/eula.txt"
printf 'online-mode=false\nserver-port=25997\n' > "$run/server.properties"
awk '$1=="class"{print $2}' "$crate/data/island/shapes-26.3.txt" > "$run/fingerprint-classes.txt"
FLAGS=$(grep -v '^$' "$crate/scripts/runtime/lowmem.opts" | tr '\n' ' ')
# The export holds woven game classes and .fabric/ the processed mod jars: gone whatever happens.
trap 'rm -rf "$run/.mixin.out" "$run/.fabric" "$run/mods" "$run/libraries" "$run/versions" "$run/jtmp"' EXIT
cd "$run"
set +e
timeout 900 env -i PATH=/usr/bin:/bin HOME="$run" unshare -rn "$JDK/java" $FLAGS -Djava.awt.headless=true \
  -Djava.io.tmpdir="$run/jtmp" -Dfabric.gameJarPath="$SJ" -Doracle.when=main -Doracle.out="$run/oracle.txt" \
  -Doracle.creativecore=true -Doracle.fingerprint="$run/fingerprint-classes.txt" -Dmixin.debug.export=true \
  -cp "$CP" net.fabricmc.loader.impl.launch.knot.KnotServer nogui >"$run/out.log" 2>"$run/err.log" </dev/null
rc=$?
set -e
echo "reference $name exit=$rc"
"$JDK/java" "$here/tools/islandtools/ExportList.java" "$run/.mixin.out/class" "$run/fingerprint-classes.txt" \
  "$here/p198/selected-superset.tsv" > "$run/applied.tsv"
echo "services hits: $(grep -i -c services "$run/out.log" "$run/err.log" "$run/logs/latest.log" 2>/dev/null | tr '\n' ' ')"
grep -c . "$run/oracle.txt" || true
