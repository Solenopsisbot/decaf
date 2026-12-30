#!/usr/bin/env bash
# Fetch CI-allowed public library jars (pinned SHA-256) and build the Java half + spike shims
# for crates/decaf-hotspot tests.
#
# Never fetches or uses Mojang game jars, version manifests, authlib, mod jars, or private storage.
#
# Sources (default, 29 pinned jars):
#   - Maven Central (https://repo1.maven.org/maven2): 27 open-source jars (ASM, MixinExtras,
#     Commons IO/Lang3, Guava, FailureAccess, FastUtil, Gson, JOML, Log4j, SLF4J, Netty,
#     Oshi, JNA, LWJGL, NightConfig)
#   - Fabric Maven (https://maven.fabricmc.net): 2 jars (sponge-mixin, fabric-loader)
#
# Optional opt-in (OFF by default; +3 pinned jars -> 32 total):
#   - Set DECAF_FETCH_MOJANG_LIBS=1 (in GitHub Actions, repository variable
#     DECAF_CI_FETCH_MOJANG_LIBS=true) to also fetch brigadier-1.3.11, datafixerupper-10.0.21,
#     and logging-1.7.12 from https://libraries.minecraft.net/com/mojang/... with pinned SHA-256
#     verification. Those 3 jars are placed only in $SCRATCH/libs (never in $SCRATCH/public-libs
#     which CI caches) and are never cached or uploaded as artifacts.
#
# Usage:
#   bash crates/decaf-hotspot/ci/fetch_ci_inputs.sh [SCRATCH_DIR]
#   (defaults to ./scratch; writes env exports to $SCRATCH_DIR/ci-env.sh)
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
SCRATCH=${1:-"$ROOT/scratch"}
mkdir -p "$SCRATCH"
SCRATCH=$(cd "$SCRATCH" && pwd)
FETCH_MOJANG_LIBS=${DECAF_FETCH_MOJANG_LIBS:-0}

mkdir -p "$SCRATCH/public-libs" "$SCRATCH/gamelibs" "$SCRATCH/loader" "$SCRATCH/nightconfig" "$SCRATCH/build/classes"

download_pinned() {
  local sha="$1" url="$2" dest_dir="$3"
  local file="$dest_dir/${url##*/}"
  if [ ! -f "$file" ] || ! echo "$sha  $file" | sha256sum -c --status -; then
    curl -fsSL --retry 4 --retry-delay 2 "$url" -o "$file.part"
    mv "$file.part" "$file"
    echo "$sha  $file" | sha256sum -c --quiet - || { rm -f "$file"; exit 1; }
  fi
}

# 1. Mixin runtime (ASM 9.10.1, sponge-mixin 0.17.5, MixinExtras 0.5.5) -> 7 jars in public-libs
. "$ROOT/crates/decaf-hotspot/scripts/fetch_mixin.sh" "$SCRATCH/public-libs"

# 2. Redistributable Maven Central libraries matching Minecraft 26.3's server classpath -> 13 jars
while read -r sha url; do
  [ -z "$sha" ] && continue
  download_pinned "$sha" "$url" "$SCRATCH/public-libs"
