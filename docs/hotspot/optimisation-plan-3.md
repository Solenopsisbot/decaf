# Decaf-on-HotSpot Optimisation Plan (Pass 3)

*Measured 2026-12-08 on `origin/hotspot` (`e2fef7904`, merging Pass 2 `hotspot-optplan2` and `hotspot-compat`, H3 pinned Fabric surface `70d9b323f`, Temurin JDK 25, `lowmem` profile, no archive) in agentbox `decaf-hs-optplan3` (`standard-4`: 4 vCPU, 12 GiB RAM, 20 GB disk).*

---

## 1. Executive Summary & Scope

Pass 1 and Pass 2 cut Decaf-on-HotSpot's 200-mod footprint by >60% (`664.5 MiB` → `~258 MiB` warm entry RSS / `~232 MiB` warm GC-RSS). Pass 3 profiles the current `origin/hotspot` (`e2fef7904`) across all six candidate areas before writing any optimisation code, measures exact ceilings and attributions at **N = 10, 32, 84, and 200**, and ranks every candidate strictly by measured impact and honesty risk.

### Pack Definition Note (`e2fef7904`)
Following `hotspot-compat` (`2532c4296`), Fabric resolution refuses any jar that bundles its own MixinExtras provider (`konkrete_fabric_1.11.1_MC_26.3.jar!META-INF/jars/mixinextras-fabric-0.5.4.jar`), so `hotspot_pack_bench.py`'s `select_base` selects a **22-jar bootable base set** from the 40-jar Fabric corpus (all 23 previous base jars minus `konkrete`). Pass 3 measures exact prefixes of size **N = 10, 32, 84, and 200** from this 22-jar base set plus ASM-relocated replicas (`Relocate.java`). Because N = 32 and N = 84 include relocated replicas of all 22 base mods (not only the quiet subset real Fabric accepts), their absolute baseline RSS (`164 MiB` warm GC-RSS at N = 84) is higher than Pass 2's quiet-only 84-mod subset (`141 MiB`), while N = 10 (`106.3 MiB` warm GC-RSS) and N = 200 (`231.9 MiB` warm GC-RSS / `236.1 MiB` pure-cold GC-RSS) match closely. All before/after measurements in Pass 3 are **interleaved** on these exact same four packs.

### Hard Constraints & Files Left Untouched
- **Honesty rule:** every mod-visible answer matches JDK 25 and the real platform mod loader (Fabric Knot 0.20.1 / NeoForge `ModuleClassLoader` + `TransformingClassLoader`) identically, or is `COUNTED`, or is `REFUSED`.
- **Strict allow-lists only** (never deny-lists); no silent fallbacks or panics on corrupted input.
- **Files owned by other agents (left completely untouched):** file I/O model, `sandbox/Boundary.java`, `FileStreams.java`, `Models.java`, `io_epoch.rs`, `sandbox.rs`, `Policy.java`, `LibraryGen.java`, generated `LibraryMembers`/`GatedMembers`, `nested_jars.rs`, and `mixin/compat.rs`.

---

## 2. Baseline Measurements on `origin/hotspot` (`e2fef7904`, `lowmem`, no archive)

All cells are **medians of 3** processes under `unshare -rn`, `DECAF_JVM_PROFILE=lowmem`, `DECAF_ARCHIVE_MODE=none`, `DECAF_SCALE_GC=1`.

### A. Resolve-Only (`DECAF_RESOLVE_ONLY=1`, `DECAF_RESOLVE_SMAPS=1`)

| N | RSS (MiB) | Peak HWM (MiB) | `malloc` live (MiB) | `smaps` anon (MiB) | Residual anon − malloc (MiB) | Resolve time (ms) | `rehome` step (ms) | Dormant / Revived / Reparsed |
|---:|---:|---:|---:|---:|---:|---:|---:|---|
| **10** | 25.02 | 35.59 | 3.54 | — | — | 136.5 | — | `2,476 / 0 / 14` |
| **32** | 33.18 | 51.20 | 7.81 | — | — | 446.5 | — | `8,867 / 0 / 48` |
| **84** | 45.44 | 81.96 | 16.40 | 26.70 | 10.30 | 1,100.1 | 109.1 | `22,978 / 0 / 122` |
| **200** | **75.42** | **148.35** | **35.12** | **56.56** | **21.44** | 2,632.7 | **257.6** | `54,894 / 0 / 277` |

