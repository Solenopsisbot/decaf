# Sourced by every sandbox payload: fetch the mod jars and the real library jars (never
# committed) from agentbox storage into scratch/.
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
mkdir -p scratch
curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" "$AGENTBOX_STORAGE_URL/decaf-hotspot-spike/libs.tgz" | tar xz -C scratch