done <<'MAVEN_CENTRAL'
df90bba0fe3cb586b7f164e78fe8f8f4da3f2dd5c27fa645f888100ccc25dd72 https://repo1.maven.org/maven2/commons-io/commons-io/2.20.0/commons-io-2.20.0.jar
69e5c9fa35da7a51a5fd2099dfe56a2d8d32cf233e2f6d770e796146440263f4 https://repo1.maven.org/maven2/org/apache/commons/commons-lang3/3.20.0/commons-lang3-3.20.0.jar
cbfc3906b19b8f55dd7cfd6dfe0aa4532e834250d7f080bd8d211a3e246b59cb https://repo1.maven.org/maven2/com/google/guava/failureaccess/1.0.3/failureaccess-1.0.3.jar
9094ae67d01d0ad246f886f11ad557fc2e79c72cbf3feed83e1512a8ae90a74a https://repo1.maven.org/maven2/it/unimi/dsi/fastutil/8.5.18/fastutil-8.5.18.jar
2cbd119bf1961c28788310963dc80ba65f58cdeec1dd139c8bdb1240faa2c36f https://repo1.maven.org/maven2/com/google/code/gson/gson/2.14.0/gson-2.14.0.jar
dc573e1fca4fd5454f4a5fd3d7da2df03002876a4175bafc14a95980dd7713b3 https://repo1.maven.org/maven2/com/google/guava/guava/33.6.0-jre/guava-33.6.0-jre.jar
feca4db853371704338621c120acc5cc32300d8af635fa42414b6213301e216b https://repo1.maven.org/maven2/org/joml/joml/1.10.9/joml-1.10.9.jar
820de7bbaf430eaf2e3e5ccb92f23e2085797c5ac4d4f7fc6c8b660fbefa1dbc https://repo1.maven.org/maven2/org/apache/logging/log4j/log4j-api/2.26.0/log4j-api-2.26.0.jar
7b751d952061954d5abfed7181c1f645d336091b679891591d63329c622eb832 https://repo1.maven.org/maven2/org/slf4j/slf4j-api/2.0.17/slf4j-api-2.0.17.jar
cc36ae9fbd0b03fe755eb4eb4424ca53b59cfd297d7fd47d49e5b1059beded6c https://repo1.maven.org/maven2/io/netty/netty-buffer/4.2.16.Final/netty-buffer-4.2.16.Final.jar
feb410225938d9970de6b624a0c031d079804fa5cc5e1ec6e9298f16db5998a7 https://repo1.maven.org/maven2/io/netty/netty-codec-base/4.2.16.Final/netty-codec-base-4.2.16.Final.jar
9825ee68a0dc4cd2b53e2f532502401b2211bad9b77e8b04882d9e64487283ff https://repo1.maven.org/maven2/io/netty/netty-common/4.2.16.Final/netty-common-4.2.16.Final.jar
cfa3f654caff906653385f4b7ddaa539d795b78f5711a622482b17d2b73484c0 https://repo1.maven.org/maven2/io/netty/netty-transport/4.2.16.Final/netty-transport-4.2.16.Final.jar
MAVEN_CENTRAL

# 3. Log4j binding (2 jars in public-libs), game library policy jars (4), NightConfig 3.6.5 (2)
. "$ROOT/crates/decaf-hotspot/scripts/fetch_logging.sh" "$SCRATCH/public-libs"
. "$ROOT/crates/decaf-hotspot/scripts/fetch_gamelibs.sh" "$SCRATCH/gamelibs"
. "$ROOT/crates/decaf-hotspot/scripts/fetch_nightconfig.sh" "$SCRATCH/nightconfig"

