# Decaf pack memory and startup

> These are the measurements at base `92765b4d4`, before the per-jar memory work. [`pack-memory.md`](pack-memory.md) has the results after it (3.43 MiB/slot).

**One shared Decaf host added 9.07 MiB RSS and 94.1 ms per additional jar from 50 to 200 slots.** Of that growth, 7.60 MiB and 48.0 ms per jar were already present at the load-only checkpoint. The 200-slot process reached 2,154.9 MiB (2.10 GiB) after attempting 173 server entrypoints in 17.95 s. These are repeated real jars with shared class names. The 200-distinct-mod slope is **not measured**.

## Shared-host scaling

Release build, median of three fresh processes per point. This series cycles through the 39 Fabric jars for which global bootstrap completed at every size. “Returned / failed” counts individual entrypoint attempts. Client-only jars can add to RSS without a server entrypoint.

| Jar slots | Loaded RSS (MiB) | After entrypoints (MiB) | Load time (s) | Total (s) | Returned / failed | Counted host calls |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 4.5 | 4.5 | 0.00010 | 0.00012 | 0 / 0 | 0 |
| 10 | 177.9 | 185.3 | 0.342 | 0.406 | 7 / 1 | 35 |
| 50 | 704.0 | 794.6 | 2.213 | 3.829 | 37 / 6 | 95 |
| 200 | 1,843.9 | 2,154.9 | 9.407 | 17.950 | 140 / 33 | 264 |

The average subtracts the empty-process checkpoint and divides by all slots. The marginal subtracts the preceding row and divides by the number of added slots. Each calculation uses unrounded checkpoint medians.

| Interval | Marginal loaded MiB/slot | Marginal final MiB/slot | Marginal total ms/slot | Average loaded MiB/slot at endpoint | Average final MiB/slot at endpoint | Average total ms/slot |
|---|---:|---:|---:|---:|---:|---:|
| 0 → 10 | 17.34 | 18.08 | 40.6 | 17.34 | 18.08 | 40.6 |
| 10 → 50 | 13.15 | 15.23 | 85.6 | 13.99 | 15.80 | 76.6 |
| 50 → 200 | 7.60 | **9.07** | **94.1** | 9.20 | **10.75** | 89.8 |

### HotSpot comparison

| 50 → 200 marginal | RSS (MiB/slot) | Time (ms/slot) | What the clock includes |
|---|---:|---:|---|
| Decaf shared host, 39-source series | 7.60 | 48.0 | Parse roots and link them |
| Decaf shared host, same series | 9.07 | 94.1 | Above, bootstrap and entrypoint attempts |
| Decaf shared host, full 40-source series | 7.37 | 47.6 | Parse roots and link them, before the bootstrap gate |
| HotSpot spike, 40 sources | 2.98–3.39 | 253–398 | Eager class loading and reflection linking under separate loaders |

The spike measured 1.8–1.9 MiB/slot of metaspace, with 748.4–973.6 MiB RSS and 54.0–78.0 s total for 200 slots across its reported configurations. It did not execute pack entrypoints in this experiment. The difference in work and the two class-loader arrangements limit the comparison. HotSpot RSS after those entrypoints and Decaf RSS under isolated class loaders are **not measured**. The source is `git show ed71cced405639c3465951f87668d0d27d90c6bf:docs/spikes/decaf-on-hotspot.md`, §5.

## All 60 original jars and the oracle set

The original pure-60 set reached 858.5 MiB after load. Global bootstrap then threw in Servux's `MixinSharedConstants#servux_enableServerDevelopmentMode`, at `StringUtils#getModVersionString +62` calling `Version.getFriendlyString()` on null. The 50-slot prefix of the full 40-source Fabric series hit the same failure. The 200-slot full series, which repeats the mixin sources, completed the normal bootstrap gate. The runtime counts ambiguous bootstrap mixin ordering across sources. The run did not trace which decision changed for that callback.