### B. Full Launch Matrix (`e2fef7904`)

*`pure_cold` clears both `~/.cache/decaf/hotspot/facts` and `~/.cache/decaf/hotspot/rewrites`; `cold (cached facts)` keeps `facts.bin` and clears the rewrite cache; `warm` keeps both.*

| N | Mode | Total (ms) | Seed / Open / Entry (ms) | RSS entry (MiB) | GC-RSS (MiB) | Peak HWM (MiB) | Live Heap (MiB) | Metaspace (MiB) | `malloc` live (MiB) | Classes / Xform / Hits | Revived / Reparsed | Census (`ep/fail/cnt/ref/reg`) |
|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---|---|---|
| **10** | pure cold | 1,508.3 | `325.6 / 385.6 / 716.3` | 125.22 | 112.59 | 127.29 | 9.38 | 22.53 | 21.57 | `4,002 / 135 / 0` | `1 / 15` | `12/4/22/1/1` |
| **10** | cold (cached facts) | 1,373.9 | `142.6 / 395.4 / 737.8` | 126.19 | 112.48 | 128.21 | 9.43 | 22.53 | 21.54 | `4,003 / 135 / 0` | `1 / 15` | `12/4/22/1/1` |
| **10** | warm | 928.7 | `131.5 / 389.4 / 338.3` | 113.64 | 106.32 | 115.70 | 8.65 | 22.20 | 20.89 | `3,903 / 3 / 201` | `1 / 15` | `12/4/22/1/1` |
| **32** | pure cold | 2,801.1 | `652.6 / 501.3 / 1,569.2` | 163.79 | 139.69 | 165.02 | 12.34 | 29.97 | 31.01 | `5,683 / 550 / 0` | `21 / 69` | `40/15/52/4/20` |
| **32** | cold (cached facts) | 2,560.3 | `454.0 / 498.3 / 1,547.0` | 164.28 | 140.00 | 165.55 | 12.34 | 29.97 | 30.90 | `5,682 / 550 / 0` | `21 / 69` | `40/15/52/4/20` |
| **32** | warm | 1,729.6 | `443.8 / 482.2 / 717.1` | 143.33 | 134.39 | 144.76 | 11.22 | 29.65 | 30.54 | `5,584 / 8 / 845` | `21 / 69` | `40/15/52/4/20` |
| **84** | pure cold | 4,772.7 | `1,370.8 / 610.5 / 2,704.9` | 207.42 | 172.32 | 208.86 | 16.75 | 36.67 | 44.62 | `7,747 / 1,233 / 0` | `55 / 177` | `105/39/138/12/51` |
| **84** | cold (cached facts) | 4,591.8 | `1,158.6 / 626.9 / 2,749.9` | 203.70 | 168.59 | 205.19 | 16.75 | 36.67 | 44.45 | `7,747 / 1,233 / 0` | `55 / 177` | `105/39/138/12/51` |
| **84** | warm | 3,135.0 | `1,129.4 / 602.2 / 1,264.9` | 178.24 | 163.95 | 179.57 | 15.45 | 36.36 | 44.08 | `7,650 / 19 / 1,867` | `55 / 177` | `105/39/138/12/51` |
| **200** | pure cold | 9,565.0 | `3,116.0 / 890.1 / 5,475.2` | 303.55 | 236.12 | 309.94 | 26.12 | 52.00 | 71.56 | `12,402 / 2,753 / 0` | `140 / 417` | `247/91/322/27/146` |
| **200** | cold (cached facts) | 9,580.0 | `2,897.8 / 883.0 / 5,708.9` | 311.12 | 243.57 | 317.39 | 26.09 | 52.00 | 71.58 | `12,401 / 2,753 / 0` | `140 / 417` | `247/91/322/27/146` |
| **200** | warm | 6,468.6 | `2,984.1 / 885.6 / 2,538.0` | 258.10 | 231.85 | 260.76 | 23.09 | 51.67 | 75.05 | `12,301 / 46 / 4,096` | `140 / 417` | `247/91/322/27/146` |

