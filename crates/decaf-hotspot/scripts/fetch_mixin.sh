# H7 (docs/hotspot/mixin.md). Sourced by fetch_inputs.sh, or run on its own:
#
#   . crates/decaf-hotspot/scripts/fetch_mixin.sh [DIR]
#
# Downloads the Mixin runtime the embedded JVM weaves mod classes with into DIR (default
# scratch/libs, next to the game libraries). These are the exact jars Fabric Loader 0.19.3
# runs: sponge-mixin, the ASM it is built against, and the MixinExtras build the loader
# bundles (META-INF/jars/mixinextras-fabric-0.5.4.jar inside fabric-loader-0.19.3.jar has
# the same SHA-256). All are MIT or BSD licensed, none is Mojang code. Each file is
# verified against its pinned SHA-256 and a mismatch stops the script.
mixin_dir=${1:-scratch/libs}
mkdir -p "$mixin_dir"
while read -r sha url; do
  [ -z "$sha" ] && continue
  file="$mixin_dir/${url##*/}"
  if [ ! -f "$file" ] || ! echo "$sha  $file" | sha256sum -c --status -; then
    curl -fsSL "$url" -o "$file.part" && mv "$file.part" "$file"
    echo "$sha  $file" | sha256sum -c --quiet - || { rm -f "$file"; return 1 2>/dev/null || exit 1; }
  fi
done <<'PINNED'
ed825d10ab1399c8c0cb669e688cf0c8c82629b4c8399b58352b68e92ca10fcb https://repo1.maven.org/maven2/org/ow2/asm/asm/9.10.1/asm-9.10.1.jar
dede75a21306b65974ecd8f87114ff6970f09fb794157a4ca09ab25c888c2bfc https://repo1.maven.org/maven2/org/ow2/asm/asm-analysis/9.10.1/asm-analysis-9.10.1.jar
6d0abefb7cbf972ea16edb37ec14835372505063a45f976ab7ea889ed9497895 https://repo1.maven.org/maven2/org/ow2/asm/asm-commons/9.10.1/asm-commons-9.10.1.jar
3dfb0d5b6a106cd40b5b250e39935fbf2f927f4477546a5369a3ac609cf0506b https://repo1.maven.org/maven2/org/ow2/asm/asm-tree/9.10.1/asm-tree-9.10.1.jar
1bb99d091fba2597dc6d51193e9bbcf0d8447e7ed96bd8f0198b18152f09655c https://repo1.maven.org/maven2/org/ow2/asm/asm-util/9.10.1/asm-util-9.10.1.jar
9e90efec71d2bad5b96c9089f019d14a8603227d3c5f408d12f53fae89d99d41 https://maven.fabricmc.net/net/fabricmc/sponge-mixin/0.17.3+mixin.0.8.7/sponge-mixin-0.17.3+mixin.0.8.7.jar
bd79ddb2f54b39a08deeb50cb12439bba01481264dd5a9f5ea830551bfef31ff https://repo1.maven.org/maven2/io/github/llamalad7/mixinextras-fabric/0.5.4/mixinextras-fabric-0.5.4.jar
PINNED