| Shared-host input | Parsed / admitted | Loaded MiB | End MiB | Load / total (s) | Entrypoints returned / failed |
|---|---:|---:|---:|---:|---|
| Full Fabric, 10 slots | 10 / 10 | 178.0 | 185.5 | 0.348 / 0.409 | 7 / 1 |
| Full Fabric, 50 slots | 50 / 50 | 716.7 | 753.0 | 2.346 / 2.576 | Bootstrap stopped, 0 attempted |
| Full Fabric, 200 slots | 200 / 200 | 1,822.3 | 2,144.0 | 9.491 / 18.218 | 137 / 38 |
| Pure 60, original 40 Fabric + 20 NeoForge | 60 / 59 | 858.5 | 908.7 | 2.931 / 3.283 | Bootstrap stopped, 0 attempted |
| Oracle, 10 original NeoForge | 10 / 10 | 142.1 | 150.9 | 0.316 / 0.389 | 3 / 7 |
| Full Fabric, 50 slots, diagnostic continuation | 50 / 50 | 716.6 | 807.6 | 2.387 / 4.094 | 36 / 7 |
| Pure 60, diagnostic continuation | 60 / 59 | 858.4 | 985.8 | 2.978 / 5.797 | 43 / 9 |

For the two stopped rows, ordinary post-entrypoint RSS is **not measured**. The end column is the RSS after refusal. The diagnostic rows are separate sets of three fresh processes. They measure what the entrypoint attempts cost if the harness continues on the partially bootstrapped host.

### Sunrise's host layout

This separate control runs in one process with Sunrise's per-jar hosts and dependency selection. RSS includes all parsed roots at these startup checkpoints. The headless harness stops before the later game lifecycle.

| Input | Prepared hosts | Loaded MiB | End MiB | Load / total (s) | Entrypoints returned / failed |
|---|---:|---:|---:|---:|---|
| 10 Fabric, same first ten | 7 | 110.1 | 126.4 | 0.246 / 0.284 | 7 / 1 |
| 50 Fabric, 39-source series | 34 | 466.3 | 501.2 | 1.334 / 1.755 | 36 / 4 |
| 200 Fabric, 39-source series | 123 | 1,744.2 | 1,841.2 | 4.815 / 6.604 | 138 / 10 |
| Full Fabric, 200 slots | 120 | 1,710.6 | 1,799.6 | 4.740 / 6.471 | 135 / 10 |
| Pure 60 | 39 | 561.8 | 573.0 | 1.686 / 1.821 | Bootstrap stopped, 0 attempted |
| Oracle 10 | 10 | 133.6 | 141.3 | 0.313 / 0.368 | 3 / 7 |

The 39-source control added 8.52 MiB/slot after preparation and 8.93 MiB/slot after entrypoints from 50 to 200. Its total-time marginal was 32.3 ms/slot. At N=200 the control prepared 123 hosts for 200 parsed roots. This count matters when comparing its entrypoint work to the shared host.
## What occupies memory

A separate release build used a counting wrapper around Rust's system allocator. After the last RSS checkpoint it dismantled the live pack, one owner at a time. The rows below measure net requested bytes released, including vector capacity, map nodes and owned payloads. The class rows include the root maps and the first-wins linked class table. Shared allocations are attributed to the owner that released the last reference. The measured parts sum to the change in the allocator counter before and after teardown. Allocator rounding and retained pages, executable mappings and stacks are outside that counter. Their individual RSS contributions were **not measured**.

Medians of three, MiB. The 10 / 50 / 200 columns use the bootstrap-completing series. Pure 60 is its ordinary stopped run.

| Disjoint owner | 10 slots | 50 slots | 200 slots | Pure 60 |
|---|---:|---:|---:|---:|
| Parsed root classes | 53.61 | 269.04 | 1,115.57 | 339.85 |
| Parsed linked classes, including selected nested classes | 49.76 | 219.37 | 219.36 | 250.24 |
| Resource indexes, resource bytes and data layers across roots, host and links | 41.17 | 118.97 | 259.76 | 138.49 |
| Other root state, including per-root caches and metadata | 1.78 | 65.66 | 256.77 | 2.85 |
| Other linked-table state | 0.65 | 3.83 | 15.00 | 4.98 |
| Other `StdHost` records and collections, including persistent class state | 0.45 | 2.28 | 4.31 | 0.42 |
| Host-call history, both method and invocation vectors plus posted events | 0.36 | 2.74 | 11.42 | 0.09 |
| Interpreter's persistent `JavaHeap` | 0.08 | 0.60 | 0.84 | 0.00 |
| **Total released** | **147.86** | **682.48** | **1,883.03** | **736.91** |