---

## 3. Measured Candidate Attributions

### Candidate 1: Post-Resolve `LinkedClassTable` & `ClassSummary` Compaction (+ `resources` & `mixin_configs.classes`)

**What we measured:**
- Post-resolve live Rust `malloc` is **`16.40 MiB` at N=84** (`22,978` dormant linked classes + `6,984` resources) and **`35.12 MiB` at N=200** (`54,894` dormant linked classes + `17,062` resources).
- **Critical honesty finding:** While `DECAF_RESOLVE_ONLY=1` reports `revived = 0`, full launches actually revive **`1 / 21 / 55 / 140` linked classes** at N = 10 / 32 / 84 / 200 (0.25% of all dormant classes — listener/callback classes read by `verdict::event_facts` / `host.game_listeners` and host models). Therefore, dropping linked classes completely would break honesty; we MUST preserve exact on-demand revival with `JarSource` identity + CRC-32 checks!
- **Why each dormant entry currently costs ~487 B/class (~26.7 MiB at N=200):**
  1. `BTreeMap<Arc<str>, LinkedClass>` node + heap `Arc<str>` key (`~133 B/class` = `~7.3 MiB`).
  2. `Arc<Slot>` (`OnceLock<ClassFile>` + `Option<Arc<JarBytes>>` + `Option<ClassSummary>` = `112 B` glibc chunk = `~6.1 MiB`).
  3. `Arc<JarBytes>` (`FileSlice` + `OnceLock<Box<[u8]>>` = `112 B` glibc chunk = `~6.1 MiB`).
  4. `ClassSummary` `Box<[PoolText]>` slices + retained `pool_text` interned strings (`~4.6 MiB` at N=200, `~2.0 MiB` at N=84) — **`ClassSummary` is only needed during resolve's whole-pack Mixin scans and supertype walks, never after resolve!**
  5. `LinkedMixinConfigSet.classes: BTreeSet<Arc<str>>` retains every class in every jar with a Mixin config (~40,000 entries, `~1.1 MiB`), even though its sole reader (`interface_mixins.rs:3612`) immediately filters by `annotated.contains_key(*n)` (only the `3,843` `@Mixin` classes at N=200!).
  6. `LinkedClassTable.resources: BTreeMap<Arc<str>, (String, ResourceBytes)>` retains `17,062` entries at N=200 (`14,607` = `85.6%` are `assets/`), duplicating every path string in `"jar-resource/<name>"` plus wrapping each in `Arc<JarBytes>` (`~340 B/entry` = `~5.5 MiB` at N=200, `~2.3 MiB` at N=84).
  7. **Residual arena slack (`smaps` anon − `malloc` = `21.44 MiB` at N=200, `10.30 MiB` at N=84):** `rehome_after_resolve_with` currently takes **`257.6 ms` at N=200 (`109.1 ms` at N=84)** rebuilding ~300,000 small heap allocations interleaved with `BTreeMap` splits and `pool_text` hash-table resizes.
- **Replacing dormant disk-backed classes and resources with flat sorted compact arrays** (`names: Box<str>` + `entries: Box<[CompactClass]>` @ 28–32 B/entry + `sources: Box<[Arc<JarSource>]>` + lazy revival pool for the 0.25% of classes actually touched, and `CompactResources` with a 2-bit marker tag):
  - **Attributed saving at N=84:** **`−11 to −12 MiB` live malloc**, **`−13 to −17 MiB` RSS / GC-RSS**, **`−70 to −90 ms` resolve (`rehome`)**.
  - **Attributed saving at N=200:** **`−26 to −28 MiB` live malloc** (`35.1 → ~7–9 MiB`), **`−32 to −42 MiB` RSS / GC-RSS**, **`−180 to −220 ms` resolve (`rehome`)**.

---

### Candidate 2: Compact `Annotation` Representation

