#!/bin/bash
# Captures tests/logging/*.txt: the logging answers a mod sees in the real game
# (docs/hotspot/sandbox.md, "Game logging"). Local only, never in CI: it runs the real servers,
# each under `unshare -rn` (no network, so nothing reaches Mojang's services).
#
#   JAVA_HOME=<JDK 25> FABRIC_SERVER=<dir> NEOFORGE_SERVER=<dir> CLIENT_LOG_CONFIG=<file> \
#     MOJANG_LOGGING_JAR=<jar> LIBS=<dir> crates/decaf-hotspot/tests/logging/oracle/oracle.sh [fabric|neoforge|client]
#
# FABRIC_SERVER: a Fabric Loader 0.20.1 server for Minecraft 26.3 (its libraries/ and
#   versions/26.3/server-26.3.jar). The mod runs from its `main` entrypoint.
# NEOFORGE_SERVER: the libraries/ the NeoForge 26.3.0.101 installer writes; the server starts
#   through its unix_args.txt, as run.sh does. The mod runs from its constructor.
# CLIENT_LOG_CONFIG: the launcher's client-1.21.2.xml (the 26.3 version JSON's logging.client,
#   SHA-1 39384bd1...), MOJANG_LOGGING_JAR: com.mojang:logging:1.7.12 (its LegacyXMLLayout), and
#   LIBS: scratch/libs (log4j and slf4j). The rows run in a plain JVM with that configuration
#   given as the launcher gives it, -Dlog4j.configurationFile.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=$(dirname "$here")
java=$JAVA_HOME/bin
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
which=${1:-all}
cp "$out/LogRows.java" "$here"/*.java "$work/"
cd "$work"
if [ "$which" = all ] || [ "$which" = fabric ]; then
  cp=$(find "$FABRIC_SERVER/libraries" -name '*.jar' | sort | tr '\n' ':')
  mkdir -p cf run-fabric/mods
  "$java/javac" --release 25 -nowarn -cp "$cp" -d cf LogRows.java FabricInit.java
  cp "$here/fabric.mod.json" cf/
  "$java/jar" cf run-fabric/mods/logprobe.jar -C cf .
  echo eula=true >run-fabric/eula.txt
  printf 'online-mode=false\nserver-port=25999\n' >run-fabric/server.properties
  (cd run-fabric && timeout 300 unshare -rn "$java/java" -Xmx2G \
    -Dfabric.gameJarPath="$FABRIC_SERVER/versions/26.3/server-26.3.jar" -cp "$cp" \
    net.fabricmc.loader.impl.launch.knot.KnotServer nogui >out.txt 2>err.txt </dev/null) || true
  sed -n '/ROWS-BEGIN/,/ROWS-END/p' run-fabric/out.txt | grep -v ROWS- >"$out/fabric-server.txt"
fi
if [ "$which" = all ] || [ "$which" = neoforge ]; then
  cp=$(find "$NEOFORGE_SERVER/libraries" -name '*.jar' | grep -v -E 'slim|extra|unpacked' | tr '\n' ':')
  mkdir -p cn/META-INF run-neoforge/mods
  "$java/javac" --release 25 -proc:none -nowarn -cp "$cp" -d cn LogRows.java NeoForgeMod.java
  cp "$here/neoforge.mods.toml" cn/META-INF/
  "$java/jar" cf run-neoforge/mods/logprobe.jar -C cn .
  ln -s "$NEOFORGE_SERVER/libraries" run-neoforge/libraries
  echo eula=true >run-neoforge/eula.txt
  printf 'online-mode=false\nserver-port=25998\n' >run-neoforge/server.properties
  (cd run-neoforge && timeout 600 unshare -rn "$java/java" -Xmx3G \
    @libraries/net/neoforged/neoforge/26.3.0.101/unix_args.txt nogui >out.txt 2>err.txt </dev/null) || true
  # FML routes System.out through Log4j: strip the console layout's prefix.
  sed -n '/ROWS-BEGIN/,/ROWS-END/p' run-neoforge/out.txt | grep -v ROWS- | sed 's/^.*\]: //' >"$out/neoforge-server.txt"
fi
if [ "$which" = all ] || [ "$which" = client ]; then
  cp=$(ls "$LIBS"/*.jar | tr '\n' ':')
  mkdir -p cc
  "$java/javac" --release 25 -nowarn -cp "$cp" -d cc LogRows.java Plain.java
  # The client's console layout writes each event to stdout as XML: keep the rows.
  unshare -rn "$java/java" -Dlog4j.configurationFile="$CLIENT_LOG_CONFIG" -cp "cc:$cp:$MOJANG_LOGGING_JAR" \
    probe.Plain >client-out.txt 2>client-err.txt
  sed -n '/ROWS-BEGIN/,/ROWS-END/p' client-out.txt | grep -E '^[a-zA-Z0-9._]+=' >"$out/client.txt"
fi
wc -l "$out"/*.txt
