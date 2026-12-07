# Decaf-on-HotSpot Optimisation Plan

*Measured 2026-12-07 on `hotspot` base `bc32fd243` (H3 shims `70d9b323f`, JDK 25.0.4.1, `lowmem` profile) in agentbox `decaf-hs-optplan` (`standard-4`: 4 vCPU, 12 GiB RAM, 20 GB disk), and referenced against the cytonic real-Fabric comparison in [`scale.md` (`origin/hotspot` `161c5783c`)](scale.md).*

## 1. Executive Summary

The real-Fabric benchmark (`scale.md`, "Against vanilla Fabric", cytonic, `lowmem`) sets the memory bar Decaf-on-HotSpot has to clear:

- On the **84-mod pack** (the largest pack real Fabric accepts; the 50- and 200-mod harness packs include relocated replicas that real Minecraft refuses for duplicate packets/configs/registries), real Fabric 0.20.1 + Minecraft 26.3 takes **310.4 MiB RSS at mod init** and **396.4 MiB RSS at `Done` with a loaded world** (0-mod floor: **265.5 MiB** init / **339.3 MiB** `Done`).
- **Marginal cost per mod (`32 → 84`, +52 accepted mods):** real Fabric adds **0.09 MiB/mod** and **6.6 ms/mod**. At base `bc32fd243`, Decaf's mod layer alone adds **0.54 MiB/mod** (agentbox post-trim; **0.55 MiB/mod** cold on cytonic) and **16.7–18 ms/mod** — **6.0× worse per mod on memory** — while starting from a **304.7 MiB pre-trim / 223.4 MiB post-trim** fixed floor at 10 mods before Sunrise runs a tick.

Profiling (`smaps_rollup`, `malloc_info`, `heaptrack`, HotSpot NMT, agent HPROF, `perf`, JFR, `-Xlog:class+load`) explains **100% of both gaps**:

1. **Why Decaf's per-mod memory slope is 6× worse than real Fabric:** **80–84% of Decaf's per-mod RSS slope comes from Rust-side `horizon-native-java` resolve** (`+0.454 MiB/mod` out of `+0.541` on `32 → 84`; `+1.713 MiB/mod` out of `+2.133` on `50 → 200`), which real Fabric never runs. `NativeJar` loads every `.class` entry (`100.0 MiB` compressed at 200 mods) and every resource (`60.7 MiB`, of which **`53.58 MiB` [88.3%] is client-only `assets/`** while `data/` is `0.20 MiB`) into RAM via `JarBytes`, eagerly parses all 67,187 classes across 4 threads (peaking at `626 MiB` malloc), and then leaves 56,641 of them `dormant` (`linked_revived == 0` on every pack). The surviving `JarBytes` and 3×-duplicated class-name keys pin **`224.6 MiB` of dead glibc multi-arena fragmentation RSS** (`388.8 MiB` free bytes across 6 arenas) that `malloc_trim(0)` cannot reclaim.
2. **Why Decaf's fixed floor started at 305 MiB pre-trim / 223 MiB post-trim (10 mods):**
   - **~115 MiB transient Java allocation spike** from `ModClassLoader` loading all of `facts.txt` into a single `String` + `split("\n")` and `ClassInputs`/`RewriteCache` hashing whole jars as `byte[]`, inflating SerialGC heap commitment to `109–124 MiB` (this also caused the mysterious 88 MiB RSS swing at 23 mods noted in `scale.md`).
   - **~52 MiB** of Rust `Facts` + `Routes` (~180k heap-allocated `String`s from `facts.txt`).
   - **~39 MiB** bare JDK 25 floor (`libjvm.so` 16.1 + default CDS 14.3 + `decaf-hotspot` binary 16.4 - overlap) + **~14.2 MiB** baseline Java live heap (`ZipFile$Source` CENs 5.3 + `ShimFields` 4.1 + `RewriteCache` 1.4 + runtime).
3. **What the five prototype commits on `hotspot-optplan` already delivered** (all inside `crates/decaf-hotspot/`, without touching `horizon-native-java`, verified at **70 / 70 jars, 0 parity differences**):
   - **10 mods warm:** RSS **`304.2 → 152.1 MiB` (−152.1 MiB, −50.0%)**, post-trim **`223.0 → 153.1 MiB` (−69.9 MiB)**, time **`1,244.9 → 1,027.7 ms` (−217.2 ms)**.
   - **84 mods warm (real-Fabric accepted):** RSS **`389.0 → 226.0 MiB` (−163.0 MiB, −41.9%)**, post-trim **`313.8 → 226.7 MiB` (−87.1 MiB)**, HWM **`389.0 → 226.8 MiB` (−162.2 MiB)**, time **`3,230.7 → 2,708.0 ms` (−522.7 ms)**, live Java heap **`28.4 → 15.0 MiB` (−47.2%)**.
   - **200 mods warm:** RSS **`664.5 → 576.1 MiB` (−88.5 MiB)**, post-trim **`665.6 → 565.0 MiB` (−100.6 MiB)**, HWM **`696.3 → 578.8 MiB` (−117.5 MiB)**, live Java heap **`68.9 → 29.1 MiB` (−39.8 MiB, −57.8%)**, time **`8,422.9 → 7,389.2 ms` (−1,033.7 ms, −12.3%)**.
   - **Steady-state & bridge:** `session_bench` `fromNamespaceAndPath` **`−36.5%` boxed / `−17.2%` lane**, `literal` **`−23.7%` / `−16.3%`**, `getGameDir` **`−19.4%` / `−22.7%`**; Collective `onWorldTick` **`1,130.4 → 944.6 ns` (−16.4%)** (`fired_from_rust` `1,391.1 → 1,130.6 ns`, −18.7%); 70-jar parity board median peak RSS **`218.8 → 138.4 MiB` (−80.4 MiB)**.
4. **How to finish the job:** Landing Items **#1–#2** in `horizon-native-java` (disk-backed `JarBytes::FileSlice` + lazy class parsing + server-side `assets/` skip + post-resolve `LinkedClassTable` drop) removes the remaining Rust per-mod mountain, cutting Decaf's `32 → 84` slope to **~0.06 MiB/mod (below real Fabric's 0.09 MiB/mod)**, 84-mod total RSS to **~135 MiB** (vs real Fabric's 310 MiB init / 396 MiB `Done`), and 200-mod RSS to **~195 MiB**.

---

## 2. Baseline Measurements & Methodology

All sandbox measurements ran in agentbox `decaf-hs-optplan` (`standard-4`, 4 vCPU, 12 GiB RAM) under `unshare -rn`, `DECAF_JVM_PROFILE=lowmem`, pinned H3 shims `70d9b323f` (`facts.txt` 22.92 MiB, `shims.jar` 19.39 MiB, 20,791 shim classes), runtime libs (`34.03 MiB`, 23 jars), and `rt.jar` (`0.35 MiB`). Pack manifests match `tools/hotspot_pack_bench.py` (`10, 23, 50, 200`) plus the exact real-Fabric accepted subsets (`32` from 50, `84` from 200). All prototype before-vs-after runs interleaved `before` (`/root/before`, built at `bc32fd243`) and `after` in the same sandbox, taking the **median of 3 processes** and asserting identical `entrypoints`, `failed`, `counted`, and `registrations` counts.

### Baseline Pack Matrix (`bc32fd243`, `lowmem`, warm rewrite cache, agentbox)

| Pack | Jars (root+JiJ) | Total ms | Resolve ms | Open ms | Entry ms | RSS post-resolve MiB | RSS post-entry MiB | RSS post-trim MiB | Peak HWM MiB | Heap comm MiB | Heap live MiB | Metaspace MiB | Loaded classes | Malloc live MiB |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **10** | 10 + 1 | 1,232.0 | 277.5 | 469.1 | 357.3 | 89.48 | 304.71 | 223.39 | 304.71 | 109.16 | 14.22 | 13.25 | 3,906 | 124.23 |
| **23** | 23 + 8 | 2,125.8 | 588.0 | 566.8 | 836.9 | 122.25 | 358.06 | 281.34 | 358.06 | 120.22 | 25.27 | 18.88 | 5,209 | 144.73 |
| **32*** | 32 + 12 | 2,264.9 | 664.6 | 546.3 | 933.9 | 126.51 | 364.71 | 287.28 | 364.71 | 121.92 | 25.94 | 19.19 | 5,299 | 146.87 |
| **84*** | 84 + 27 | 3,132.3 | 1,280.2 | 696.4 | 1,008.7 | 150.13 | 389.89 | 315.40 | 389.89 | 123.97 | 29.28 | 20.62 | 5,743 | 160.34 |
| **50** | 50 + 16 | 3,197.4 | 1,129.3 | 711.3 | 1,206.3 | 180.12 | 353.28 | 353.67 | 426.21 | 51.87 | 32.61 | 22.50 | 6,331 | 174.71 |
| **200** | 200 + 68 | 8,415.2 | 4,101.9 | 1,213.5 | 2,952.0 | 437.03 | 673.04 | 673.68 | 696.28 | 84.84 | 72.27 | 41.25 | 12,052 | 304.94 |

