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

### Headline Wins in Pass 2 (`906ac7d9a` → `dd640c152`, Pass 2 + Fix Rounds 1–2 on `hotspot-optplan2`)

All code commits are stacked cleanly on `origin/hotspot` (`906ac7d9a`), re-measured interleaved after Fix Round 2 (median of 3, `lowmem`, no archive). Note: `RSS` (`after_entry`) is measured before end-of-launch `State::verify_facts()`, while `GC-RSS` is measured after `verify_facts()` re-hashes `facts.bin` and calls `madvise(MADV_DONTNEED)` on the `10.15 MiB` read-only mapping plus `System.gc()` + `malloc_trim(0)`.

| Metric | `origin/hotspot` (`906ac7d9a`) | Pass-2 Final (`dd640c152`) | Δ |
|---|---:|---:|---:|
| **Resolve-only RSS, N=200** | 122.58 MiB | **84.17 MiB** | **−38.41 MiB (−31.3%)** |
| **Resolve-only slope, 10 → 200** | 0.446 MiB/mod | **0.311 MiB/mod** | **−30.3%** |
| **10-mod warm RSS / GC-RSS** | 129.88 / 130.34 MiB | **113.45 / 106.18 MiB** | **−16.43 / −24.16 MiB** |
| **10-mod warm startup** | 1,170 ms | **990 ms** | **−180 ms (−15.4%)** |
| **84-mod cold RSS / GC-RSS** | 185.47 / 175.05 MiB | **169.34 / 145.55 MiB** | **−16.13 / −29.50 MiB** |
| **84-mod cold startup (empty facts cache / cached `facts.bin`)** | 3,583 / 3,441 ms | **3,570 / 3,327 ms** | **−13 ms (−0.4%) / −114 ms (−3.3%)** |
| **84-mod warm RSS / GC-RSS / startup** | 165.24 / 165.79 MiB / 2,732 ms | **149.63 / 141.22 MiB / 2,491 ms** | **−15.61 / −24.57 MiB / −241 ms (−8.8%)** |
| **200-mod cold RSS / GC-RSS / HWM** | 335.15 / 294.03 / 343.05 MiB | **304.06 / 238.40 / 310.20 MiB** | **−31.09 / −55.63 (−18.9%) / −32.85 MiB** |
| **200-mod cold startup (empty facts cache / cached `facts.bin`)** | 10,440 / 10,291 ms | **10,860 / 10,055 ms** | **+420 ms (+4.0%) / −237 ms (−2.3%)** |
| **200-mod warm RSS / GC-RSS / HWM** | 289.05 / 277.99 / 294.05 MiB | **264.86 / 236.92 / 267.43 MiB** | **−24.20 / −41.07 (−14.8%) / −26.61 MiB** |
| **200-mod warm startup** | 7,264 ms | **7,068 ms** | **−196 ms (−2.7%)** |
| **200-mod live Java heap (cold / warm)** | 37.0 / 28.6 MiB | **25.4 / 23.0 MiB** | **−11.6 (−31.4%) / −5.6 MiB (−19.6%)** |
| **200-mod `malloc` in use (cold / warm)** | 109.8 / 107.7 MiB | **71.1 / 74.7 MiB** | **−38.7 (−35.2%) / −33.0 MiB (−30.6%)** |
| **Cold GC-RSS slope `32 → 84` / `10 → 200`** | 0.253 / 0.819 MiB/mod | **0.176 / 0.660 MiB/mod** | **−30.6% / −19.4%** |
| **Warm GC-RSS slope `32 → 84` / `10 → 200`** | 0.235 / 0.777 MiB/mod | **0.209 / 0.688 MiB/mod** | **−11.0% / −11.5%** |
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