**What we measured (classfile census across all root + JiJ jars):**
- **N=84:** `23,421` classes, `1,615` `@Mixin` classes, `16,382` total annotations (`8,188` on `@Mixin` classes; `13,566` pairs; `52.8%` have 0 pairs, `21.9%` have 1 pair, `25.4%` have 2+ pairs).
- **N=200:** `55,337` classes, `3,843` `@Mixin` classes, `37,868` total annotations (`19,512` on `@Mixin` classes; `32,080` pairs; `51.8%` have 0 pairs, `22.4%` have 1 pair, `25.8%` have 2+ pairs).
- Currently `Annotation` holds `descriptor: String` (24 B + heap), `values: BTreeMap<String, AnnotationValue>` (24 B + **632-byte `BTreeMap` leaf node on the heap even for 1 pair!**), and `order: Vec<String>` (24 B + duplicated element-name `String`s).
- **Important correction to Pass 2's estimate:** Because `lazyparse` drops non-`@Mixin` `ClassFile`s during parse and `make_linked_classes_dormant()` drops all `@Mixin` `ClassFile`s at the end of resolve (`dormant` drops `116.2 → 45.3 MiB` at N=200), `Annotation` instances **do not survive post-resolve** in `LinkedClassTable`!
  - **Attributed saving at N=84:** **`−3.8 MiB` resolve peak malloc (`−4 to −5 MiB` resolve HWM)**, **`~−0.1 to −0.3 MiB` post-resolve RSS**, **`−15 to −30 ms` resolve**.
  - **Attributed saving at N=200:** **`−9.1 MiB` resolve peak malloc (`−10 to −12 MiB` resolve HWM)**, **`~−0.2 to −0.5 MiB` post-resolve RSS**, **`−40 to −80 ms` resolve**. (Also benefits the standalone interpreter directly where classes stay parsed.)

---

### Candidate 3: Hot/Cold Split of `shims.jar`

**What we measured:**
- `-Xlog:class+load` confirms only **`252` shims at N=10** and **`374` shims at N=84 and N=200** load out of `16,816` `.class` entries in the pinned H3 `shims.jar` (`19.39 MiB`).
- However, cold bytecode rewriting (`ShimFields.read` + `ModClassLoader.openHierarchyResource`) reads `.class` resources for additional referenced shim supertypes without loading them into the JVM: a jar with only the 374 JVM-loaded classes fails parity (`match=False`), whereas scanning references + supertype closure produces `2,817` classes (`4.07 MiB`, 79% smaller than `shims.jar`), matching parity at N=10 (`match=True`).
- **Measured parity-exact A/B ceiling (separate rewrite caches, warm, interleaved median of 3):**
  - **N=10 (`match=True`):** RSS `113.21 → 110.66` (**−2.55 MiB**), GC-RSS `105.96 → 103.40` (**−2.55 MiB**), live Java heap `8.85 → 6.93` (**−1.92 MiB**), native `malloc` `20.87 → 20.83` (**−0.05 MiB**), `open_ms` `384.0 → 380.4` (**−3.6 ms**).
  - **N=84 (same 79%-smaller jar):** RSS `−2.60 MiB`, live Java heap **`−1.96 MiB`**, `malloc` `−0.28 MiB`, `open_ms` `−3.2 ms`.
  - **N=200 (same 79%-smaller jar):** live Java heap **`−1.59 MiB`**, `malloc` `−0.32 MiB`.
- **Honest verdict:** Contrary to Pass 2's `4–5 MiB` estimate, JDK 25 stores the zip CEN in Java heap (`byte[]`) rather than native `libzip` `malloc`. The **total fixed-floor ceiling** even with a 100%-cold split is only **`~2.5–3.0 MiB` RSS (`~2.3 MiB` Java heap, `~0.1–0.3 MiB` malloc, `0 MiB/mod` slope)** — while requiring either regenerating the pinned external H3 `shims.jar` or splitting it behind a custom `ShimClassLoader` that intercepts JNI `FindClass` and `Class.forName(..., systemLoader)` with high honesty risk. **Deferred (plan only).**

---

### Candidate 4: Per-Object and Per-Class Cost of `$decaf$handle`