*\*32 and 84 are the exact subsets real Fabric 0.20.1 + MC 26.3 accepts from the 50- and 200-mod harness packs (`scale.md`). Note the non-monotonic jump in `Heap comm` between N=84 (`123.97 MiB`) and N=50 (`51.87 MiB`): on 10/23/32/84, SerialGC never ran a full GC after the `ModClassLoader` `facts.txt` spike, leaving ~95 MiB of dead garbage committed until `trim_heap()`; on 50/200, heavier allocation triggered a full GC before exit (`HWM 426.2 → RSS 353.3`).*

---

## 3. Fixed-Floor Memory Breakdown (`bc32fd243`, `lowmem`)

### A. Bare HotSpot Floor (`decaf-hotspot bare`, `lowmem`)

- Process before `JNI_CreateJavaVM`: **3.85 MiB** RSS (`decaf-hotspot` text/rodata + libc).
- After `JNI_CreateJavaVM` (`18.0 ms` create, `0.12 ms` first `FindClass`): **38.74 MiB** RSS (`smaps_rollup`; **38.80 MiB** with full 54 MiB classpath — classpath jars on `-Djava.class.path` cost only **0.06 MiB** until opened).
- NMT committed at bare: **37.02 MiB** (`Java Heap 16.00`, `Shared class space 14.33`, `Code 2.45`, `Symbol 1.56`, `Class 0.11`, `Thread 0.45`, `GC/Other 2.12`).

### B. 10-Mod Fixed Floor Reconciliation (`304.71 MiB` Pre-Trim → `223.39 MiB` Post-Trim)

Reconciled across `smaps_rollup` (`211.29 MiB` under `-javaagent` probe after GC), `malloc_info`, NMT, HPROF, and `heaptrack` (10-mod warm, `bc32fd243`):

| Component | Pre-Trim MiB | Post-Trim MiB | Source / Evidence |
|---|---:|---:|---|
| **Process / shared executable & CDS mappings** | **52.0** | **52.0** | `smaps`: `decaf-hotspot` binary `16.43`, `libjvm.so` `16.09`, default JDK CDS `14.28`, `sys .so` `2.64`, `jdk/lib/modules` `1.75`, `jdk_other` `0.80` |
| **Rust: `Facts` + `Routes` (from 22.9 MiB `facts.txt`)** | **~51.7** | **~51.7** | `heaptrack`: ~180k heap `String`s + `HashMap`s (`Facts` ~44 MiB + `Routes` ~8 MiB); fixed regardless of pack size |
| **Rust: 10-mod `NativeJar` + `LinkedClassTable` + `pool_text`** | **~15.8** | **~15.8** | `malloc_info` post-resolve `total_live 67.51` minus `Facts/Routes` (~51.7): 2,954 classes (`4.50` comp), 1,336 resources (`5.29` comp, `4.89` `assets/`), `pool_text`, `StdHost` |
| **Rust: glibc dead arena fragmentation (post-resolve)** | **~18.2** | **~18.2** | `malloc_info`: `arena_free 18.17 MiB` across 6 arenas (`rss_before_vm 89.48` vs `total_live 67.51` + `binary 16.4`) |
| **Java Heap: live objects** | **14.2** | **14.2** | `Scale.heap_live 14.22` / HPROF `16.37`: `ZipFile$Source` CENs `5.32` (`shims.jar` + 23 libs), `ShimFields.INDEXES` `4.09` (`classes 2.24` + `overridden 1.55`), `RewriteCache` `1.44`, `Lambdas` `0.39`, JDK/Mixin/mods `~3.0` |
| **Java Heap: uncommitted/dead SerialGC slack** | **94.9** | **~13.6** | `heap_comm 109.16 − heap_live 14.22 = 94.94 MiB` pre-trim! Caused by `ModClassLoader` reading 22.9 MiB `facts.txt` into `String` + `split("\n")` (~115 MiB transient spike). `trim_heap()` (`System.gc()`) reclaimed `81.32 MiB` |
| **JVM Native: Metaspace + Class Space + Symbol + Code + Arenas + libzip** | **~57.9** | **~57.9** | `meta 13.25`, `class_space 2.87`, `code 4.69` (NMT `6.72`), `Symbol 3.98`, `Arena Chunk 5.78`, `Thread/GC/Internal 2.4`, plus native `libzip`/JNI/post-VM `malloc` (`124.2 − 67.5 − ~32 = ~25 MiB` incl. `shims.jar` + libs mmap/zstream + post-VM Rust) |
| **Total RSS** | **304.7** | **223.4** | Clean `bc32fd243`: `304.71` post-entry, `223.39` post-trim (`−81.32` trim delta) |

### Two Mysteries from `scale.md` Explained & Fixed

1. **The 88 MiB RSS swing at 23 mods (`scale.md` "Things that surprised"):** `ModClassLoader.<init>` did `Files.readString(factsPath).split("\n")` on the 22.9 MiB `facts.txt` just to read **line 1** (the header hash), allocating ~115 MiB of `byte[]`/`String[]` in one shot. Together with `ClassInputs.digestFile` and `RewriteCache.parentFingerprint` reading entire jars as `byte[]`, this drove SerialGC heap commitment to `109–124 MiB`. Below ~23–50 mods no full GC triggered before exit, leaving ~88–95 MiB of dead garbage in RSS; once a pack crossed the old-gen threshold, a full GC dropped RSS by ~80–90 MiB mid-run. Streaming line 1 and streaming SHA-256 digests (Commit 2) dropped N=10 `heap_comm` from **`109.2 → 20.5 MiB`** and eliminated the transient peak at every pack size.
2. **Why the rewrite cache showed 0% warm hits on nested jars (`scale.md`):** `RewriteCache.JarCache.entryKey` included the absolute jar path, which for every extracted nested (JiJ) jar contained a per-process PID temp directory (`/tmp/decaf-nested-<pid>/...`). Warm runs missed on every nested jar (131–136 classes re-rewritten every launch at N=32/84/200). Stripping the temp-dir prefix (Commit 2, cache `FORMAT 0x48433603`) cut warm re-rewrites on N=32/84 from **`136 → 5`** and on N=200 from **`175 → 44`**, cutting warm rewrite time by `−260` to `−285 ms`.

---

## 4. Per-Mod Memory Slope Breakdown (Decaf vs Real Fabric)

This is the single most important table in the plan. It places Decaf's **real-Fabric-accepted slope (`32 → 84`, +52 quiet mods)** next to the **full harness slope (`50 → 200`, +150 heavy/replica mods)** and **real Fabric `lowmem` (`32 → 84`)**, decomposing every MiB/mod by exact subsystem.

### A. Component-by-Component Per-Mod Slope (`bc32fd243` Baseline vs Post-Commit-5 `1982668be`)

| Component | Real Fabric `lowmem` (`32→84`) | Decaf Baseline `32→84` (+52) | Share | Decaf Post-C5 `32→84` (+52) | Decaf Baseline `50→200` (+150) | Share | Decaf Post-C5 `50→200` (+150) |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Total Post-Trim RSS / mod** | **+0.090 MiB** *(init)* | **+0.541 MiB** (`+28.12`) | **100%** | **+0.515 MiB** (`+26.8`) | **+2.133 MiB** (`+320.01`) | **100%** | **+1.992 MiB** (`+298.8`) |
| **1. Rust Post-Resolve RSS (total)** | **0.000** | **+0.454 MiB** (`+23.62`) | **84.0%** | **+0.408 MiB** (`+21.2`) | **+1.713 MiB** (`+256.91`) | **80.3%** | **+1.717 MiB** (`+257.5`) |
| ↳ 1a. Rust live heap (`malloc_info`) | 0.000 | +0.159 (`+8.28`) | 29.4% | *unchanged (H4/H9)* | +0.701 (`+105.21`) | 32.9% | *unchanged (H4/H9)* |
| &nbsp;&nbsp;&nbsp;• `.class` deflated `JarBytes` (in-RAM) | 0.000 | *+0.166* (`+8.63` comp) | — | *—* | *+0.492* (`+73.84` comp) | — | *—* |
| &nbsp;&nbsp;&nbsp;• Resource `JarBytes`: `assets/` (client-only!) | 0.000 | *+0.034* (`+1.75` comp) | — | *—* | *+0.250* (`+37.44` comp) | — | *—* |
| &nbsp;&nbsp;&nbsp;• Resource `JarBytes`: `data/` + META-INF | 0.000 | *+0.012* (`+0.60` comp) | — | *—* | *+0.036* (`+5.36` comp) | — | *—* |
| &nbsp;&nbsp;&nbsp;• `LinkedClassTable` 3× keys + `pool_text` + host | 0.000 | *(net w/ dedup)* | — | *—* | *(incl. above)* | — | *—* |
| ↳ 1b. Rust dead glibc arena fragmentation RSS | 0.000 | **+0.295 MiB** (`+15.34`) | **54.6%** | *+0.249 (trim help)* | **+1.011 MiB** (`+151.70`) | **47.4%** | *+1.016 (not trimmable)* |
| &nbsp;&nbsp;&nbsp;*(malloc_info `arena_free` trapped in 6 arenas)* | 0.000 | *(`+29.50` free MiB)* | — | — | *(`+285.75` free MiB)* | — | — |
| **2. JVM Post-Trim RSS (total)** | **+0.090 MiB** | **+0.087 MiB** (`+4.50`) | **16.0%** | **+0.107 MiB**\*\* | **+0.421 MiB** (`+63.10`) | **19.7%** | **+0.275 MiB** (`+41.3`) |
| ↳ 2a. Java live heap (`Scale.heap_live`) | *(incl.)* | **+0.064 MiB** (`+3.34`) | 11.9% | **+0.024 MiB** (−62%) | **+0.264 MiB** (`+39.66`) | 12.4% | **+0.086 MiB** (−67%) |
| ↳ 2b. Metaspace used (`Scale.meta`) | *(incl.)* | +0.027 (`+1.43`, +8.5 cls) | 5.1% | +0.028 | +0.125 (`+18.75`, +38.1 cls) | 5.9% | +0.125 |
| ↳ 2c. Code cache used (`Scale.code`) | *(incl.)* | +0.008 (`+0.44`) | 1.6% | +0.008 | +0.006 (`+0.94`) | 0.3% | +0.006 |
| ↳ 2d. JVM native (`Symbol`/libzip/heap slack) | *(incl.)* | −0.012 *(net slack)* | — | +0.047\*\* | +0.026 (`+3.75`) | 1.2% | +0.058 |
| **Warm Startup Time / mod** | **+6.60 ms** | **+16.68 ms** (`+867 ms`) | — | **+15.22 ms** (`+791 ms`) | **+34.79 ms** (`+5,218 ms`) | — | **+31.51 ms** (`+4,726 ms`) |

