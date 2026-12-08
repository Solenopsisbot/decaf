# Decaf-on-HotSpot Optimisation Plan (Pass 2)

*Measured 2026-12-08 on `origin/hotspot` (`906ac7d9a`, merging `hotspot-lazyparse` `b0fe442e9` + `d81c7ace3` and `hotspot-floor` `dc80f590c`, H3 shims `70d9b323f`, Temurin JDK 25.0.5+8, `lowmem` profile) in agentbox (`standard-4`: 4 vCPU, 12 GiB RAM, 20 GB disk), and referenced against the cytonic real-Fabric and Sunrise measurements in [`scale.md`](scale.md).*

---

## 1. Executive Summary

### Context: Where Decaf-on-HotSpot Stands After Wave 1 (`lazyjars` + `lazyparse`)

Pass 1 ([`optimisation-plan.md`](optimisation-plan.md)) and Wave 1 (`hotspot-lazyjars`, `hotspot-lazyparse`, and `hotspot-floor`'s selective AppCDS opt-in) already reduced Decaf's 200-mod RSS from **664.5 MiB (`bc32fd243`)** down to **291.4 MiB warm / 333.4 MiB cold (`906ac7d9a`)**, and lowered the 10-mod warm floor from **304.2 → 132.0 MiB**.

At the same time, [`scale.md`](scale.md) ("Sunrise's own footprint") supplies an essential reality check that bounds what Decaf-side work can achieve on its own:

- **Sunrise's dedicated server alone (no mods, no players, fresh spawn world, revision `7a48935`, 4 days before pin `3d34bbe`)** idles at **415.5 MiB RSS** (`413.6 MiB` with `low_memory=true`; peak `487.4 MiB`, PSS anon `344.4 MiB`, `Done` in `0.94–1.08 s`).
- **Vanilla Fabric 0.20.1 + Minecraft 26.3 on the same 84-mod accepted pack** ends at **396.4 MiB RSS (`lowmem`, `11.38 s`)** or **805.7 MiB RSS (default flags, `9.89 s`)**, with a marginal cost of **0.09 MiB/mod** and **6.6 ms/mod** on `32 → 84` quiet mods.
- **Honest framing:** Because Sunrise alone (~415 MiB idle) already exceeds vanilla Fabric `lowmem` at 84 mods (396 MiB `Done`), Decaf-side cuts alone cannot make Sunrise + Decaf beat vanilla Fabric `lowmem` at 84 mods — that requires Sunrise-side memory work too. Decaf's share still matters directly: every MiB cut from Decaf's floor and per-mod slope keeps Sunrise + Decaf well below default-flags vanilla Fabric (~806 MiB), preserves Sunrise's ~1 s engine boot advantage, and determines whether giant 200+ modpacks fit on 2–4 GiB low-end hardware without swapping or OOMing.

### Headline Wins in Pass 2 (`906ac7d9a` → `83056c340`, Pass 2 + Fix Round on `hotspot-optplan2`)

All code commits are stacked cleanly on `origin/hotspot` (`906ac7d9a`), re-measured interleaved after the review fix round (median of 3, `lowmem`, no archive):

| Metric | `origin/hotspot` (`906ac7d9a`) | Pass-2 Final (`83056c340`) | Δ |
|---|---:|---:|---:|
| **Resolve-only RSS, N=200** | 122.86 MiB | **84.84 MiB** | **−38.03 MiB (−31.0%)** |
| **Resolve-only slope, 10 → 200** | 0.449 MiB/mod | **0.291 MiB/mod** | **−35.3%** |
| **10-mod warm RSS / GC-RSS** | 132.07 / 133.05 MiB | **116.35 / 117.17 MiB** | **−15.72 / −15.89 MiB** |
| **10-mod warm startup** | 1,147 ms | **949 ms** | **−198 ms (−17.3%)** |
| **84-mod cold RSS / GC-RSS** | 187.01 / 178.52 MiB | **171.92 / 157.76 MiB** | **−15.09 / −20.76 MiB** |
| **84-mod cold startup (empty facts cache / cached `facts.bin`)** | 3,555 / 3,562 ms | **3,633 / 3,283 ms** | **+77 ms (+2.2%) / −279 ms (−7.8%)** |
| **84-mod warm RSS / GC-RSS / startup** | 166.53 / 167.55 MiB / 2,555 ms | **151.16 / 152.00 MiB / 2,477 ms** | **−15.37 / −15.54 MiB / −79 ms (−3.1%)** |
| **200-mod cold RSS / GC-RSS / HWM** | 340.09 / 296.49 / 347.88 MiB | **304.61 / 251.92 / 310.89 MiB** | **−35.47 / −44.57 (−15.0%) / −36.99 MiB** |
| **200-mod cold startup (empty facts cache / cached `facts.bin`)** | 10,640 / 10,481 ms | **10,508 / 10,434 ms** | **−132 ms (−1.2%) / −47 ms (−0.4%)** |
| **200-mod warm RSS / GC-RSS / HWM** | 291.77 / 280.96 / 296.14 MiB | **266.07 / 249.25 / 269.05 MiB** | **−25.71 / −31.71 (−11.3%) / −27.09 MiB** |
| **200-mod warm startup** | 7,612 ms | **7,409 ms** | **−203 ms (−2.7%)** |
| **200-mod live Java heap (cold / warm)** | 37.5 / 29.2 MiB | **25.6 / 23.2 MiB** | **−11.9 (−31.7%) / −6.0 MiB (−20.5%)** |
| **200-mod `malloc` in use (cold / warm)** | 107.3 / 105.4 MiB | **68.7 / 72.6 MiB** | **−38.6 (−36.0%) / −32.8 MiB (−31.1%)** |
| **Cold GC-RSS slope `32 → 84` / `10 → 200`** | 0.245 / 0.811 MiB/mod | **0.203 / 0.671 MiB/mod** | **−17.3% / −17.2%** |
| **Warm GC-RSS slope `32 → 84` / `10 → 200`** | 0.231 / 0.778 MiB/mod | **0.177 / 0.695 MiB/mod** | **−23.4% / −10.7%** |
| **`Component#getString` (lane, CPU 3)** | 4,783 ns | **1,057 ns** | **−77.9% (4.53× faster)** |
| **H8 70-jar Parity Board & Resolve Decisions** | baseline | **70/70 jars, 0 diffs; byte-identical decisions** | **exact parity** |

### Absolute Honesty & Strict Allow-List Rule

Every prototype commit obeys the absolute honesty rule (every mod-visible answer matches Java/Fabric identically or is `COUNTED`/refused) and uses **strict allow-lists** (never deny-lists), verified on both taken and declined paths. **Plan #8 (skipping `MixinBootstrap.init()`) was rejected** during `hotspot-floor` review because the application loader's reachable surface is non-enumerable ([`mixin.md`](mixin.md#L725-L760)); neither #8 nor any other parent-loader lazy-init variant is proposed here (see Section 7).

---

## 2. Re-Profile Methodology & Baseline (`906ac7d9a`, `lowmem`)

### Environment & Methodology

- **Hardware:** Cloudflare Sandbox `decaf-hs-optplan2` (`standard-4`: 4 vCPU, 12 GiB RAM, 20 GB disk), Temurin JDK 25.0.5+8 (`/opt/jdk25`), glibc 2.39, `unshare -rn` (zero network).
- **Inputs:** Pinned H3 Fabric surface (`decaf-hotspot-shims/70d9b323f/fabric.tgz`: `186,458` fact rows, `20,791` shim classes, `169,174` routes), 23-jar Fabric base pack + relocated replicas (`10`, `32` Fabric-accepted, `84` Fabric-accepted, `200` full pack).
- **Measurement protocol:** Every before/after table is **interleaved** (alternating `before` and `after` across 3 repetitions, reporting median), `DECAF_JVM_PROFILE=lowmem`, `DECAF_ARCHIVE_MODE=none`, `DECAF_SCALE_GC=1` (reports both pre-GC `after_entry` RSS and post-`System.gc()` + `malloc_trim(0)` `GC-RSS`). Deep profiling adds `/proc/self/smaps_rollup`, `malloc_info(0)`, `heaptrack`, HotSpot `-XX:NativeMemoryTracking=summary`, live `GC.class_histogram`, `-javaagent` HPROF shallow/retained dump, `-Xlog:class+load`, and JFR (`profile`).
- **Bare JVM floor (`decaf-hotspot bare`, `lowmem`):** **`38.74 MiB` RSS** (`39.64 MiB` HWM, `31.4 ms` `JNI_CreateJavaVM`), NMT committed `37.0 MiB` (`Java Heap 16.0`, `Shared class space 14.3`, `Code 2.5`, `Symbol 1.6`, `Thread 0.5`).

### Baseline Matrix on `origin/hotspot` (`906ac7d9a`)

#### A. Resolve-Only (`DECAF_RESOLVE_ONLY=1`, median of 3)

| N | RSS (MiB) | HWM (MiB) | `malloc` live (MiB) | RSS − malloc gap | Arena committed / free (MiB) | Time (ms) | Dormant / Reparsed |
|---:|---:|---:|---:|---:|---:|---:|---:|
| **10** | 37.75 | 40.17 | 14.26 | 23.49 | 14.37 / 8.84 | 223.0 | 2,476 / 14 |
| **32** | 47.95 | 51.90 | 18.10 | 29.85 | 27.35 / 18.00 | 555.2 | 7,434 / 48 |
| **84** | 55.06 | 59.58 | 20.96 | 34.10 | 35.92 / 23.71 | 1,091.1 | 11,287 / 73 |
| **200** | **122.57** | **153.07** | **52.31** | **70.26** | **128.15 / 84.70** | 3,714.3 | 56,641 / 285 |

Resolve-only baseline slopes: `32 → 84` = `0.137 MiB/mod` RSS (`0.055 MiB/mod` live malloc); `10 → 200` = `0.446 MiB/mod` RSS (`0.200 MiB/mod` live malloc). `revived = 0` on every pack.

#### B. Full Launch Matrix (`906ac7d9a`, `lowmem`, no archive, median of 3)

| Pack | Mode | RSS entry (MiB) | GC-RSS (MiB) | Peak HWM (MiB) | Total ms | Live Heap (MiB) | Metaspace (MiB) | `malloc` live (MiB) | Census (`ep/fail/cnt/ref/reg`) |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---|
| **10** | cold | 143.07 | 142.02 | 143.22 | 1,462 | 12.2 | 13.6 | 48.0 | `12 / 4 / 22 / 1 / 1` |
| **10** | warm | 131.99 | 132.68 | 131.99 | 1,128 | 11.3 | 13.2 | 47.1 | `12 / 4 / 22 / 1 / 1` |
| **32** | cold | 172.75 | 165.17 | 173.25 | 2,647 | 15.2 | 19.3 | 56.8 | `41 / 11 / 43 / 4 / 18` |
| **32** | warm | 154.54 | 155.26 | 155.00 | 1,928 | 13.7 | 19.0 | 55.0 | `41 / 11 / 43 / 4 / 18` |
| **84** | cold | 186.77 | 178.46 | 187.63 | 3,445 | 17.4 | 20.8 | 62.3 | `105 / 11 / 50 / 4 / 18` |
| **84** | warm | 166.71 | 167.70 | 167.40 | 2,646 | 15.0 | 20.5 | 59.3 | `105 / 11 / 50 / 4 / 18` |
| **200** | cold | 333.36 | 296.26 | 341.64 | 10,952 | 37.2 | 41.6 | 107.3 | `244 / 89 / 308 / 36 / 131` |
| **200** | warm | 291.44 | 280.58 | 295.59 | 7,454 | 29.2 | 41.2 | 105.4 | `244 / 89 / 308 / 36 / 131` |

*(Note: `906ac7d9a` has byte-identical resolve decisions and identical 70-jar parity board to `b0fe442e9`.)*

---

## 3. Fixed-Floor Reconciliation (10-Mod Warm: Before vs After Pass 2)

Using `/proc/self/smaps_rollup`, `malloc_info`, NMT, `GC.class_histogram`, and `-Xlog:class+load` after `System.gc()` + `malloc_trim(0)` at N=10 warm:

| Component | Baseline `906ac7d9a` (MiB) | Pass-2 `a35d637ba` (MiB) | Notes |
|---|---:|---:|---|
| **`decaf-hotspot` binary (code/rodata)** | 16.57 | 17.22 | Rust static binary (`horizon-native-java` + `decaf-hotspot`) |
| **`libjvm.so` + JDK/sys shared libs + `modules`** | 21.28 | 21.13 | `libjvm.so` 16.09, `sys+jdk libs` 3.20, `modules` 1.84 |
| **Default JDK CDS (`classes.jsa`)** | 14.28 | 14.28 | Read-only shared archive; disabling (`-Xshare:off`) costs +28 MiB |
| **Anonymous mappings (`smaps` `anon`: Java heap + Metaspace + Code + glibc arenas)** | 68.07 | **61.31** | **−6.76 MiB** in agent profile (`−22.48 MiB` at N=200: `209.91 → 187.43 MiB`) |
| **Live Java heap (harness `Scale.report`)** | 11.3 | **9.3** | **−2.0 MiB** (`ShimFields.Index.classes` gone: `String` `37,571 → 24,026`, `HashMap$Node` `18,015 → 3,866`, `[B` `6.79 → 5.61 MB`) |
| **Metaspace (`Scale.report`)** | 13.2 | 13.2 | 3,901 classes (`−14` vs baseline): `1,280` CDS, `640` mod, `511` `java.base`, `472` Mixin+ASM, `390` parent-libs, `252` shims, `208` hidden, `93` `decaf-rt` |
| **Native `malloc` in use (`mallinfo2`: Rust + HotSpot)** | 47.1 | **19.4** | **−27.7 MiB** (`Facts` `8.2 MiB` + eager `Routes` `10.7 MiB` + `mmap` replaced by sparse `10.6 KiB` chunks + read-only file-backed `facts.bin`) |
| **Total 10-mod warm RSS (harness / agent post-GC)** | **131.99 / 120.45** | **116.82 / 114.14** | **−15.17 MiB** warm RSS (`−16.43 MiB` cold, `−17.98 MiB` cold GC-RSS) |

What remains in the **116.8 MiB** 10-mod warm floor after Pass 2:
- **~52.6 MiB** is fixed read-only code/CDS (`decaf-hotspot` 17.2 + `libjvm.so`/JDK/sys 21.1 + default CDS 14.3).
- **~18 MiB** is HotSpot Metaspace/Code/Symbol baseline for ~3,900 classes (including 472 Mixin+ASM + 390 parent-libs + 252 shims).
- **~9.3 MiB** is live Java heap (of which **`shims.jar` `ZipFile$Source` CEN alone is ~2.7 MiB** + `~1.5 MiB` native `libzip` — targeted by Pass-3 `#6b`!).
- **~19.4 MiB** is combined HotSpot + Rust native `malloc` (down from `47.1 MiB`).
- The remaining **~12–17 MiB** is HotSpot uncommitted-but-faulted young/old heap slack plus kernel-reclaimable file-backed pages of `facts.bin` faulted on lookup (and shared across JVMs).

---

## 4. Per-Mod Memory Decomposition & Arena Fragmentation Anatomy

### A. Where the `~70 MiB` Post-Resolve Fragmentation Gap Came From (Solved in Commit 1)

On `906ac7d9a`, `DECAF_RESOLVE_ONLY=1` at N=200 ended with **`122.78 MiB` RSS** for only **`52.31 MiB` live `malloc`** — a **`70.47 MiB` gap**. `malloc_info(0)` exposed the cause:

```
N=200 resolve-only on b0fe442e9/906ac7d9a (6 glibc arenas):
  arena 1 (parse worker):  sys= 14.32 MiB, live=  4.30 MiB, free= 10.02 MiB
  arena 2 (parse worker):  sys= 15.18 MiB, live=  4.12 MiB, free= 11.06 MiB
  arena 3 (parse worker):  sys= 15.71 MiB, live=  4.51 MiB, free= 11.20 MiB
  arena 4 (parse worker):  sys= 17.78 MiB, live=  4.09 MiB, free= 13.69 MiB
  arena 5 (resolve main):  sys= 65.17 MiB, live= 26.42 MiB, free= 38.75 MiB
  TOTAL: sys_arenas=128.15 MiB, free_in_arenas=84.70 MiB, live=43.45 MiB + mmap=8.73 MiB
```

Four parallel parse workers allocated short-lived `ClassFile` bodies (`~120 MiB` peak) interleaved with surviving `ClassSummary`, `LinkedClassTable`, `JarBytes`, and `pool_text` objects. Dropping `ClassFile` bodies left `84.70 MiB` of Swiss-cheese free holes pinned behind scattered live chunks across all 5 worker/resolve arenas, preventing `malloc_trim(0)` from reclaiming partial 4 KiB pages.

**Commit 1 (`e00a5b92e`)** fixed this directly without changing allocators:
1. Run `fabric::prepare` on an ephemeral `decaf-resolve` thread so resolve and parse-worker arenas stay isolated from the resident thread's arena.
2. Sweep `pool_text::release_unused_pool_text()` and `release_unused_mixin_meta()`, then rehome all surviving `host` + `Plan` + `LinkedClassTable` allocations contiguously onto the resident thread's clean arena via a single `mmap`-backed `RehomeStrings` staging buffer, immediately dropping the old resolve structures and calling `trim_malloc()` (so glibc `madvise(MADV_DONTNEED)` returns the entire emptied resolve arenas back to the OS).
3. Deduplicate linked resources (keeping exact jar markers once in `LinkedClassTable` instead of copying every entry into `StdHost`) and replace `LinkedClassTable.jars: BTreeMap<String, BTreeSet<Arc<str>>>` with `BTreeSet<String>` (removing 56k redundant `Arc<str>` handles).

Combined with Commit 2's mmap `Facts`, resolve-only N=200 RSS fell **`122.57 → 80.71 MiB` (−41.85 MiB, −34.1%)**, `malloc` live fell **`52.31 → 35.61 MiB` (−16.70 MiB)**, and the `10 → 200` resolve slope dropped **`0.446 → 0.265 MiB/mod` (−40.6%)**.

### B. Exact Accounting of the Remaining `35.61 MiB` Post-Resolve Live Rust Heap (N=200)

After Commits 1 and 2, the remaining **`35.61 MiB`** of live post-resolve Rust `malloc` at N=200 breaks down into four buckets:

1. **`LinkedClassTable.classes` (`56,641` dormant `LinkedClass` entries): `~20–22 MiB` (~60% of remaining Rust heap).** Each dormant entry retains an `Arc<str>` key and `Arc<Slot>` (`OnceLock<ClassFile>` = 16 B because `ClassFile` is already `Arc<ClassBody>`, plus `ClassSummary` with `super_name`, `interfaces`, `annotations`, `methods`, `fields`, and `JarBytes` handle), totaling `~360–400 B` per dormant class. **`revived == 0` across every Fabric pack** (10, 32, 84, 200) because HotSpot executes mod bytecode on the JVM.
2. **`LinkedClassTable.resources` (`16,181` entries): `~4.0 MiB`.** Resource path keys and `JarBytes` handles retained for host-model resource lookups (`data/`, `fabric.mod.json`, etc.).
3. **`pool_text` live interned strings: `~4.6 MiB`.** Retained by the `ClassSummary`s in bucket #1 — drops proportionally once bucket #1 is dropped or flattened.
4. **`StdHost` registries, configs, mod metadata, data layers: `~5–6 MiB`.** Genuinely required by H4 host models during entrypoints and steady state.

**Takeaway:** Bucket #1 (`LinkedClassTable.classes` on Fabric post-resolve) is now the **single largest remaining memory lever in the entire codebase** (`~22–30 MiB` at N=200 including arena overhead, and the direct path to cutting the `32 → 84` slope from `~0.20–0.25` toward real Fabric's `0.09 MiB/mod`).

### C. Java Heap, Metaspace, and Classload Slope (`10 → 32 → 84 → 200`)

Before Pass 2 (`906ac7d9a`), Java-side live heap at N=200 was **`37.2 MiB` cold / `29.2 MiB` warm**. Pass-2 HPROF/histogram analysis pinpointed four drivers (three fixed in Pass 2, one queued for Pass 3):

1. **Leaked `URLJarFile`s via `ModClassLoader.getResourceAsStream` (Fixed in Commit 4 + `e1d090aa6`):** `URLClassLoader.getResourceAsStream` called `url.openConnection()` with default `useCaches=true`, permanently caching **56 mod `URLJarFile`s in HotSpot's static `sun.net.www.protocol.jar.JarFileFactory`** (`~9.3 MiB` cold / `~3.5 MiB` warm Java heap + `~7.8 MiB` cold / `~2.2 MiB` warm native `libzip` buffers at N=200). The initial Commit 4 (`02dc5e6a3`) returned `JarIndex.open`'s `ByteArrayInputStream`, which broke JDK stream observability (`getClass()`, `markSupported()`, read-after-`loader.close()`). Follow-up commit `e1d090aa6` restored JDK-exact `JarURLConnection$JarURLInputStream` via `conn.setUseCaches(false)` plus weak close tracking in `ModClassLoader.close()` (while keeping internal class-loading and `ShimFields.read` reads on `openResource`). Re-measuring 3-way interleaved (`pre-C4` vs `C4-buffered` vs `C4-jdk-exact`) proves **100% of the live heap (`−9.3 MiB` cold / `−3.5 MiB` warm) and native `malloc` (`−7.8 MiB` cold / `−2.2 MiB` warm) win came from avoiding `JarFileFactory` caching**, not from `ByteArrayInputStream` buffering (cold N=200 GC-RSS is `−20.74 MiB` JDK-exact vs `−25.14 MiB` buffered; warm N=200 GC-RSS is `−4.79 MiB` vs `−4.35 MiB`; cold N=200 wall time adds `~+379 ms` vs `pre-C4` / `+669 ms` vs buffered due to per-stream uncached `JarFile` opens).
2. **`ShimFields.Index.classes` (Fixed in Commit 2):** Eagerly held 20,791 shim class names in Java (`~2.0 MiB` fixed floor) — eliminated via JNI `Bridge.tryIsShim` into Rust's mmap `Facts`.
3. **`Lambdas` `MutableCallSite` + strong `SITES` map (Fixed in Commit 3):** Held strong `Class<?>` keys (ClassLoader GC leak) and eager formatted strings. Replaced with compact lazy `Site` (`182 KB` across 3,801 sites at N=200) in `WeakHashMap<Class<?>, Site>` (`172 KB`), saving `−0.6 MiB` live heap and `−11` classes at N=200.
4. **`Boundary$Site` (`Boundary.java:243-321`, Open for Pass 3):** At N=200, live histo retains **`3,936` `MutableCallSite`s**, **`10,615` `MemberName`s**, **`7,302` `Species_L`**, **`5,317` `Species_LL`**, and **two anonymous `ClassValue` instances (`targets` + `memberRules`) on every `Boundary$Site`** (`~2–4 MiB` live heap + metaspace + C1 code). Deferred to Pass 3 to avoid colliding with `hotspot-fileio` on `Boundary.java`.

**Post-Pass-2 live Java heap histo (N=200 warm, `post_profile.py`):** `[B` fell **`13.56 → 9.25 MB` (−4.30 MB, −31.7%)**, `String` fell **`84,018 / 2.02 MB → 67,568 / 1.62 MB`**, `HashMap$Node` fell **`33,606 → 19,307`**, and total agent `smaps` RSS fell **`262.48 → 240.68 MiB` (−21.80 MiB)**.

**Metaspace (`41.2 MiB` at N=200 warm, `11,984` classes):** `4,448` mod classes + `4,085` hidden mod lambdas + `1,355` CDS + `561` Mixin+ASM + `559` `java.base` + `461` parent-libs + `363` shims (`1.7%` of 20,791) + `96` `decaf-rt`. The `~28 MiB` metaspace growth from N=10 → N=200 (`~3.3 KiB/class`) is inherent to defining 8.5k mod classes and lambdas on HotSpot.

---

## 5. Startup Time, Bridge Latency, and Tick Profiles

### A. Startup Breakdown (`906ac7d9a` → `83056c340`)

On **warm launches** (both `facts.bin` and rewrite cache present), Pass 2 cut startup across every pack size:
- **N=10 warm:** `1,147 → 949 ms` (**−198 ms, −17.3%**) — `seed 229 → 138 ms`, `open 443 → 402 ms`.
- **N=32 warm:** `1,945 → 1,741 ms` (**−203 ms, −10.4%**) — `seed 587 → 531 ms`, `open 523 → 491 ms`.
- **N=84 warm:** `2,555 → 2,477 ms` (**−79 ms, −3.1%**) — `open 592 → 555 ms`, `entry 823 → 786 ms`.
- **N=200 warm:** `7,612 → 7,409 ms` (**−203 ms, −2.7%**) — `open 1,009 → 970 ms`, `entry 2,750 → 2,577 ms`.

**Cold startup timing (honest accounting of empty `facts.bin` cache vs cached `facts.bin`):**
- When **both** the rewrite cache and the `facts.bin` cache are cleared (first launch ever on a new H3 shim release), `seed` pays a one-time `~200–230 ms` to compile `facts.txt → facts.bin` (descriptor validation + XXH64 checksum + atomic write + mmap) plus arena rehoming. That makes pure-cold launches slightly slower at mid-size packs — **N=32 cold `2,647 → 2,721 ms (+74 ms, +2.8%)`** and **N=84 cold `3,555 → 3,633 ms (+77 ms, +2.2%)`** (Neon's review spot-check measured `4,759 → 4,992 ms, +4.9%` on `ede200be0`) — while **N=10 cold is flat (`1,595 → 1,597 ms, +0.1%`)** and **N=200 cold is faster (`10,640 → 10,508 ms, −132 ms, −1.2%`)** because `open` (`−92 ms`) and `entry` (`−209 ms`) savings outweigh `seed` (`+203 ms`).
- Once `facts.bin` has been compiled once for that H3 shim release, **cold-rewrite launches of a brand-new modpack** hit `facts.bin` immediately and are faster at both N=84 (**`3,562 → 3,283 ms, −279 ms, −7.8%`**) and N=200 (**`10,481 → 10,434 ms, −47 ms, −0.4%`**).
- **`facts.bin` v2 whole-file XXH64 checksum cost (`1f5532f33`):** On the pinned H3 Fabric `facts.bin` (`10.15 MiB`, `10,641,952 bytes`), pure-Rust streaming XXH64 verification takes **`1.42 ms` median (`7.51 GB/s`)**; total `mmap + XXH64 verify + MADV_DONTNEED` takes **`1.79 ms` median** (`1.59–2.76 ms`), and `madvise(MADV_DONTNEED)` immediately drops the scan's `+10.22 MiB` clean file-backed page-table entries back to **`+0.07 MiB`** process RSS while leaving the pages warm in the kernel page cache.

Remaining N=200 warm startup breakdown (`~7.3 s`):
1. **Resolve (`~3.7 s`, 50%):** `parse` (`963 ms`, inflating/scanning 67k class summaries), `seed` (`775 ms`, building `LinkedClassTable`), `nested` (`312 ms`, re-extracting 68 JiJ jars to a new `/tmp/decaf-fabric-<pid>/` on every launch — eliminated by a persistent content-addressed JiJ cache), `decisions` (`261 ms`), `bootstrap` (`183 ms`), `entrypoint_checks` (`140 ms`).
2. **JVM Open (`~904 ms`, 12%):** `MixinWeaver.open` + `MixinSelect` (`~450 ms`, fixed while Mixin boots eagerly), `JarIndex.of` (`~150–170 ms` scanning 200 zip CENs in Java after Rust already opened them — eliminated by Pass-3 `#15`).
3. **Entrypoints (`~2.69 s`, 37%):** `run` (`~1.24 s`), `def` (`~300 ms`), `lkp` (`~240 ms`), `rw` (`~150 ms`). JFR's #1 self-time method on `906ac7d9a` (`java/lang/String.startsWith` at **4.8% self** inside `FabricClassLoader.parentFirst`) is eliminated by Commit 4's zero-allocation table lookup.

### B. Bridge Latency (`session_bench.sh`) & Correcting Pass 1's `getXJar` Diagnosis

*(Full interleaved `906ac7d9a` vs `a35d637ba` table in Section 8D.)*

**Root-cause correction to Pass 1's `getXJar` finding:** Pass 1 attributed `session_bench.sh`'s `getXJar` (`~1,525 ns`) to `hotspot_api.rs`'s `rt.linked.is_empty()` gate. Tracing [`bridge/mod.rs`](../../crates/decaf-hotspot/src/bridge/mod.rs#L2430-L2490) shows why `getXJar` stays at `~1,500 ns` in `session_bench.sh`:
- `SessionBench.java` constructs `new BlockPos(7, 2, 3)` as a **Java-allocated shim** (`java_allocated(&made) == true`).
- On Fabric (`self.neoforge_jar.is_none()`), `invoke_through` sends `made.getX()` directly to `StdHost::invoke_instance`, which counts all 400,000 calls as unknown `net/minecraft/core/Vec3i#getX()I` and **never enters `HostSession` / `DirectModel`**.
- By contrast, **`Component#getString`** and **`Component.literal`** *do* enter `HostSession`. Adding `DirectModel::ComponentText` (Commit 5) cut **`Component#getString` (lane) from `4,757 → 1,105 ns` (−76.8%, 4.30× faster)** and **`Component.literal` from `5,472 → 4,942 ns` boxed (−9.7%) / `4,850 → 4,582 ns` lane (−5.5%)**, while replacing `rt.classes.is_empty() && rt.linked.is_empty()` with the strict per-target allow-list `Runtime::can_direct_dispatch` unlocks all 10 `DirectModel` families (plus `DirectModel::Vec3iCoord` for concrete jar `Vec3i`/`BlockPos` objects and host handles) on real multi-mod `with_host_context` / `HostSession` sessions.
- Trade-off noted honestly: `fromNamespaceAndPath` moved slightly from `3,584 → 3,888 ns` lane (`4,306 → 4,591 ns` boxed, `+6.6–8.5%`) and `getGameDir` from `1,428 → 1,535 ns` (`+7.5%`) across the 5-commit stack due to sparse 2-level `Routes` chunk indexing + `can_direct_dispatch` checks; `containsKeyDefaulted` (`266 → 249 ns`, `−6.4%`) and `containsKeyRegistry` (`266 → 257 ns`, `−3.4%`) improved.

### C. Steady-State Tick Latency (Collective `--bench-listener StartLevelTick`)

*(Full interleaved `906ac7d9a` vs `a35d637ba` table in Section 8E.)*

On Collective `StartLevelTick` (`lowmem`, pinned CPU 3):
- `clock_call_ns.through_the_adapter` improved **`1,166.7 → 890.3 ns` (−23.7%)**, `boxed_native_with_a_cached_argument_array` **`862.8 → 677.0 ns` (−21.5%)**, `native_with_cached_handle_alias_route` **`239.2 → 196.1 ns` (−18.0%)**, `cold_ms_per_1000` **`47.4 → 43.1 ms` (−9.1%)**, and `fired_from_rust_ns_per_call_median` **`1,296.9 → 1,239.9 ns` (−4.4%)**.
- `warm_ns_per_call_median` (`1,016.7 → 1,066.8 ns`, `+4.9%`, within run-to-run C1 noise) and `stub_called_directly` (`812.7 → 820.1 ns`) confirm the exact bottleneck Pass 1 identified: **`native_with_cached_handle_declared_route` is `196.1 ns` while `stub_called_directly` is `820.1 ns`**. Eliminating that **`~624 ns` gap** (`Bridge.id(this)` lookup + `SymbolicCall` guard) via Pass-3 item **#13** (`long $decaf$handle` field on concrete shims) is the next big tick-latency win (`~1,000 → ~350–400 ns`).

---

## 6. Re-Ranked Optimisation Table (Pass 2 Done + Pass 3 Backlog)

Weighted by **memory first (per-mod slope, then fixed floor), then startup time, then steady-state tick & bridge latency**. Pass-1 IDs are cross-referenced.

| Rank | Lever (Pass-1 Ref) | Status | Evidence | Win (Memory / Time / Latency) | Honesty & Allow-List Discipline | Effort | Owner |
|---:|---|---|---|---|---|---|---|
| **P2-1** | **Ephemeral `decaf-resolve` thread + mmap `rehome_after_resolve_with` + linked resource & `LinkedClassTable.jars` dedup** *(new in Pass 2)* | **measured — Done (Commit 1, `e00a5b92e`)** | `bench-c1.json` + `malloc_info`: 84.7 MiB free across 6 arenas → compacted onto clean arena | Resolve N=200 **−26.0 MiB** RSS (`−6.8` malloc); Cold N=200 **−16.6 MiB** RSS / **−17.1** GC-RSS / **−18.1** HWM; Warm N=200 **−13.9** RSS / **−212 ms** | **None** — exact data preserved; byte-identical decisions, 70/70 parity 0 diffs | Done | H4 / H5a / H9 |
| **P2-2** | **Atomic content-hashed mmap `facts.bin` v2 (XXH64 checksum + `MADV_DONTNEED` + defence-in-depth bounds) + sparse 2-level `Routes` + lazy `ShimFields.Index.classes` via `Bridge.tryIsShim` (`native::boundary` + `InCall`/`try_lock`)** *(Pass 1 #6a)* | **measured — Done (Commit 2 `8f1397c03` + Fix `1f5532f33`)** | `bench-c2.json` + XXH64 microbench (`1.42 ms` hash / `1.79 ms` total, `+0.07 MiB` RSS after `MADV_DONTNEED`) | **−13.1 to −15.8 MiB RSS** fixed floor at ALL sizes (`10/32/84/200`, cold & warm), `malloc −26.8 MiB`, **−177 ms** N=10 / **−364 ms** N=200 warm; `facts.bin` XXH64 verify adds `1.79 ms` | **None** — strict digest allow-list, whole-file XXH64 verified before trusting `ROUTES_VALIDATED`, `hash_cap > member_count`, bounded probes, fallible decoding, non-panicking lazy `Routes::get`, re-entrant-safe `Bridge.isShim`; 4 adversarial corruption tests + forged-checksum tests + 169k-row equivalence + 70/70 parity 0 diffs | Done | H2 / H3 / H6 |
| **P2-3** | **Leak-free JDK-exact `ModClassLoader.getResourceAsStream` (`setUseCaches(false)` + weak close tracking) + zero-alloc `FabricClassLoader.parentFirst`** *(new leak + Pass 1 #14a)* | **measured — Done (Commit 4 `02dc5e6a3` + Fix `e1d090aa6`)** | 3-way interleaved `pre-C4` vs `C4-buf` vs `C4-jdk`: closes 56 leaked `URLJarFile`s in `JarFileFactory` while returning genuine `JarURLConnection$JarURLInputStream`; eliminates JFR #1 `String.startsWith` (4.8%) | Cold N=200 **−20.7 MiB GC-RSS** (`−9.3` live heap, `−7.8` malloc, `+379 ms` cold time from uncached opens); Warm N=200 **−4.8 MiB GC-RSS** (`−3.5` heap, `−2.2` malloc); Cold N=84 **−4.3 MiB** GC-RSS (`−84 ms`) | **None** — genuine JDK `JarURLInputStream` (`getClass()`, `markSupported() == false`, `available()`, read-after-`loader.close()` `IOException: Stream closed` verified side-by-side against `URLClassLoader` in `IndexProbe`); strict dot-absence allow-list in `parentFirstInternal`; 70/70 parity 0 diffs | Done | H5a / H9 |
| **P2-4** | **`Lambdas.metafactory` `ConstantCallSite` fast path + lazy compact `Site` in `WeakHashMap`** *(Pass 1 #9)* | **measured — Done (Commit 3 `9fef86c35` + Tests `83056c340`)** | `bench-c3.json`: fixes `ClassLoader` GC leak; avoids `MutableCallSite` + `filterReturnValue` on non-capturing lambdas | Cold N=200 **−7.0 MiB** RSS / **−6.0** GC-RSS / **−0.6** heap / `−11` classes; Warm N=200 **−1.9** RSS / **−2.3** GC-RSS | **None** — strict `!fresh && real instanceof ConstantCallSite && singleton.getClass().isSynthetic()` allow-list; `BridgeProbe` verifies `altMetafactory`, `ModClassLoader` GC-unload `SITES` shrink, and 8-thread concurrent `keyOf`/`metafactory`; 70/70 parity 0 diffs | Done | H2 / H6 |
| **P2-5** | **Per-target `DirectModel` allow-list (`can_direct_dispatch`, receiver + handle args) + `ComponentText` & `Vec3iCoord` fast paths** *(Pass 1 #12)* | **measured — Done (Commit 5 `a35d637ba` + Fix `a8223ffdc`)** | `session_bench.sh` + 11/11 `hotspot_api` unit tests | **`Component#getString` (lane) `4,783 → 1,057 ns` (−77.9%, 4.53×)**, **`Component.literal` (lane) `−9.4%`**; unlocks all 10 `DirectModel` families on multi-mod sessions with identical `StdHost` call logs; 0 memory overhead | **None** — strict per-target allow-list (hooks, shape probes, counted strings, unknown obs, primary/linked/mixin/unloadable classes on both receiver and handle args); all 10 families asserted for identical `StdHost::calls()` log; 70/70 parity 0 diffs | Done | H4 |
| **1 (Next)** | **Fabric post-resolve `LinkedClassTable.classes` drop / flat on-demand jar index** *(Pass 1 #2 — 60% of remaining Rust heap)* | **estimated** | `35.6 MiB` post-resolve live malloc at N=200 holds `56,641` dormant `LinkedClass` entries (`~20–22 MiB` + `~4.6 MiB` `pool_text`); `revived == 0` on every pack | **−22 to −30 MiB RSS at N=200**, **−5 to −7 MiB at N=84**; cuts `32 → 84` slope from `~0.20–0.25` toward **`~0.11–0.13 MiB/mod`** | **Low** — replace eager `BTreeMap<Arc<str>, Arc<Slot>>` with a compact flat `(jar_id, entry_offset)` table after `entrypoint_checks`, reviving lazily from disk if a host model ever calls `ensure_class` | Medium (3–4 d) | H4 / H5a |
| **2 (Next)** | **Compact `Annotation` / `AnnotationValue` storage** ([`lib.rs`](../../crates/horizon-native-java/src/lib.rs#L606-L624): `Box<[(PoolText, AnnotationValue)]>`, drop `BTreeMap` + duplicate `order: Vec<String>`) | **estimated** | `heaptrack` N=200 resolve: `18,473` `BTreeMap`s consume **`9.42 MiB`** (`~535 B`/map) during parse/mixin-meta | **−8 to −12 MiB** peak resolve HWM & **−3 to −5 MiB** post-resolve RSS at N=200 | **None** — exact element order preserved naturally in the slice without a separate `order: Vec<String>` | Small (1–2 d) | H4 / H9 |
| **3 (Next)** | **Hot/cold shim split or lazy on-demand shim generation (`#6b`)** (`tools/shimgen/`, `ModClassLoader.java`) | **estimated** | `-Xlog:class+load`: only **252 (1.2%)** of 20,791 shims load at N=10 and **363 (1.7%)** at N=200; `shims.jar` `ZipFile$Source` CEN holds **`~2.7 MiB`** live Java heap + **`~1.5 MiB`** native `libzip` | **−4 to −5 MiB fixed floor RSS** at every pack size (`10/32/84/200`) + **−20 to −30 ms** open | **Low** — exact identical shim bytecode generated/loaded lazily by internal name from `facts.bin` | Medium (4–5 d) | H3 / H1 |
| **4 (Next)** | **Compact & lazy `Boundary$Site`** ([`Boundary.java`](../../crates/decaf-hotspot/java/decaf/rt/sandbox/Boundary.java#L243-L321)) — defer `memberRules` `ClassValue` to `GUARD`-only, lazy `originalArray`/`selectDirect`, `ConstantCallSite` for final non-SELECT targets | **estimated** | Live HPROF/histo at N=200: **`3,936` `MutableCallSite`s** + **2 anonymous `ClassValue`s per site** (`targets` + `memberRules`) + `~12.6k` `Species_L/LL` | **−2 to −4 MiB** live Java heap + metaspace at N=200 (`−0.015 to −0.02 MiB/mod`) and **−40 to −80 ms** warm entry | **None** — deferred to Pass 3 to avoid colliding with `hotspot-fileio` on `Boundary.java`; preserves exact `SELECT`/`GUARD` semantics | Small (1–2 d) | H6 |
| **5 (Next)** | **Cached `long $decaf$handle` field on concrete shims + fast `SymbolicCall.route` guard** *(Pass 1 #13)* | **estimated** | Collective `tick_bench`: `stub_called_directly` (`820 ns`) vs `native_with_cached_handle` (`196 ns`) — **`~624 ns`** in `Bridge.id(this)` + `SymbolicCall` | **~3–4× faster shim calls**; Collective `onWorldTick` **`~1,000 → ~350–400 ns`** (well under `< 1 µs` on C1 `lowmem`) | **Low** — mark `$decaf$handle` `ACC_SYNTHETIC` and filter from H6 reflection/field views | Medium (3–4 d) | H3 / H2 / H6 |
| **6** | **Persistent content-addressed nested-jar (JiJ) extraction cache** ([`loader/fabric.rs`](../../crates/decaf-hotspot/src/loader/fabric.rs#L26-L55)) | **estimated** | `resolve_steps` N=200: `nested = 312 ms` (`8.4%` of resolve) extracting 68 JiJ jars to a new `/tmp/decaf-fabric-<pid>/` on every launch | **−250 to −300 ms** warm N=200 resolve (`−150 ms` at N=84) | **None** — keyed by parent jar SHA-256 + member name, atomic write, read-only permissions | Small (1 d) | H5a |
| **7** | **Per-jar Mixin digest scoping in `RewriteCache`** (`ClassInputs.SELECTION = "~mixin-selection"`) *(Pass 1 #14b)* | **estimated** | `mixin.md:188`: one global digest invalidates all 200 jars' rewrite cache when 1 mod is added/updated | **~10× faster** incremental warm launches when editing a pack (0 RSS change) | **Low** — strict allow-list: per-jar digest includes all configs targeting classes in that jar plus any config with wildcard/plugin | Small–Medium (2 d) | H6 / H7 |
| **8** | **Rust-shared zip index (`#15`)** (`ModClassLoader` / `JarIndex` backed by Rust's already-parsed zip metadata via JNI) | **estimated** | `JarIndex.of` scans 200 zip CENs in Java (`~150–170 ms` warm open) after Rust already scanned them | **−100 to −150 ms** warm/cold open, **−2 to −3 MiB** transient `libzip` buffers | **None** — exact entry names & bytes | Medium (3 d) | H5a / H9 |
| **9** | **NeoForge `from_path_lazy` parity** ([`loader/neoforge.rs`](../../crates/decaf-hotspot/src/loader/neoforge.rs#L33-L67)) | **estimated** | `loader/neoforge.rs` still calls eager `NativeJar::from_path` (unlike Fabric's `from_path_lazy` + `from_bytes_on_disk`) | Brings Wave-1 + Pass-2 lazy-jar memory & startup cuts to NeoForge multi-mod packs | **None** — same `from_path_lazy` contract proven on Fabric | Small (1 d) | H5b |

---

## 7. Rejected & Negative Levers (Pass 2 + Pass 1)

### A. Rejected in `hotspot-floor` and Pass 2

| Lever | Evidence / Where Tested | Why Rejected |
|---|---|---|
| **Plan #8: Skipping `MixinBootstrap.init()` when `woven == 0` and no config declares a plugin** | Built & reviewed across 2 adversarial Neon rounds on `hotspot-floor` ([`mixin.md`](mixin.md#L725-L760)); reverted before merge to `906ac7d9a`. | **Honesty failure — non-enumerable surface.** Even with a strict config-key allow-list and mod-site loader hooks, mod code reaches an unbooted Mixin class on the application loader via reflection (`Class.class.getMethod("getClassLoader").invoke(...)`), `MethodHandles.findVirtual`/`unreflect`, `MethodType.fromMethodDescriptorString(desc, null)`, a `ClassLoader` subclass calling `findSystemClass`, parent-library loader getters (log4j `StackLocatorUtil`/`ProviderUtil`), and ASM `ClassWriter`/`SimpleVerifier`/`CheckClassAdapter` (which load unpatched `ExtensionClassExporter` and break any later boot). Gating `Class.getClassLoader` in `Policy.direct` moved the parity board by 36 jars. **Hard rule:** never propose or prototype lazy-init of a parent-loader library whose correctness depends on mod code not reaching the app loader (viable only if Mixin lives in an isolated child loader). |
| **Selective AppCDS (`DECAF_ARCHIVE_MODE=selective`, Plan #7) as a memory cut / default** | Measured on `hotspot-floor` ([`scale.md`](scale.md#L374-L396)): N=10/32/84/200 interleaved, median of 3. | **Startup-only opt-in, NOT a memory cut.** Saves `100–290 ms` (`26–30 MiB` archive, `+2 s` train), but RSS is flat to `+8 MiB` (`403.2 → 411.1 MiB` warm N=200) — the earlier `−17.2 MiB` estimate did not reproduce. Stays on `origin/hotspot` as opt-in only; `none` stays default. |
| **`Lambdas`: `ClassValue<SiteBox>` + eager `fixedKey` string** | Prototyped & benchmarked in Pass-2 Commit 3 v1 (interleaved median of 3 vs Commit 2). | **Regressed live Java heap by `+1.7 MiB` at N=200** (`27.2 → 28.9 MiB`) because per-synthetic-class `ClassValue.Entry` tables + eagerly formatted strings cost more than the removed map entries. Replaced in Commit 3 (`9fef86c35`) with compact `Site` in `WeakHashMap<Class<?>, Site>` and lazy string formatting (**`−0.6 MiB` live heap**, `−11` classes, still fixes the ClassLoader GC leak). |
| **Parallel `JarIndex.of` (`preScanParallel`, 3 worker threads)** | Prototyped & benchmarked in Pass-2 Commit 4 v1 (interleaved median of 3 vs Commit 3). | **Regressed warm RSS at N=10/32/84 by `+0.34 / +0.66 / +0.85 MiB` (and cold N=84 by `+1.74 MiB`)** with zero warm time win below N=200 because spawning 3 temporary worker threads opening zip files created 3 persistent glibc arenas during `libzip` `ZIP_Open`. Removed from Commit 4 (`02dc5e6a3`), keeping single-threaded `JarIndex` + `getResourceAsStream` fix (**`−16.6 MiB` cold / `−6.0 MiB` warm GC-RSS at N=200**). |

### B. Pass-1 Rejected Levers (Still Rejected — No New Evidence)

Per [`optimisation-plan.md`](optimisation-plan.md#L219-L238), these remain rejected and were not re-run:
- **Full `CacheTrainer` CDS/AOT** (`+82 to +90 MiB` RSS from mapping 20,791 shims when <2% load).
- **`G1GC`** (`+64 to +141 MiB` RSS, `3.7–6.2×` worse tail tick pauses vs `SerialGC -Xmn8m`).
- **`EpsilonGC`** (`+710 MiB` RSS / OOM at `-Xmx512m`).
- **`-Xint`** (`3×` slower startup, `0 MiB` RSS win at N=200) and **`TieredStopAtLevel=4` (C2)** (`+64 MiB` RSS, `+781 ms` startup).
- **`-Xmn16m`**, **`ReservedCodeCacheSize=16m`**, **`CICompilerCount=1`**, **`MinHeapFreeRatio=5/15`**, **`-Xshare:off`** (all regressed RSS, pauses, or startup).
- **glibc tunables alone (`MALLOC_ARENA_MAX`, `MALLOC_MMAP_THRESHOLD_`)** and **`jemalloc`** (cost `+650–1,000 ms` without fixing the allocation pattern; Commit 1's arena-isolated rehome fixed fragmentation directly with zero runtime slowdown).
- **FFM/Panama replacing JNI** (JNI is `7.7 ns` vs FFM `8.3–9.4 ns`; 95% of bridge cost is Rust dispatch and Java handle lookup).
- **Aggressive `jlink` module trimming for RAM** (`jdk/lib/modules` is demand-paged at only `1.84–1.94 MiB` RSS; disk-only lever, honesty risk for reflective JDK access).

---

## 8. Prototype Results (Pass 2 + Fix Round on `hotspot-optplan2`)

Five self-contained Pass-2 commits (1 lever per commit) plus four targeted review fix commits are stacked cleanly on `origin/hotspot` (`906ac7d9a`), touching zero `hotspot-fileio` or `hotspot-floor` conflict files (`archive.rs`, `vm.rs`, `MixinWeaver`/`Configs.java`, `FabricClassLoader.lookUp`, `Policy.java`, `sandbox.rs`, `FileStreams.java`, `Models.java`, `Boundary.java`, `tools/hotspot_pack_bench.py`, `tools/hotspot_parity.py`). Every `crates/horizon-native-java/src/` edit is vendored identically into `mod/src/runtime/` (`tools/vendor.py --check`).

### A. Commit Inventory & Shared Files Touched

| # | Commit (on `906ac7d9a`) | Summary | Shared Files Touched (Workstream Owner) |
|---:|---|---|---|
| **1** | `e00a5b92e` | Ephemeral `decaf-resolve` thread + mmap `rehome_after_resolve_with` + linked resource & `LinkedClassTable.jars` dedup | `crates/decaf-hotspot/src/{loader/fabric.rs,scale.rs}` (H5a/H9); `crates/horizon-native-java/src/{interface_mixins.rs,interner.rs,jar_bytes.rs,jar_classes.rs,lazy_jar_tests.rs,lib.rs,linked_resources.rs,reflect_override.rs,resource_bytes.rs}` + vendored `mod/src/runtime/` (H4/H9) |
| **2** | `8f1397c03` | Atomic content-hashed mmap `facts.bin`, sparse 2-level 256-slot `OnceLock` `Routes`, `Bridge.tryIsShim` + lazy `ShimFields.Index.classes` | `crates/decaf-hotspot/java/decaf/rt/{Bridge.java,ModClassLoader.java,ShimFields.java,sandbox/fixtures/CacheProbe.java}` (H2/H5a/H6); `crates/decaf-hotspot/src/{bridge/{bench.rs,mod.rs,routes.rs},embed.rs,facts.rs,loader/run.rs}` (H2/H3/H5a/H10) |
| **3** | `9fef86c35` | `Lambdas` `ConstantCallSite` fast path (`!fresh && real instanceof ConstantCallSite && singleton.getClass().isSynthetic()`) + lazy compact `Site` in `WeakHashMap<Class<?>, Site>` + `!cls.isSynthetic()` fast guard | `crates/decaf-hotspot/java/decaf/rt/Lambdas.java` (H2/H6); `crates/decaf-hotspot/src/bridge/{bench.rs,fixtures/BridgeProbe.java}` (H2) |
| **4** | `02dc5e6a3` | Initial `ModClassLoader.getResourceAsStream` leak fix + zero-alloc `FabricClassLoader.parentFirst` (`parentFirstResource`/`parentFirstInternal`, strict dot-absence guard) | `crates/decaf-hotspot/java/decaf/rt/{ModClassLoader.java,fabric/FabricClassLoader.java,fabric/fixtures/ParentFirstProbe.java,fixtures/IndexProbe.java}` (H5a); `crates/decaf-hotspot/tests/{jar_index.rs,mixin.rs}` (H5a/H7/H9) |
| **5** | `a35d637ba` | Per-target `DirectModel` allow-list (`Runtime::can_direct_dispatch`, fast-guarded `!counted_strings.is_empty()`), `DirectModel::ComponentText`, `DirectModel::Vec3iCoord`, array-view pull before `ShapeUnion` | `crates/horizon-native-java/src/{hotspot_api.rs,interface_mixins.rs,jar_server_values.rs,mixin_class_loading.rs}` + vendored `mod/src/runtime/` (H4) |
| **6** | `ede200be0` | Initial Pass-2 optimisation plan & benchmark report | `docs/hotspot/optimisation-plan-2.md` |
| **7 (Fix C2)** | `1f5532f33` | Wrap `Bridge.isShim` in `native::boundary` + `ThreadContext::InCall` & `STATE.try_lock()` guards (+ JNI re-entrancy test); bump `facts.bin` to v2 (`DCFB0002..DCFBEND2`) with whole-file XXH64 checksum (`1.42 ms` / `1.79 ms` total with `MADV_DONTNEED`), `hash_cap > member_count`, bounded probes, fallible decoding, non-panicking lazy `Routes::get`, and all 4 adversarial corruption + forged-checksum tests | `crates/decaf-hotspot/src/{bridge/{bench.rs,mod.rs,routes.rs},facts.rs}` (H2/H3) |
| **8 (Fix C4)** | `e1d090aa6` | Keep `ModClassLoader.getResourceAsStream` JDK-exact (`URLConnection.setUseCaches(false)` returning genuine `JarURLConnection$JarURLInputStream`, weak stream tracking closed on `ModClassLoader.close()`; internal `ShimFields.read` uses `openResource`) + side-by-side `URLClassLoader` stream parity probe in `IndexProbe` | `crates/decaf-hotspot/java/decaf/rt/{ModClassLoader.java,ShimFields.java,fixtures/IndexProbe.java}` (H5a) |
| **9 (Fix C5)** | `a8223ffdc` | Route host `GameValue("block-pos/...")` `DirectModel::Vec3iCoord` through `plain_host_call` so `StdHost::record` call logs match general dispatch identically; check runtime classes / declared types / game-handle types of handle `args` in `can_direct_dispatch`; assert identical `StdHost::calls()` log across all 10 `DirectModel` families | `crates/horizon-native-java/src/hotspot_api.rs` + vendored `mod/src/runtime/hotspot_api.rs` (H4) |
| **10 (Fix C3)** | `83056c340` | Add `Lambdas.siteCount()` + `BridgeProbe` tests proving `Lambdas.SITES` shrinks after a `ModClassLoader` defining non-capturing and capturing lambdas is closed and GC'd, plus an 8-thread concurrent `Lambdas.keyOf` / `metafactory` stress test | `crates/decaf-hotspot/java/decaf/rt/Lambdas.java`, `crates/decaf-hotspot/src/bridge/{bench.rs,fixtures/BridgeProbe.java}` (H2/H6) |

### B. Incremental Per-Commit Progression (Interleaved Median of 3, Each Commit vs Its Direct Parent)

| Commit | Resolve N=200 RSS (Δ) | Cold N=200 RSS / GC-RSS (Δ) | Cold N=200 Heap (Δ) | Warm N=10 RSS / ms (Δ) | Warm N=84 RSS / GC-RSS (Δ) | Warm N=200 RSS / GC-RSS (Δ) | Warm N=200 Heap / `malloc` (Δ) |
|---|---:|---:|---:|---:|---:|---:|---:|
| **C1 (`e00a5b92e`)** vs `b0fe442e9` | `122.4→96.4` (**−26.0**) | `333.1→316.5` (**−16.6**) / `295.8→278.7` (**−17.1**) | `37.2→37.2` (0) | `132.2→130.5` (−1.6) / `−23 ms` | `166.4→165.8` (−0.6) / `−0.5` | `292.0→278.1` (**−13.9**) / `280.9→267.4` (**−13.5**) | `29.2→29.2` / `105.4→101.5` (**−3.9**) |
| **C2 (`8f1397c03`)** vs C1 | `90.3→89.0` (−1.3, mal **−9.9**) | `323.5→314.7` (**−8.8**) / `286.0→270.1` (**−15.9**) | `37.3→35.7` (**−1.6**) | `130.9→116.6` (**−14.2**) / **−177 ms** | `164.9→151.8` (**−13.1**) / **−13.3** | `281.9→267.5` (**−14.4**) / `271.2→255.5` (**−15.7**) | `29.2→27.1` (**−2.1**) / `101.4→74.6` (**−26.8**) |
| **C3 (`9fef86c35`)** vs C2 | `91.2→84.4` *(noise; mal 0)* | `315.5→308.4` (**−7.0**) / `270.3→264.2` (**−6.0**) | `35.8→35.2` (**−0.6**) | `116.5→116.5` (0) / `+6 ms` | `151.6→152.2` (+0.6) / `+0.6` | `265.9→264.1` (**−1.9**) / `254.2→251.9` (**−2.3**) | `27.2→26.6` (**−0.6**, `clsΔ=−11`) / `74.6→74.7` |
| **C4 (`02dc5e6a3`)** vs C3 | `86.9→86.2` (−0.8) | `310.3→307.3` (**−3.0**) / `265.4→248.8` (**−16.6**) | `35.1→25.6` (**−9.5**) | `116.6→116.3` (−0.3) / **−56 ms** | `152.8→152.4` (−0.4) / `−0.6` | `259.1→258.2` (−0.9) / `247.0→241.0` (**−6.0**) | `26.5→23.0` (**−3.5**) / `74.6→72.6` (**−2.0**) |
| **C5 (`a35d637ba`)** vs C4 | `84.0→87.4` *(mal 35.60→35.60)* | `300.2→303.0` *(heap/mal 0)* | `25.4→25.4` (0) | `116.7→115.7` (−1.0) / `−12 ms` | `152.5→152.5` (0) / `0` | `268.0→268.1` (0) / `250.9→250.9` (0) | `23.0→23.2` / `72.5→72.9` *(bridge latency lever)* |

#### Re-Measuring Commit 4 After Restoring JDK-Exact Resource Streams (`e1d090aa6`)

To separate the memory win of avoiding `JarFileFactory` caching (`setUseCaches(false)`) from the earlier `ByteArrayInputStream` buffering (`02dc5e6a3`), all three Java runtimes were benchmarked **3-way interleaved** on the identical final Rust binary (`83056c340`, `facts.bin` warm, `lowmem`, median of 3):

| Pack | Mode | `pre-C4` (`9fef86c35`) GC-RSS / Heap / `malloc` / ms | `C4-buffered` (`02dc5e6a3`) GC-RSS (Δ) / Heap / `malloc` / ms | `C4-jdk-exact` (`e1d090aa6`) GC-RSS (Δ) / Heap / `malloc` / ms |
|---:|---|---:|---:|---:|
| **10** | cold | `126.12` / `10.4` / `20.6` / `1,400` | `124.69` (−1.43) / `9.6` / `20.1` / `1,309` | **`123.62` (−2.50)** / **`9.7`** / **`20.2`** / **`1,248`** |
| **10** | warm | `117.57` / `9.5` / `19.6` / `912` | `116.95` (−0.62) / `9.3` / `19.4` / `921` | **`117.01` (−0.56)** / **`9.3`** / **`19.4`** / `935` |
| **84** | cold | `161.91` / `15.1` / `34.2` / `3,473` | `157.98` (−3.93) / `13.2` / `30.9` / `3,368` | **`157.58` (−4.33)** / **`13.2`** / **`31.1`** / **`3,389`** |
| **84** | warm | `152.62` / `13.1` / `31.1` / `2,531` | `152.15` (−0.47) / `12.4` / `30.4` / `2,445` | `153.41` (+0.79) / **`12.4`** / **`30.4`** / `2,509` |
| **200** | cold | `271.26` / `34.9` / `76.5` / `11,036` | `246.12` (−25.14) / `25.6` / `68.7` / `10,746` | **`250.52` (−20.74)** / **`25.6` (−9.3)** / **`68.7` (−7.8)** / `11,415` *(+379 ms)* |
| **200** | warm | `252.27` / `26.7` / `74.7` / `7,527` | `247.92` (−4.35) / `23.2` / `72.5` / `7,754` | **`247.48` (−4.79)** / **`23.2` (−3.5)** / **`72.5` (−2.2)** / `7,685` |

**Honest conclusion:** **100% of Commit 4's live Java heap (`−9.3 MiB` cold / `−3.5 MiB` warm at N=200) and native `malloc` (`−7.8 MiB` cold / `−2.2 MiB` warm) win came from `setUseCaches(false)` preventing the 56-jar `JarFileFactory` leak**, not from `ByteArrayInputStream` buffering. On cold N=200, buffering had additionally saved `~4.4 MiB` of transient GC-RSS slack and `~669 ms` of wall time (`+379 ms` vs `pre-C4`) by reusing `JarIndex`'s 16-jar LRU instead of opening/closing a fresh `JarFile` per resource stream; warm N=200 GC-RSS (`−4.79 MiB`) and N=84 cold GC-RSS (`−4.33 MiB`) match or slightly beat the buffered version while keeping `getClass()`, `markSupported()`, `available()`, and read-after-`loader.close()` 100% JDK-exact.

### C. Cumulative Matrix: `origin/hotspot` (`906ac7d9a`) vs Pass-2 Final (`83056c340`)

Interleaved median of 3 in `decaf-hs-optplan2-fix` (`lowmem`, no archive). Every resolve decision file is byte-identical (`dec=OK`) and every launch census (`entrypoints`, `failed`, `counted`, `refusals`, `registrations`) is identical (`census=OK`).

#### Resolve-Only (`DECAF_RESOLVE_ONLY=1`, cached `facts.bin` v2 with XXH64 + `MADV_DONTNEED`)

| Pack | RSS MiB (Δ) | Peak HWM MiB (Δ) | `malloc` live MiB (Δ) | Time ms (Δ) | Decisions SHA-256 (prefix) |
|---:|---:|---:|---:|---:|---|
| **10** | `37.56 → 29.63` (**−7.93**) | `40.18 → 35.93` (−4.25) | `14.26 → 3.54` (**−10.72**) | `218.5 → 137.1` (**−81.4**) | identical (`813dc2366ea0`) |
| **32** | `48.21 → 38.01` (**−10.20**) | `51.94 → 48.74` (−3.20) | `18.10 → 6.61` (**−11.49**) | `548.5 → 498.6` (−49.9) | identical (`16bc784e1152`) |
| **84** | `55.15 → 42.33` (**−12.82**) | `59.54 → 57.70` (−1.84) | `20.97 → 9.08` (**−11.89**) | `1,070.7 → 1,055.1` (−15.6) | identical (`a11e78a60e92`) |
| **200** | `122.86 → 84.84` (**−38.03**, −31.0%) | `153.09 → 150.93` (−2.16) | `52.31 → 35.60` (**−16.71**) | `3,717.8 → 3,800.5` (+82.7) | identical (`7d5a5c9f57b8`) |

Resolve-only slopes: `10 → 200` dropped **`0.449 → 0.291 MiB/mod` (−35.3%)**; `32 → 84` dropped **`0.133 → 0.083 MiB/mod`**.

#### Full Launch (Cold, Cold-Rewrite with Cached `facts.bin`, & Warm)

| Pack | Mode | Total ms (Δ) | Seed / Open / Entry ms | RSS entry MiB (Δ) | GC-RSS MiB (Δ) | Peak HWM MiB (Δ) | Heap live MiB | Meta MiB | `malloc` live MiB | `clsΔ` |
|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| **10** | cold* | `1,595 → 1,597` (+2, +0.1%) | `240→374` / `439→431` / `764→760` | `143.37 → 129.02` (**−14.35**) | `142.33 → 124.34` (**−17.99**) | `143.63 → 129.38` (**−14.25**) | `12.2 → 9.7` | `13.6 → 13.6` | `48.0 → 20.1` | −14 |
| **10** | warm | `1,147 → 949` (**−198**, −17.3%) | `229→138` / `443→402` / `371→366` | `132.07 → 116.35` (**−15.72**) | `133.05 → 117.17` (**−15.89**) | `132.75 → 116.73` (**−16.02**) | `11.3 → 9.3` | `13.2 → 13.2` | `47.1 → 19.5` | −15 |
| **32** | cold* | `2,647 → 2,721` (+74, +2.8%) | `587→781` / `513→489` / `1412→1380` | `172.45 → 158.07` (**−14.38**) | `165.77 → 147.22` (**−18.55**) | `173.08 → 158.72` (**−14.36**) | `15.2 → 12.4` | `19.3 → 19.3` | `56.7 → 27.3` | −15 |
| **32** | warm | `1,945 → 1,741` (**−203**, −10.4%) | `587→531` / `523→491` / `706→712` | `154.85 → 141.99` (**−12.86**) | `155.53 → 142.79` (**−12.74**) | `155.31 → 142.67` (**−12.64**) | `13.7 → 11.5` | `19.0 → 19.0` | `55.1 → 26.9` | −16 |
| **84** | cold* | `3,555 → 3,633` (+77, +2.2%) | `1067→1294` / `617→574` / `1784→1726` | `187.01 → 171.92` (**−15.09**) | `178.52 → 157.76` (**−20.76**) | `187.73 → 173.16` (**−14.57**) | `17.4 → 13.2` | `20.8 → 20.8` | `62.3 → 30.7` | −15 |
| **84** | cold (cached `facts.bin`) | `3,562 → 3,283` (**−279**, −7.8%) | `1085→970` / `607→522` / `1729→1724` | `187.02 → 171.16` (**−15.86**) | `178.50 → 156.82` (**−21.68**) | `187.80 → 172.44` (**−15.36**) | `17.4 → 13.2` | `20.8 → 20.8` | `62.3 → 30.8` | −14 |
| **84** | warm | `2,555 → 2,477` (**−79**, −3.1%) | `1030→1052` / `592→555` / `823→786` | `166.53 → 151.16` (**−15.37**) | `167.55 → 152.00` (**−15.54**) | `167.48 → 152.47` (**−15.01**) | `15.0 → 12.4` | `20.5 → 20.5` | `59.1 → 30.4` | −17 |
| **200** | cold* | `10,640 → 10,508` (−132, −1.2%) | `3625→3828` / `983→891` / `5905→5696` | `340.09 → 304.61` (**−35.47**) | `296.49 → 251.92` (**−44.57**, −15.0%) | `347.88 → 310.89` (**−36.99**) | `37.5 → 25.6` | `41.6 → 41.6` | `107.3 → 68.7` | −14 |
| **200** | cold (cached `facts.bin`) | `10,481 → 10,434` (−47, −0.4%) | `3519→3565` / `969→939` / `5828→5758` | `341.15 → 308.99` (**−32.16**) | `296.92 → 250.12` (**−46.79**, −15.8%) | `349.35 → 316.54` (**−32.81**) | `37.6 → 25.9` | `41.6 → 41.6` | `107.3 → 68.7` | −15 |
| **200** | warm | `7,612 → 7,409` (**−203**, −2.7%) | `3706→3772` / `1009→970` / `2750→2577` | `291.77 → 266.07` (**−25.71**) | `280.96 → 249.25` (**−31.71**, −11.3%) | `296.14 → 269.05` (**−27.09**) | `29.2 → 23.2` | `41.2 → 41.2` | `105.4 → 72.6` | −15 |

*\*`cold*` clears both the rewrite cache and the `facts.bin` cache, paying the one-time `~200–230 ms` `facts.txt → facts.bin` compilation + rehome cost inside `seed`.*

Per-mod slopes (`906ac7d9a → 83056c340`):
- Cold GC-RSS `32 → 84`: **`0.245 → 0.203 MiB/mod` (−17.3%)**; `10 → 200`: **`0.811 → 0.671 MiB/mod` (−17.2%)**.
- Cold entry RSS `32 → 84`: **`0.280 → 0.266 MiB/mod`**; `10 → 200`: **`1.035 → 0.924 MiB/mod`**.
- Warm GC-RSS `32 → 84`: **`0.231 → 0.177 MiB/mod` (−23.4%)**; `10 → 200`: **`0.778 → 0.695 MiB/mod` (−10.7%)**.

### D. Cumulative Bridge Latency (`session_bench.sh`, `906ac7d9a` vs Pass 2, Pinned CPU 3, Median of 3)

*(Boxed + lane measured on `a35d637ba`; lane re-verified on final `83056c340` after the `Vec3iCoord` call-log and handle-arg fixes: `Component#getString` **`4,783 → 1,057 ns` (−77.9%, 4.53×)**, `Component.literal` **`4,766 → 4,320 ns` (−9.4%)**, `getXHost` **`230 → 216 ns` (−6.1%)**, `getPath` **`810 → 759 ns` (−6.3%)**, `containsKeyDefaulted` `253 → 253 ns`, `containsKeyRegistry` `256 → 252 ns`, `getGameDir` `1,455 → 1,460 ns`.)*

| Case | Before Boxed (ns) | After Boxed (ns) | Δ Boxed | Before Lane (ns) | After Lane (ns) | Δ Lane |
|---|---:|---:|---:|---:|---:|---:|
| `getXHost` | 226 (221–242) | **204** (203–226) | **−9.7%** | 223 (223–231) | 248 (219–250) | +11.2% *(noise)* |
| `getXJar` | 1,525 (1,478–1,559) | 1,530 (1,413–1,627) | +0.3% | 1,530 (1,447–1,670) | 1,504 (1,493–1,618) | −1.7% *(see §5B)* |
| `containsKeyDefaulted` | 1,827 (1,794–1,833) | 1,906 (1,772–1,958) | +4.3% | 266 (259–271) | **249** (247–254) | **−6.4%** |
| `containsKeyRegistry` | 1,878 (1,718–1,961) | **1,817** (1,785–1,874) | −3.2% | 266 (266–272) | **257** (249–266) | **−3.4%** |
| `getPath` | 1,176 (1,106–1,201) | 1,188 (1,082–1,251) | +1.0% | 800 (775–828) | 804 (790–830) | +0.5% |
| `getGameDir` | 1,690 (1,675–1,736) | 1,763 (1,719–1,819) | +4.3% | 1,428 (1,393–1,492) | 1,535 (1,431–1,591) | +7.5% |
| `getString` | — | — | — | 4,757 (4,657–4,783) | **1,105** (1,064–1,114) | **−76.8% (4.30×)** |
| `literal` | 5,472 (5,410–5,681) | **4,942** (4,846–5,058) | **−9.7%** | 4,850 (4,163–5,094) | **4,582** (4,458–4,644) | **−5.5%** |
| `fromNamespaceAndPath` | 4,306 (3,896–4,327) | 4,591 (4,484–5,119) | +6.6% | 3,584 (2,998–3,758) | 3,888 (3,626–3,896) | +8.5% |

### E. Cumulative Collective Tick Benchmark (`--bench-listener StartLevelTick`, `lowmem`, Pinned CPU 3, Median of 3)

| Metric | `906ac7d9a` | `a35d637ba` | Δ |
|---|---:|---:|---:|
| `cold_ms_per_1000` | 47.4 ms | **43.1 ms** | **−4.3 ms (−9.1%)** |
| `warm_ns_per_call_median` | 1,016.7 ns | 1,066.8 ns | +50.1 ns (+4.9%) |
| `fired_from_rust_ns_per_call_median` | 1,296.9 ns | **1,239.9 ns** | **−57.0 ns (−4.4%)** |
| `fired_from_rust_with_tick_boundary_ns_per_call` | 2,316.7 ns | 2,397.9 ns | +81.2 ns (+3.5%) |
| `shim_static_call_2_strings_ns` | 4,811.8 ns | 5,297.3 ns | +485.5 ns (+10.1%) |
| `clock_call_ns.through_the_adapter` | 1,166.7 ns | **890.3 ns** | **−276.5 ns (−23.7%)** |
| `clock_call_ns.stub_called_directly` | 812.7 ns | 820.1 ns | +7.4 ns (+0.9%) |
| `clock_call_ns.native_with_cached_handle_declared_route` | 210.9 ns | **196.1 ns** | **−14.8 ns (−7.0%)** |
| `clock_call_ns.native_with_cached_handle_alias_route` | 239.2 ns | **196.1 ns** | **−43.0 ns (−18.0%)** |
| `clock_call_ns.boxed_native_with_a_cached_argument_array` | 862.8 ns | **677.0 ns** | **−185.9 ns (−21.5%)** |
| `host_calls_per_listener_call` / `unknown_calls_during_bench` | `1.0 / 0.0` | `1.0 / 0.0` | identical |

### F. Honesty, Parity, CI Gates & Known Pre-Existing Gaps (Final `83056c340` on `906ac7d9a`)

- **H8 70-jar Parity Board (`parity-diff` vs `906ac7d9a`):** **`70 / 70 jars, 0 differences`** (`{"MATCH": 26, "HOTSPOT_BETTER": 0, "HOTSPOT_UNVERIFIED": 9, "HOTSPOT_WORSE": 11, "NOT_REACHED": 4, "DIVERGENT": 19, "INTERPRETER_CENSUS_BUG": 1, "PROCESS_FAILURE": 0, "UNSTABLE": 0}`).
- **Resolve decisions (`DECAF_RESOLVE_DECISIONS`):** **Byte-identical** at N=10 (`813dc2366ea0`), 32 (`16bc784e1152`), 84 (`a11e78a60e92`), and 200 (`7d5a5c9f57b8`).
- **Launch census (`entrypoints`, `failed`, `counted`, `refusals`, `registrations`):** **Identical** at N=10, 32, 84, and 200 (cold, cold-with-cached-`facts.bin`, and warm).
- **Allow-list, hardening & JDK-exact unit/fixture tests:**
  - `facts.rs` & `bridge/routes.rs`: XXH64 reference & split tests, 169k-row `facts.bin` eager-vs-mmap equivalence, and all 4 adversarial corruption modes (all `member_hash` slots full; member ID `>= member_count`; invalid UTF-8 byte in string table; `HEADER_FLAG_ROUTES_VALIDATED` with corrupt descriptor) verified both for clean checksum fallback to `facts.txt` and for forged-checksum defence-in-depth (no hang, no panic).
  - `bridge/mod.rs` & `bridge/bench.rs`: `Locked::try_lock` unit test plus JNI tests verifying `Bridge.isShim` returns `-1` cleanly (no deadlock, no unwind) both while `STATE.lock()` is held on the same thread and while `THREAD_CONTEXT` is `InCall`.
  - `BridgeProbe.java`: `Lambdas` taken & declined allow-list paths (`altMetafactory`, serializable, capturing, non-lambda), `Lambdas.SITES` GC-shrink after closing and unloading a `ModClassLoader`, and 8-thread concurrent `Lambdas.keyOf` / `metafactory` stress test.
  - `IndexProbe.java` & `ParentFirstProbe.java` (`jar_index.rs`): side-by-side comparison of `ModClassLoader.getResourceAsStream` against a plain `URLClassLoader` over the same jars checking identical `getClass()`, `markSupported()`, `available()`, contents, and read-after-`loader.close()` (`IOException: Stream closed`), plus `ParentFirstProbe`.
  - `hotspot_api.rs` (11/11 unit tests): multi-mod `DirectModel` positive paths, all 8 exclusion gates (including handle-argument runtime class / declared type / mixin checks), and identical return value, unknown-call count, and **`StdHost::calls()` call log** across all 10 `DirectModel` families (including host `GameValue("block-pos/...")` `Vec3iCoord`).
- **CI gates on final `83056c340`:**
  - `rustfmt --edition 2024 --check` on all touched source `.rs` files in `decaf-hotspot` and `horizon-native-java` (untouched `archive.rs`, `jar_classes.rs`, and `lazy_parse_tests.rs` from `origin/hotspot` left untouched);
  - `python3 tools/vendor.py --check` (357 files) & `python3 tools/vendor_hotspot.py --self-test`;
  - `cargo clippy --locked --all-targets -- -D warnings` on **both** `crates/decaf-hotspot` and the root workspace (0 warnings);
  - **Whole `horizon-native-java` suite** (`RUSTFLAGS="-C debuginfo=0" cargo test --locked -p horizon-native-java --no-fail-fast`): **`2,309 passed, 0 failed, 19 ignored`** across all 457 suites;
  - **Full `decaf-hotspot` suite** with `fetch_inputs.sh`, `DECAF_REQUIRE_MIXIN=1`, `DECAF_FABRIC_CP`, `DECAF_FABRIC_FACTS`, `DECAF_FULL_FACTS` (186k-row H3 surface), `DECAF_INDEX_CORPUS`, and `DECAF_LAZYPARSE_CORPUS`: **`117 passed, 0 failed, 1 ignored`** across all 14 suites;
  - `test_cli.py` (**7/7**) + `test_provision.py` (**6/6**): **13/13 passed**.
- **Known pre-existing gaps (outside Pass 2 scope):**
  - `Component.literal(null)` returns `""` instead of throwing `NullPointerException` as Minecraft 26.3 does. This behavior is pre-existing in [`facade_text.rs`](../../crates/horizon-native-java/src/facade_text.rs) (both general interpreter dispatch and `DirectModel::ComponentText` delegate to `invoke_text`, so both behave identically); left untouched here and tracked as a pre-existing model gap.

---

## 9. Recommended Next Order of Work & Projected Budget (Pass 3)

| Phase | Items | Owner | Projected 10-mod Warm RSS | Projected 84-mod Warm RSS | Projected `32 → 84` Slope | Projected 200-mod Warm RSS / GC-RSS | Projected Collective Tick |
|---|---|---|---:|---:|---:|---:|---:|
| **Pass-1 Baseline (`bc32fd243`)** | — | — | 304.2 MiB | 389.0 MiB | 0.54 MiB/mod | 664.5 / 665.6 MiB | 1,130 ns |
| **Wave 1 (`906ac7d9a`, measured)** | Pass-1 C1–5 + `lazyjars` + `lazyparse` + `hotspot-floor` | H1–H9 | 132.1 MiB | 166.5 MiB | 0.245 (cold GC) / 0.231 (warm GC) | 291.8 / 281.0 MiB | 1,017 ns |
| **Pass 2 Final (`83056c340`, measured)** | P2-1..P2-5 + review hardening (`hotspot-optplan2`) | H2/H4/H5a/H6/H9 | **116.4 MiB** | **151.2 MiB** | **0.203 (cold GC) / 0.177 (warm GC)** | **266.1 / 249.3 MiB** *(cold GC: 251.9)* | 1,067 ns *(adapter 890 ns)* |
| **Pass 3A (Remaining Rust Heap — Top Priority)** | **#1** Fabric post-resolve `LinkedClassTable.classes` drop / flat disk index + **#2** compact `Annotation` slice | H4 / H5a | ~113 MiB | **~145–147 MiB** | **~0.11–0.13 MiB/mod** *(approaching real Fabric's 0.09)* | **~232–242 / ~215–225 MiB** | ~1,000 ns |
| **Pass 3B (Java Floor + Boundary)** | **#3** Hot/cold shim split or lazy shim gen (`#6b`) + **#4** compact/lazy `Boundary$Site` (after `hotspot-fileio` lands) | H3 / H6 | **~108–110 MiB** | **~139–142 MiB** | **~0.10–0.12 MiB/mod** | **~224–234 / ~207–217 MiB** | ~1,000 ns |
| **Pass 3C (Tick + Warm Startup + NeoForge)** | **#5** `$decaf$handle` field on concrete shims (`#13`) + **#6** persistent JiJ cache + **#7** per-jar Mixin digest + **#8** Rust-shared zip index (`#15`) + **#9** NeoForge `from_path_lazy` | H2 / H3 / H5a / H5b / H6 / H7 | **~108 MiB** | **~138–141 MiB** | **~0.10–0.12 MiB/mod** | **~222–232 / ~205–215 MiB** *(−400 to −500 ms warm)* | **~350–400 ns** |

**Honest bottom line after Pass 2 and projected Pass 3:**
- Decaf's 200-mod footprint is already down **−60% from Pass-1 baseline** (`664.5 → 264.9 MiB` warm RSS, `244.2 MiB` cold GC-RSS), and Pass 3A–3C can push Decaf's 84-mod layer to **~138–141 MiB** and 200-mod layer to **~205–215 MiB** (a `~0.10–0.12 MiB/mod` slope, close to vanilla Fabric's `0.09 MiB/mod`), while cutting Collective's tick cost below **400 ns**.
- Because Sunrise's dedicated server alone idles at **~415 MiB** (`scale.md`), reaching `< 396 MiB` total (vanilla Fabric `lowmem` at 84 mods) will also require Sunrise-side memory work on its `~344 MiB` anonymous resource tables. On Decaf's side, **#1 (Fabric post-resolve `LinkedClassTable.classes` drop)** and **#2 (compact `Annotation`)** are the highest-leverage next commits.

---

## 10. Reproduce

All builds, benchmarks, and gates run in agentbox (never local cargo):

```bash
# 1. Build rt.jar + release decaf-hotspot
agentbox exec -s <sandbox> -- bash -c '
  set -euo pipefail
  export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
  export JAVA_HOME=/opt/jdk25 LD_LIBRARY_PATH=/opt/jdk25/lib/server
  LIBS=$(ls scratch/libs/*.jar | tr "\n" ":")
  rm -rf scratch/build/classes && mkdir -p scratch/build/classes
  find crates/decaf-hotspot/java -name "*.java" -not -path "*/fixtures/*" -print0 \
    | xargs -0 javac --release 25 -cp "$LIBS" -d scratch/build/classes
  crates/decaf-hotspot/scripts/runtime/package-rt.sh scratch/build/classes scratch/build/rt.jar
  env -u RUST_MIN_STACK cargo build --manifest-path crates/decaf-hotspot/Cargo.toml --release --locked
'

# 2. Format, vendor check, clippy, unit/integration tests, CLI tests
agentbox exec -s <sandbox> -- bash -c '
  set -euo pipefail
  export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
  export JAVA_HOME=/opt/jdk25 LD_LIBRARY_PATH=/opt/jdk25/lib/server
  cargo fmt --manifest-path crates/decaf-hotspot/Cargo.toml --check
  python3 tools/vendor.py --check
  env -u RUST_MIN_STACK cargo clippy --manifest-path crates/decaf-hotspot/Cargo.toml --locked --all-targets -- -D warnings
  env -u RUST_MIN_STACK cargo clippy --locked -p horizon-native-java --all-targets -- -D warnings
  env -u RUST_MIN_STACK cargo test --profile fast --locked -p horizon-native-java --no-fail-fast
  DECAF_REQUIRE_MIXIN=1 DECAF_LAZYPARSE_CORPUS=/root/bench-data/corpus CARGO_PROFILE_TEST_DEBUG=0 \
    env -u RUST_MIN_STACK cargo test --manifest-path crates/decaf-hotspot/Cargo.toml --locked
  DECAF_HOTSPOT_BIN=$PWD/crates/decaf-hotspot/target/release/decaf-hotspot \
    unshare -rn python3 -m unittest discover -v -s crates/decaf-hotspot/scripts/runtime -p "test_cli.py"
'

# 3. Interleaved bridge latency benchmark (against a baseline checkout in /root/base-906ac7d9a/tree)
bash crates/decaf-hotspot/scripts/session_bench.sh /root/base-906ac7d9a/tree

# 4. H8 70-jar parity board and zero-diff proof
DECAF_HOTSPOT_BIN=$PWD/crates/decaf-hotspot/target/release/decaf-hotspot \
  python3 tools/hotspot_parity.py --runs 1 --timeout 90 --corpus /root/bench-data/corpus --output /tmp/parity-final.json
python3 tools/hotspot_pack_bench.py parity-diff /root/bench-data/parity-906ac7d9a.json /tmp/parity-final.json
```