**What we measured (`GC.class_histogram` after GC + Collective `--bench-listener StartLevelTick` on CPU 3):**
- **Live shim instances in Java heap:**
  - **N=84:** **`1,960` instances across `99` shim classes (`41.7 KiB` total)**.
  - **N=200:** **`4,378` instances across `99` shim classes (`91.0 KiB` total)**.
- **Exact memory cost of adding `long $decaf$handle` (8 B field) under `-XX:+UseCompactObjectHeaders`:**
  - **Per-object heap cost:** at most `8 B` per concrete shim instance = **`+15.3 KiB` at N=84** and **`+34.2 KiB` at N=200** (`0.03 MiB` — negligible!).
  - **Per-class Metaspace cost:** ~40–80 B field metadata × `~374` loaded shim classes = **`~15–30 KiB`** (negligible!).
- **Latency benefit (`--bench-listener StartLevelTick`, `lowmem`, CPU 3):**
  - `warm_ns_per_call_median = 1,038.8 ns`, `fired_from_rust = 1,250.7 ns`, `clock_call_ns.through_the_adapter = 1,052.1 ns`, `clock_call_ns.stub_called_directly = 799.2 ns` vs `native_with_cached_handle_declared_route = 194.6 ns` (`−604.6 ns` gap in `Bridge.linkHandle` + `SymbolicCall.route`).
- **Why deferred from Pass 3 commits:** The memory cost is virtually zero (`+34 KiB`) and the steady-state tick win is real (~3× faster shim calls), **but** it requires (a) regenerating the pinned H3 `shims.jar` artifact (`70d9b323f`) and (b) filtering `$decaf$handle` out of H6 reflection/field views in `Policy.java` / `Boundary.java`, which are owned by other agents right now. Documented here for the next H3/H6 coordinated pass.

---

### Candidate 5: Profiling the 3.1 s Cold-Start Time Gap (N=200: `9,565 ms` Cold vs `6,469 ms` Warm)

**Measured phase-by-phase decomposition (N=84 and N=200, `lowmem`, no archive):**

| Phase / Component | N=84 Pure Cold (ms) | N=84 Cold Cached `facts` (ms) | N=84 Warm (ms) | N=84 Cold − Warm (ms) | N=200 Pure Cold (ms) | N=200 Cold Cached `facts` (ms) | N=200 Warm (ms) | N=200 Cold − Warm (ms) | Share of N=200 Gap |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`seed` (`facts.bin` compile + resolve)** | 1,370.8 | 1,158.6 | 1,129.4 | `+241.4` (`+29` cached) | 3,116.0 | 2,897.8 | 2,984.1 | `+131.9` (`~200` compile) | **~6–7%** |
| **`jvm_create` + `open` (loader + Mixin)** | 630.5 | 646.9 | 622.2 | `+8.3` | 910.1 | 903.0 | 905.6 | `+4.5` | **0%** |
| **`Scale.REWRITE` (load-time bytecode rewriter)** | **1,286.2** | **1,328.2** | **113.7** | **`+1,172.5`** | **2,572.0** | **2,671.7** | **182.6** | **`+2,389.4`–`+2,489.1`** | **78–80%** |
| **`Scale.DEFINE` + `PARENT` + C1 JIT + `.jarcache` disk flush (`17.9 MiB`) + GC** | 1,485.2 | 1,458.1 | 1,269.7 | `+215.5` | 2,966.9 | 3,107.5 | 2,396.3 | `+570.6` | **~15–18%** |
| **Total** | **4,772.7** | **4,591.8** | **3,135.0** | **`+1,637.7`** | **9,565.0** | **9,580.0** | **6,468.6** | **`+3,096.4`** | **100%** |

**Answer to "Is the gap `facts.bin` build, class parsing, CDS, or something else?":**
- **`facts.bin` build:** only **`~180–220 ms` (6–7%)**, and `0 ms` once built once per shim release.
- **Rust class parsing:** **`0 ms`** of the cold-warm gap (identical cold and warm).
- **CDS / JVM create / Mixin open:** **`0 ms`** of the cold-warm gap.
- **Java load-time bytecode rewriting (`Scale.REWRITE`):** **`~2.4–2.5 s` (`78–80%` of the entire cold-warm gap at N=200; `~1.17 s` at N=84)**, transforming `2,753` classes at N=200 (`1,233` at N=84) and flushing `206` `.jarcache` files (`17.86 MiB`).

