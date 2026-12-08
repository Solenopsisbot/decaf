# The game's slf4j binding (docs/hotspot/sandbox.md, "Game logging"). Sourced by
# fetch_inputs.sh, or run on its own:
#
#   . crates/decaf-hotspot/scripts/fetch_logging.sh [DIR]
#
# Downloads log4j-core and log4j-slf4j2-impl into DIR (default scratch/libs, next to the
# log4j-api and slf4j-api the spike's libs.tgz already holds). Minecraft 26.3 ships all four
# at these versions: the real Fabric 26.3 server's library list
# (crates/horizon-native-java/src/fabric_server_bootstrap_classes_26_3.txt) names
# log4j-api/core/slf4j2-impl 2.26.0 and slf4j-api 2.0.17 with these SHA-256s, and NeoForge
# 26.3.0.101's unix_args.txt names the same versions. The Maven Central jars are
# byte-identical to the game's (same SHA-256). Apache-2.0 / MIT, none is Mojang code. Each
# file is verified against its pinned SHA-256 and a mismatch stops the script.
logging_dir=${1:-scratch/libs}
mkdir -p "$logging_dir"
while read -r sha url; do
  [ -z "$sha" ] && continue
  file="$logging_dir/${url##*/}"
  if [ ! -f "$file" ] || ! echo "$sha  $file" | sha256sum -c --status -; then
    curl -fsSL "$url" -o "$file.part" && mv "$file.part" "$file"
    echo "$sha  $file" | sha256sum -c --quiet - || { rm -f "$file"; return 1 2>/dev/null || exit 1; }
  fi
done <<'PINNED'
406bb3132c47a5d322e5c571feb0787ca84496469f346eb51f1ef2ee45499902 https://repo1.maven.org/maven2/org/apache/logging/log4j/log4j-core/2.26.0/log4j-core-2.26.0.jar
cfc1bddbd39e684b698ae968291d8a3b3a55ee0ec2ef3d3ea5c2336a9e151598 https://repo1.maven.org/maven2/org/apache/logging/log4j/log4j-slf4j2-impl/2.26.0/log4j-slf4j2-impl-2.26.0.jar
PINNED
# The two APIs come from libs.tgz; the binding must match them exactly.
while read -r sha jar; do
  echo "$sha  $logging_dir/$jar" | sha256sum -c --quiet - ||
    { echo "fetch_logging: $jar is not the game's" >&2; return 1 2>/dev/null || exit 1; }
done <<'APIS'
820de7bbaf430eaf2e3e5ccb92f23e2085797c5ac4d4f7fc6c8b660fbefa1dbc log4j-api-2.26.0.jar
7b751d952061954d5abfed7181c1f645d336091b679891591d63329c622eb832 slf4j-api-2.0.17.jar
APIS