At N=200 the host itself owned another 34.67 MiB in resource maps, already in the resource row. Its 22,224 logged methods and 22,224 invocation records consumed 11.42 MiB together with posted events. Of the 256.77 MiB in other root state at N=200, 254.00 MiB belonged to the per-root runtime lookup caches. At N=50 those caches occupied 65.02 MiB. The 60-jar run had zero bytes in the persistent `JavaHeap` at its bootstrap stop. Static fields and modeled Java collections live in host tables and are charged there. The effect of #694 on this workload was **not measured**. The benchmark base predates that change.

### Three largest allocation groups at N=200

These are disjoint groups within the 1,883.03 MiB released. Proposed savings and the resulting startup times were **not measured**.

1. **Decoded constant pools, 654.22 MiB.** The fixed-size `Cp` slots occupied 433.11 MiB and their owned UTF-8 strings occupied 221.11 MiB. At N=200, 115.15 MiB of the root slot arrays was unused capacity. The linked arrays had zero spare slot capacity. First test right-sizing the vector to the validated class-file count. A compact tagged entry could hold offsets into immutable class data. Resolve and cache modified UTF-8 on demand, preserving the existing inexact-string handling. Share parsed class data between a root and the linked table. [Class representation and pool reader](../crates/horizon-native-java/src/lib.rs)
2. **Raw class bytes, 381.80 MiB.** Every parsed class retains its original bytes while methods own decoded structures, including copies of bytecode. Keep one immutable backing per class, including when linked, and use ranges into it for method code. A lazy method representation still needs to support later callbacks, exception tables and weaving. Method structures and their contents accounted for a separate 177.62 MiB. [Class parser and method reader](../crates/horizon-native-java/src/lib.rs)
3. **Resources and their indexes, 259.76 MiB.** Roots owned 190.27 MiB, the host 34.67 MiB and linked-resource tables and data layers 34.81 MiB. Share immutable payloads across these owners while preserving their separate path lookups, data-layer order and size limits. Test deferring inflation of ordinary resources until first access. [Linked resources and data layers](../crates/horizon-native-java/src/linked_resources.rs)

The **full 40-source series** at N=200 changes third place. Decoded pools occupied 651.78 MiB and raw class backing 380.81 MiB. Per-root runtime lookup caches occupied **255.39 MiB**, followed by resources at 251.58 MiB. Test sharing immutable linked-class mixin metadata across roots, keeping each root's side, configuration, loader precedence and failure decisions in its own cache. [Runtime cache keys and mixin indexes](../crates/horizon-native-java/src/interface_mixins.rs)

### Allocation sites at 50 slots

Heaptrack 1.5.0 recorded a separate 50-slot shared-host run through process exit. It counted **24,743,358 allocations, 19,548,116 frees and 5,195,242 live allocations totaling 683.35 MiB**. All 50 roots linked. The run reproduced the unprofiled outcomes (37 returned, 6 failed, 95 counted unknown calls). Independent typed teardown counted 683.36 MiB live at its corresponding checkpoint. Timings above come from unprofiled runs.

| Innermost Decaf allocation site | Live MiB | Share |
|---|---:|---:|
| `read_pool` grows the decoded slot vector, `lib.rs:44340` | 92.61 | 13.55% |
| `ClassFile::parse_with_warnings` copies the raw class, `lib.rs:21551` | 76.09 | 11.13% |
| `ClassFile::clone` copies raw backing, `lib.rs:21480` | 67.37 | 9.86% |
| `ClassFile::clone` copies pool slots, `lib.rs:21472` | 55.89 | 8.18% |
| `NativeJar::read` retains resource bytes, `lib.rs:24483` | 48.99 | 7.17% |
| Modified UTF-8 decoder allocates text, `modified_utf8.rs:75` | 44.05 | 6.45% |
| Cloning parsed `Cp::Utf8` owns another string, `lib.rs:22090` | 38.85 | 5.69% |
| Linked resource table copies a payload, `linked_resources.rs:34` | 34.02 | 4.98% |
| Host classpath resource merge copies a payload, `lib.rs:5754` | 33.77 | 4.94% |
| Mixin index inserts per-class metadata, `interface_mixins.rs:3272` | 18.90 | 2.77% |
| All other sites | 172.81 | 25.29% |