**1 ms JFR profile of `Scale.REWRITE` at N=200 cold (`2,272` execution samples) pinpoints five exact bottlenecks:**
1. **Redundant second full-bytecode stream pass in `FabricClassLoader.rewrittenMethods` (`46.8%` of `rewriteClass` inclusive samples!):** `ModClassLoader.rewrittenMethods` walks every method's `CodeModel`, and then `FabricClassLoader.rewrittenMethods` walks **every method of every class a second time** via `mm.code().get().elementStream().anyMatch(FabricClassLoader::entrypointQuery)` (even for methods already marked for rewrite!).
2. **`CompoundElement.elementList()` + `iterator()` materialization (`7.7%` of ALL cold CPU):** `for (CodeElement e : mm.code().get())` materializes an `ArrayList` of every instruction, label, line number, and local variable for every method instead of streaming via `CodeModel.forEach` or scanning only when needed.
3. **Per-instruction `String` concatenation & hashing in `Rewrite.objectCall` / `checkedOperands` + `Rewrite.site` (`~17%` of ALL cold CPU; `ConcurrentHashMap.computeIfAbsent` is `#1` self-time inside `rewriteClass` at `20.3%`!):** Every `InvokeInstruction` concatenates `name + descriptor` and `owner + "#" + name + descriptor` before checking if the method name is even one of the 13 checked calls or 4 `Object` methods, and allocates a `new Member(...)` key to probe `sites` even for trivial `Policy.jdk(owner)` `PASS` calls.
4. **Two-pass `rewrittenMethods` + `rewrite` duplication:** Every instruction of every rewritten method is classified twice (`routedOwner`, `rewritesField`, `placeholderUse`, `site`) — once in `rewrittenMethods` and again in `transformClass`.
5. **Stream allocation in `Rewrite.validate(cm)` (`5.1%` of `rewriteClass`)** and **duplicate `ClassFile.parse` across `Rewrite.shapes`, `ShimFields.nodes`, and `ModClassLoader.hierarchyBase`**.

- **Attributed saving from optimising cold `ModClassLoader` / `FabricClassLoader` / `Rewrite` (zero change to rewritten bytecode):**
  - **N=84 cold:** **`−400 to −650 ms`** (`−30%` to `−50%` of cold `rewrite`).
  - **N=200 cold:** **`−800 to −1,300 ms`** (`−30%` to `−50%` of cold `rewrite`).

---

### Candidate 6: Malloc Arenas, Thread Stacks, Metaspace, and Other Surfaced Items

Measured via HotSpot NMT (`-XX:NativeMemoryTracking=summary -XX:+PrintNMTStatistics`), `/proc/self/status`, `/proc/self/smaps`, and `GC.class_histogram`:

| Subsystem | N=84 Measured | N=200 Measured | Attribution & Action |
|---|---:|---:|---|
| **Residual glibc arena slack post-resolve (`smaps anon − malloc`)** | `10.30 MiB` | **`21.44 MiB`** | Caused by `rehome_after_resolve_with` rebuilding ~300k tiny `LinkedClassTable` allocations interleaved with `BTreeMap` splits and `pool_text` resizes. **Eliminated together with Candidate 1** by replacing the 300k allocations with 2 contiguous flat arrays! |
| **Post-JVM `malloc` growth from revived/reparsed `ClassFile`s** | `55` revivals / `177` reparses (`~1–2 MiB`) | `140` revivals / `417` reparses (`~3–5 MiB`) | `verdict::event_facts` / `host.game_listeners` revives linked classes at launch end, keeping full `ClassFile` ASTs live in `OnceLock`. Handled cleanly in Candidate 1's compact revival design. |
| **Thread stacks (`-Xss512k`, 16 threads)** | `0.65 MiB` NMT (`136 KiB` `VmStk`) | `0.69 MiB` NMT (`144 KiB` `VmStk`) | **Negligible (`< 0.2 MiB` cuttable)**; lowering `-Xss512k` risks `StackOverflowError`. **Do not touch.** |
| **Metaspace (`Class` + non-class)** | `36.4 MiB` (`7,650` classes: `1,910` hidden) | `51.7 MiB` (`12,301` classes: `4,191` hidden) | Driven by real mod classes (`4,670`) and real mod lambdas (`4,191` hidden classes). `Boundary$Site` `ClassValue`/MH savings (~2–4 MiB) are deferred because `Boundary.java` is owned by another agent. |
| **HotSpot `Symbol` + `Code` + `Arena Chunk`** | `8.5 + 9.7 + 5.5 MiB` | `10.7 + 11.2 + 1.9 MiB` | Inherent to 12.3k loaded classes & C1 JIT under `lowmem`. |