# Rebuild uncached $SCRATCH/libs from verified $SCRATCH/public-libs so toggling opt-in off
# cannot leave stale libraries.minecraft.net jars behind, and CI never caches $SCRATCH/libs.
rm -rf "$SCRATCH/libs"
mkdir -p "$SCRATCH/libs"
for jar in "$SCRATCH"/public-libs/*.jar; do
  ln "$jar" "$SCRATCH/libs/${jar##*/}" 2>/dev/null || cp "$jar" "$SCRATCH/libs/${jar##*/}"
done

# 4. Fabric Loader 0.20.1 (1 jar in loader; resolver CP points at $SCRATCH/libs ASM jars)
. "$ROOT/crates/decaf-hotspot/scripts/fetch_loader.sh" "$SCRATCH/loader" "$SCRATCH/libs"

# 5. Opt-in ONLY (OFF by default): Mojang's three libraries.minecraft.net jars.
# Never placed in $SCRATCH/public-libs (not cached by CI, never uploaded as an artifact).
if [ "$FETCH_MOJANG_LIBS" = "1" ]; then
  while read -r sha url; do
    [ -z "$sha" ] && continue
    download_pinned "$sha" "$url" "$SCRATCH/libs"
  done <<'MOJANG_LIBS'
9d09cf4819de83dfcd38bcb212d5f2227131791cef3abbfca3321d6fb2b9a64d https://libraries.minecraft.net/com/mojang/brigadier/1.3.11/brigadier-1.3.11.jar
3547cb1da8993fb7ebd42494d0e78997d2cfbe90c421f5efd022863e6909941e https://libraries.minecraft.net/com/mojang/datafixerupper/10.0.21/datafixerupper-10.0.21.jar
3c7ac9742fa98c773275379eb1046c048b5d2ee989152a8c69e7ba696c3f8538 https://libraries.minecraft.net/com/mojang/logging/1.7.12/logging-1.7.12.jar
MOJANG_LIBS
fi

# 6. Build the Java half (classes + rt.jar) and spike shims (shims-fabric.jar, shims-neoforge.jar)
SPIKE="$ROOT/crates/decaf-hotspot"
OUT="$SCRATCH/build"
rm -rf "$OUT"
mkdir -p "$OUT/classes"
LIBS=$(ls "$SCRATCH"/libs/*.jar | tr '\n' ':')
if [ "$FETCH_MOJANG_LIBS" = "1" ]; then
  find "$SPIKE/java" -name '*.java' -not -path '*/fixtures/*' -print0 \
    | xargs -0 javac --release 25 -cp "$LIBS" -d "$OUT/classes" "$SPIKE"/tools/shimgen/*.java
else
  # java/brigadier/decaf/rt/KiwiEval.java is the only runtime source importing com.mojang.brigadier.*.
  find "$SPIKE/java" -name '*.java' -not -path '*/fixtures/*' -not -path '*/brigadier/*' -print0 \
    | xargs -0 javac --release 25 -cp "$LIBS" -d "$OUT/classes" "$SPIKE"/tools/shimgen/*.java
fi
(cd "$OUT/classes" && jar cf ../rt.jar .)
for side in fabric neoforge; do
  java -cp "$OUT/classes:$LIBS" decaf.rt.ShimGen "$SPIKE/facts/$side.txt" "$OUT/shims-$side"
  (cd "$OUT/shims-$side" && jar cf "../shims-$side.jar" .)
done

ABS_SCRATCH=$(cd "$SCRATCH" && pwd)
ABS_LIBS=$(ls "$ABS_SCRATCH"/libs/*.jar | tr '\n' ':')
cat > "$ABS_SCRATCH/ci-env.sh" <<EOF
export DECAF_FETCH_MOJANG_LIBS="$FETCH_MOJANG_LIBS"
export DECAF_MIXIN_LIBS="$ABS_SCRATCH/libs"
export DECAF_GAME_LIBS="$ABS_SCRATCH/gamelibs"
export DECAF_FABRIC_LOADER_JAR="$ABS_SCRATCH/loader/fabric-loader-0.20.1.jar"
export DECAF_FABRIC_RESOLVER_CP="$DECAF_FABRIC_RESOLVER_CP"
export DECAF_NIGHTCONFIG_JAR="$DECAF_NIGHTCONFIG_JAR"
export DECAF_FABRIC_CP="$ABS_SCRATCH/build/classes:$ABS_SCRATCH/build/shims-fabric.jar:$ABS_LIBS"
EOF
if [ "$FETCH_MOJANG_LIBS" = "1" ]; then
  echo "fetch_ci_inputs: built rt.jar + shims and verified 32 pinned jars (29 public + 3 opt-in libraries.minecraft.net) in $ABS_SCRATCH"
else
  echo "fetch_ci_inputs: built rt.jar + shims and verified 29 pinned public jars (DECAF_FETCH_MOJANG_LIBS=0; libraries.minecraft.net not contacted) in $ABS_SCRATCH"
fi