The sandbox killed Heaptrack's stock symbol reader at its memory limit. The completed measurement uses Heaptrack's **raw** allocation/free records, executable mapping and stack IDs. The analyzer matches outstanding addresses at exit, resolves the distinct live return addresses with GNU `addr2line` against the exact binary's line tables, and charges each allocation once to its innermost Decaf source frame. It accounted for every live byte, including 27,769 bytes with no runtime source frame in “all other sites”. The interrupted trace supplied none of the table. [Raw trace analyzer](../tools/pack-memory-slope/sites.py)

## What ran in one process

A Decaf invocation borrows a jar's classes and constructs a temporary Rust `Runtime`. Its persistent heap, class state and call records live on `StdHost`. The **shared** experiment seeds the first root on one server host with game version 26.3, links every later root with `host.link_jar`, and keeps every parsed root until the final RSS read. The roots and their selected nested dependencies share this host for bootstrap and entrypoints. Every accepted root supplies its own entrypoint bytecode. The classpath is first-wins for duplicate linked class names. The primary loader context, initialized classes, registrations, and heap are shared. This is a pack-size experiment in the census execution model.

The **Sunrise layout control** follows the server's dependency plan, filters missing dependencies and roots without a server entrypoint, seeds one host per eligible jar, links its declared siblings, joins the common IMC bus, and runs bootstrap across all prepared hosts. The control reads jar bytes one at a time. It holds the parsed folder and prepared hosts through the entrypoint checkpoint. Full Sunrise server RSS, later NeoForge lifecycle events, game-hook registration, and steady-state residency after refused roots are dropped were **not measured**. [Sunrise loader](../mod/src/content.rs) · [Server entrypoint driver](../mod/src/lib.rs) · [Census driver](../crates/horizon-native-java/src/main.rs)

Both layouts use `role_entrypoints(false)`, the same 30-second per-stage budget as Sunrise, Fabric main then server or the eligible NeoForge constructors, and subscriber injection after at least one successful entrypoint for that root. An entrypoint failure is recorded and later entries are attempted. An ordinary bootstrap failure prevents all entrypoints. The explicitly named `shared-diagnostic` run records that failure and then attempts entrypoints on the resulting host. A returned entrypoint can still have counted unknown calls.

### Inputs and checkpoints

- The 40 Fabric inputs are byte-identical to all 40 jars in the HotSpot spike's corpus archive (checked by filename and SHA-256). Each list uses case-sensitive filename order. The full-corpus series takes the first 10, then the 40 plus the first 10 again, then five passes over the 40.
- The bootstrap-completing series omits `servux-fabric-26.3-0.12.3.jar`. Its 200 slots are five passes over the remaining 39 plus their first five again. Its 50 slots are the 39 plus the first 11. Both series start with the same 10.
- Every repeated root is a separately read ZIP file. The preparer suffixes the Fabric root ID and any provided aliases with `_r2`, `_r3`, and so on, and serializes that JSON again. A literal newline in Entity Model Features' metadata description becomes a JSON escape in its replicas. Class files, nested jars, dependency declarations, embedded mod-ID strings and other entry payloads retain their original bytes. Root class parsing recurs for every slot. Linked classes with the same name resolve first-wins and nested candidates can be deduplicated. A pack of 200 distinct mod binaries was **not measured**.
- The pure-60 run uses the original 40 Fabric jars followed by all 20 original NeoForge jars. The separate oracle run uses the 10 original NeoForge oracle jars. Both sets use their original metadata. The pure set contains two builds that claim the Fabric ID `collective`. Shared linking refused the second, `collective-26.3.0-8.82.jar`. Its parsed bytes remain in the RSS and its entrypoints are skipped.
- Each row uses three fresh processes on the standard-4 agentbox (4 vCPU, 12 GiB), an ordinary Cargo release build of base `92765b4d4`, and the system allocator. Both RSS columns read Linux `VmRSS` in KiB and divide by 1024 for MiB. “Loaded” is after root parsing and linking, before global bootstrap. “End” is after bootstrap and the entrypoint pass, before teardown. The in-process clock starts after reading the manifest, before opening any jar. Total includes per-slot RSS sampling and diagnostic writes. A cold disk cache was **not measured**. Peak RSS was **not measured**.