---

## 4. Ranked Implementation Plan (Pass 3)

| Rank | Lever | Attributed N=84 Win | Attributed N=200 Win | Honesty Risk | Pass 3 Plan |
|---:|---|---|---|---|---|
| **1** | **Compact post-resolve `LinkedClassTable` (flat sorted dormant classes dropping `ClassSummary`/`Arc<Slot>`/`Arc<JarBytes>` + lazy revival, compact `resources`, `@Mixin`-only `LinkedMixinConfigSet.classes`)** *(Candidates 1 & 6a)* | **−11 to −12 MiB** malloc, **−13 to −17 MiB** RSS/GC-RSS, **−70 to −90 ms** `rehome` | **−26 to −28 MiB** malloc, **−32 to −42 MiB** RSS/GC-RSS, **−180 to −220 ms** `rehome` | **None** — exact `contains_key`, `in_any_mixin_config_jar`, `class_count`, `get`/`slot` revival with full `JarSource` mtime/len/CRC-32 checks, exact `resources` markers & payloads | **Implement — Commit 1** |
| **2** | **Fast cold-start bytecode rewriter** (merge `FabricClassLoader.rewrittenMethods` into single pass, avoid `CompoundElement.elementList()`, zero-alloc `Rewrite.objectCall`/`checkedOperands`, fast-path `Rewrite.site` for trivial JDK `PASS` calls, plain loop `Rewrite.validate`) *(Candidate 5)* | **−400 to −650 ms** cold startup | **−800 to −1,300 ms** cold startup | **None** — produces byte-identical rewritten classfiles; strict allow-list fast paths only | **Implement — Commit 2** |
| **3** | **Compact `Annotation` storage** (`PoolText` descriptor + `Box<[(PoolText, AnnotationValue)]>`, dropping `BTreeMap` + duplicate `order: Vec<String>`) *(Candidate 2)* | **−4 to −5 MiB** resolve HWM, **−15 to −30 ms** resolve | **−10 to −12 MiB** resolve HWM, **−40 to −80 ms** resolve | **None** — preserves exact element insertion order & duplicate-element first-position semantics | **Implement — Commit 3** |
| **4** | **Hot/cold `shims.jar` split** *(Candidate 3)* | **−2.5 to −3.0 MiB** fixed RSS (`−2.0 MiB` heap) | **−2.5 to −3.0 MiB** fixed RSS (`−2.0 MiB` heap) | **High** — pinned external H3 jar; JNI `FindClass` / `Class.forName` system-loader visibility | **Defer** (small fixed floor vs high loader risk) |
| **5** | **Cached `long $decaf$handle` on concrete shims** *(Candidate 4)* | `+15 KiB` heap, ~3× faster ticks (`1,039 → ~380 ns`) | `+34 KiB` heap, ~3× faster ticks | **Blocked** — needs H3 shim regen + `Policy.java`/`Boundary.java` reflection filter (owned by other agents) | **Defer** (coordinate with H3/H6) |
| **6** | **Thread stacks / Metaspace trimming** *(Candidate 6c)* | `< 0.2 MiB` | `< 0.2 MiB` | **SOE / correctness risk** | **Rejected** |

---

## 5. Commit Progression & Final Results

*(Populated below after implementing and benchmarking Commits 1–3 interleaved against `e2fef7904`.)*
