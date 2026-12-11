# Decaf pack memory per jar

**One shared Decaf host now adds 3.43 MiB RSS per additional jar from 50 to 200 slots, down from 9.10 MiB, with no slower startup (81.4 ms/slot against 84.5).** A 200-slot pack ends at 758 MiB instead of 2,164 MiB. Every answer stayed the same: the entrypoint and call counts match at every size, the CLI census of the 60 real jars is byte-identical, and no test expectation changed. The 3 MiB/slot target was **not reached**; [what is left](#what-is-left) says where the rest goes.

The harness, inputs and checkpoints are the ones [`pack-memory-slope.md`](pack-memory-slope.md) describes: release build, one shared server host, the first root seeded and the rest linked with `link_jar`, then global bootstrap and the server entrypoints.

## Before and after

Base is `3d378e6b8`, `main` (`8000a5e4b`, #707) plus the harness commits. Head is the pack-memory branch on it. Both binaries were built and run in one standard-4 agentbox, alternating base and head for each point, three fresh processes each. Cells are medians.

**Bootable series** (the 39 Fabric jars whose bootstrap completes, repeated with suffixed mod ids; byte-identical class files across replicas):

| Slots | Base loaded MiB | Head loaded MiB | Base final MiB | Head final MiB | Base total s | Head total s | Returned / failed, counted unknown (both) |
|---:|---:|---:|---:|---:|---:|---:|---|
| 10 | 180.1 | 58.7 | 185.7 | 63.7 | 0.370 | 0.318 | 5 / 3, 31 |
| 50 | 711.5 | 216.5 | 799.5 | 243.8 | 3.323 | 3.035 | 26 / 17, 67 |
| 200 | 1,864.4 | 682.3 | 2,164.4 | 757.9 | 16.001 | 15.248 | 102 / 71, 172 |
| **50 → 200 marginal** | 7.69 /slot | **3.11 /slot** | 9.10 /slot | **3.43 /slot** | 84.5 ms/slot | **81.4 ms/slot** | |

**Distinct series** (the same jars, but every replica class carries one extra unused `CONSTANT_Utf8`, so no two jars share a class file's bytes; see `prepare.py`'s `pool_suffixed`). It rules out savings that only come from replicas being identical:

| Slots | Base final MiB | Head final MiB | Base total s | Head total s |
|---:|---:|---:|---:|---:|
| 10 | 185.6 | 63.7 | 0.346 | 0.308 |
| 50 | 799.8 | 243.8 | 3.328 | 3.180 |
| 200 | 2,170.2 | 760.2 | 16.303 | 15.837 |
| **50 → 200 marginal** | 9.14 /slot | **3.44 /slot** | 86.5 ms/slot | **84.4 ms/slot** |

Interning shares equal text and equal Mixin metadata, but nothing shares a whole class or jar because its bytes match; the two series differing by 0.01 MiB/slot is the check.

## Per step

Each step is one commit, measured as it landed on the old base `92765b4d4` (before the merge train, whose entrypoint counts differ), median of three, bootable series. Every run printed the base's counts.

| Step | Commit | Final MiB/slot | Saved | 200-slot loaded / final MiB | ms/slot |
|---|---|---:|---:|---|---:|
| Base `92765b4d4` | | 9.07 | | 1,843.9 / 2,155.0 | 93.4 |
| 1. Right-size pools and annotation lists | Size constant pools and annotation lists exactly | 8.48 | 0.59 | 1,728.7 / 2,039.8 | 88.1 |
| 2. One copy of each class's bytes; bytecode as ranges | Share each parsed class's body and keep its bytes once | 8.34 | 0.14 | 1,461.3 / 1,785.8 | 77.8 |
| 3. Intern constant-pool UTF-8 | Intern constant-pool UTF-8 text across classes and jars | 6.40 | 1.94 | 1,102.6 / 1,426.8 | 87.3 |
| 4. Share resource payloads | Share each resource payload between the jar, host and linked tables | 6.40 | 0.00 marginal (−26.5 MiB at 10 slots, −68 MiB at 50 and 200) | 1,032.0 / 1,358.9 | 89.7 |
| 5. Intern Mixin class metadata | Intern each root's Mixin class metadata across runtime indexes | 5.28 | 1.12 | 1,033.0 / 1,129.7 | 92.9 |
| 6. Keep entries deflated until read | Keep class files and resources as the jar stored them until read | 4.55 | 0.73 | 895.8 / 986.4 | 87.5 |
| 7. Method and field names as pool text | Name methods and fields with the pool's interned text | 3.97 | 0.58 | 778.1 / 868.6 | 92.7 |

Step 2's marginal is small because the old `ClassFile::clone` into the linked table copied raw bytes only for first-wins classes, which the 10 → 50 interval already holds. It cut 254 MiB at 200 slots. Step 4's payloads are shared between the jar and the first-wins host and linked tables, so its saving is per distinct resource name and shows up as a constant.

After the rebase on the merge train, the 200-slot profile showed that `LinkedClassTable::link_services` read every resource of a linked jar to find its `META-INF/services/` files, which inflated every payload step 6 kept deflated (133 MB live at 200 slots). It now reads only those files; `link_service_file` ignored every other name, so the providers it seeds are the same. That fix is part of step 6's commit. On the merge-train base (`cddd565ad`) the steps without it measured 3.99 MiB/slot (separate sandbox), with it 3.43.

### Lazy class parsing (not done)

The brief's last step, parsing classes lazily, was not taken. Every class is parsed when the jar is read anyway: the parse errors and warnings are part of what a jar load reports, NeoForge `@Mod` and Mixin discovery read every class's annotations, and the per-root Mixin index visits every class. A lazy parse would move that work, not remove it, and would move diagnostics out of the load. Step 6 does the lazy part that saves memory without that risk: the class file's bytes stay deflated until something reads them.

## Where the memory is now

Heaptrack 1.5 raw trace of one 200-slot bootable run of head on the merge-train base (`cddd565ad`; `main` adds only the callback-dispatch stack fix, which moves no class or resource data), live bytes at process exit (after the final checkpoint), each allocation charged to its innermost Decaf source frame by [`sites.py`](../tools/pack-memory-slope/sites.py). The run reproduced the unprofiled counts. 704.2 MiB live in total.

| Owner | MiB | Share |
|---|---:|---:|
| Decoded constant-pool slots (`read_pool`) | 178.2 | 25.3% |
| Class files and resources kept deflated, as the jar stores them (`JarBytes::from_entry`) | 164.6 | 23.4% |
| Methods, fields, attributes and annotations | 91.2 | 13.0% |
| Entries kept plain: under 256 bytes, stored, or compressing by less than 1/8 | 58.5 | 8.3% |
| Interned pool text (interner, modified-UTF-8 decode, class names) | 43.6 | 6.2% |
| Entries inflated on first read (classes that run or that Mixin inspects, nested jars) | 40.2 | 5.7% |
| Mixin indexes and runtime caches | 39.7 | 5.6% |
| Parsed class bodies and jar maps | 33.7 | 4.8% |
| Everything else | 31.9 | 4.5% |
| Linked-class and linked-resource tables | 16.4 | 2.3% |
| Host-call history | 6.2 | 0.9% |

`sites.py --callers jar_bytes.rs:110` lists what inflated the 40.2 MiB: nested-jar selection at seeding, Mixin class inspection for the runtime index, and the interpreter loading classes it runs.

### What is left

- **Pool slots, 178 MiB.** `Cp` is 16 bytes: its UTF-8 variant holds an 8-byte `Arc`, so the tag pads to 16. Eight-byte slots need the text behind a 4-byte handle and `Long`/`Double` out of line, which touches every `Cp` match (about 320) and needs an arena that can free text when hosts drop. That alone is about 0.45 MiB/slot, enough for the 3 MiB target.
- **Kept class and resource bytes, 223 MiB with the plain ones.** The weaver, attribute readers and method bytecode read them. Dropping them would mean reopening the jar on demand, which changes what a deleted or replaced jar file does mid-run.
- **Method and attribute structures, 91 MiB.** Annotations and method records are still decoded eagerly; they are what the Mixin and NeoForge scanners read at load.

## Regression guard

[`fixture_pack_memory_per_jar.rs`](../crates/horizon-native-java/tests/fixture_pack_memory_per_jar.rs) loads one javac-built jar (12 classes, 288 methods, 24 data recipes, 24 asset models) sixteen times into a shared host and counts live heap with a counting global allocator. It bounds the bytes each jar past the fourth keeps: 256,698 on base `3d378e6b8` (the test fails there), 119,616 on head, bound 135,000. Reverting step 7 alone reads 146,328 and fails it. The debug-build counts are deterministic run to run.

## Correctness evidence

- The CLI census (`--json`, `--json --game-version 26.3 … server` and `--mixin-plans`) of the 40 Fabric and 20 NeoForge jars: all 180 outputs and their stderr and exit codes are byte-identical between base and head (`bench.sh LABEL census`, then `diff -r`).
- Admitted, refused, bootstrap, returned and failed entrypoints, injection errors, logged calls and invocations, and counted unknown calls are identical at 10, 50 and 200 slots in both series.
- The integration suite passes with no expectation edited. The test-tree diff is the new guard plus three tests whose `method.code` reads became `.as_deref().unwrap().to_vec()`, a type-only change.
- Debug builds re-inflate every entry kept deflated as the jar loads and assert it equals what zip's reader gave, so the whole test suite checks the kept bytes. A later inflation goes through zip's own stream reader, which checks the entry's CRC-32, and asserts the length.

## Reproduce

In the agentbox checkout, with the corpus tarballs in agentbox storage under `pack-memory/`:

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
unset RUST_MIN_STACK
bash tools/pack-memory-slope/bench.sh LABEL census   # 10/50/200 × 3 for both series, plus the census
python3 tools/pack-memory-slope/table.py scratch/out/LABEL
bash tools/pack-memory-slope/profile.sh LABEL bootable200   # heaptrack raw trace → sites.txt
python3 tools/pack-memory-slope/sites.py --callers jar_bytes.rs:110 /root/trace.raw.gz \
  target/release/examples/pack-memory-slope
cargo test --locked -p horizon-native-java --test fixture_pack_memory_per_jar -- --nocapture
```