*\*\*Why Post-C5 `32→84` shows `Rust +0.408 / JVM +0.107` while Java live heap dropped from `+0.064 → +0.024`: Commit 4's `trim_malloc()` after resolve reclaimed `2.1 MiB` more glibc pages at N=84 than at N=32, shifting that delta into the JVM window when those pages were later reused by Mixin/libzip. Total Post-C5 post-trim RSS at N=32 is `199.9 MiB` (`−86.7 MiB` vs baseline) and at N=84 is `226.7 MiB` (`−87.1 MiB` vs baseline).*

### B. Exact Rust Zip Census & Allocation Anatomy (`rust-xray.json`, `bc32fd243`)

| Pack | Root + JiJ jars | `.class` count | `.class` comp / uncomp MiB | Resource count | `assets/` comp / uncomp MiB | `data/` comp / uncomp MiB | Peak resolve malloc MiB | Post-resolve live malloc MiB | `arena_free` MiB (6 arenas) | Dormant / Revived |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **10** | 10 + 1 | 2,954 | 4.50 / 11.22 | 1,336 | 4.89 / 8.45 | 0.00 / 0.00 | 82.7 | 67.51 | 18.17 | 2,476 / **0** |
| **32** | 32 + 12 | 8,656 | 12.53 / 31.89 | 1,903 | 6.32 / 10.46 | 0.02 / 0.06 | 124.6 | 83.50 | 53.73 | 7,434 / **0** |
| **84** | 84 + 27 | 16,129 | 21.16 / 54.00 | 2,410 | 8.07 / 12.43 | 0.02 / 0.06 | 158.9 | 91.78 | 83.23 | 11,287 / **0** |
| **50** | 50 + 16 | 17,209 | 26.18 / 67.36 | 4,744 | 16.14 / 27.74 | 0.05 / 0.13 | 206.8 | 107.38 | 103.09 | 15,227 / **0** |
| **200** | 200 + 68 | 67,187 | **100.02 / 260.42** | 16,181 | **53.58 / 90.42** | **0.20 / 0.57** | **597.0** | **212.59** | **388.84** | 56,641 / **0** |

**Key structural facts uncovered:**
- **`linked_revived == 0` across every pack size (10, 23, 32, 84, 50, 200).** Not a single dormant class is ever parsed again after resolve on HotSpot! Yet `horizon-native-java` eagerly parses all 67,187 classes (inflating `260.4 MiB` of bytecode and allocating ~403 MiB of transient ASTs), then retains all `100.0 MiB` of deflated `.class` `JarBytes` plus `53.58 MiB` of client-only `assets/` (textures, sounds, lang files) in RAM forever.
- **`LinkedClassTable::metadata_only` already exists** (`crates/horizon-native-java/src/lib.rs:6024, 23077`) and is already enabled by NeoForge (`crates/decaf-hotspot/src/loader/neoforge.rs:61`), but Fabric (`src/loader/fabric.rs:483`) still calls `make_linked_classes_dormant()` instead of dropping class payloads or indexing jars lazily.
- **Why glibc fragmentation is 1.44× larger than the live data itself at N=200:** Eager 4-thread parsing builds 600 MiB of interleaved transient `ClassFile` structs and long-lived `JarBytes`/`LinkedClassTable` nodes across 6 glibc arenas. Dropping the 403 MiB of ASTs leaves Swiss-cheese arenas (`388.8 MiB` free bytes trapped below surviving top chunks). Eliminating eager parsing and in-RAM `JarBytes` kills **both** the live bytes AND the fragmentation simultaneously — which is why tuning glibc/jemalloc alone fails (see Section 7).

### C. Exact Java Live Heap Breakdown by Retained Root (Agent HPROF, `bc32fd243`)

| Retained Root (HPROF after GC) | N=10 MiB | N=32 MiB | N=84 MiB | N=200 MiB | `50→200` / `32→84` Behavior | Status in Commits 1–5 |
|---|---:|---:|---:|---:|---|---|
| **Total HPROF Live Java Heap** | **16.37** | **30.99** | **34.95** | **77.13** | **62–67% cut in Commits 3–4** | **`Scale.heap_live`: `68.9 → 29.1 MiB` at N=200** |
| `RewriteCache.jars` (`JarCache.entries`) | 1.00 | 6.66 | 7.59 | **23.14** | Scales linearly w/ cached class bytecode | **Released post-entry (Commit 4)** |
| `RewriteCache.localClasses` (excl. `jars`) | 0.44 | 1.26 | 1.85 | **9.56** | Scales w/ all mod classes (unused after open!) | **Deleted (Commit 3)** |
| `ZipFile$Source.files` (CEN byte arrays) | 5.32 | 6.20 | 6.94 | **14.69** | `5.32` fixed (shims+libs) + `9.37` mod jars | **Mod jars closed & `findResources` routed via `JarIndex` (Commit 4)** |
| `ShimFields.INDEXES` (`classes` + `overridden`) | 4.09 | 4.15 | 4.15 | 4.15 | Fixed (`classes 2.24` + `overridden 1.55`) | **`overridden` lazy + cleared post-entry (Commit 4)** |
| `ShimFields.nodes` | 0.00 | 2.54 | 2.57 | 2.74 | Bounded by loaded mod hierarchy | **Cleared post-entry (Commit 4)** |
| `Lambdas` static (`SITES` map) | 0.39 | 0.57 | 0.61 | **1.98** | Scales w/ crossed lambdas (strong `Class<?>` leak) | Item #7 (`ClassValue<Site>`) |
| `Rewrite.shapes` | 0.00 | 1.44 | 1.45 | 1.57 | Class hierarchy shapes during rewrite | **Cleared post-entry (Commit 4)** |
| `JarIndex.packages` + `single` (excl. `ZipFile`) | 0.12 | 0.31 | 0.52 | 1.75 | Compact `JarIndex` lookup tables | Needed for runtime classloading |
| `Configs.targetCache` | 0.06 | 0.13 | 0.20 | **1.04** | Only needed during Mixin `select()` | **Cleared after `select()` (Commit 4)** |
| `Rewrite.sites` + `ClassInputs.hashes` | 0.04 | 0.92 | 0.92 | 0.96 | Transient rewrite/hash memo tables | **Cleared post-entry (Commit 4)** |
| `MixinEnvironment` / `MixinProcessor` / `ClassInfo` | 0.03 | 0.11 | 0.21 | 0.75 | Sponge Mixin retained state | Item #9 (skip when `woven == 0`) |
| `FabricClassLoader.refused` | 0.04 | 0.08 | 0.12 | 0.58 | Refusal cache | Tiny |

### D. Class Loading & Metaspace Breakdown (`-Xlog:class+load`, `bc32fd243`)