1. **Leaked `URLJarFile`s from Decaf's internal class-file readers (Fixed in Commit 4 + `dd640c152`):** On `906ac7d9a`, Decaf's own internal bytecode rewriter (`ShimFields.read` and `ModClassLoader.hierarchyBase`'s `ClassHierarchyResolver.ofResourceParsing(this)`) read `.class` files through `ModClassLoader.getResourceAsStream`, which opened `jar:file:...` connections with default `useCaches=true` and permanently pinned **56 mod `URLJarFile`s in HotSpot's static `sun.net.www.protocol.jar.JarFileFactory`** (`~9.4 MiB` cold / `~3.5 MiB` warm Java heap + `~7.8 MiB` cold / `~2.1 MiB` warm native `libzip` buffers at N=200). Both early attempts that overrode `ModClassLoader.getResourceAsStream` — `02dc5e6a3` (`ByteArrayInputStream`) and `e1d090aa6` (`conn.setUseCaches(false)`) — were reverted after adversarial review: `setUseCaches(false)` closes its private `JarFile` on `in.close()`, causing a **STORED** entry read after `in.close()` to throw `ZipException: ZipFile closed` where both real mod loaders return `-1` (and diverging after `loader.close()` on `getResource().openStream()` / `openConnection().getJarFile()`). Inspecting both real loaders via `javap` confirms they match each other: Fabric Loader 0.20.1's `KnotClassLoader.getResourceAsStream` delegates to `KnotClassLoader$DynamicURLClassLoader extends URLClassLoader` (default `useCaches=true`), and NeoForge 26.3's `TransformingClassLoader extends ModuleClassLoader` (`loader-12.0.12.jar`) inherits `ClassLoader.getResourceAsStream` over `JarFileContents.findFile`'s `jar:<path>!/<entry>` URLs (also `JarURLConnection` with default `useCaches=true`). Commit `dd640c152` therefore removes the `ModClassLoader.getResourceAsStream` override completely (inheriting `URLClassLoader.getResourceAsStream` verbatim) and routes **only Decaf's own internal, mod-invisible readers** (`ShimFields.read` and `ModClassLoader.openHierarchyResource`) through `openResource`. A 3-way interleaved benchmark (Section 8B) proves those two internal readers caused **100% of the 56-jar `JarFileFactory` leak (`−9.4 MiB` cold / `−3.5 MiB` warm live heap, `−7.8 MiB` cold / `−2.1 MiB` warm `malloc`, `−18.48 MiB` cold / `−12.11 MiB` warm GC-RSS at N=200; `−4.12 MiB` cold / `−1.58 MiB` warm GC-RSS at N=84)** with no cold-time penalty (`−108 ms` cold / `−121 ms` warm at N=84; `−134 ms` warm at N=200).
2. **`ShimFields.Index.classes` (Fixed in Commit 2):** Eagerly held 20,791 shim class names in Java (`~2.0 MiB` fixed floor) — eliminated via JNI `Bridge.tryIsShim` into Rust's mmap `Facts`.
3. **`Lambdas` `MutableCallSite` + strong `SITES` map (Fixed in Commit 3):** Held strong `Class<?>` keys (ClassLoader GC leak) and eager formatted strings. Replaced with compact lazy `Site` (`182 KB` across 3,801 sites at N=200) in `WeakHashMap<Class<?>, Site>` (`172 KB`), saving `−0.6 MiB` live heap and `−11` classes at N=200.
4. **`Boundary$Site` (`Boundary.java:243-321`, Open for Pass 3):** At N=200, live histo retains **`3,936` `MutableCallSite`s**, **`10,615` `MemberName`s**, **`7,302` `Species_L`**, **`5,317` `Species_LL`**, and **two anonymous `ClassValue` instances (`targets` + `memberRules`) on every `Boundary$Site`** (`~2–4 MiB` live heap + metaspace + C1 code). Deferred to Pass 3 to avoid colliding with `hotspot-fileio` on `Boundary.java`.

**Post-Pass-2 live Java heap histo (N=200 warm, `post_profile.py`):** `[B` fell **`13.56 → 9.25 MB` (−4.30 MB, −31.7%)**, `String` fell **`84,018 / 2.02 MB → 67,568 / 1.62 MB`**, `HashMap$Node` fell **`33,606 → 19,307`**, and total agent `smaps` RSS fell **`262.48 → 240.68 MiB` (−21.80 MiB)**.

**Metaspace (`41.2 MiB` at N=200 warm, `11,984` classes):** `4,448` mod classes + `4,085` hidden mod lambdas + `1,355` CDS + `561` Mixin+ASM + `559` `java.base` + `461` parent-libs + `363` shims (`1.7%` of 20,791) + `96` `decaf-rt`. The `~28 MiB` metaspace growth from N=10 → N=200 (`~3.3 KiB/class`) is inherent to defining 8.5k mod classes and lambdas on HotSpot.

---

## 5. Startup Time, Bridge Latency, and Tick Profiles

### A. Startup Breakdown (`906ac7d9a` → `dd640c152`)

On **warm launches** (both `facts.bin` and rewrite cache present), Pass 2 cut startup across every pack size:
- **N=10 warm:** `1,170 → 990 ms` (**−180 ms, −15.4%**) — `seed 235 → 144 ms`, `open 423 → 409 ms`.
- **N=32 warm:** `1,954 → 1,690 ms` (**−264 ms, −13.5%**) — `seed 522 → 480 ms`, `open 528 → 464 ms`, `entry 712 → 669 ms`.
- **N=84 warm:** `2,732 → 2,491 ms` (**−241 ms, −8.8%**) — `seed 1,060 → 1,012 ms`, `open 603 → 568 ms`, `entry 888 → 811 ms`.
- **N=200 warm:** `7,264 → 7,068 ms` (**−196 ms, −2.7%**) — `open 961 → 891 ms`, `entry 2,608 → 2,551 ms`.

**Cold startup timing (honest accounting of empty `facts.bin` cache vs cached `facts.bin`):**
- When **both** the rewrite cache and the `facts.bin` cache are cleared (first launch ever on a new H3 shim release), `seed` pays a one-time `~200–230 ms` to compile `facts.txt → facts.bin` (descriptor validation + XXH64 checksum + temp+`sync_all`+atomic rename + mmap) plus arena rehoming. That makes pure-cold launches slightly slower at N=10 (`1,456 → 1,526 ms, +4.7%`), N=32 (`2,678 → 2,725 ms, +1.8%`), and N=200 (`10,440 → 10,860 ms, +4.0%`, `seed +601 ms` including `sync_all`), while N=84 is flat (`3,583 → 3,570 ms, −0.4%`).
- Once `facts.bin` has been compiled once for that H3 shim release, **cold-rewrite launches of a brand-new modpack** hit `facts.bin` immediately and are faster at both N=84 (**`3,441 → 3,327 ms, −114 ms, −3.3%`**) and N=200 (**`10,291 → 10,055 ms, −237 ms, −2.3%`**).
- **`facts.bin` v2 checksum & post-verify mutation hardening (`1f5532f33`, `d4d064f1d`):** On the pinned H3 Fabric `facts.bin` (`10.15 MiB`, `10,641,952 bytes`), pure-Rust streaming XXH64 verification takes **`1.42 ms` median (`7.51 GB/s`)**; total `mmap + XXH64 verify + MADV_DONTNEED` takes **`1.79 ms` median** (`1.59–2.76 ms`), dropping clean file-backed PTEs back to **`+0.07 MiB`** process RSS while leaving pages warm in the kernel page cache. Because Linux `PROT_READ | MAP_PRIVATE` shares clean pages with the page cache (it is *not* an immutable snapshot, and `MADV_DONTNEED` re-faults from the backing inode), `d4d064f1d` hardens the full lifecycle: (a) every Decaf writer writes a temp file in the same directory, calls `sync_all()`, and atomically renames (`persist`) into place (so concurrent rebuilds replace the directory entry with a new inode while live mappings stay untouched); (b) `MmapBytes` retains the open `File` descriptor and its `(dev, ino, len, mtime)` identity for the life of the mapping; (c) at the end of every launch/report (`run.rs`, `neoforge.rs`, `bin/parity.rs`, `embed.rs`/`close_with_host`), `State::verify_facts()` re-checks `fstat` on the open fd and re-hashes the mapped bytes with XXH64 (`~1.5 ms`, followed by `MADV_DONTNEED`), poisoning the session under `POISONED_BY_FACTS` so the run is reported as `verdict: "refused"` and never as clean on any in-place overwrite. **Out-of-scope note:** a hostile external third party truncating Decaf's private cache file in place while a launch is mid-read can still trigger `SIGBUS` (a loud crash, never a silent wrong answer; protecting against third-party in-place truncation of Decaf's own cache directory is out of scope).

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
| **P2-2** | **Atomic temp+fsync+rename mmap `facts.bin` v2 (open-fd identity + open & end-of-launch XXH64 verify + `POISONED_BY_FACTS` + `MADV_DONTNEED`) + sparse 2-level `Routes` + lazy `ShimFields.Index.classes` via `Bridge.tryIsShim`** *(Pass 1 #6a)* | **measured — Done (Commit 2 `8f1397c03` + Fixes `1f5532f33`, `d4d064f1d`)** | `bench-c2.json` + XXH64 microbench (`1.42 ms` hash / `1.79 ms` total, `+0.07 MiB` RSS after `MADV_DONTNEED`) | **−13.1 to −15.8 MiB** entry RSS (`−23 to −25 MiB` GC-RSS after end-of-launch `MADV_DONTNEED`) fixed floor at ALL sizes (`10/32/84/200`), `malloc −26.8 MiB`, **−180 ms** N=10 / **−196 ms** N=200 warm | **None** — strict digest allow-list, temp+fsync+rename writers, retained open fd + `(dev, ino, len, mtime)` + end-of-launch XXH64 re-check poisoning session as `POISONED_BY_FACTS` (`verdict: "refused"`), checked `usize::try_from`, `Bridge.nativesRegistered()` latch reset, `native::boundary` + `InCall`/`try_lock`; third-party in-place truncation SIGBUS documented out of scope; 70/70 parity 0 diffs | Done | H2 / H3 / H6 |
| **P2-3** | **Internal `openResource` for `ShimFields.read` & `ModClassLoader.openHierarchyResource` (with verbatim inherited `URLClassLoader.getResourceAsStream`) + zero-alloc `FabricClassLoader.parentFirst`** *(new leak + Pass 1 #14a)* | **measured — Done (Commit 4 `02dc5e6a3` + Fix `dd640c152`)** | 3-way interleaved `pre-C4` vs `ShimFields`-only vs `dd640c152` + `javap` of Fabric Knot 0.20.1 & NeoForge 26.3 (`loader-12.0.12.jar`): closes 56 internal-rewriter `URLJarFile` leaks while keeping `ModClassLoader.getResourceAsStream` identical to both real loaders | Cold N=200 **−18.48 MiB GC-RSS** (**−9.4** live heap, **−7.8** malloc); Warm N=200 **−12.11 MiB GC-RSS** (**−3.5** heap, **−2.1** malloc, **−134 ms**); Cold N=84 **−4.12 MiB** GC-RSS (**−108 ms**); Warm N=84 **−1.58 MiB** (**−121 ms**) | **None** — `ModClassLoader` does NOT override `getResourceAsStream` (inherits `URLClassLoader.getResourceAsStream` with `useCaches=true`, matching both Fabric Knot and NeoForge FML, including STORED entry read-after-`in.close()` returning `-1` verified in `IndexProbe`); only mod-invisible internal rewriter reads use `openResource`; strict dot-absence allow-list in `parentFirstInternal`; 70/70 parity 0 diffs | Done | H5a / H9 |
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
| **Parallel `JarIndex.of` (`preScanParallel`, 3 worker threads)** | Prototyped & benchmarked in Pass-2 Commit 4 v1 (interleaved median of 3 vs Commit 3). | **Regressed warm RSS at N=10/32/84 by `+0.34 / +0.66 / +0.85 MiB` (and cold N=84 by `+1.74 MiB`)** with zero warm time win below N=200 because spawning 3 temporary worker threads opening zip files created 3 persistent glibc arenas during `libzip` `ZIP_Open`. Removed from Commit 4 (`02dc5e6a3`). |
| **`ModClassLoader.getResourceAsStream` override (`ByteArrayInputStream` in `02dc5e6a3`, `URLConnection.setUseCaches(false)` in `e1d090aa6`)** | Adversarial Neon reviews Round 1 & Round 2 + `javap` of `fabric-loader-0.20.1.jar` and NeoForge `loader-12.0.12.jar`. | **Mod-visible stream divergence.** `ByteArrayInputStream` changed `getClass()` / `markSupported()` / close semantics. `setUseCaches(false)` returned `JarURLConnection$JarURLInputStream` but closed its private `JarFile` on `in.close()`, causing a **STORED** entry read after `in.close()` to throw `ZipException: ZipFile closed` where both real Fabric Knot (`DynamicURLClassLoader extends URLClassLoader`) and NeoForge FML (`ModuleClassLoader` -> `ClassLoader.getResourceAsStream` on `jar:file:...`) return `-1`, and diverged after `loader.close()` on `getResource().openStream()` / `openConnection().getJarFile()`. Reverted in `dd640c152`; moving only Decaf's internal, mod-invisible readers (`ShimFields.read` and `ModClassLoader.openHierarchyResource`) to `openResource` preserved **100% of the heap & malloc win** with zero divergence from either real mod loader. |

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

## 8. Prototype Results (Pass 2 + Fix Rounds 1–2 on `hotspot-optplan2`)

Five self-contained Pass-2 commits (1 lever per commit) plus six targeted review fix commits (Round 1 + Round 2) are stacked cleanly on `origin/hotspot` (`906ac7d9a`), touching zero `hotspot-fileio` or `hotspot-floor` conflict files (`archive.rs`, `vm.rs`, `MixinWeaver`/`Configs.java`, `FabricClassLoader.lookUp`, `Policy.java`, `sandbox.rs`, `FileStreams.java`, `Models.java`, `Boundary.java`, `tools/hotspot_pack_bench.py`, `tools/hotspot_parity.py`). Every `crates/horizon-native-java/src/` edit is vendored identically into `mod/src/runtime/` (`tools/vendor.py --check`).

### A. Commit Inventory & Shared Files Touched

| # | Commit (on `906ac7d9a`) | Summary | Shared Files Touched (Workstream Owner) |
|---:|---|---|---|
| **1** | `e00a5b92e` | Ephemeral `decaf-resolve` thread + mmap `rehome_after_resolve_with` + linked resource & `LinkedClassTable.jars` dedup | `crates/decaf-hotspot/src/{loader/fabric.rs,scale.rs}` (H5a/H9); `crates/horizon-native-java/src/{interface_mixins.rs,interner.rs,jar_bytes.rs,jar_classes.rs,lazy_jar_tests.rs,lib.rs,linked_resources.rs,reflect_override.rs,resource_bytes.rs}` + vendored `mod/src/runtime/` (H4/H9) |
| **2** | `8f1397c03` | Atomic content-hashed mmap `facts.bin`, sparse 2-level 256-slot `OnceLock` `Routes`, `Bridge.tryIsShim` + lazy `ShimFields.Index.classes` | `crates/decaf-hotspot/java/decaf/rt/{Bridge.java,ModClassLoader.java,ShimFields.java,sandbox/fixtures/CacheProbe.java}` (H2/H5a/H6); `crates/decaf-hotspot/src/{bridge/{bench.rs,mod.rs,routes.rs},embed.rs,facts.rs,loader/run.rs}` (H2/H3/H5a/H10) |
| **3** | `9fef86c35` | `Lambdas` `ConstantCallSite` fast path (`!fresh && real instanceof ConstantCallSite && singleton.getClass().isSynthetic()`) + lazy compact `Site` in `WeakHashMap<Class<?>, Site>` + `!cls.isSynthetic()` fast guard | `crates/decaf-hotspot/java/decaf/rt/Lambdas.java` (H2/H6); `crates/decaf-hotspot/src/bridge/{bench.rs,fixtures/BridgeProbe.java}` (H2) |
| **4** | `02dc5e6a3` | Initial `ModClassLoader.getResourceAsStream` leak fix (later superseded by `dd640c152`) + zero-alloc `FabricClassLoader.parentFirst` (`parentFirstResource`/`parentFirstInternal`, strict dot-absence guard) | `crates/decaf-hotspot/java/decaf/rt/{ModClassLoader.java,fabric/FabricClassLoader.java,fabric/fixtures/ParentFirstProbe.java,fixtures/IndexProbe.java}` (H5a); `crates/decaf-hotspot/tests/{jar_index.rs,mixin.rs}` (H5a/H7/H9) |
| **5** | `a35d637ba` | Per-target `DirectModel` allow-list (`Runtime::can_direct_dispatch`, fast-guarded `!counted_strings.is_empty()`), `DirectModel::ComponentText`, `DirectModel::Vec3iCoord`, array-view pull before `ShapeUnion` | `crates/horizon-native-java/src/{hotspot_api.rs,interface_mixins.rs,jar_server_values.rs,mixin_class_loading.rs}` + vendored `mod/src/runtime/` (H4) |
| **6** | `ede200be0` | Initial Pass-2 optimisation plan & benchmark report | `docs/hotspot/optimisation-plan-2.md` |
| **7 (Fix R1-C2)** | `1f5532f33` | Wrap `Bridge.isShim` in `native::boundary` + `ThreadContext::InCall` & `STATE.try_lock()` guards (+ JNI re-entrancy test); bump `facts.bin` to v2 (`DCFB0002..DCFBEND2`) with whole-file XXH64 checksum (`1.42 ms` / `1.79 ms` total with `MADV_DONTNEED`), `hash_cap > member_count`, bounded probes, fallible decoding, non-panicking lazy `Routes::get`, and all 4 adversarial corruption + forged-checksum tests | `crates/decaf-hotspot/src/{bridge/{bench.rs,mod.rs,routes.rs},facts.rs}` (H2/H3) |
| **8 (Fix R1-C4)** | `e1d090aa6` | Moved internal `ShimFields.read` to `openResource` and switched `ModClassLoader.getResourceAsStream` to `setUseCaches(false)` (the `getResourceAsStream` override was later reverted in `dd640c152`; `ShimFields.read` kept) | `crates/decaf-hotspot/java/decaf/rt/{ModClassLoader.java,ShimFields.java,fixtures/IndexProbe.java}` (H5a) |
| **9 (Fix R1-C5)** | `a8223ffdc` | Route host `GameValue("block-pos/...")` `DirectModel::Vec3iCoord` through `plain_host_call` so `StdHost::record` call logs match general dispatch identically; check runtime classes / declared types / game-handle types of handle `args` in `can_direct_dispatch`; assert identical `StdHost::calls()` log across all 10 `DirectModel` families | `crates/horizon-native-java/src/hotspot_api.rs` + vendored `mod/src/runtime/hotspot_api.rs` (H4) |
| **10 (Fix R1-C3)** | `83056c340` | Add `Lambdas.siteCount()` + `BridgeProbe` tests proving `Lambdas.SITES` shrinks after a `ModClassLoader` defining non-capturing and capturing lambdas is closed and GC'd, plus an 8-thread concurrent `Lambdas.keyOf` / `metafactory` stress test | `crates/decaf-hotspot/java/decaf/rt/Lambdas.java`, `crates/decaf-hotspot/src/bridge/{bench.rs,fixtures/BridgeProbe.java}` (H2/H6) |
| **11 (Docs R1)** | `7d386af18` | Updated Pass-2 report after Fix Round 1 | `docs/hotspot/optimisation-plan-2.md` |
| **12 (Fix R2-C2)** | `d4d064f1d` | Harden `facts.bin` against post-verify mutation: `sync_all()` before atomic `persist`; retain open `File` fd + `(dev, ino, len, mtime)` in `MmapBytes`; re-verify `fstat` + XXH64 (`MADV_DONTNEED`) at end of every launch/report (`run.rs`, `neoforge.rs`, `bin/parity.rs`, `embed.rs`/`close_with_host`), poisoning session under `POISONED_BY_FACTS` -> `verdict: "refused"`; accurate `SAFETY` comments (documenting third-party in-place truncation `SIGBUS` out of scope); `usize::try_from` length check; `Bridge.nativesRegistered()` latch reset (+ unit & e2e `facts_mutation.rs` tests) | `crates/decaf-hotspot/src/{facts.rs,bridge/{mod.rs,bench.rs},embed.rs,loader/{run.rs,neoforge.rs},bin/parity.rs}`, `crates/decaf-hotspot/java/decaf/rt/Bridge.java`, `crates/decaf-hotspot/tests/facts_mutation.rs` (H2/H3/H5a/H5b/H10) |
| **13 (Fix R2-C4)** | `dd640c152` | Remove `ModClassLoader.getResourceAsStream` override and `openStreams` tracking (inheriting `URLClassLoader.getResourceAsStream` verbatim to match both Fabric Knot 0.20.1 and NeoForge 26.3); route internal `ModClassLoader.openHierarchyResource` (alongside `ShimFields.read`) through `openResource`; update `IndexProbe` against a Knot-style loader including STORED entry read-after-`in.close()` returning `-1` and post-`loader.close()` `getResource().openStream()` / `openConnection().getJarFile()` parity | `crates/decaf-hotspot/java/decaf/rt/{ModClassLoader.java,fixtures/IndexProbe.java}` (H5a) |

### B. Incremental Per-Commit Progression (Interleaved Median of 3, Each Commit vs Its Direct Parent)

| Commit | Resolve N=200 RSS (Δ) | Cold N=200 RSS / GC-RSS (Δ) | Cold N=200 Heap (Δ) | Warm N=10 RSS / ms (Δ) | Warm N=84 RSS / GC-RSS (Δ) | Warm N=200 RSS / GC-RSS (Δ) | Warm N=200 Heap / `malloc` (Δ) |
|---|---:|---:|---:|---:|---:|---:|---:|
| **C1 (`e00a5b92e`)** vs `b0fe442e9` | `122.4→96.4` (**−26.0**) | `333.1→316.5` (**−16.6**) / `295.8→278.7` (**−17.1**) | `37.2→37.2` (0) | `132.2→130.5` (−1.6) / `−23 ms` | `166.4→165.8` (−0.6) / `−0.5` | `292.0→278.1` (**−13.9**) / `280.9→267.4` (**−13.5**) | `29.2→29.2` / `105.4→101.5` (**−3.9**) |
| **C2 (`8f1397c03`)** vs C1 | `90.3→89.0` (−1.3, mal **−9.9**) | `323.5→314.7` (**−8.8**) / `286.0→270.1` (**−15.9**) | `37.3→35.7` (**−1.6**) | `130.9→116.6` (**−14.2**) / **−177 ms** | `164.9→151.8` (**−13.1**) / **−13.3** | `281.9→267.5` (**−14.4**) / `271.2→255.5` (**−15.7**) | `29.2→27.1` (**−2.1**) / `101.4→74.6` (**−26.8**) |
| **C3 (`9fef86c35`)** vs C2 | `91.2→84.4` *(noise; mal 0)* | `315.5→308.4` (**−7.0**) / `270.3→264.2` (**−6.0**) | `35.8→35.2` (**−0.6**) | `116.5→116.5` (0) / `+6 ms` | `151.6→152.2` (+0.6) / `+0.6` | `265.9→264.1` (**−1.9**) / `254.2→251.9` (**−2.3**) | `27.2→26.6` (**−0.6**, `clsΔ=−11`) / `74.6→74.7` |
| **C4 (`02dc5e6a3`)** vs C3 | `86.9→86.2` (−0.8) | `310.3→307.3` (**−3.0**) / `265.4→248.8` (**−16.6**) | `35.1→25.6` (**−9.5**) | `116.6→116.3` (−0.3) / **−56 ms** | `152.8→152.4` (−0.4) / `−0.6` | `259.1→258.2` (−0.9) / `247.0→241.0` (**−6.0**) | `26.5→23.0` (**−3.5**) / `74.6→72.6` (**−2.0**) |
| **C5 (`a35d637ba`)** vs C4 | `84.0→87.4` *(mal 35.60→35.60)* | `300.2→303.0` *(heap/mal 0)* | `25.4→25.4` (0) | `116.7→115.7` (−1.0) / `−12 ms` | `152.5→152.5` (0) / `0` | `268.0→268.1` (0) / `250.9→250.9` (0) | `23.0→23.2` / `72.5→72.9` *(bridge latency lever)* |

#### Re-Measuring Commit 4 After Removing the `getResourceAsStream` Override (`dd640c152`)

Inspecting both real mod loaders via `javap` confirmed they behave identically on `getResourceAsStream`:
- **Fabric Loader 0.20.1 (`fabric-loader-0.20.1.jar`)**: `KnotClassLoader.getResourceAsStream(name)` delegates to `KnotClassLoader$DynamicURLClassLoader.getResourceAsStream(name)` (a plain `URLClassLoader` with default `useCaches = true`), falling back to `originalLoader.getResourceAsStream(name)` (no `close()`).
- **NeoForge 26.3 (`loader-12.0.12.jar`)**: neither `TransformingClassLoader` nor `ModuleClassLoader` overrides `getResourceAsStream`; they inherit `java.lang.ClassLoader.getResourceAsStream(name)`, calling `url.openStream()` on the `jar:<path.toUri()>!/<entry>` URL built by `JarFileContents.findFile` (likewise `JarURLConnection` with default `useCaches = true`).

Commit `dd640c152` therefore drops `ModClassLoader.getResourceAsStream` completely (inheriting `URLClassLoader.getResourceAsStream` verbatim) and routes only Decaf's own internal, mod-invisible class-file readers (`ShimFields.read` and `ModClassLoader.openHierarchyResource`) through `openResource`. Benchmarking all three Java runtimes **3-way interleaved** on the identical final Rust binary (`d4d064f1d`, `facts.bin` warm, `lowmem`, median of 3):

| Pack | Mode | `pre-C4` (`9fef86c35`) GC-RSS / Heap / `malloc` / ms | `ShimFields`-only GC-RSS (Δ) / Heap / `malloc` / ms | `dd640c152` (`ShimFields` + `openHierarchyResource`, verbatim `getResourceAsStream`) GC-RSS (Δ) / Heap / `malloc` / ms |
|---:|---|---:|---:|---:|
| **84** | cold | `149.70` / `14.6` / `35.9` / `3,428` | `147.07` (−2.63) / `13.6` / `32.5` / `3,467` | **`145.58` (−4.12)** / **`13.4` (−1.2)** / **`32.1` (−3.8)** / **`3,320` (−108 ms)** |
| **84** | warm | `142.82` / `12.7` / `32.8` / `2,568` | `142.44` (−0.38) / `12.4` / `31.9` / `2,512` | **`141.23` (−1.58)** / **`12.4` (−0.3)** / **`32.0` (−0.8)** / **`2,447` (−121 ms)** |
| **200** | cold | `256.81` / `34.8` / `78.9` / `10,804` | `239.23` (−17.58) / `26.8` / `71.7` / `10,718` | **`238.32` (−18.48)** / **`25.4` (−9.4)** / **`71.1` (−7.8)** / `10,921` *(+117 ms)* |
| **200** | warm | `244.98` / `26.5` / `76.8` / `7,339` | `234.70` (−10.29) / `23.0` / `74.7` / `7,146` | **`232.87` (−12.11)** / **`23.0` (−3.5)** / **`74.7` (−2.1)** / **`7,205` (−134 ms)** |

**Honest conclusion:** **100% of the 56-jar `JarFileFactory` leak (`−9.4 MiB` cold / `−3.5 MiB` warm live heap, `−7.8 MiB` cold / `−2.1 MiB` warm `malloc` at N=200) came from Decaf's own internal bytecode rewriter (`ShimFields.read` + `ModClassLoader.openHierarchyResource`), not from mod code calling `getResourceAsStream`.** Removing the `ModClassLoader.getResourceAsStream` override keeps **100% of the heap & `malloc` win**, removes the earlier `+379 ms` uncached-open penalty, and makes `ModClassLoader.getResourceAsStream` identical to both real Fabric Knot and real NeoForge FML (any `URLJarFile` opened directly by mod code through `getResourceAsStream` is cached in `JarFileFactory` exactly as real Fabric and NeoForge do).

### C. Cumulative Matrix: `origin/hotspot` (`906ac7d9a`) vs Pass-2 Final (`dd640c152`)

Interleaved median of 3 in `decaf-hs-optplan2-fix2` (`lowmem`, no archive). Every resolve decision file is byte-identical (`dec=OK`) and every launch census (`entrypoints`, `failed`, `counted`, `refusals`, `registrations`) is identical (`census=OK`).

#### Resolve-Only (`DECAF_RESOLVE_ONLY=1`, cached `facts.bin` v2 with open + end-of-resolve XXH64 + `MADV_DONTNEED`)

| Pack | RSS MiB (Δ) | Peak HWM MiB (Δ) | `malloc` live MiB (Δ) | Time ms (Δ) | Decisions SHA-256 (prefix) |
|---:|---:|---:|---:|---:|---|
| **10** | `37.80 → 25.10` (**−12.70**) | `40.27 → 35.61` (−4.66) | `14.26 → 3.53` (**−10.73**) | `216.9 → 133.2` (**−83.7**) | identical (`813dc2366ea0`) |
| **32** | `48.22 → 32.58` (**−15.64**) | `52.01 → 48.36` (−3.65) | `18.10 → 6.61` (**−11.49**) | `525.7 → 489.8` (−35.9) | identical (`16bc784e1152`) |
| **84** | `54.98 → 38.14` (**−16.84**) | `59.48 → 58.07` (−1.41) | `20.96 → 9.08` (**−11.88**) | `1,016.7 → 954.4` (−62.3) | identical (`a11e78a60e92`) |
| **200** | `122.58 → 84.17` (**−38.41**, −31.3%) | `152.95 → 151.20` (−1.75) | `52.31 → 35.61` (**−16.70**) | `3,483.4 → 3,632.5` (+149.1) | identical (`7d5a5c9f57b8`) |

Resolve-only slopes: `10 → 200` dropped **`0.446 → 0.311 MiB/mod` (−30.3%)**; `32 → 84` dropped **`0.130 → 0.107 MiB/mod`**.

#### Full Launch (Cold, Cold-Rewrite with Cached `facts.bin`, & Warm)

*(Pre-GC `RSS entry` is measured before end-of-launch `State::verify_facts()`; `GC-RSS` is measured after `verify_facts()` re-hashes `facts.bin` and calls `madvise(MADV_DONTNEED)` on the `10.15 MiB` clean file-backed mapping, followed by `System.gc()` + `malloc_trim(0)`.)*

| Pack | Mode | Total ms (Δ) | Seed / Open / Entry ms | RSS entry MiB (Δ) | GC-RSS MiB (Δ) | Peak HWM MiB (Δ) | Heap live MiB | Meta MiB | `malloc` live MiB | `clsΔ` |
|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|
| **10** | cold* | `1,456 → 1,526` (+69, +4.7%) | `219→338` / `375→383` / `707→724` | `140.99 → 126.83` (**−14.16**) | `138.38 → 113.02` (**−25.36**) | `141.11 → 128.86` (**−12.25**) | `11.7 → 9.5` | `22.5 → 22.5` | `49.5 → 21.5` | −14 |
| **10** | warm | `1,170 → 990` (**−180**, −15.4%) | `235→144` / `423→409` / `358→360` | `129.88 → 113.45` (**−16.43**) | `130.34 → 106.18` (**−24.16**) | `130.34 → 115.51` (**−14.83**) | `10.8 → 8.5` | `22.2 → 22.2` | `48.7 → 20.9` | −13 |
| **32** | cold* | `2,678 → 2,725` (+47, +1.8%) | `530→715` / `521→498` / `1406→1403` | `171.06 → 157.79` (**−13.27**) | `161.87 → 136.40` (**−25.47**) | `171.53 → 159.05` (**−12.48**) | `14.5 → 12.1` | `28.7 → 28.7` | `58.4 → 28.9` | −13 |
| **32** | warm | `1,954 → 1,690` (**−264**, −13.5%) | `522→480` / `528→464` / `712→669` | `153.04 → 138.30` (**−14.74**) | `153.57 → 130.35` (**−23.22**) | `153.57 → 139.45` (**−14.12**) | `13.4 → 11.1` | `28.4 → 28.4` | `56.7 → 28.3` | −15 |
| **84** | cold* | `3,583 → 3,570` (−13, −0.4%) | `1021→1227` / `599→563` / `1778→1761` | `185.47 → 169.34` (**−16.13**) | `175.05 → 145.55` (**−29.50**) | `186.41 → 170.55` (**−15.86**) | `17.0 → 13.4` | `30.2 → 30.1` | `63.8 → 32.2` | −16 |
| **84** | cold (cached `facts.bin`) | `3,441 → 3,327` (**−114**, −3.3%) | `1015→1032` / `592→578` / `1663→1718` | `185.77 → 170.74` (**−15.02**) | `175.33 → 146.72` (**−28.61**) | `186.80 → 172.16` (**−14.64**) | `17.0 → 13.4` | `30.2 → 30.1` | `63.8 → 32.2` | −16 |
| **84** | warm | `2,732 → 2,491` (**−241**, −8.8%) | `1060→1012` / `603→568` / `888→811` | `165.24 → 149.63` (**−15.61**) | `165.79 → 141.22` (**−24.57**) | `166.03 → 151.18` (**−14.84**) | `14.6 → 12.4` | `29.8 → 29.8` | `60.8 → 32.0` | −15 |
| **200** | cold* | `10,440 → 10,860` (+420, +4.0%) | `3373→3974` / `941→915` / `5771→5829` | `335.15 → 304.06` (**−31.09**) | `294.03 → 238.40` (**−55.63**, −18.9%) | `343.05 → 310.20` (**−32.85**) | `37.0 → 25.4` | `50.9 → 50.9` | `109.8 → 71.1` | −17 |
| **200** | cold (cached `facts.bin`) | `10,291 → 10,055` (**−237**, −2.3%) | `3517→3542` / `984→941` / `5666→5484` | `334.94 → 301.03` (**−33.91**) | `294.07 → 235.68` (**−58.39**, −19.9%) | `343.49 → 307.13` (**−36.36**) | `37.1 → 25.5` | `50.9 → 50.9` | `109.8 → 71.2` | −15 |
| **200** | warm | `7,264 → 7,068` (**−196**, −2.7%) | `3523→3509` / `961→891` / `2608→2551` | `289.05 → 264.86` (**−24.20**) | `277.99 → 236.92` (**−41.07**, −14.8%) | `294.05 → 267.43` (**−26.61**) | `28.6 → 23.0` | `50.6 → 50.6` | `107.7 → 74.7` | −16 |

*\*`cold*` clears both the rewrite cache and the `facts.bin` cache, paying the one-time `~200–230 ms` `facts.txt → facts.bin` compilation (`sync_all` + atomic rename) + rehome cost inside `seed`.*

Per-mod slopes (`906ac7d9a → dd640c152`):
- Cold GC-RSS `32 → 84`: **`0.253 → 0.176 MiB/mod` (−30.6%)**; `10 → 200`: **`0.819 → 0.660 MiB/mod` (−19.4%)**.
- Cold entry RSS `32 → 84`: **`0.277 → 0.222 MiB/mod`**; `10 → 200`: **`1.022 → 0.933 MiB/mod`**.
- Warm GC-RSS `32 → 84`: **`0.235 → 0.209 MiB/mod` (−11.0%)**; `10 → 200`: **`0.777 → 0.688 MiB/mod` (−11.5%)**.
- Warm entry RSS `32 → 84`: **`0.235 → 0.218 MiB/mod`**; `10 → 200`: **`0.838 → 0.797 MiB/mod`**.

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

### F. Honesty, Parity, CI Gates & Known Pre-Existing Gaps (Final `dd640c152` on `906ac7d9a`)

- **H8 70-jar Parity Board (`parity-diff` vs `906ac7d9a`):** **`70 / 70 jars, 0 differences`** (`{"MATCH": 26, "HOTSPOT_BETTER": 0, "HOTSPOT_UNVERIFIED": 9, "HOTSPOT_WORSE": 11, "NOT_REACHED": 4, "DIVERGENT": 19, "INTERPRETER_CENSUS_BUG": 1, "PROCESS_FAILURE": 0, "UNSTABLE": 0}`).
- **Resolve decisions (`DECAF_RESOLVE_DECISIONS`):** **Byte-identical** at N=10 (`813dc2366ea0`), 32 (`16bc784e1152`), 84 (`a11e78a60e92`), and 200 (`7d5a5c9f57b8`).
- **Launch census (`entrypoints`, `failed`, `counted`, `refusals`, `registrations`):** **Identical** at N=10, 32, 84, and 200 (cold, cold-with-cached-`facts.bin`, and warm).
- **Allow-list, hardening & loader-parity unit/integration tests:**
  - `facts.rs`, `bridge/routes.rs`, `bridge/mod.rs`, & `tests/facts_mutation.rs`: XXH64 reference & split tests, 169k-row `facts.bin` eager-vs-mmap equivalence, all 4 adversarial corruption modes + forged-checksum defence-in-depth, concurrent temp+fsync+rename rebuild leaving live mappings intact (`verify_integrity() == Ok(())`), in-place mutation detection (byte flip, preserved-mtime flip, forged-checksum overwrite, and truncation caught via `fstat` before hashing without SIGBUS), `State::verify_facts()` session poisoning under `POISONED_BY_FACTS`, and end-to-end live Fabric launch tests (`run` and `--facts-json`) proving atomic rename stays clean while in-place mutation produces `verdict: "refused"` with `POISONED_BY_FACTS` counted once.
  - `bridge/mod.rs` & `bridge/bench.rs`: `Locked::try_lock` unit test, JNI tests verifying `Bridge.isShim` returns `-1` cleanly (no deadlock, no unwind) while `STATE.lock()` is held or `THREAD_CONTEXT` is `InCall`, plus pre-registration `Bridge.tryIsShim` test confirming `register_on` (`Bridge.nativesRegistered()`) enables native lookup rather than leaving `isShimLinked` latched `false`.
  - `BridgeProbe.java`: `Lambdas` taken & declined allow-list paths (`altMetafactory`, serializable, capturing, non-lambda), `Lambdas.SITES` GC-shrink after closing and unloading a `ModClassLoader`, and 8-thread concurrent `Lambdas.keyOf` / `metafactory` stress test.
  - `IndexProbe.java` & `ParentFirstProbe.java` (`jar_index.rs`): side-by-side comparison of `ModClassLoader.getResourceAsStream` against a Knot-style `URLClassLoader` (default `useCaches=true`) over the same jars checking identical `getClass()`, `markSupported()`, `available()`, contents, **STORED entry read-after-`in.close()` returning `-1`** (not `ZipException: ZipFile closed`), DEFLATED entry read-after-`in.close()`, and post-`loader.close()` `getResourceAsStream`, `getResource().openStream()`, and `openConnection().getJarFile()` parity, plus `ParentFirstProbe` (`10,167` checks) and `194,939` `JarIndex` lookups across the 60-jar corpus.
  - `hotspot_api.rs` (11/11 unit tests): multi-mod `DirectModel` positive paths, all 8 exclusion gates (including handle-argument runtime class / declared type / mixin checks), and identical return value, unknown-call count, and **`StdHost::calls()` call log** across all 10 `DirectModel` families (including host `GameValue("block-pos/...")` `Vec3iCoord`).
- **CI gates on final `dd640c152`:**
  - `rustfmt --edition 2024 --check` on all touched source `.rs` files in `decaf-hotspot` and `horizon-native-java` (untouched `archive.rs`, `jar_classes.rs`, and `lazy_parse_tests.rs` from `origin/hotspot` left untouched);
  - `python3 tools/vendor.py --check` (357 files) & `python3 tools/vendor_hotspot.py --self-test`;
  - `cargo clippy --locked --all-targets -- -D warnings` on **both** `crates/decaf-hotspot` and the root workspace (0 warnings);
  - **Whole `horizon-native-java` suite** (`RUSTFLAGS="-C debuginfo=0" cargo test --locked -p horizon-native-java --no-fail-fast`): **`2,309 passed, 0 failed, 19 ignored`** across all 457 suites;
  - **Full `decaf-hotspot` suite** under `unshare -rn` with `fetch_inputs.sh`, `DECAF_REQUIRE_MIXIN=1`, `DECAF_FABRIC_CP`, `DECAF_FABRIC_FACTS`, `DECAF_FULL_FACTS` (186k-row H3 surface), `DECAF_INDEX_CORPUS`, and `DECAF_LAZYPARSE_CORPUS`: **`121 passed, 0 failed, 1 ignored`** across all 15 suites (`lazyparse equivalence`: 96 jars, 45,983 classes);
  - `test_cli.py` (**7/7**) + `test_provision.py` (**6/6**): **13/13 passed**.
- **Known pre-existing gaps & documented scope limits:**
  - `Component.literal(null)` returns `""` instead of throwing `NullPointerException` as Minecraft 26.3 does. This behavior is pre-existing in [`facade_text.rs`](../../crates/horizon-native-java/src/facade_text.rs) (both general interpreter dispatch and `DirectModel::ComponentText` delegate to `invoke_text`, so both behave identically); left untouched here and tracked as a pre-existing model gap.
  - External third-party truncation of Decaf's private `<cache>/facts/*.factsbin` file in place while a launch is mid-read can still raise `SIGBUS` (a loud crash, never a silent wrong answer; out of scope). Decaf's own writers always use temp+fsync+rename, and in-place overwrites (or truncations before report time) are caught by end-of-launch `fstat` + XXH64 re-verification and refuse the report under `POISONED_BY_FACTS`.

---

## 9. Recommended Next Order of Work & Projected Budget (Pass 3)

| Phase | Items | Owner | Projected 10-mod Warm RSS | Projected 84-mod Warm RSS | Projected `32 → 84` Slope | Projected 200-mod Warm RSS / GC-RSS | Projected Collective Tick |
|---|---|---|---:|---:|---:|---:|---:|
| **Pass-1 Baseline (`bc32fd243`)** | — | — | 304.2 MiB | 389.0 MiB | 0.54 MiB/mod | 664.5 / 665.6 MiB | 1,130 ns |
| **Wave 1 (`906ac7d9a`, measured)** | Pass-1 C1–5 + `lazyjars` + `lazyparse` + `hotspot-floor` | H1–H9 | 129.9 MiB | 165.2 MiB | 0.253 (cold GC) / 0.235 (warm GC) | 289.1 / 278.0 MiB | 1,017 ns |
| **Pass 2 Final (`dd640c152`, measured)** | P2-1..P2-5 + review hardening (`hotspot-optplan2`) | H2/H4/H5a/H6/H9 | **113.5 MiB** *(GC: 106.2)* | **149.6 MiB** *(GC: 141.2)* | **0.176 (cold GC) / 0.209 (warm GC)** | **264.9 / 236.9 MiB** *(cold GC: 238.4)* | 1,067 ns *(adapter 890 ns)* |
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
