# Sourced by every sandbox payload: fetch the mod jars and the real library jars (never
# committed) from agentbox storage into scratch/.
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
mkdir -p scratch
curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-spike/libs.tgz" | tar xz -C scratch
# H7: the Mixin runtime (sponge-mixin, ASM, MixinExtras), pinned by SHA-256.
. crates/decaf-hotspot/scripts/fetch_mixin.sh scratch/libs
# H7 adversarial round 2: oshi, JNA and LWJGL core for the library-policy tests, pinned too.
. crates/decaf-hotspot/scripts/fetch_gamelibs.sh scratch/gamelibs
# Real pack: Minecraft's com.mojang:logging (LogUtils) on the parent class path, as the real
# server serves it; pinned, from agentbox storage (never from Mojang).
. crates/decaf-hotspot/scripts/fetch_mojang_logging.sh scratch/libs
# The real Fabric Loader 0.20.1 that selects every Fabric launch's mods (`loader::real`), pinned;
# kept out of scratch/libs (never on a JVM class path). Exports DECAF_FABRIC_RESOLVER_CP.
. crates/decaf-hotspot/scripts/fetch_loader.sh scratch/loader scratch/libs
# The game's slf4j binding: log4j-core and log4j-slf4j2-impl 2.26.0, pinned (fetch_logging.sh).
. crates/decaf-hotspot/scripts/fetch_logging.sh scratch/libs
# Realpack-r16: nightconfig 3.6.5 for the AsynchronousFileChannel tests, pinned; exports
# DECAF_NIGHTCONFIG_JAR (fetch_nightconfig.sh).
. crates/decaf-hotspot/scripts/fetch_nightconfig.sh scratch/nightconfig