| Source | N=10 Classes | N=200 Classes | Delta (10→200) | Notes |
|---|---:|---:|---:|---|
| **Total loaded classes** | **3,983** | **12,068** | **+8,085** | Metaspace `13.25 → 41.25 MiB` (`+28.00 MiB`, ~3.5 KiB/class) |
| `__JVM_DefineClass__` (hidden lambdas + `LambdaForm`s + mod classes) | 210 | **4,089** | **+3,879** | **48% of all class growth!** Each non-capturing lambda crossing `Lambdas.metafactory` builds a `MethodHandle` wrapper + hidden class |
| `cds:shared_objects_file` + `jrt:/java.base` + `java.management` | 1,899 | 2,024 | +125 | Fixed JDK floor (1,283–1,358 shared via default CDS) |
| `sponge-mixin` + `mixinextras` + `asm` + `asm-tree` | 461 | 517 | +56 | **~6 MiB RSS fixed** even when `woven_classes == 0` (Item #9) |
| **`shims.jar` (out of 20,791 total shims!)** | **252 (1.2%)** | **363 (1.7%)** | **+111** | **98.3% of `shims.jar` is never loaded!** (Item #3) |
| Mod classes (`FabricClassLoader` + dynamic proxies) | ~710 | ~4,600 | +3,890 | Mod code + 49 dynamic proxies |
| `gson`, `datafixerupper`, `log4j`, `fastutil`, `slf4j`, `guava`, `rt.jar` | 451 | 475 | +24 | Fixed runtime library floor (~1,476 total parent classes → Item #4 Selective CDS) |

---

## 5. Startup, Steady-State Tick, and Bridge Profiles

### A. Startup Phase & CPU Profile (`bc32fd243`, N=200 Warm = `8,415 ms`)

1. **Rust Resolve (`4,102 ms`, 48.7% of total wall time at N=200):**
   - `parse`: **1,476.6 ms** (67,187 classes inflated + parsed across 4 threads)
   - `seed`: **957.5 ms** (populating `LinkedClassTable` + `StdHost` registries)
   - `nested`: **398.0 ms** (extracting 68 nested JiJ jars)
   - `decisions`: **259.2 ms**, `entrypoint_checks`: **163.0 ms**, `state_and_rows`: **149.7 ms**, `bootstrap`: **129.4 ms**, `dormant`: **4.8 ms**, `graph`: **3.5 ms**.
   - **`perf` cycles on resolve (`perf_resolve_200_self.txt`):**
     - `horizon_native_java::interner::Interner<String>::intern` = **8.87% self** + `std::sys::sync::mutex::futex::Mutex::lock_contended` = **8.01% self** (`7.94%` directly inside `pool_text::intern`!) + `shrink_to_fit()` + realloc inside `pool_text::intern` (`pool_text.rs:142`) = **~20.8% of total resolve CPU** spent contending on one global `Mutex` and calling `text.shrink_to_fit()` *before* checking if the string is already interned!
     - `zlib_rs` / `flate2` inflate + CRC32 (`~28%`) and `ClassFile::parse_backed` (`~22%`), both of which vanish under lazy parsing (Item #1).
2. **JVM Open (`1,214 ms`, 14.4%) & Entrypoints (`2,952 ms`, 35.1%):**
   - Baseline N=200 warm breakdown: `loader` `383 ms`, `mixin_open` `498 ms`, `mixin_select` `123 ms`, `rewrite` `436 ms` (`175` transformed — `131` of which were nested-jar cache misses fixed in Commit 2!), `define`/`run` `~2,500 ms`.
   - **JFR 200-mod warm top self-time methods (`962 samples`):**
     1. `java/lang/String.startsWith` — **4.8%** (`FabricClassLoader.parentFirst` linear array scan on every class/resource lookup + `Configs.owns` linear prefix scan; `Configs.owns` fixed in Commit 5, `parentFirst` is Item #10).
     2. `jdk/internal/util/ArraysSupport.unsignedHashCode` — **3.8%** (`String` hashing during `facts.txt` parse, `JarIndex`, and `RewriteCache`).
     3. `java/lang/StringCoding.countPositives` (2.7%) & `String.<init>` (2.1%) & `ModClassLoader.<init>` (1.6%) — dominated by `facts.txt` loading (fixed in Commit 2).
     4. `ZipUtils.CENNAM` (1.4%) + `ZipFile$Source.initCEN` (0.6%) + `URLClassPath.getLoader` (0.7%) — opening 200 jars twice (fixed in Commits 3–4).
     5. `MixinProcessor.couldTransformClass` (0.9%) + `prepareConfigs` (0.6%) — 16.0% inclusive in `MixinTransformer`.
     6. `MethodHandleNatives.linkCallSite` — **18.5% inclusive** (includes `Lambdas.metafactory` at **~12.6%** of Java CPU).

### B. Bridge & Steady-State Tick Profiles

1. **JNI vs FFM/Panama Microbenchmark (`bridge-bench`, 1M iterations, median of 3):**

| Operation | JNI (ns) | FFM Downcall (ns) | FFM Critical (ns) | FFM Upcall RT (ns) | Verdict |
|---|---:|---:|---:|---:|---|
| `empty` | **7.72** | 9.38 | 8.34 | 37.29 | JNI wins by 0.6–1.7 ns |
| `BlockPos.getX` | **189.8** | 205.2 | — | — | JNI wins; Rust host/lock dominates |
| `Registry.containsKey` | **167.8** | 172.9 | — | — | Parity (within noise) |
| `IEventBus.post` | **146.4** | 149.5 | — | — | Parity (within noise) |
| `List.size` | **167.6** | 174.3 | — | — | Parity (within noise) |
| Upcall `Bridge.describe`: by name vs cached `jmethodID` | **1,081.2 → 111.8 ns** | — | — | — | **9.7× win** from caching `jmethodID`s (applied in Commit 5!) |
| Inherited call: cached handle / lane direct / linked adapter / legacy | **197.7 / 200.4 / 235.6 / 3,143.1 ns** | — | — | — | Legacy reflection adapter is **15.9× slower** |

2. **Why `session_bench` `getXJar` is `1,412 ns` while `getXHost` is `191 ns` (`DirectModel` bug):**
   In `crates/horizon-native-java/src/hotspot_api.rs:336-337, 632-633`, `DirectModel` fast-path dispatch checks `rt.classes.is_empty() && rt.linked.is_empty()`. Because **every multi-mod pack (`N >= 2`) populates `rt.linked`**, `DirectModel` is **completely disabled** for all real packs, falling back to full interpreter `Frame` construction (**7.4× slower**)! Replacing `rt.linked.is_empty()` with `!rt.linked.contains_class(&m.owner)` restores `DirectModel` safely (Item #5).
3. **Collective `onWorldTick` (`ServerLevel.getGameTime()` inside registered lambda, `lowmem` C1):**
   - Baseline (`bc32fd243`, interleaved): warm **`1,130.4 ns`**, `fired_from_rust` **`1,391.1 ns`**, `tick_boundary` **`2,234.0 ns`**, `shim_static_2_strings` **`6,924.4 ns`**.
   - Breakdown of the `1,130 ns` tick: `native_with_cached_handle` is only **`179.4 ns`**, while `stub_called_directly` is **`786.4 ns`** and `through_the_adapter` is **`967.8 ns`**! The **`~607 ns` gap** between `stub_called_directly` and `native_with_cached_handle` is `Bridge.id(this)` (`IdentityHashMap` / `Bridge.Entry` lookup) + `SymbolicCall` dynamic route guard on every call — eliminated by storing a `long $decaf$handle` field on concrete shim classes (Item #6).
   - **600-Tick GC Stress Loop (200 mods + 100 calls/tick + 2 MiB garbage/tick):** `SerialGC lowmem` (`-Xmn8m`) achieves **`p50 = 0.445 ms, p99 = 1.430 ms, max = 2.138 ms`** at **`881.1 MiB`** end RSS — crushing `SerialGC -Xmn16m` (`max 13.39 ms`), `G1GC SoftMaxHeapSize=64m` (`max 13.19 ms, 1,021.7 MiB`), and `G1GC IHOP=20` (`max 7.94 ms, 993.1 MiB`). Keep `SerialGC -Xmn8m`!

---

## 6. Ranked Optimisation Table (Weighted Toward Memory)

Every entry is tagged **`measured`** (directly measured in `decaf-hs-optplan`) or **`estimated`** (calculated from measured profiler/census budgets), ordered by memory impact (per-mod slope first, then fixed floor, then tick/bridge/startup).

| Rank | Optimisation | Status | Evidence | Expected Win (Memory / Time / Latency) | Honesty Risk | Effort | Owner |
|---:|---|---|---|---|---|---|---|
| **1** | **Disk-backed `JarBytes::FileSlice` (`pread` on demand) + lazy `ClassFile` parsing + server-side `assets/` skip** in `horizon-native-java` (`jar_bytes.rs`, `lib.rs`, `loader/fabric.rs`) | **estimated** | Zip census + `malloc_info`: 67,187 classes (`100.0 MiB` comp), 13,513 `assets/` (`53.58 MiB` comp vs `0.20 MiB` `data/`), `linked_revived == 0` on all packs; `388.8 MiB` `arena_free` caused by 597 MiB eager-parse peak | **−370 to −400 MiB RSS & −3.0 to −3.5 s at N=200**; **−85 to −95 MiB at N=84**; cuts **`32→84` slope from `0.54 → ~0.06 MiB/mod`** (beating real Fabric's `0.09`!) | **Low** (keep CRC/size validation on first read; keep `assets/` skipped only on dedicated-server role where client assets are never read) | Large (1–2 wks) | H4 / H5a / H9 |
| **2** | **Post-resolve `LinkedClassTable::clear_class_bytes` (extend `metadata_only` to Fabric) + `Arc<str>` deduplicated keys** (`horizon-native-java/src/lib.rs:6024`, `loader/fabric.rs:483`) | **estimated** | `neoforge.rs:61` already uses `with_metadata_only_classpath()`; `linked_revived == 0` on all Fabric packs; 3× duplicated `String` keys in `LinkedClassTable` (`BTreeMap`/`BTreeSet`) | **−110 to −140 MiB live Rust heap** + **−100 to −150 MiB** frag RSS at N=200 (**−25 to −35 MiB** at N=84) as an immediate bridge before #1 | **Low** (if a host model ever needs bytecode of a linked class, revive from jar path via `JarBytes::FileSlice`) | Medium (2–3 d) | H4 / H5a |
| **3** | **Compact interned `Facts` + pre-sized `Routes`** (`src/facts.rs`, `src/bridge/routes.rs`) — **Prototype Commit 1** | **measured** | `proto-c1-facts.json`, `heaptrack`: ~180k heap `String`s packed into 1 contiguous `String` + `u32` spans + `intern()` | **−38.7 MiB RSS (N=10)**, **−63.0 MiB RSS (N=200)** fixed floor; `malloc −39.5 MiB` | **None** (`parity-diff` 70/70, 0 diffs) | Done (Commit 1) | H2 / H9 |
| **4** | **Stream `facts.txt` line-1 header + stream jar SHA-256 + strip PID temp-dir from `RewriteCache.entryKey`** (`ModClassLoader.java`, `ClassInputs.java`, `RewriteCache.java`) — **Prototype Commit 2** | **measured** | `proto-c2-java-heap.json`: eliminates ~115 MiB transient Java spike & nested-jar cache miss bug (`136→5` transforms at N=32/84, `175→44` at N=200) | **−111.7 MiB pre-trim / −30.0 MiB post-trim** incremental at N=10 (`heap_comm 109.2→20.5`), **−154.2 MiB HWM** at N=50, **−188 to −592 ms** warm | **None** (`parity-diff` 70/70, 0 diffs) | Done (Commit 2) | H6 / H9 |
| **5** | **Drop `RewriteCache.localClasses`, share `JarIndex` scan, bounded `JarFile` LRU, release startup/rewrite caches & idle jar loaders, lazy `ShimFields.overridden`, `malloc_trim(0)`** — **Prototype Commits 3 & 4** | **measured** | `proto-c3` + `proto-c4`: HPROF showed `localClasses 9.56`, `RewriteCache.jars 23.14`, mod `ZipFile$Source 9.37`, `ShimFields 6.89`, `targetCache 1.04`, `sites/shapes 2.53 MiB` at N=200 | **−39.8 MiB live Java heap (−57.8%)** at N=200 (`68.9→29.1 MiB`), **−13.4 MiB (−47%)** at N=84; cuts Java live heap slope **−62 to −67%** (`0.264→0.086` on `50→200`, `0.064→0.024` on `32→84`); **−250 ms** warm | **None** (caches reload lazily on post-init dynamic classloads; `parity-diff` 70/70, 0 diffs) | Done (Commits 3–4) | H5a / H6 / H7 / H9 |
| **6** | **Binary `mmap` `facts.bin` + lazy on-demand shim generation** (or split hot/cold shim jars) (`tools/shimgen/`, `src/facts.rs`, `ShimFields.java`) | **estimated** | `-Xlog:class+load`: only **252 (1.2%)** of 20,791 shims load at N=10 and **363 (1.7%)** at N=200. Remaining fixed costs: Rust `Facts+Routes` `~19.5 MiB` + `145 ms` parse; `shims.jar` `ZipFile$Source` CEN `~2.7 MiB` + `~1.5 MiB` libzip; `ShimFields.classes` `2.24 MiB` | **−22 to −26 MiB fixed floor RSS** (`Facts/Routes` `19.5→~1 MiB` shared mmap, `shims.jar` CEN `2.7→0.1`, `ShimFields` `2.24→0`), **−140 ms** startup | **Low** (same exact shim bytecode generated or loaded lazily by internal name; `ShimFields` queries `facts.bin` via JNI) | Medium–Large (1 wk) | H3 / H2 |
| **7** | **Selective CDS archive on loaded parent classes (~1,476 classes)** instead of full `CacheTrainer` (20,791 shims) (`scripts/runtime/`, `src/archive.rs`) | **measured, built** (`hotspot-floor`) | `DECAF_ARCHIVE_MODE=selective`: a static archive of only the classes a launch loaded, 26–30 MiB, keyed on mode + JDK + class path + per-jar SHA-256 + flags. `hotspot_pack_bench.py`, lowmem, interleaved, median of 3 (see `scale.md`, "Selective archive") | **Time −100 to −290 ms** (e.g. 23-jar pack, N=200 cold `9,062 → 8,706`, N=10 warm `916 → 714`). **RSS: no win** — −3 to +8 MiB (N=200 warm, 403.2 → 411.1). The plan's −17.2 MiB did not reproduce (why was not isolated). First launch +2 s to train | **None** (a stale or mismatched key rebuilds or falls back; never maps a foreign archive) | Done, **opt-in, not the default** | H1 |
| **8** | **Skip `MixinBootstrap.init()` when `woven == 0` and no config declares `"plugin"`** | **tried, rejected** (`hotspot-floor`) | Built as a deferred weaver with a config-key allow-list and boot triggers on every route to a Mixin class; two review rounds found 12 more eager-vs-lazy divergences (parent-loader reflection, `MethodHandles`, `MethodType`, `findSystemClass`, ASM frame computation, config-key semantics). See `mixin.md`, "Skipping the bootstrap: tried and rejected" | Would have been 4–6 MiB RSS and 85–210 ms on packs with no Mixin plugin; none on packs with one, which giant packs nearly always have | A silent-wrong path the app loader's reachable surface makes impossible to close by listing | Reverted: Mixin boots as on `hotspot` | H7 |
| **9** | **`Lambdas.metafactory`: direct `ConstantCallSite` for non-capturing lambdas + `ClassValue<Site>`** (`java/decaf/rt/Lambdas.java:33, 145`) | **estimated** | `-Xlog:class+load`: `__JVM_DefineClass__` grows `210 → 4,089` classes at N=200 (**+3,879**, ~13.5 MiB Metaspace); HPROF `Lambdas.SITES = 1.98 MiB` (strong `Class<?>` key prevents classloader GC); JFR `12.6%` Java CPU | **−4 to −8 MiB Metaspace+heap at N=200** (`−0.03 to −0.05 MiB/mod`), fixes `ClassLoader` leak, **−150 to −250 ms** entry time at N=200 | **Low** (preserve exact `Lambdas.keyOf` identity for crossed lambdas; only bypass dynamic proxy/adapter wrapper when non-capturing) | Small–Medium (2–3 d) | H2 / H6 |
| **10** | **Sharded `&str`-lookup `pool_text::Interner` (drop pre-lookup `shrink_to_fit`)** (`horizon-native-java/src/{pool_text.rs:142,interner.rs}`) | **estimated** | `perf_resolve_200_self`: `Interner::intern` (`8.87%`) + futex contention (`8.01%`) + `shrink_to_fit()` realloc = **20.8% of total resolve CPU** | **−300 to −450 ms** at N=200 resolve (`−20%` resolve CPU) and **−5 to −10 MiB** glibc arena churn during parse | **None** (pure internal string interning; identical `Arc<str>`/`PoolText` equality) | Small (1 d) | H4 / H9 |
| **11** | **Bridge per-call fast paths + parallel Mixin config loading** (`Bridge.java`, `bridge/{mod,lanes,routes}.rs`, `mixin/`) — **Prototype Commit 5** | **measured** | `session_bench`, `tick-bench-c5`, `proto-c5-final`: lazy `Entry.handle()`, `markLinked()`, cached `jclasses`/`HandleFields`/`Upcall` IDs, stack `string_value`, `is_constructor` guard, O(depth) `packagePrefixes`, parallel `config_rows` | **`fromNamespaceAndPath` `−36.5%` boxed / `−17.2%` lane**, **`literal` `−23.7%`/`−16.3%`**, **`getGameDir` `−19.4%`/`−22.7%`**, Collective tick **`−16.4%`** (`1,130→945 ns`), N=200 warm **`−265 ms`** incremental (`mxo −77 ms`) | **None** (`parity-diff` 70/70, 0 diffs) | Done (Commit 5) | H2 / H7 |
| **12** | **Fix `DirectModel` disabled on multi-mod packs (`hotspot_api.rs:337, 633`) + extend to `Identifier.fromNamespaceAndPath` / `Component.literal` / `getString`** | **estimated** | `session_bench`: `getXHost` (`191 ns`, `DirectModel`) vs `getXJar` (`1,412 ns`, interpreter fallback — **7.4× slower**); `rt.linked.is_empty()` is false on every pack with `N >= 2`; `literal`/`fromNamespaceAndPath` still `3,692–4,656 ns` on lane | **Up to 7.4× faster** (`1,412 → ~195 ns` on `getXJar`, `3,692–4,656 → ~300–500 ns` on `Identifier`/`Component` constructors) on multi-mod packs | **Low** (check `!rt.linked.contains_class(&m.owner)` so mod-overridden classes still use interpreter; keep exact validation/exception semantics) | Small–Medium (2–3 d) | H4 |
| **13** | **Cached `long $decaf$handle` field on concrete shim classes + fast-path `SymbolicCall` guard** (`tools/shimgen/`, `Bridge.java`, `SymbolicCall.java`) | **estimated** | Collective `tick_bench`: `stub_called_directly` (`684 ns`) vs `native_with_cached_handle` (`178 ns`) — **`~505 ns` overhead** per call from `Bridge.id(this)` table lookup + `SymbolicCall` guard | **~3.5× faster shim calls** (`684 → ~200 ns`); Collective `onWorldTick` **`945 → ~350–400 ns`** (well under `< 1 µs` target even on C1 `lowmem`) | **Low** (keep `$decaf$handle` package-private/synthetic, filter out of reflection/sandbox views in H6) | Medium (3–4 d) | H3 / H2 / H6 |
| **14** | **`FabricClassLoader.parentFirst` prefix-trie/HashSet + per-jar Mixin digest scoping + parallel `JarIndex.of`** (`FabricClassLoader.java:113`, `JarIndex.java`, `RewriteCache.java`) | **estimated** | JFR 200 warm: `String.startsWith` is **#1 self-time method (4.8%)**; `mixin.md:188` notes single global Mixin digest invalidates all jars when one mod changes; `JarIndex.of` scans 200 jars serially (`loader 214 ms`) | **−150 to −250 ms** warm startup at N=200; **10× faster** incremental rebuilds when adding/updating 1 mod in a 200-mod pack | **None** (exact prefix set equivalence; per-jar digest includes all configs targeting classes in that jar) | Small (1–2 d) | H5a / H6 / H7 |
| **15** | **Per-mod `JarFile` open elimination in `ModClassLoader` via `mmap` / Rust-shared zip index** | **estimated** | Even with 16-entry `JarFile` LRU (Commit 3), cold launches still open 200 jars in Java after Rust already opened them; `read` + `JarIndex.of` = `~230 ms` at N=200 | **−100 to −150 ms** cold/warm open, **−3 to −5 MiB** transient `libzip` native buffers | **None** (exact zip entry bytes) | Medium (3–4 d) | H5a / H9 |

---

## 7. Measured Negative & Rejected Levers

Every lever below was directly benchmarked in `decaf-hs-optplan` (`bc32fd243`, `lowmem`) and **rejected** because it regressed memory, latency, or honesty, or offered no real win.

| Lever Tested | Measured Result (N=10 / N=200 or Microbench) | Why Rejected |
|---|---|---|
| **Full `CacheTrainer` AOT / CDS** (`112.4 MiB`, all 20,791 shims) | Wall **`380.8 ms`** vs `274.7 ms` default CDS (**+106 ms**); Peak RSS **`149.23 MiB`** vs `67.30 MiB` (**+81.9 MiB RSS!**) | Pre-loading 20,791 shims (98.3% unused!) maps a 112 MiB archive and bloats RSS by +82 MiB. Replaced by **Selective CDS (#7)** on 1,476 loaded parent classes (`50.1 MiB`, `77.3 ms`). |
| **`G1GC` on `lowmem`** (`-XX:+UseG1GC`, SoftMax 64m / IHOP 20) | N=200 RSS **`738.3 MiB`** (+63.6 vs Serial `674.7`), HWM **`783.8 MiB`** (+87.5); 600-tick loop: end RSS **`993–1,022 MiB`** (+112–141 MiB), max tick **`7.94–13.19 ms`** vs Serial **`2.14 ms`** | Worse on both RSS and tail tick latency at low heap sizes due to G1 remembered sets, card tables, and concurrent worker threads. Keep `SerialGC`. |
| **`-XX:+UseEpsilonGC` for launch** | N=10 RSS **`367.2 MiB`** (+62.7, +79 ms); N=200 **OOM at `-Xmx512m`**, at `-Xmx1g` RSS **`1,385.2 MiB`** (+710.5 MiB!) | Launch allocates ~912 MiB of short-lived objects at N=200; without GC, RSS explodes by +710 MiB and `trim_heap` cannot collect. |
| **`-Xint` (interpreter only)** | N=10 **`3,596 ms`** (vs `1,240`, **2.9× slower**), RSS `294.0` (−10.5); N=200 **`24,054 ms`** (vs `8,051`, **3.0× slower**), RSS `675.2` (+0.5) | 3× startup regression for 0 MiB RSS win at N=200. |
| **`-XX:TieredStopAtLevel=4` (C2 enabled)** | N=10 **`1,466 ms`** (+226), RSS **`334.9 MiB`** (+30.4); N=200 **`8,832 ms`** (+781), RSS **`739.0 MiB`** (+64.3) | C2 compiler threads + code cache add +64 MiB RSS and +781 ms startup. Keep `TieredStopAtLevel=1` on `lowmem`. |
| **`-Xmn16m` (larger young gen)** | N=200 **`8,488 ms`** (+437), RSS **`705.8 MiB`** (+31.1); 600-tick loop max tick **`13.39 ms`** vs **`2.14 ms`** (`-Xmn8m`) | Doubles young-pause worst case (6.3× worse max tick) and adds +31 MiB RSS. Keep `-Xmn8m`. |
| **`-XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=15`** | N=200 **`8,182 ms`** (+131), RSS **`680.7 MiB`** (+6.0) | Extra full-GC churn with slightly worse RSS than `10/30`. |
| **`-XX:ReservedCodeCacheSize=16m`** | N=200 **`8,465 ms`** (+414), RSS **`687.2 MiB`** (+12.5) | Code cache pressure/flushing hurts both startup and RSS; keep `48m`. |
| **`-XX:CICompilerCount=1`** | N=200 **`8,380 ms`** (+329), RSS **`685.9 MiB`** (+11.2) | Single C1 thread starves JIT during classload storm. |
| **`-Xshare:off`** | N=200 **`8,417 ms`** (+366), RSS **`702.6 MiB`** (+27.9) | Default JDK CDS already saves 28 MiB RSS & 366 ms at N=200. |
| **glibc tuning (`MALLOC_ARENA_MAX=1/2/4`, `MALLOC_MMAP_THRESHOLD_=8k/16k/128k`)** | `arena_max=1`: N=200 **`9,044 ms`** (+993), RSS `672.1` (−2.6); `arena2+mmap128k`: **`8,710 ms`** (+659), RSS `661.2` (−13.5); `mmap8k`: +2.8 s | Only nibbles 3–13 MiB out of 225 MiB dead fragmentation at a huge lock/syscall penalty because surviving `JarBytes` still pin pages across arenas. Fix the allocation pattern (#1/#2) instead. |
| **`jemalloc` (`LD_PRELOAD`)** | `default`: N=200 **`809.8 MiB`** (+92.4 vs glibc `717.4`), `8,115 ms`; `dirty_decay_ms:0` / `narenas:2`: **`685.1–688.5 MiB`** (−29 to −32 MiB) at **`9,339–9,404 ms`** (+950–1,016 ms!) | Default jemalloc blows up RSS by +92 MiB; aggressive decay costs ~1 full second for only −30 MiB while still leaving ~172 MiB of slab fragmentation. |
| **FFM / Panama downcalls replacing JNI** | `bridge-bench` (1M calls): `empty` FFM `9.38` / critical `8.34` vs JNI **`7.72 ns`**; `BlockPos.getX` FFM `205.2` vs JNI **`189.8 ns`**; `Registry.containsKey` `172.9` vs **`167.8 ns`** | JNI is already `~8 ns` and equal or faster than FFM; 95% of bridge latency is Rust host dispatch/locking and Java-side handle lookup (#12, #13). |
| **`jlink` aggressive module trimming** | `smaps_rollup` shows `jdk/lib/modules` demand-paged at only **`1.75 MiB` (N=10)** to **`2.88 MiB` (N=200)** | Zero RSS win (unused JDK modules are never faulted into RAM), while trimming JDK classes that a mod reflectively touches creates honesty/parity risk. Keep `jlink` minimal for **disk footprint only** (H1), not RAM. |

---

## 8. Prototype Results (5 Commits on `hotspot-optplan`)

Five independent, self-contained commits were implemented on `hotspot-optplan` (base `bc32fd243`), touching only `crates/decaf-hotspot/` (no `crates/horizon-native-java/` edits). Every commit was tested in `decaf-hs-optplan` with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` (0 warnings), `DECAF_REQUIRE_MIXIN=1 cargo test --locked`, and `test_cli.py` (7/7), and the final stack was verified on the **H8 70-jar parity board**.

### A. Commit Inventory & Shared Files Touched

| # | Commit | Summary | Files Touched (Workstream Owner) |
|---:|---|---|---|
| **1** | `719c8a2a4` | Compact interned `Facts` string pool (`u32` byte spans in one contiguous `String`, pre-sized `Routes` index) | `src/facts.rs` (H3/H2), `src/bridge/routes.rs` (H2) |
| **2** | `578c61e7b` | Stream line-1 `facts.txt` header, stream jar SHA-256 digests (`ClassInputs`/`RewriteCache`), strip PID temp-dir from `RewriteCache.JarCache.entryKey` (`FORMAT 0x48433603`) | `java/decaf/rt/ModClassLoader.java` (H5a/H6), `java/decaf/rt/sandbox/{ClassInputs,RewriteCache}.java` (H6) |
| **3** | `b55c7bcc4` | Delete `RewriteCache.localClasses`, share `JarIndex` zip scan via `PreScan`, bounded 16-entry `JarFile` LRU in `JarIndex.open(URL)`, cache `ClassHierarchyResolver` & shared `ClassFile` | `java/decaf/rt/{JarIndex,ModClassLoader}.java` (H5a/H9), `java/decaf/rt/mixin/impl/Service.java` (H7), `java/decaf/rt/sandbox/{ClassInputs,RewriteCache}.java` (H6) |
| **4** | `6f5229cc0` | Lazy `ShimFields.Index.overridden`, clear `Configs.targetCache`, route `findResources` via `JarIndex.findAll`, `releaseStartupCaches()` (`RewriteCache.releaseMemory()`, `JarIndex.releaseIdleLoaders()`, `clearTransientCaches()`), `release_unused_pool_text()` + `trim_malloc()` after resolve/entry/trim | `java/decaf/rt/{Driver,JarIndex,ModClassLoader,ShimFields}.java` (shared/H5a/H6), `java/decaf/rt/mixin/impl/Configs.java` (H7), `java/decaf/rt/sandbox/{ClassInputs,Rewrite,RewriteCache}.java` (H6), `src/{embed,vm,loader/run}.rs` (H10/H1/H5a) |
| **5** | `1982668be` | Lazy `Bridge.Entry.handle()` + `markLinked()`, cached `jclasses` (`is_instance_of`) / `HandleFields` / `empty_string_array` / `Upcall` IDs, stack `string_value`, `Route::is_constructor` guard, O(depth) `Configs.packagePrefixes`, cached `MixinWeaver` reflection fields, buffered `fabric_metadata` & 4-thread deterministic `config_rows` | `java/decaf/rt/Bridge.java` (H2), `src/bridge/{mod,lanes,routes}.rs` (H2), `java/decaf/rt/mixin/impl/{Configs,MixinWeaver}.java` (H7), `src/mixin/mod.rs` (H7) |

### B. Cumulative Progression Across Commits (Warm, Interleaved Median of 3 vs `bc32fd243`)

| Stage | N=10 RSS ent / trim (MiB) | N=10 Time (ms) | N=84 RSS ent / trim (MiB) | N=84 Time (ms) | N=200 RSS ent / trim / HWM (MiB) | N=200 Live Heap (MiB) | N=200 Time (ms) |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Baseline (`bc32fd243`)** | 304.2 / 223.0 | 1,244.9 | 389.0 / 313.8 | 3,230.7 | 664.5 / 665.6 / 696.3 | 68.9 | 8,422.9 |
| **+ Commit 1** (`Facts`) | 265.7 / 184.5 | 1,318.6 | — | — | *708.5* / *709.0*\* (−63.0 vs paired base) | — | 8,534.3 |
| **+ Commit 2** (`Java heap + cache key`) | 154.1 / 154.8 | 1,149.5 | — | — | 591.9 / 592.7 / 591.9 (−188.9 vs paired) | 64.8 | 7,972.7 |
| **+ Commit 3** (`JarIndex + localClasses`) | 153.9 / 154.7 | 1,097.0 | 229.4 / 230.4 | 2,786.4 | 583.6 / 584.6 / 583.6 | 56.9 | 7,903.0 |
| **+ Commit 4** (`Release caches + trim`) | 151.6 / 152.7 | 1,084.5 | 225.2 / 225.9 | 2,748.9 | 575.6 / 564.1 / 578.6 | **29.1** | 7,894.8 |
| **+ Commit 5** (`Bridge + Mixin`) | **152.1 / 153.1** | **1,027.7** | **226.0 / 226.7** | **2,708.0** | **576.1 / 565.0 / 578.8** | **29.1** | **7,389.2** |

*\*Before Commit 2's cache-key fix, N=200 occasionally missed GC before exit (`771–781 MiB` vs `664 MiB`). Every row in `proto-c5-final.json` below is directly interleaved with `bc32fd243` in the same run.*

### C. Final Full Pack Matrix: Baseline (`bc32fd243`) vs After All 5 Commits (`1982668be`)

Interleaved median of 3 processes in `decaf-hs-optplan` (`scratch/results/proto-c5-final.json`). All answer counts (`entrypoints`, `failed`, `counted`, `registrations`) verified identical.

| Pack | Mode | Total ms (Δ) | Resolve ms | Open ms | Entry ms | RSS entry MiB (Δ) | RSS trim MiB (Δ) | Peak HWM MiB (Δ) | Heap comm MiB | Heap live MiB | Malloc live MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **10** | warm | `1,244.9 → 1,027.7` (**−217.2**, −17.4%) | `276 → 234` | `474 → 380` | `359 → 311` | `304.2 → 152.1` (**−152.1**, −50.0%) | `223.0 → 153.1` (**−69.9**, −31.3%) | `304.2 → 152.1` (**−152.1**) | `109.2 → 18.8` | `14.2 → 11.3` | `123.9 → 60.7` |
| **10** | cold | `1,668.3 → 1,431.3` (**−237.0**, −14.2%) | `306 → 259` | `523 → 404` | `703 → 680` | `313.4 → 163.0` (**−150.4**, −48.0%) | `234.7 → 161.9` (**−72.8**, −31.0%) | `313.4 → 163.0` (**−150.4**) | `115.0 → 26.3` | `20.1 → 12.2` | `125.0 → 61.7` |
| **32*** | warm | `2,398.7 → 1,916.7` (**−482.0**, −20.1%) | `687 → 630` | `621 → 506` | `962 → 662` | `363.4 → 199.2` (**−164.2**, −45.2%) | `286.6 → 199.9` (**−86.7**, −30.3%) | `363.4 → 199.6` (**−163.8**) | `120.0 → 23.7` | `25.1 → 13.8` | `147.1 → 80.9` |
| **32*** | cold | `2,750.0 → 2,462.2` (**−287.8**, −10.5%) | `668 → 600` | `639 → 495` | `1,330 → 1,265` | `370.5 → 216.8` (**−153.7**, −41.5%) | `295.9 → 209.9` (**−86.1**, −29.1%) | `370.5 → 217.3` (**−153.2**) | `125.8 → 36.4` | `30.6 → 15.2` | `148.0 → 82.6` |
| **84*** | warm | `3,230.7 → 2,708.0` (**−522.7**, −16.2%) | `1,237 → 1,219` | `736 → 572` | `1,121 → 788` | `389.0 → 226.0` (**−163.0**, −41.9%) | `313.8 → 226.7` (**−87.1**, −27.8%) | `389.0 → 226.8` (**−162.2**) | `123.4 → 26.7` | `28.4 → 15.0` | `160.3 → 90.4` |
| **84*** | cold | `3,642.9 → 3,533.9` (**−109.0**, −3.0%) | `1,199 → 1,159` | `693 → 592` | `1,600 → 1,641` | `399.0 → 246.0` (**−152.9**, −38.3%) | `326.7 → 237.4` (**−89.3**, −27.3%) | `399.0 → 247.1` (**−151.9**) | `130.3 → 41.3` | `35.2 → 17.4` | `162.7 → 93.5` |
| **50** | warm | `3,252.8 → 2,663.3` (**−589.5**, −18.1%) | `1,151 → 1,032` | `687 → 568` | `1,274 → 960` | `352.3 → 266.6` (**−85.8**, −24.4%) | `352.7 → 266.2` (**−86.6**, −24.5%) | `426.2 → 267.2` (**−159.0**) | `50.6 → 31.1` | `31.7 → 16.2` | `174.9 → 107.6` |
| **50** | cold | `4,072.0 → 3,870.8` (**−201.2**, −4.9%) | `1,169 → 1,094` | `760 → 585` | `2,052 → 2,047` | `364.9 → 290.0` (**−74.9**, −20.5%) | `365.3 → 274.9` (**−90.4**, −24.7%) | `434.6 → 290.6` (**−144.0**) | `61.7 → 50.0` | `41.4 → 19.0` | `176.3 → 109.5` |
| **200** | warm | `8,422.9 → 7,389.2` (**−1,033.7**, −12.3%) | `4,078 → 3,876` | `1,190 → 954` | `3,000 → 2,483` | `664.5 → 576.1` (**−88.5**, −13.3%) | `665.6 → 565.0` (**−100.6**, −15.1%) | `696.3 → 578.8` (**−117.5**) | `76.0 → 61.5` | `68.9 → 29.1` | `304.9 → 226.2` |
| **200** | cold | `11,263.2 → 10,816.6` (**−446.6**, −4.0%) | `4,114 → 3,948` | `1,250 → 934` | `5,700 → 5,758` | `705.6 → 624.6` (**−81.0**, −11.5%) | `706.1 → 581.3` (**−124.8**, −17.7%) | `709.5 → 630.6` (**−78.9**) | `114.8 → 105.1` | `100.5 → 37.6` | `305.6 → 228.1` |

### D. Bridge Latency (`session_bench.sh`, Interleaved Median of 3, Pinned CPU 3)

| Case | Before Boxed (ns) | After Boxed (ns) | Δ Boxed | Before Lane (ns) | After Lane (ns) | Δ Lane |
|---|---:|---:|---:|---:|---:|---:|
| `getXHost` | 226 (225–226) | 227 (220–247) | +0.4% | 230 (195–252) | 229 (217–237) | −0.4% |
| `getXJar` | 1,482 (1,237–1,515) | 1,409 (1,402–1,469) | −4.9% | 1,437 (1,415–1,576) | 1,555 (1,437–1,727) | +8.2% *(noise; needs #12)* |
| `containsKeyDefaulted` | 1,658 (1,592–1,659) | 1,651 (1,644–1,693) | −0.4% | 249 (249–252) | **236** (234–236) | **−5.2%** |
| `containsKeyRegistry` | 1,682 (1,627–1,686) | 1,649 (1,615–1,751) | −2.0% | 245 (234–248) | **234** (233–252) | **−4.5%** |
| `getPath` | 1,059 (1,006–1,081) | 1,105 (1,018–1,106) | +4.3% | 727 (719–730) | **712** (687–772) | −2.1% |
| `getGameDir` | 1,983 (1,845–2,036) | **1,598** (1,493–1,613) | **−19.4%** | 1,721 (1,624–1,878) | **1,331** (1,327–1,426) | **−22.7%** |
| `getString` | — | — | — | 4,393 (4,366–4,404) | 4,514 (4,484–4,790) | +2.8% |
| `literal` | 6,873 (6,827–7,161) | **5,242** (4,880–5,270) | **−23.7%** | 5,563 (4,818–5,593) | **4,656** (4,267–4,783) | **−16.3%** |
| `fromNamespaceAndPath` | 6,513 (5,616–6,564) | **4,136** (3,900–4,195) | **−36.5%** | 4,459 (4,352–4,536) | **3,692** (2,741–3,747) | **−17.2%** |

### E. Collective `onWorldTick` (`--bench-listener StartLevelTick`, `lowmem`, Interleaved Median of 3)

| Metric | Before (`bc32fd243`) | After (`1982668be`) | Δ |
|---|---:|---:|---:|
| `warm_ns` (listener call) | 1,130.4 ns | **944.6 ns** | **−185.8 ns (−16.4%)** |
| `fired_from_rust_ns` | 1,391.1 ns | **1,130.6 ns** | **−260.5 ns (−18.7%)** |
| `tick_boundary_ns` | 2,234.0 ns | **2,005.0 ns** | **−229.0 ns (−10.3%)** |
| `shim_static_2_strings_ns` | 6,924.4 ns | **4,363.2 ns** | **−2,561.2 ns (−37.0%)** |
| `clock.stub_called_directly` | 786.4 ns | **683.7 ns** | **−102.7 ns (−13.1%)** |
| `clock.through_the_adapter` | 967.8 ns | **917.0 ns** | **−50.8 ns (−5.2%)** |
| `clock.native_with_cached_handle` | 179.4 ns | 178.4 ns | −0.6% |

### F. Honesty, Parity & Test Verification

- **H8 70-jar Parity Board (`tools/hotspot_pack_bench.py parity-diff`):**
  - **`70 / 70 jars, 0 differences`** (`MATCH: 26, HOTSPOT_BETTER: 0, HOTSPOT_UNVERIFIED: 9, HOTSPOT_WORSE: 11, NOT_REACHED: 4, DIVERGENT: 19, INTERPRETER_CENSUS_BUG: 1, PROCESS_FAILURE: 0, UNSTABLE: 0`).
  - Across those 70 individual corpus jars (`-Xmx128m`), median peak RSS dropped **`218.8 → 138.4 MiB` (−80.4 MiB, −36.7%)** and median wall time dropped **`886.0 → 726.0 ms` (−160.0 ms, −18.1%)**.
- **Checks passed on Commit 5 (`1982668be`):**
  - `cargo fmt --manifest-path crates/decaf-hotspot/Cargo.toml --check`: **pass**
  - `cargo clippy --manifest-path crates/decaf-hotspot/Cargo.toml --locked --all-targets -- -D warnings`: **0 warnings**
  - `DECAF_REQUIRE_MIXIN=1 cargo test --manifest-path crates/decaf-hotspot/Cargo.toml --locked`: **all pass** (30 unit + 3 `bridge_corpus` + 5 `fabric_entrypoints` + 1 `heap_trim` + 1 `jar_index` + 49 `mixin` + 1 `neoforge` + 5 `placeholders` + 1 `shutdown_timeout` + 1 doc-test)
  - `python3 -m unittest discover -v -s crates/decaf-hotspot/scripts/runtime -p 'test_cli.py'`: **7/7 OK**

---

## 9. Recommended Order of Work & Projected Budget

To bring Decaf-on-HotSpot decisively below real Fabric `lowmem` on both per-mod slope and total RSS:

| Phase | Items | Owner | Projected 10-mod RSS | Projected 84-mod RSS | Projected `32→84` Slope | Projected 200-mod RSS | Projected Collective Tick |
|---|---|---|---:|---:|---:|---:|---:|
| **Baseline (`bc32fd243`)** | — | — | 304.2 / 223.0 | 389.0 / 313.8 | 0.54 MiB/mod | 664.5 / 665.6 | 1,130 ns |
| **Wave 0 (Done: `hotspot-optplan`)** | #3, #4, #5, #11 (Commits 1–5) | H2/H5a/H6/H7/H9 | **152.1 / 153.1** | **226.0 / 226.7** | **0.51 MiB/mod** *(JVM live heap −62%)* | **576.1 / 565.0** | **945 ns** |
| **Wave 1 (Highest ROI: `horizon-native-java`)** | #2 (Fabric `metadata_only` + key dedup) → #1 (disk-backed `JarBytes::FileSlice` + lazy parse + server `assets/` skip) + #10 (sharded `pool_text`) | H4 / H5a / H9 | ~130 MiB | **~135–145 MiB** | **~0.06–0.08 MiB/mod** *(≤ real Fabric's 0.09!)* | **~195–215 MiB** | 945 ns |
| **Wave 1, measured (`hotspot-lazyjars` + `hotspot-lazyparse`, cold / warm)** | #1 (disk-backed `JarBytes`, then parse-to-check + `ClassSummary` + re-parse on demand; `assets/` kept, not skipped) + #2 key dedup (`Arc<str>`) + #10 (16-shard `pool_text`); `metadata_only` not done | H4 / H5a / H9 | **143.0 / 143.2** | **186.0 / 185.9** | **0.256 / 0.268 MiB/mod** | **338.6 / 331.5** | not measured |
| **Wave 2 (Fixed Floor)** | #6 (binary `mmap` `facts.bin` + lazy shims) + #7 (Selective CDS, 26 MiB) (#8, skipping `MixinBootstrap`, was tried and rejected) | H1 / H3 / H7 | **~85–95 MiB** | **~95–105 MiB** | **~0.06 MiB/mod** | **~155–175 MiB** | 945 ns |
| **Wave 3 (Metaspace + Steady-State Tick & Bridge)** | #9 (`Lambdas` `ConstantCallSite` + `ClassValue`) + #12 (`DirectModel` multi-mod fix) + #13 (`$decaf$handle` field on shims) + #14 (`parentFirst` trie + per-jar Mixin digest) | H2 / H3 / H4 / H6 | ~85 MiB | ~95 MiB | **~0.05 MiB/mod** | **~145–165 MiB** | **~350–400 ns** |

Measured (`scale.md`, "lazyjars" and "lazyparse"): Wave 1 as built reaches 186 MiB at 84 mods and 0.26 MiB/mod for 32→84, not the projected 135–145 MiB and 0.06–0.08. Of that 0.26 MiB/mod, about 0.14 is what resolve leaves (RSS after resolve 48.1 → 55.2 MiB) and about 0.12 comes after it (entrypoints and the JVM). The projection below is kept as written. At the end of Wave 1 alone, Decaf's 84-mod mod layer drops to **~135–145 MiB** (leaving **~250 MiB of headroom** under real Fabric's 396.4 MiB `Done` server RSS for Sunrise + world), and after Wave 2 it reaches **~95–105 MiB** (~300 MiB headroom) with a per-mod slope **lower than real Fabric itself**.

---

## 10. Reproduce

All builds and benchmarks run in agentbox (never local cargo):

```bash
# 1. Build, lint, unit/integration tests, and CLI tests
agentbox run --id decaf-hs-optplan --snapshot decaf-dev -- "
  export PATH=/opt/jdk25/bin:/root/.cargo/bin:\$PATH
  export LD_LIBRARY_PATH=/opt/jdk25/lib/server
  set -eo pipefail
  cargo fmt --manifest-path crates/decaf-hotspot/Cargo.toml --check
  env -u RUST_MIN_STACK cargo clippy --manifest-path crates/decaf-hotspot/Cargo.toml --locked --all-targets -- -D warnings
  . crates/decaf-hotspot/scripts/build.sh
  set -e
  crates/decaf-hotspot/scripts/runtime/package-rt.sh scratch/build/classes scratch/build/rt.jar
  DECAF_REQUIRE_MIXIN=1 env -u RUST_MIN_STACK cargo test --manifest-path crates/decaf-hotspot/Cargo.toml --locked
  DECAF_HOTSPOT_BIN=\$PWD/crates/decaf-hotspot/target/release/decaf-hotspot \
    python3 -m unittest discover -v -s crates/decaf-hotspot/scripts/runtime -p 'test_cli.py'
"

# 2. Pack scale benchmark (10, 50, 200 mods)
python3 tools/hotspot_pack_bench.py --agentbox --id decaf-hs-optplan --sizes 10,50,200 --reps 3 --archives none --no-interpreter --profile

# 3. Interleaved bridge latency benchmark (against a baseline checkout in /root/before)
bash crates/decaf-hotspot/scripts/session_bench.sh /root/before

# 4. H8 70-jar parity board and zero-diff proof
python3 tools/hotspot_parity.py --agentbox --id decaf-hs-optplan --runs 1 --timeout 120
python3 tools/hotspot_pack_bench.py parity-diff scratch/results/parity-before.json scratch/results/parity.json
```
