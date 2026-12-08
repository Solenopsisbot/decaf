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
