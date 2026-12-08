# Sourced by fetch_inputs.sh, or run on its own:
#
#   . crates/decaf-hotspot/scripts/fetch_mojang_logging.sh [DIR]
#
# Puts Minecraft's own `com.mojang:logging:1.7.12` (com.mojang.logging.LogUtils and friends)
# into DIR (default scratch/libs), the parent class path. A real 26.3 server lists this jar in
# its `libraries/` and serves it from the system class loader, so `LogUtils` is visible to
# every mod (Fabric's loader delegates `com.mojang.` parent-first). Before this, the parent had
# no such jar and 11 real-pack mods stopped at `ClassNotFoundException:
# com.mojang.logging.LogUtils` (docs/hotspot/scale.md, "Real pack").
#
# It is Mojang code, so it is never committed and never downloaded from Mojang: the copy in
# agentbox storage was taken from a local server's `libraries/com/mojang/logging/1.7.12/`
# and is pinned here by SHA-256. A mismatch stops the script.
#
# `LibraryPolicy` keeps `com/mojang/logging/` in the COUNT family: every call into it is
# counted, never run. `LogUtils.getLogger()` answers a log4j-backed slf4j logger on the real
# server; the parent's slf4j binds no provider (NOP), so running it would be a wrong answer.
logging_dir=${1:-scratch/libs}
mkdir -p "$logging_dir"
logging_file="$logging_dir/logging-1.7.12.jar"
logging_sha=3c7ac9742fa98c773275379eb1046c048b5d2ee989152a8c69e7ba696c3f8538
if [ ! -f "$logging_file" ] || ! echo "$logging_sha  $logging_file" | sha256sum -c --status -; then
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" \
    "$AGENTBOX_STORAGE_URL/decaf-hotspot-gamelibs/logging-1.7.12.jar" -o "$logging_file.part" &&
    mv "$logging_file.part" "$logging_file"
  echo "$logging_sha  $logging_file" | sha256sum -c --quiet - || { rm -f "$logging_file"; return 1 2>/dev/null || exit 1; }
fi
