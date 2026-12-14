# The Runes release check (tests/fabric_runes.rs) as a gate: the real Runes 1.3.2 jar with the
# pinned Fabric API on HotSpot, through the pinned Fabric shim release. The test is #[ignore]d
# because its inputs are external, so `cargo test` and CI never run it; this script is the one
# committed place that does, and every review gate of a decaf-hotspot change runs it.
#
# Run in agentbox from the checkout root, with the Runes jar (a mod jar, never committed):
#   RUNES_JAR=/path/to/runes-fabric-1.3.2+26.3.jar bash crates/decaf-hotspot/scripts/gate_runes.sh
#
# It builds this tree (scripts/build.sh, which also fetches the libraries and the pinned loader)
# unless DECAF_FABRIC_CP says a build already ran, downloads the pinned Fabric shim release
# (tools/hotspot_parity.py's SHIM_ARCHIVES, SHA-256 checked) and the pinned Fabric API jar
# (tools/fabric_api.py) while the network is up, then runs the test without the network
# (`unshare -rn`). It fails, never skips: an unset or missing RUNES_JAR, a resolver class path
# jar that is missing, an input that does not match its pin, a failed test, and a run whose
# output says `skipped:` (the test's own message when its inputs are missing) all exit non-zero.
set -uo pipefail
cd "$(dirname "$0")/../../.."
fail() { echo "gate_runes: $*" >&2; exit 1; }
test -n "${RUNES_JAR:-}" || fail "RUNES_JAR is unset (the Runes 1.3.2 jar; mod jars are never committed)"
test -f "$RUNES_JAR" || fail "RUNES_JAR=$RUNES_JAR does not exist"
export RUNES_JAR=$(cd "$(dirname "$RUNES_JAR")" && pwd)/$(basename "$RUNES_JAR")
out=${GATE_RUNES_OUT:-scratch/gate-runes}
rm -rf "$out"; mkdir -p "$out"
if test -z "${DECAF_FABRIC_CP:-}"; then
  # build.sh and the fetchers it sources are written for plain `sh` settings.
  set +u
  . crates/decaf-hotspot/scripts/build.sh > "$out/build.log" 2>&1 || fail "build failed ($out/build.log)"
  set -uo pipefail
fi
test -n "${DECAF_FABRIC_RESOLVER_CP:-}" || . crates/decaf-hotspot/scripts/fetch_loader.sh scratch/loader scratch/libs \
  || fail "the pinned Fabric loader did not fetch"
# Every jar on the resolver's class path must be there before the test starts. fetch_loader.sh
# names the ASM 9.10.1 jars that build.sh (fetch_mixin.sh) puts in scratch/libs without fetching
# them, so with DECAF_FABRIC_CP pre-set and no build in this tree they may be absent: fail here,
# naming the jar, rather than inside the test.
IFS=: read -ra resolver_cp <<< "$DECAF_FABRIC_RESOLVER_CP"
for jar in "${resolver_cp[@]}"; do
  test -f "$jar" || fail "DECAF_FABRIC_RESOLVER_CP names $jar, which is missing (run scripts/build.sh, or unset DECAF_FABRIC_CP to build)"
done
# The pinned Fabric shim release, the one the board and the pack benches launch with.
read -r release sha < <(python3 -c "
import sys; sys.path.insert(0, 'tools'); import hotspot_parity as h
print(*h.SHIM_ARCHIVES['fabric'])") || fail "no pinned Fabric shim release"
shims=$PWD/scratch/gate-runes-shims/$release
if ! test -f "$shims/shims.jar"; then
  mkdir -p "$shims"
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" \
    "$AGENTBOX_STORAGE_URL/decaf-hotspot-shims/$release/fabric.tgz" -o "$shims/fabric.tgz" \
    || fail "could not download decaf-hotspot-shims/$release/fabric.tgz"
  echo "$sha  $shims/fabric.tgz" | sha256sum -c --quiet - || { rm -rf "$shims"; fail "shim release $release does not match its pin"; }
  tar xzf "$shims/fabric.tgz" -C "$shims" && rm "$shims/fabric.tgz" || fail "could not unpack the shim release"
fi
export DECAF_MODMETA_SHIMS=$shims
# The pinned Fabric API jar (Runes depends on fabric-api; the real resolver refuses it alone).
DECAF_FABRIC_API_JAR=$(python3 tools/fabric_api.py fetch "$PWD/scratch/fabric-api" 2> "$out/fabric-api.err") \
  || fail "the pinned Fabric API jar did not fetch ($out/fabric-api.err)"
export DECAF_FABRIC_API_JAR
echo "runes: $RUNES_JAR"; echo "shims: $release"; echo "fabric api: $DECAF_FABRIC_API_JAR"
# No network from here on: game-side Java never runs with it. `--nocapture`, or libtest swallows
# a passing test's `skipped:` line and the skip check below could never fire.
(cd crates/decaf-hotspot && unshare -rn env -u RUSTC_WRAPPER cargo test --offline --no-fail-fast \
  --test fabric_runes -- --ignored --nocapture) > "$out/runes.log" 2>&1
status=$?
grep -E "^test |test result|skipped:" "$out/runes.log"
test $status -eq 0 || fail "fabric_runes failed ($out/runes.log)"
if grep -q "skipped:" "$out/runes.log"; then fail "fabric_runes skipped: an input is missing"; fi
grep -q "test result: ok. 1 passed" "$out/runes.log" || fail "fabric_runes did not run exactly one test"
echo "gate_runes: ok"
