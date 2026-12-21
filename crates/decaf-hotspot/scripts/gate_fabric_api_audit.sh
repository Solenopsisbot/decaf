# The Fabric API audit launches (tests/fabric_api_audit.rs) as a gate: the pinned Fabric API and
# shim release on HotSpot. The tests are #[ignore]d because their inputs are external, so
# `cargo test` and CI never run them; this script is the one committed place that does.
#
# Run from the checkout root in arcbox, which presets the inputs:
#   bash crates/decaf-hotspot/scripts/gate_fabric_api_audit.sh
# Elsewhere set DECAF_MODMETA_SHIMS (the unpacked Fabric shim release; gate_runes.sh leaves it in
# scratch/gate-runes-shims/<release>), DECAF_FABRIC_LOADER_JAR and DECAF_PACK_ARCHIVE (the
# realpack-modrinth-26.3 jars, a gzipped tar; five of its mod jars are read, never committed).
#
# Two tests need an overlay built from Mojang's client jar (docs/hotspot/shims.md, "Keep the JSON
# and overlay local"), which never goes to a runner. They run only where DECAF_INPUT_TABLE and
# DECAF_INPUT_OVERLAY are both set; otherwise they are skipped by name, and the output says so.
#
# It fails, never skips silently: a missing input, a jar that does not match its pin, a failed
# test, and a run that left out any test but those two all exit non-zero.
set -uo pipefail
cd "$(dirname "$0")/../../.."
fail() { echo "gate_fabric_api_audit: $*" >&2; exit 1; }
crate=crates/decaf-hotspot
out=${GATE_FABRIC_API_AUDIT_OUT:-$PWD/scratch/gate-fabric-api-audit}
rm -rf "$out"; mkdir -p "$out/mods"
test -f "${DECAF_MODMETA_SHIMS:-}/shims.jar" || fail "DECAF_MODMETA_SHIMS has no shims.jar"
test -f "${DECAF_FABRIC_LOADER_JAR:-}" || fail "DECAF_FABRIC_LOADER_JAR is unset or missing"

# The libraries, then this tree's Java runtime, unless a build already named its class path.
if test -z "${DECAF_FABRIC_CP:-}"; then
  # The fetchers are written for plain `sh` settings.
  set +u
  . $crate/scripts/fetch_inputs.sh > "$out/fetch.log" 2>&1 || fail "inputs did not fetch ($out/fetch.log)"
  set -u
  libs=$(ls "$PWD"/scratch/libs/*.jar | paste -sd:)
  mkdir -p "$out/classes"
  find $crate/java -name '*.java' -not -path '*/fixtures/*' -print0 \
    | xargs -0 javac --release 25 -cp "$DECAF_MODMETA_SHIMS/shims.jar:$libs" -d "$out/classes" \
      $crate/tools/shimgen/*.java > "$out/javac.log" 2>&1 || fail "javac failed ($out/javac.log)"
  export DECAF_FABRIC_CP=$out/classes:$DECAF_MODMETA_SHIMS/shims.jar:$libs
fi
if test -z "${DECAF_FABRIC_API_JAR:-}"; then
  DECAF_FABRIC_API_JAR=$(python3 tools/fabric_api.py fetch "$PWD/scratch/fabric-api") \
    || fail "the pinned Fabric API jar did not fetch"
  export DECAF_FABRIC_API_JAR
fi

# The real mods whose accessor interfaces and config plugin the client tests read, and c2me, whose
# Identifier.toString cache c2me_identifier_cache_is_proven_or_counted reads.
pack=${DECAF_PACK_ARCHIVE:-/store/realpack-modrinth-26.3/jars}
test -f "$pack" || fail "DECAF_PACK_ARCHIVE=$pack does not exist"
tar -xzf "$pack" -C "$out/mods" --transform 's#.*/##' --wildcards \
  '*CreativeCore_FABRIC_v2.14.25_mc26.3.jar' '*sodium-fabric-0.9.4+mc26.3.jar' \
  '*balm-fabric-26.3-26.3.0.4.jar' '*Axiom-6.2.0-for-MC26.3.jar' \
  '*c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar' || fail "$pack lacks a mod jar"
python3 -I -c 'import sys, zipfile
sys.stdout.buffer.write(zipfile.ZipFile(sys.argv[1]).read("META-INF/jars/lattice-2.2.0.jar"))' \
  "$out/mods/Axiom-6.2.0-for-MC26.3.jar" > "$out/mods/lattice-2.2.0.jar" || fail "no nested Lattice jar"
(cd "$out/mods" && sha256sum -c --quiet - <<'PINS') || fail "a mod jar does not match its pin"
65d3dbfd869d884c3952970f9162363afcd81f7d265b1190c4bdf603a4442179  CreativeCore_FABRIC_v2.14.25_mc26.3.jar
eaabe835d00c45d27fecdaeb41f4a1d8b2152882619f8732b0f4a8c79667462f  sodium-fabric-0.9.4+mc26.3.jar
31df3121df5e25cb7382d2c677aeb3ac49f13224400a28b3b324e3367a030aa4  balm-fabric-26.3-26.3.0.4.jar
f52b3de998e91fb379d2de86a2a71cde0a087d0328df9da7d7ce7525e2e49d2c  lattice-2.2.0.jar
1e86ebcb7faf27103d1b7dc796c0b1254c0e9fa896789a746e156ce16fa01afe  c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar
PINS
export DECAF_CLIENT_MODS=$out/mods DECAF_LATTICE_JAR=$out/mods/lattice-2.2.0.jar
export DECAF_C2ME_JAR=$out/mods/c2me-fabric-mc26.3-0.4.2-alpha.0.126.jar

skip=()
if test -z "${DECAF_INPUT_TABLE:-}" || test -z "${DECAF_INPUT_OVERLAY:-}"; then
  for name in local_input_registry client_kuma_reads_current_key_before_counting_injected_modifiers; do
    echo "not run (needs the local client input overlay): $name"
    skip+=(--skip "$name")
  done
fi
# Game-side Java never runs with a network.
unshare -rn env -u RUSTC_WRAPPER cargo test --locked --offline --manifest-path $crate/Cargo.toml \
  --no-fail-fast --test fabric_api_audit -- --include-ignored "${skip[@]}" > "$out/audit.log" 2>&1
status=$?
grep -E "^test |^test result" "$out/audit.log"
test $status -eq 0 || fail "fabric_api_audit failed ($out/audit.log)"
# A renamed test would slip past its --skip or be dropped by it: exactly those two are left out.
grep -qE "^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored; 0 measured; $((${#skip[@]} / 2)) filtered out" \
  "$out/audit.log" || fail "a test other than the named ones did not run"
echo "gate_fabric_api_audit: ok"
