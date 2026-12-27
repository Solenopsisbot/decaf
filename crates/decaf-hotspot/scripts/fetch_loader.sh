# The real Fabric Loader the launch's mods are selected with (docs/hotspot/fabric.md, "The real
# resolver"). Sourced by fetch_inputs.sh, or run on its own:
#
#   . crates/decaf-hotspot/scripts/fetch_loader.sh [DIR [LIBS]]
#
# Downloads fabric-loader-0.20.1.jar (Apache-2.0, maven.fabricmc.net; the loader the 26.3 server
# runs, the same SHA-256 `src/loader/real.rs` pins) into DIR (default scratch/loader) and exports
# DECAF_FABRIC_RESOLVER_CP: the loader, then the ASM 9.10.1 jars `fetch_mixin.sh` pinned into
# scratch/libs, which the loader's constructor links. DIR must not be scratch/libs: build.sh and
# the parity harness put every jar there on the JVM's class path, and the real
# `net.fabricmc.loader.impl.*` must never meet Decaf's shims of the same names. The jar is never
# committed (`*.jar` is ignored).
loader_dir=${1:-scratch/loader}
mkdir -p "$loader_dir"
loader_sha=d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad
loader_jar="$loader_dir/fabric-loader-0.20.1.jar"
if [ ! -f "$loader_jar" ] || ! echo "$loader_sha  $loader_jar" | sha256sum -c --status -; then
  curl -fsSL https://maven.fabricmc.net/net/fabricmc/fabric-loader/0.20.1/fabric-loader-0.20.1.jar -o "$loader_jar.part" \
    && mv "$loader_jar.part" "$loader_jar"
  echo "$loader_sha  $loader_jar" | sha256sum -c --quiet - || { rm -f "$loader_jar"; return 1 2>/dev/null || exit 1; }
fi
asm_cp=""
for name in asm asm-tree asm-commons asm-analysis asm-util; do
  asm_cp="$asm_cp:$(cd "${2:-scratch/libs}" && pwd)/$name-9.10.1.jar"
done
DECAF_FABRIC_RESOLVER_CP="$(cd "$loader_dir" && pwd)/fabric-loader-0.20.1.jar$asm_cp"
export DECAF_FABRIC_RESOLVER_CP
