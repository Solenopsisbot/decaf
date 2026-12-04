# H7 adversarial round 2 (docs/hotspot/sandbox.md, "Game libraries"). Sourced by
# fetch_inputs.sh, or run on its own:
#
#   . crates/decaf-hotspot/scripts/fetch_gamelibs.sh [DIR]
#
# Downloads the game libraries the parent class path serves on the real launcher that the
# spike's libs.tgz lacks, into DIR (default scratch/gamelibs): oshi (which spawns processes),
# JNA (native calls) and LWJGL's core (raw memory through MemoryUtil). The library-policy
# tests put them on the parent class path to check Decaf refuses a mod's calls into them.
# These are the versions the game ships. Each file is verified against its pinned SHA-256 and
# a mismatch stops the script.
gamelibs_dir=${1:-scratch/gamelibs}
mkdir -p "$gamelibs_dir"
while read -r sha url; do
  [ -z "$sha" ] && continue
  file="$gamelibs_dir/${url##*/}"
  if [ ! -f "$file" ] || ! echo "$sha  $file" | sha256sum -c --status -; then
    curl -fsSL "$url" -o "$file.part" && mv "$file.part" "$file"
    echo "$sha  $file" | sha256sum -c --quiet - || { rm -f "$file"; return 1 2>/dev/null || exit 1; }
  fi
done <<'PINNED'
ec2afad57aca1d362c3b313c258aa9f66b517a28c60162a70d5fab3ae1659288 https://repo1.maven.org/maven2/com/github/oshi/oshi-core/6.6.5/oshi-core-6.6.5.jar
a564158d28ab5127fc6a958028ed54279fe0999662c46425b6a3b09a2a52094d https://repo1.maven.org/maven2/net/java/dev/jna/jna/5.15.0/jna-5.15.0.jar
18b7f6e7d34ce89309a6d9052ae1a987e8e64057e2f683e01e50f2f2b59cd153 https://repo1.maven.org/maven2/net/java/dev/jna/jna-platform/5.15.0/jna-platform-5.15.0.jar
dc9c7b2d48e8396d68895f8902ffa01e46253de44dfe927533ff09457ebfeec4 https://repo1.maven.org/maven2/org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3.jar
PINNED
