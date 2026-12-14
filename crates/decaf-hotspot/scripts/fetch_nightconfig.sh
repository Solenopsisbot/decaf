# nightconfig 3.6.5 (`core` and `toml`, LGPL-3.0, Maven Central) for the realpack-r16 tests in
# tests/fabric_entrypoints.rs (docs/hotspot/sandbox.md, "Asynchronous file writes"). Sourced by
# fetch_inputs.sh, or run on its own:
#
#   . crates/decaf-hotspot/scripts/fetch_nightconfig.sh [DIR]
#
# Downloads both jars into DIR (default scratch/nightconfig), checks their SHA-256 and exports
# DECAF_NIGHTCONFIG_JAR as a path list of the two. Their `WriteAsyncFileConfig` classes are
# byte-identical to the copy the real pack's Iceberg 1.4.3.1 ships, so the tests run the bytes
# `AsyncFiles.PAIRS` allows. The jars are never committed (`*.jar` is ignored).
nightconfig_dir=${1:-scratch/nightconfig}
mkdir -p "$nightconfig_dir"
for nightconfig_pin in \
  core:d47fd261e4c20c6f800a0f354644b5e83840347dde17d46537a9cb1c5a4207ba \
  toml:12774bf07aeb893044fba8c38d80419f6f3adc0a28cc3b88325018dcf12e8bdf; do
  nightconfig_name=${nightconfig_pin%%:*}
  nightconfig_sha=${nightconfig_pin#*:}
  nightconfig_jar="$nightconfig_dir/$nightconfig_name-3.6.5.jar"
  if [ ! -f "$nightconfig_jar" ] || ! echo "$nightconfig_sha  $nightconfig_jar" | sha256sum -c --status -; then
    curl -fsSL "https://repo1.maven.org/maven2/com/electronwill/night-config/$nightconfig_name/3.6.5/$nightconfig_name-3.6.5.jar" \
      -o "$nightconfig_jar.part" && mv "$nightconfig_jar.part" "$nightconfig_jar"
    echo "$nightconfig_sha  $nightconfig_jar" | sha256sum -c --quiet - || { rm -f "$nightconfig_jar"; return 1 2>/dev/null || exit 1; }
  fi
done
DECAF_NIGHTCONFIG_JAR="$(cd "$nightconfig_dir" && pwd)/core-3.6.5.jar:$(cd "$nightconfig_dir" && pwd)/toml-3.6.5.jar"
export DECAF_NIGHTCONFIG_JAR
