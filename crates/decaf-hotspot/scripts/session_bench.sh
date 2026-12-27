# Time the calls a mod makes most, on generated shims through the model session
# (docs/hotspot/bridge.md, "Generated shims through the model session").
#
# Run in agentbox from the checkout root, after `scripts/build.sh` has built this tree:
#   bash crates/decaf-hotspot/scripts/session_bench.sh [BEFORE_DIR]
#
# Each case is its own process (tools/session_bench/probe/SessionBench.java), on both stub ABIs:
# boxed (this tree's `scripts/build.sh` shims) and lane (H3's artifact, SHIM_RELEASE). With
# BEFORE_DIR, another checkout already built with its own `scripts/build.sh` is timed too, in the
# same rounds and interleaved with this tree, so both see the same worker load. Every process is
# pinned to one CPU. The table is the median of ROUNDS processes per tree, ABI and case.
set -uo pipefail
cd "$(dirname "$0")/../../.."
root=$PWD
tools=crates/decaf-hotspot/tools/session_bench
out=${SESSION_BENCH_OUT:-/root/session-bench}
if test -z "${SUMMARY_ONLY:-}"; then rm -rf "$out"; fi
mkdir -p "$out"
# The lane ABI's release. H2's `977250daa-h2` is the only release generated with lane stubs
# (`Bridge.invokeN`/`objectN`); the pinned board and pack releases (`fdcd7c055` for Fabric,
# tools/hotspot_parity.py's SHIM_ARCHIVES) are boxed, so they are this tree's own `boxed` row,
# never a lane default. The archive is checked against its recorded SHA-256 (docs/hotspot/
# shims.md, "Pinned releases"); another SHIM_RELEASE is taken as given.
release=${SHIM_RELEASE:-977250daa-h2}
lane=$root/scratch/session-bench-shims/$release
if ! test -f "$lane/shims.jar"; then
  mkdir -p "$lane"
  curl -fsSL -H "Authorization: Bearer $AGENTBOX_CACHE_TOKEN" \
    "$AGENTBOX_STORAGE_URL/decaf-hotspot-shims/$release/fabric.tgz" -o "$lane/fabric.tgz" || exit 1
  if test "$release" = 977250daa-h2; then
    echo "f941fe299f14bd2a790540980c1e668f736f9516b3b662739c531af8a03fa652  $lane/fabric.tgz" \
      | sha256sum -c --quiet - || exit 1
  fi
  tar xzf "$lane/fabric.tgz" -C "$lane" && rm "$lane/fabric.tgz" || exit 1
fi
libs=$(ls "$root"/scratch/libs/*.jar | tr '\n' ':')
cases=${CASES:-getXHost getXJar containsKeyDefaulted containsKeyRegistry getPath getGameDir getString literal fromNamespaceAndPath}
rounds=${ROUNDS:-3}
trees="after=$root"
if test -n "${1:-}"; then trees="before=$1 $trees"; fi
opts="-Xss8m -XX:+UseSerialGC -Xmx640m --enable-native-access=ALL-UNNAMED"
export LD_LIBRARY_PATH=/opt/jdk25/lib/server

# One probe jar per ABI and case, compiled against that ABI's shims. The jars are the same for
# every tree.
for abi in boxed lane; do
  case $abi in
    boxed) shims=$root/scratch/build/shims-fabric.jar ;;
    lane) shims=$lane/shims.jar ;;
  esac
  mkdir -p "$out/$abi/stubs"
  javac --release 25 -cp "$shims:$libs" -d "$out/$abi/stubs" $(find "$tools/stubs" -name '*.java') || exit 1
  for c in $cases; do
    mkdir -p "$out/$abi/$c/classes"
    sed "s/@@CASE@@/$c/" "$tools/probe/SessionBench.java" > "$out/$abi/$c/SessionBench.java"
    javac --release 25 -cp "$out/$abi/stubs:$shims:$libs" -d "$out/$abi/$c/classes" \
      "$out/$abi/$c/SessionBench.java" || exit 1
    printf '{"schemaVersion":1,"id":"session-bench","version":"1","entrypoints":{"main":["probe.SessionBench"]}}' \
      > "$out/$abi/$c/classes/fabric.mod.json"
    (cd "$out/$abi/$c/classes" && jar cf "$out/$abi/$c.jar" .)
  done
done

for round in $(seq "$rounds"); do
  if test -n "${SUMMARY_ONLY:-}"; then break; fi
  for tree in $trees; do
    label=${tree%%=*}
    dir=${tree#*=}
    bin=$dir/crates/decaf-hotspot/target/release/decaf-hotspot
    for abi in boxed lane; do
      case $abi in
        boxed) facts=$dir/crates/decaf-hotspot/facts/fabric.txt; shims=$dir/scratch/build/shims-fabric.jar
               export DECAF_SPIKE_FACTS=1 ;; # spike facts, no release header (realpack-r13)
        lane) facts=$lane/facts.txt; shims=$lane/shims.jar; unset DECAF_SPIKE_FACTS ;;
      esac
      for c in $cases; do
        DECAF_JVM_OPTS="$opts" taskset -c 3 unshare -rn "$bin" run --facts "$facts" \
          --cp "$dir/scratch/build/classes:$shims:$libs" --kind fabric "$out/$abi/$c.jar" \
          > "$out/$label-$abi-$c-$round.json" 2> /dev/null
      done
    done
  done
done

python3 - "$out" "$rounds" "$trees" "$cases" <<'PY'
import re, statistics, sys
out, rounds, trees, cases = sys.argv[1], int(sys.argv[2]), sys.argv[3].split(), sys.argv[4].split()
labels = [t.split('=', 1)[0] for t in trees]
print('ns per call, median of %d processes (min-max)' % rounds)
print('%-22s' % 'case' + ''.join('%26s' % f'{label} {abi}' for abi in ('boxed', 'lane') for label in labels))
for case in cases:
    row = '%-22s' % case
    for abi in ('boxed', 'lane'):
        for label in labels:
            values = []
            for i in range(1, rounds + 1):
                # The report is the first line; the timing is the entrypoint's failure message.
                try:
                    text = open(f'{out}/{label}-{abi}-{case}-{i}.json').read()
                except OSError:
                    continue
                found = re.search(r'SESSION_BENCH \S+ (\d+)', text)
                if found:
                    values.append(int(found.group(1)))
            cell = f'{statistics.median(values):,.0f} ({min(values):,}-{max(values):,})' if values else 'no result'
            row += '%26s' % cell
    print(row)
PY