## Reproduce

Run these commands in the agentbox checkout. Put the 40 and 20 original jars under `scratch/corpus/fabric` and `scratch/corpus/neoforge`, respectively, and the ten oracle jars under `scratch/oracle`. The preparer writes synthetic copies and ordered manifest files under `scratch/inputs`.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
unset RUST_MIN_STACK
python3 tools/pack-memory-slope/prepare.py scratch/corpus scratch/oracle scratch/inputs
cargo build --locked --release -p horizon-native-java --example pack-memory-slope
bin=target/release/examples/pack-memory-slope
mkdir -p scratch/results
for mode in shared sunrise; do
  for point in empty bootable10 bootable50 bootable200 fabric10 fabric50 fabric200 pure60 oracle10; do
    for rep in 1 2 3; do
      "$bin" "$mode" "scratch/inputs/$point.txt" \
        > "scratch/results/$mode-$point-$rep.tsv" 2> "scratch/results/$mode-$point-$rep.err"
    done
  done
done
# For the two stopped cases, repeat with mode shared-diagnostic for a forced entrypoint pass.
```

Each `sample` row is stage, slot, current RSS in KiB and elapsed microseconds. The footer lists admitted roots, refused roots, bootstrap success (1 or 0), returned entrypoints, failed entrypoints, subscriber-injection problems, logged methods, logged invocations and counted unknown calls. For the per-jar-host control, admitted means a host was prepared. Stderr names each failed entrypoint or bootstrap callback.

For the N=50 allocation sites, install Debian's `heaptrack`. For ownership accounting, the helper builds a private copy of the same runtime so it can take apart its private maps at the final checkpoint.

```sh
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo build --locked --release \
  -p horizon-native-java --example pack-memory-slope
objcopy --strip-debug "$bin" scratch/pack-symbols
heaptrack --raw -o scratch/pack50 scratch/pack-symbols shared scratch/inputs/bootable50.txt
python3 tools/pack-memory-slope/sites.py scratch/pack50.raw.gz "$bin"
python3 tools/pack-memory-slope/ownership.py
cargo build --locked --manifest-path scratch/ownership-build/Cargo.toml --release \
  -p horizon-native-java --example pack-memory-slope
scratch/ownership-build/target/release/examples/pack-memory-slope shared scratch/inputs/bootable200.txt
```

## Validation

Commands ran in agentbox `decaf-pack-slope` with the JDK 25 and Cargo paths exported and `RUST_MIN_STACK` unset.

| Check | Result |
|---|---|
| `python3 tools/vendor.py` and `python3 tools/vendor.py --check` | 340 files matched |
| `cargo fmt --check` and `find mod/src -maxdepth 1 -name '*.rs' -print0 \| xargs -0 rustfmt --edition 2024 --check --config skip_children=true` | Passed |
| `cargo clippy --locked --all-targets -- -D warnings` | Passed |
| `cargo test --locked -p horizon-native-java --lib` | 762 passed, 0 failed, 6 ignored |
| `cargo test --locked --no-fail-fast -p horizon-native-java --tests` | 2,168 passed, 0 failed, 17 ignored across 423 binaries. All 421 integration targets ran (1,395 passed, 0 failed, 11 ignored) |
| `cargo build --profile fast --locked -p horizon-native-java -p horizon-jvm` | Passed |
| `python3 -m unittest tests.test_real_mod_corpus tests.test_real_mod_fixtures` | 27 run, 0 failed, 1 skipped |
| `python3 -m unittest discover -s tests` | 357 run, 0 failed, 4 skipped |

`git diff --stat 92765b4d4..HEAD -- crates/horizon-native-java/tests` produced no output. The harness uses the existing interpreter and loader behavior.
