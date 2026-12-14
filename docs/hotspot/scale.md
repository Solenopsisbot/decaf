# H9: memory and startup at pack scale

> **Scale-2 update ([below](#scale-2-resolve-the-host-it-leaves-and-class-lookup)).** On the same
> base, a 200-mod launch now takes 12.1 s (was 23.6 s) and ends at 965 MiB (was 1,045 MiB) RSS
> after entrypoints. Resolve fell from 14.3 s to 4.4 s (no archive, cold, medians of 3). No answer
> changed: resolve's decisions, every pack count and H8's board are identical. The H9 text below
> keeps H9's own numbers.

**At 200 mods, one Decaf-on-HotSpot launch now takes 20–22 s and ends at 1.10–1.14 GiB RSS,
down from 28–30 s and 1.42–1.43 GiB.** The interpreter does the same 200 mods in 28 s and 751 MiB.
Each extra mod costs 2.4–2.8 MiB and ~100 ms on HotSpot, against 3.66 MiB and 167 ms on the
interpreter. But HotSpot starts from a much higher floor (548 MiB at 10 mods, against the
interpreter's 53 MiB), so it still uses more memory than the interpreter at every pack size measured. Three of H10's four
targets are missed:

| H10 target at 200 mods | Measured (lowmem, standard-4, median of 3) | |
|---|---|---|
| Warm JVM start 30 ms | 18–28 ms without an archive; with a real archive 45–55 ms (CDS) or ~250 ms (AOT), see [Archives](#archives) | met without an archive only |
| Under 2 MiB per mod | 2.41–2.80 MiB/mod (50 → 200) | **missed** |
| About 440 MiB total | 1,103–1,143 MiB RSS after entrypoints | **missed** |
| Pack start under 10 s | 19.9–22.2 s | **missed** |

(These H9 ranges include cells labelled aot and cds that ran without an archive and with the JDK's default CDS off; read them as no-archive cells. Scale-2's current numbers are in its own section below.)

Two cuts landed (below). Neither changes an answer: H8's parity board is identical before and after,
70 of 70 jars. The two biggest costs left are not in the JVM at all:

- **Resolve** is H5a's `fabric::prepare`. It parses every mod into the interpreter's `NativeJar`,
  seeds an interpreter host with the whole pack, and runs Fabric's entrypoint checks on it. That takes
  14 s of the 22 s at 200 mods, and part of it grows quadratically.
- **The Rust side** carries all of the marginal memory: the interpreter host that resolve builds
  grows ~3 MiB per mod. On top of that there is a fixed ~265 MiB for H2's bridge tables over H3's full
  facts.

The JVM itself adds only 0.12 MiB of metaspace and 0.2–0.3 MiB of live heap per mod.


## How it is measured

`tools/hotspot_pack_bench.py --agentbox --profile` does everything below in one standard-4 agentbox (4 vCPU, 12 GiB)
and pulls `scratch/results/scale.json` and `scratch/results/scale-profile.tgz`.

**The real launch path.** Every point is one `decaf-hotspot run --kind fabric --facts F --cp CP JAR...` process under
`unshare -rn`, dedicated-server side: H5a's resolver (`fabric::prepare`, which seeds the interpreter host that H4's
models run on), one JVM, H5a's single `FabricClassLoader` for the whole pack, H6's rewrite and policy, H7's Mixin
(selection and weave), H2's bridge with H4's model session, then every `main` and `server` entrypoint. The shims and
facts are H3's pinned full Fabric surface (`decaf-hotspot-shims/70d9b323f/fabric.tgz`, the inputs H8's parity board
uses): 186 458 fact rows, 169 174 bridge routes.

**The profile.** H1's `lowmem` (`DECAF_JVM_PROFILE=lowmem`: SerialGC, compact object headers, `-Xms16m -Xmx512m
-Xss512k`, `ReservedCodeCacheSize=48m`, C1 only). Archives are H1's `DECAF_ARCHIVE_MODE=cds|aot`, trained by an
unmeasured priming launch of the same pack; `none` runs without one. (H1, 2026-12-04: `lowmem` has since added
heap-sizing flags, and the cds and aot cells here turned out to run without an archive; see `vm.md`, "Sizing
lowmem's heap". Re-measured with working archives on 2026-12-07: [Archives](#archives).)

**Rewrite cache.** One fixed directory, emptied before each `cold` run, which then fills it; the `warm` run right
after reuses it. Since 2026-12-07 the harness reaches it through the JDK's default path
(`~/.cache/decaf/hotspot/rewrites`, a symlink to the fixed directory) instead of `-Ddecaf.rewrite.cache=DIR`: that
option is not cacheable, so with it every cds and aot launch ran without an archive. Before then the option was passed
(the archive key covers JVM flags).

**What is recorded.**

| Field | Source |
|---|---|
| Total, resolve, JVM create, loader open, entrypoints | `decaf-hotspot run`'s `timing` (`seed_ms` is resolve; `open_ms` is new: `FabricClassLoader` plus Mixin) |
| Shim (parent) loads, own lookups and reads, weave, rewrite, define, Mixin open and select | `decaf.rt.Scale`, new: per-phase exclusive nanoseconds, nested phases subtracted, so the columns add up |
| Mod code, link, init | entrypoint time outside every class-loading phase |
| RSS after entrypoints, peak RSS | `/proc/self/status` in the report; peak is the child's `ru_maxrss` from `wait4` |
| Heap after GC, metaspace, code cache, heap committed | `decaf.rt.Scale.report()` (the JVM's memory pool beans), after `System.gc()` (`DECAF_SCALE_GC=1`) |
| malloc in use | glibc `mallinfo2`: Rust's allocations plus HotSpot's own C heap |

`decaf-hotspot run` writes this as a new `scale` object in its ordinary report. The `--facts-json` census that H8's
board reads is untouched.

**The pack.** Each of the 40 Fabric corpus jars is launched alone first. Real Fabric stops a whole launch when one mod
is refused before its entrypoints (a missing dependency, a client-only mod on a server, a failed Mixin selection), so
only jars that boot alone can be in a pack that boots. The rest are added greedily in name order, in repeated passes so
a dependency may come later, keeping a jar only if the pack still launches with it. 23 jars survive: BedrockSkins,
CustomPlayerModels, Jade, NoChatRestrictions, PatPat, StringDupersReturn, appleskin, architectury, armor-stand-poses,
baguettelib, clientsort, collective, e4mc, jei, konkrete, locator-heads, mcwifipnp, modernregsyncfix,
naturally_trimmed, runes, shogi, swinginglanterns, takeitout. The other 17 are client-only, need a mod the corpus
lacks (cloth-config, fzzy_config, mixinextras, fabric-resource-loader-v0, melody), declare no entrypoint, or fail
bootstrap.

**Replicas.** 100 and 200 mods repeat the base set, but every replica is a distinct mod.
`crates/decaf-hotspot/tools/scale/Relocate.java` moves every class a jar defines under `decaf_r<k>/` with ASM's
`ClassRemapper` (descriptors, signatures, frames, annotations, and string constants naming an own class, such as a
`Class.forName` argument or a Mixin target). The script then gives the mod id and `provides` the suffix `_r<k>`, and
renames and rewrites the Mixin configs, refmaps, entrypoints and service files to match. Signature files are dropped,
and nested jars stay shared libraries, as in a real pack. A byte-identical copy would measure nothing: one class loader
serves the whole pack and the first jar wins every class name, so a copy's classes would never be loaded, rewritten or
woven. Identical config paths would also refuse the launch.

**Interpreter comparison.** The same pack manifests run through `pack-memory-slope shared` (the harness behind
`docs/pack-memory.md`: one shared host, first root seeded, the rest linked, then bootstrap and server entrypoints).
Its RSS is sampled when the entrypoints are done.

## Results

Box: agentbox standard-4. Three repetitions of every point; cells are medians. Before means `50f640871`
(`origin/hotspot` at `3ba8bcdbd` plus the harness, no cuts). After means `c740ce674` (the two cuts).
Both ran at the same time in two sandboxes.

**Noise.** The 1-minute load average stayed between 1.0 and 1.4 on 4 vCPUs. Other agents' sandboxes
were running on the same service throughout. RSS is steady: min to max is under 0.5 MiB at every
point. Wall time is not:

| N | min–max total s (after, no archive, cold) |
|---:|---|
| 10 | 3.10–3.26 |
| 50 | 6.21–7.14 |
| 100 | 9.81–10.68 |
| 200 | 21.53–23.02 |

The ranges run from 5% to 15%, so a time difference under ~10% between two cells is not a result.

### Before and after the cuts (no archive, cold cache)

| N | Before total s | After total s | Before RSS after entry MiB | After RSS after entry MiB | Before peak MiB | After peak MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 10 | 8.31 | 3.24 | 875 | 548 | 885 | 561 |
| 50 | 12.82 | 6.48 | 1,060 | 723 | 1,061 | 724 |
| 100 | 17.11 | 10.45 | 1,195 | 901 | 1,195 | 901 |
| 200 | 28.43 | 22.24 | 1,434 | 1,143 | 1,436 | 1,143 |

Counts are identical in all 72 runs before and all 72 after: every mode, every repetition. These
are the entrypoints run, the counted host calls, the failed entrypoints, the bridge refusals, the
registrations, the classes the mods define, and the shim classes the JVM loads:

| N | entrypoints | counted | failed | refusals | registrations | mod classes defined | shim and parent loads |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | 12 | 13 | 5 | 3 | 1 | 187 | 269 |
| 50 | 62 | 66 | 25 | 16 | 34 | 1,119 | 452 |
| 100 | 124 | 126 | 49 | 29 | 67 | 2,026 | 452 |
| 200 | 244 | 245 | 98 | 56 | 131 | 3,862 | 452 |

Every launch reports `ran-partial`, because some entrypoints fail (98 of 244 at 200 mods).
Mixin wove no class in any pack. The base set's applying mixins all target game classes, which Decaf
leaves to H5a (`docs/hotspot/mixin.md`), so the weave phase is lookups only.

### After the cuts, every mode

> **The aot and cds rows in this table and the next, and in the marginal-cost table, ran with `-Xshare:off`: they are
> `none` cells with the JDK's default CDS turned off, not archives. Replaced by [Archives](#archives).** The `none`
> rows are unaffected.

Times are in ms. "Loader + Mixin select" is `open_ms`: `FabricClassLoader` construction, `RewriteCache`
setup, and Mixin's boot and selection.

| N | Archive / cache | Total ms | Resolve | JVM create | Loader + Mixin select | Entrypoints | RSS after entry MiB | Peak RSS MiB | Heap after GC MiB | Metaspace MiB | Code cache MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | aot/cold | 3253 | 361 | 39 | 496 | 1513 | 552.2 | 557.3 | 19.7 | 21.6 | 5.3 |
| 10 | aot/warm | 2909 | 352 | 40 | 455 | 1248 | 534.8 | 551.2 | 14.0 | 21.4 | 4.6 |
| 10 | cds/cold | 3321 | 378 | 43 | 499 | 1511 | 552.0 | 557.1 | 19.7 | 21.6 | 5.3 |
| 10 | cds/warm | 3035 | 375 | 40 | 494 | 1266 | 534.5 | 550.9 | 14.0 | 21.4 | 4.6 |
| 10 | none/cold | 3238 | 364 | 18 | 457 | 1503 | 547.8 | 561.0 | 20.1 | 12.2 | 5.2 |
| 10 | none/warm | 2968 | 371 | 20 | 451 | 1284 | 538.6 | 554.7 | 14.3 | 12.0 | 4.6 |
| 50 | aot/cold | 6790 | 2149 | 39 | 617 | 3161 | 746.2 | 746.2 | 39.0 | 30.6 | 5.1 |
| 50 | aot/warm | 5941 | 2221 | 37 | 586 | 2331 | 741.9 | 741.9 | 28.9 | 30.5 | 5.5 |
| 50 | cds/cold | 6566 | 2099 | 38 | 611 | 3033 | 746.1 | 746.4 | 39.0 | 30.6 | 5.1 |
| 50 | cds/warm | 6377 | 2189 | 41 | 668 | 2617 | 741.8 | 741.7 | 28.8 | 30.5 | 5.5 |
| 50 | none/cold | 6482 | 2000 | 18 | 601 | 3166 | 723.2 | 723.6 | 39.2 | 20.6 | 5.1 |
| 50 | none/warm | 5893 | 2041 | 18 | 572 | 2455 | 710.3 | 710.8 | 29.1 | 20.6 | 6.0 |
| 100 | aot/cold | 11120 | 4996 | 39 | 807 | 4457 | 872.3 | 872.3 | 55.8 | 36.3 | 6.1 |
| 100 | aot/warm | 9461 | 4780 | 41 | 801 | 3106 | 864.5 | 864.6 | 39.6 | 36.2 | 5.9 |
| 100 | cds/cold | 10644 | 4884 | 40 | 788 | 4132 | 871.7 | 871.6 | 55.8 | 36.3 | 6.1 |
| 100 | cds/warm | 9422 | 4885 | 42 | 753 | 3098 | 864.5 | 864.4 | 39.6 | 36.2 | 6.4 |
| 100 | none/cold | 10449 | 4863 | 19 | 736 | 3897 | 901.1 | 901.4 | 56.0 | 26.4 | 6.1 |
| 100 | none/warm | 9366 | 4696 | 22 | 757 | 3188 | 875.6 | 875.8 | 40.0 | 26.3 | 5.9 |
| 200 | aot/cold | 21964 | 13956 | 49 | 1029 | 6370 | 1114.2 | 1114.3 | 89.5 | 47.9 | 7.2 |
| 200 | aot/warm | 20467 | 14274 | 47 | 1027 | 4324 | 1103.7 | 1103.8 | 61.6 | 47.8 | 7.0 |
| 200 | cds/cold | 22179 | 13815 | 45 | 1030 | 6460 | 1114.1 | 1114.3 | 89.5 | 47.9 | 6.7 |
| 200 | cds/warm | 20649 | 14252 | 48 | 1092 | 4452 | 1103.5 | 1103.5 | 61.6 | 47.8 | 7.0 |
| 200 | none/cold | 22239 | 14012 | 24 | 992 | 6461 | 1142.6 | 1142.6 | 89.7 | 38.0 | 6.6 |
| 200 | none/warm | 19942 | 13851 | 24 | 992 | 4373 | 1118.4 | 1118.4 | 62.0 | 37.9 | 7.0 |

Entrypoint time by phase, exclusive (ms). "Mod code, link, init" is entrypoint time outside every
class-loading hook: mod bytecode, linking, verification, `<clinit>`, and host calls through H2 into
H4's models.

| N | Archive / cache | Shim + parent loads | Lookup + read | Weave | Rewrite | Define | Mixin select | Loader | Mod code, link, init |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | aot/cold | 43 | 21 | 5 | 297 | 16 | 236 | 160 | 1135 |
| 10 | aot/warm | 38 | 18 | 5 | 78 | 14 | 210 | 158 | 1096 |
| 10 | cds/cold | 44 | 22 | 5 | 304 | 43 | 243 | 165 | 1092 |
| 10 | cds/warm | 40 | 19 | 5 | 83 | 14 | 236 | 157 | 1100 |
| 10 | none/cold | 43 | 21 | 6 | 321 | 16 | 214 | 157 | 1095 |
| 10 | none/warm | 38 | 20 | 5 | 81 | 13 | 217 | 156 | 1128 |
| 50 | aot/cold | 71 | 92 | 21 | 811 | 97 | 325 | 185 | 2070 |
| 50 | aot/warm | 58 | 89 | 16 | 263 | 76 | 301 | 184 | 1835 |
| 50 | cds/cold | 65 | 92 | 19 | 756 | 93 | 329 | 178 | 2009 |
| 50 | cds/warm | 69 | 96 | 18 | 293 | 88 | 352 | 195 | 2054 |
| 50 | none/cold | 68 | 105 | 19 | 852 | 91 | 321 | 177 | 2033 |
| 50 | none/warm | 62 | 95 | 17 | 278 | 77 | 309 | 171 | 1924 |
| 100 | aot/cold | 76 | 193 | 41 | 1328 | 185 | 452 | 219 | 2630 |
| 100 | aot/warm | 65 | 187 | 34 | 304 | 190 | 458 | 217 | 2372 |
| 100 | cds/cold | 70 | 186 | 38 | 1244 | 166 | 430 | 227 | 2443 |
| 100 | cds/warm | 66 | 177 | 35 | 316 | 198 | 419 | 210 | 2304 |
| 100 | none/cold | 62 | 195 | 36 | 1190 | 221 | 409 | 212 | 2211 |
| 100 | none/warm | 68 | 196 | 37 | 343 | 184 | 425 | 208 | 2360 |
| 200 | aot/cold | 73 | 420 | 99 | 2217 | 343 | 599 | 259 | 3182 |
| 200 | aot/warm | 67 | 394 | 89 | 333 | 387 | 598 | 264 | 3054 |
| 200 | cds/cold | 74 | 371 | 102 | 2216 | 340 | 602 | 280 | 3375 |
| 200 | cds/warm | 71 | 413 | 92 | 347 | 317 | 637 | 273 | 3183 |
| 200 | none/cold | 68 | 388 | 102 | 2251 | 515 | 583 | 257 | 3124 |
| 200 | none/warm | 63 | 420 | 91 | 352 | 267 | 563 | 248 | 3168 |

### Marginal cost per mod, 50 → 200

(The aot and cds rows ran without an archive; see [Archives](#archives) for the real ones.)

| Engine / mode | RSS after entry MiB/mod | Peak RSS MiB/mod | Total ms/mod | Metaspace MiB/mod | Heap after GC MiB/mod |
|---|---:|---:|---:|---:|---:|
| HotSpot aot/cold | 2.45 | 2.45 | 101.2 | 0.12 | 0.34 |
| HotSpot aot/warm | 2.41 | 2.41 | 96.8 | 0.12 | 0.22 |
| HotSpot cds/cold | 2.45 | 2.45 | 104.1 | 0.12 | 0.34 |
| HotSpot cds/warm | 2.41 | 2.41 | 95.1 | 0.12 | 0.22 |
| HotSpot none/cold | 2.80 | 2.79 | 105.0 | 0.12 | 0.34 |
| HotSpot none/warm | 2.72 | 2.72 | 93.7 | 0.12 | 0.22 |
| Interpreter (shared host) | 3.66 | 3.67 | 166.9 | – | – |

Before the cuts, the HotSpot rows were 2.44–2.49 MiB/mod and 104–118 ms/mod. The cuts lowered the
floor; the slope stayed between 2.4 and 2.8 MiB/mod. The no-archive slope did rise, from 2.49 to
2.80 MiB/mod, and two things moved it. First, malloc rose by 0.25 MiB/mod: call sites now parse when a mod first uses
them, so they count per mod instead of in the floor. Second, SerialGC's committed heap at 50 mods was
already 185 MiB after the cut, against 82 MiB before, because the heap expands at different points.

Where the 2.8 MiB/mod goes (no archive, cold, after): malloc takes 2.12 MiB/mod, committed heap 0.13
(live heap 0.34), and metaspace 0.12. Probes inside `fabric::prepare` (one run each, below) show the
interpreter host that resolve builds growing 2.99 MiB/mod, from 225 MiB at 50 mods to 673 MiB at 200.
That is all of the marginal: the Rust host H5a seeds and H4's models run on.

The interpreter on the same manifests (`pack-memory-slope shared`, median of 3):

| N | Interpreter final RSS MiB | Peak RSS MiB | Total ms | counts |
|---:|---:|---:|---:|---|
| 10 | 53.3 | 53.3 | 272 | [10, 0, 1, 8, 4, 0, 621, 621, 28] |
| 50 | 201.5 | 202.4 | 3100 | [50, 0, 1, 31, 29, 0, 4993, 4993, 177] |
| 100 | 361.0 | 362.4 | 8966 | [100, 0, 1, 56, 66, 0, 7094, 7094, 441] |
| 200 | 750.6 | 752.8 | 28130 | [200, 0, 1, 101, 141, 0, 11270, 11270, 1019] |

The counts column is the interpreter's own census line. It counts differently from HotSpot's
report, so no cell compares the two; H8's board does that per jar.

### Archives

**Re-measured 2026-12-07 (H1 follow-up, `hotspot-archives` on `46e2d4e83`, scale-2's cuts in).** This replaces H9's
cds and aot cells above, which measured nothing: every one of them ran with `-Xshare:off`, and so without the JDK's own
default CDS archive too (`vm.md`, "Archives were silently off"). H9's conclusions on this page that came from those
cells ("37–49 ms JVM create with an archive", "+9–10 MiB metaspace", "25–30 MiB lower RSS") do not stand. The
launch-level numbers are in the [new table](#archives-the-real-ones); the rest of this page's tables are `none` cells
and are unaffected.

#### Why the cells ran without an archive, and what else the harness did

Four things stopped or retrained an archive; the first was H1's, the other three the harness's own:

1. `-Djava.awt.headless=true`: the allow-list, fixed by H1 on 2026-12-04.
2. `-Ddecaf.rewrite.cache=DIR` in `DECAF_JVM_OPTS`: still not cacheable. The harness now points the JDK-visible default
   (`~/.cache/decaf/hotspot/rewrites`) at its one fixed directory with a symlink and passes no option.
3. A classes directory as the first class-path entry: `archive::select` wants jars (`expected runtime jar, shim jar
   and explicit classpath jars`). The harness now packages `rt.jar` with `package-rt.sh`, as the launcher does.
4. A per-run `-Xlog:gc:file=…` path. `-Xlog:` is cacheable, but every option is in the archive key, so every measured
   launch trained its own archive inside the timed run (12–13 s of JVM create per launch, 1.5 GB of archives after a
   3-size run). The GC log path is now one fixed name moved after each launch, in the priming launches too.

The harness also records, for every launch, whether its archive was used (below), and wipes the archive directories
before a run.

#### How "used" is verified

For every one of the 54 measured cds and aot launches (3 sizes × 2 modes × cold/warm × 3 repetitions), from that
launch's own stderr: exactly one `Decaf: requesting <mode> archive …` line, zero `proceeding without application
archive` lines, and no HotSpot `[warning]` line (`-Xlog:all=warning,aot=info:stderr` is on in every archive launch, so
a rejected or mismatched archive would say so). **54 of 54 used their archive; 0 did not.** A launch that fails this is
logged as `ARCHIVE NOT USED` and flagged `archive_ok: false` in `scale.json`. Separately, one unmeasured launch per mode
at 10 mods with `-Xlog:class+load` counts the classes HotSpot read from the archive:

| Mode | Classes loaded | From the archive |
|---|---:|---:|
| none | 3,927 | — |
| cds | 3,905 | 1,485 (38%) |
| aot | 20,791 | 18,369 (88%) |

AOT loads far more classes up front (the cache's whole class set is loaded at startup), which is where its 250 ms JVM
create goes. HotSpot's own lines show `Opened AOT cache …` and, for cds, `initial full module graph: enabled`.

#### Archives, the real ones

Box: agentbox standard-4, lowmem, Temurin 25 (`/opt/jdk25`), cells are medians of 3, entrypoints and answers are
identical in every launch (below). Command:

```
python3 tools/hotspot_pack_bench.py --agentbox --id decaf-hs-archives --sizes 10,50,200 --reps 3 --no-interpreter
```

Times in ms. "Loader + Mixin select" is `open_ms`. "Shim + parent loads" is the shim classes the JVM reads from its
parent loader.

| N | Archive / cache | Total ms | JVM create | Shim + parent loads | Loader + Mixin select | Entrypoints | RSS after entry MiB | Peak RSS MiB | Metaspace MiB |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 10 | none/cold | 3549 | 20 | 52 | 542 | 1757 | 548.7 | 561.5 | 13.0 |
| 10 | none/warm | 3334 | 21 | 46 | 537 | 1509 | 539.8 | 555.3 | 12.8 |
| 10 | cds/cold | 3687 | 47 | 10 | 569 | 1778 | 639.0 | 651.2 | 11.4 |
| 10 | cds/warm | 3309 | 45 | 9 | 554 | 1467 | 629.0 | 644.6 | 11.2 |
| 10 | aot/cold | 3878 | 244 | 7 | 517 | 1792 | 638.1 | 649.6 | 11.5 |
| 10 | aot/warm | 3361 | 248 | 7 | 541 | 1392 | 628.0 | 643.1 | 11.2 |
| 50 | none/cold | 6801 | 22 | 80 | 777 | 3805 | 630.5 | 684.1 | 22.0 |
| 50 | none/warm | 5957 | 21 | 71 | 765 | 3005 | 616.5 | 674.0 | 22.0 |
| 50 | cds/cold | 6701 | 47 | 15 | 757 | 3751 | 778.3 | 778.3 | 19.3 |
| 50 | cds/warm | 5889 | 47 | 15 | 771 | 2850 | 782.6 | 783.0 | 19.3 |
| 50 | aot/cold | 6839 | 257 | 12 | 750 | 3660 | 795.2 | 795.4 | 19.4 |
| 50 | aot/warm | 6110 | 246 | 11 | 732 | 2920 | 782.9 | 783.1 | 19.3 |
| 200 | none/cold | 15582 | 28 | 85 | 1250 | 7645 | 964.5 | 964.7 | 40.8 |
| 200 | none/warm | 12686 | 28 | 75 | 1238 | 4848 | 921.5 | 921.9 | 40.7 |
| 200 | cds/cold | 15778 | 55 | 15 | 1250 | 7737 | 1055.6 | 1055.6 | 38.0 |
| 200 | cds/warm | 12947 | 55 | 15 | 1267 | 4751 | 1013.0 | 1013.1 | 38.0 |
| 200 | aot/cold | 16292 | 257 | 12 | 1203 | 7775 | 1052.6 | 1052.5 | 38.1 |
| 200 | aot/warm | 13258 | 248 | 12 | 1210 | 4848 | 1010.5 | 1010.7 | 38.0 |

Cold-cache totals across the 3 repetitions, to read the noise against: at 200 mods none 15.39–15.96 s, cds
15.59–16.21 s, aot 16.06–16.45 s; at 50, 6.70–6.92, 6.63–6.75, 6.72–6.85 s; at 10, 3.52–3.58, 3.63–3.70, 3.62–4.04 s.
Counts are identical in all 54 launches at each size (10 mods: 12 entrypoints, 4 failed, 22 counted, 1 refusal, 1
registration; 50: 62, 22, 93, 8, 34; 200: 244, 89, 308, 36, 131).

Marginal cost, 50 → 200 mods: RSS 1.72 (aot cold), 1.52 (aot warm), 1.85 (cds cold), 1.54 (cds warm) MiB/mod against
2.23 and 2.03 MiB/mod with no archive. The slope is not a saving per mod: the no-archive cell at 50 mods ends at
630 MiB after a 684 MiB peak (the process gave memory back), while the archive cells at 50 mods end at their peak, so
the 50 → 200 difference mostly reflects where 50 starts. Compare the 10 and 200 rows instead.

#### Answers do not change with an archive

H8's parity board (70 jars, `--runs 2`, `tools/hotspot_parity.py --agentbox --archive none|cds|aot`) was run three times on
the same build, the HotSpot side with no archive, with CDS and with AOT (3 archives trained each, one per shim jar:
Fabric, NeoForge, Servux; 339–347 MiB). `hotspot_pack_bench.py parity-diff` on every pair (none/cds, none/aot,
cds/aot): **70 / 70 jars, 0 differences**, board counts identical: 27 MATCH, 9 HOTSPOT_UNVERIFIED, 11 HOTSPOT_WORSE,
4 NOT_REACHED, 18 DIVERGENT, 1 INTERPRETER_CENSUS_BUG. The pack benchmark's per-launch counts (above) are also identical
across modes.

#### What an archive costs and buys

| | none | cds | aot |
|---|---:|---:|---:|
| Archive on disk | 0 | 115.9 MiB | 112.4 MiB |
| First launch, JVM create (trains the archive) | 20 ms | 13.2 s | 12.2 s |
| First launch, wall (10 mods) | 4.0 s | 17.6 s | 16.3 s |
| Later JVM create, 10 / 50 / 200 mods | 20 / 22 / 28 ms | 47 / 47 / 55 ms | 244 / 257 / 257 ms |
| Shim + parent loads, 200 mods | 85 ms | 15 ms | 12 ms |
| Total at 200 mods, cold / warm | 15.6 / 12.7 s | 15.8 / 12.9 s | 16.3 / 13.3 s |
| RSS after entrypoints, 10 / 200 mods | 549 / 965 MiB | 639 / 1,056 MiB | 638 / 1,053 MiB |
| Metaspace, 200 mods | 40.8 MiB | 38.0 MiB | 38.1 MiB |

- **No time win.** Both archives save 45–70 ms of shim loading and add 25–35 ms (cds) or 225–230 ms (aot) of JVM create,
  so cds nets about zero and aot loses ~200 ms. Totals are within noise at 10 and 50 mods; at 200 mods cds is 1–2% and
  aot 3–5% slower, on ranges that nearly overlap.
- **More memory, not less.** About +90 MiB RSS after entrypoints at 10 and at 200 mods, with either archive, against a
  metaspace saving of 1.5–3 MiB. Why was not isolated. The archive is 112–116 MiB because the trainer
  (`CacheTrainer`) loads the whole shim jar, H3's full 186k-row surface, and only 269–452 shim classes are ever used
  (above), so the likely cause is that the mapped archive is touched far beyond what a pack needs.
- **The archive does not depend on the pack.** One archive per JDK, profile, flags and class path (including the shim jar),
  so the 12–13 s is paid once per machine and shim release, not per pack. Pack size never retrains it.
- **First launch.** 12–13 s of training that a user would wait through unless it is done at install or in the
  background (`archive.sh cds lowmem CP DIR` pre-trains).

**Verdict for H10: neither CDS nor AOT should be the default.** They do not shorten a pack launch, they cost ~90 MiB
more RSS at every size, 112–116 MiB of disk, and a 12–13 s first launch, and they push the warm JVM create past H10's
30 ms target (45–55 ms cds, ~250 ms aot) where no archive meets it (20–28 ms). If one is offered as an option, CDS is
the one: it is the cheaper of the two on every column. AOT is not worth shipping for this workload. The earlier
`vm.md` single-mod numbers (Collective alone, a much smaller shim jar and a 16 MiB archive) are the case where an
archive pays; a trained archive limited to the shim classes a launch actually loads is the next thing to try, and was
not measured here.

### Selective archive (2026-12-08, `hotspot-floor`)

Optimisation-plan item #7, measured with `tools/hotspot_pack_bench.py`, lowmem, N = 10 / 32 / 84 / 200, cold and warm,
median of 3, `none` and `selective` interleaved in one 4-vCPU sandbox, on a 23-jar pack (8 of its jars declare a Mixin
plugin). `DECAF_ARCHIVE_MODE=selective` trains a static CDS archive of only the classes one launch loaded, 26-30 MiB.
Total ms / RSS after entry MiB, none -> selective:

| N | cold ms | warm ms | cold RSS | warm RSS |
|---:|---|---|---|---|
| 10 | 1,200 -> 1,029 | 916 -> 714 | 151.6 -> 150.5 | 140.2 -> 139.5 |
| 32 | 2,443 -> 2,203 | 1,725 -> 1,518 | 201.4 -> 201.6 | 182.4 -> 183.8 |
| 84 | 4,513 -> 4,218 | 3,343 -> 3,052 | 285.9 -> 283.2 | 256.7 -> 256.3 |
| 200 | 9,062 -> 8,706 | 6,317 -> 6,120 | 452.9 -> 453.7 | 403.2 -> 411.1 |

- **Faster, not smaller.** It saves 100-290 ms per launch and moves RSS by -3 to +8 MiB. The plan's "-17.2 MiB" did not
  reproduce; why was not isolated. Metaspace is lower (about 6 MiB at N = 10) but resident memory is not.
- **First launch** trains for about 2 s (the full-shim archive took 12-13 s). Disk 26-30 MiB per key.
- **Decision.** `selective` is an option, never the default: it never changed RSS enough to count as a memory cut.
  `none` stays the default; `cds` and `aot` are as they were.
- These cells were run with the first-round Mixin skip built in; this pack boots Mixin eagerly (it has plugins), so
  the skip changed nothing in them. That skip was rejected afterwards (`mixin.md`, "Skipping the bootstrap: tried and
  rejected"). Its own numbers, from the rejected experiment: on a 14-jar pack with no plugin, total -85 to -210 ms and
  RSS -4 to -6 MiB.

### Rewrite cache, cold and warm

After the fix, a warm launch hits the rewrite cache for every class the pack transforms: 180 hits at
10 mods, 907 at 50, 1,787 at 100 and 3,576 at 200. Rewrite time at 200 mods falls from 2.25 s cold to
0.35 s warm. Before, every pack had 0 hits and 0 cache files (see the cut below), so rewrite cost
2.1 s at 200 mods on every launch.

## Where the time and memory go (profiles)

The top three costs at 200 mods after the cuts, by wall time and RSS:

### 1. Resolve: `fabric::prepare` (H5a), 14.0 s of 22.2 s

Temporary probes (not committed) split it, one run each, no archive, cache off:

| Step | 50 mods | 100 mods | 200 mods | RSS at 200 |
|---|---:|---:|---:|---:|
| `NativeJar::from_path` per root jar (parse every class) | 1,047 ms | 1,955 ms | 3,748 ms | 524 MiB |
| nested jars (JiJ) | 93 | 189 | 367 | 546 |
| dependency graph | 1 | 2 | 4 | 546 |
| `seed_selected_fabric` (link every jar into one host) | 465 | 951 | 1,994 | 591 |
| entrypoint index, load decisions, Mixin plans | 60 | 138 | 349 | 610 |
| bootstrap injectors | 30 | 69 | 160 | 619 |
| **`check_fabric_entrypoint` for every entrypoint** | **358** | **1,760** | **6,740** | 673 |
| static state, Mixin config rows | 32 | 63 | 128 | 673 |
| **total** | 2,086 | 5,128 | 13,491 | |

The entrypoint checks grow quadratically: 4.9× from 50 to 100 mods and 3.8× from 100 to 200. Each
call runs `prepare_config_plugins_for_entrypoint` and then `with_persistent_runtime`. That builds a
fresh `Runtime` over the whole linked pack (`RuntimeMixinState::from_jar`, whose caches start empty),
adopts the resident heap, and persists class state and heap again afterwards. All of that is
per-call work that grows with the pack. Parsing is linear at ~19 ms and ~1.6 MiB per mod: the
interpreter's full `NativeJar` view of every mod. It stays resident because the seeded host is the
one H4's models answer from.

### 2. Rust-side memory: the interpreter host plus H2's tables over H3's facts

At 200 mods RSS is 1,143 MiB. HotSpot's NMT summary (profile run, no archive, warm) accounts for 286 MB
committed: Java heap 204 MB (live heap after GC is 62–90 MiB; lowmem's SerialGC does not give
committed heap back), metaspace 29 MB, class space 12 MB, code 11 MB, CDS 15 MB and symbols 8 MB.
Everything else is malloc (773 MiB in use):

- **The interpreter host** that resolve builds: ~620 MiB at 200 mods, 3 MiB per mod. This is the
  whole marginal cost per mod.
- **H2's bridge state over H3's full facts**, fixed per process. It was measured with temporary
  probes (one run each, the same jar):

  | Step | Time | RSS growth |
  |---|---:|---:|
  | Parse `facts.txt` (186,458 rows) | – | ≈ +43 MiB (RSS when the bridge starts, against the spike facts) |
  | `Routes::from_table` (169,174 routes: `MethodRef`, parameter list and a member-key map each) | 364–379 ms | +157 MiB |
  | `bind_models` into H4's `Routes` (H4 keeps its own `MethodRef` copy) | 441–445 ms (was 1,328) | +64 MiB (was +266) |

  With H2's small spike facts (2,539 routes), the same steps take 18 ms and +7 MiB.

### 3. Entrypoints: 6.5 s cold, 4.4 s warm at 200 mods

- **Mod code, link, init: 3.1 s.**
- **Rewrite: 2.25 s cold, 0.35 s warm.** That is 0.58 ms per class cold; a warm launch reads the
  cache.
- **Loader and Mixin: 1.0 s.** JFR (profile run, 200 mods, 1,035 Java samples) puts 28% of samples
  in `FabricClassLoader.<init>`: Mixin's config read and select (`Weaving.open` 14%), and
  `RewriteCache.<init>` (7%), which scans every jar's entries and Class-Path closure.
- **Lookups and defines: 0.4–0.5 s each.** JFR puts **21% of Java samples in
  `URLClassPath.findResource`**, 10% in `ZipUtils.CENNAM` alone. Every class and resource lookup
  walks the pack's 200+ jars in order until one has the entry, so a pack of N jars pays O(N) zip
  lookups per name. That is a second quadratic term, which an index from entry name to first jar
  would remove.

The JFR profile itself was 63% `Entrypoints.invoke`, 42% `ClassLoader.loadClass`, 17% `transform`
(H6), 11% `MixinTransformer.couldTransformClass` and 11% `Lambdas.metafactory`.

**heaptrack did not work here.** Under `unshare -rn` with an embedded JVM it reached 12 GiB at 10 mods
and wrote only a partial trace, and at 200 mods it wrote an empty one. Memory was attributed with
`mallinfo2`, NMT and RSS probes instead, and CPU with Debian's `perf` (user-space call graphs;
`perf_event_paranoid` is 2).

## What was cut

### 1. H4's call sites parse on first use (`crates/horizon-native-java/src/hotspot_api.rs`)

`Routes::bind` built and parsed a decoded call-site class for every member the bridge binds. With
H3's full Fabric surface, that is 164,072 sites per launch, whatever the pack. Now `bind` still
builds each site's bytes, so a member a site cannot express is refused at bind time exactly as
before. The parsed `ClassFile` is made the first time the general path runs that route
(`Route::site`, a `OnceLock`), so only the routes a pack actually reaches through that path are parsed.

To show that the deferral cannot move a refusal, a one-off check parsed every site over the whole
table: all 164,072 parse.

| | Bind step | RSS growth | Whole launch, 10 mods |
|---|---:|---:|---:|
| Before | 1,328 ms | +266 MiB | 8.31 s, 875 MiB |
| After | 441–445 ms | +64 MiB | 3.24 s, 548 MiB |

The bind saving is about 0.9 s and 200 MiB. The rest of the 5 s is in the entrypoints: mod-code time
fell from 4.95 s to 1.10 s at 10 mods and from 9.0 s to 3.1 s at 200. `perf` on the 10-mod pack (one
run each) shows where it went:

- **Before:** 7,156 samples (~14 s of CPU). The bridge's handle reaper thread took 35% of all
  samples, spinning in `bridge::release` on the session lock (spin, then `sched_yield`). The main
  thread spent ~17% of all samples in the process-wide constant-pool interner: `pool_text::intern`,
  and hashbrown `reserve_rehash`, `insert` and `shrink_to`.
- **After:** 2,214 samples (~4.4 s of CPU). The reaper and the interner are both gone from the
  profile.

The likely mechanism: the 164,072 parsed sites kept their constant-pool text in that interner for
the life of the process, including each site's own class name, which is unique per site. Every later
intern then worked against the bigger table and its sweeps. Why that made the reaper spin longer was not isolated. The
spin waits for host calls that hold the session lock, so slower host calls mean a longer spin. The
measured result stands either way. The reaper's design remains an open item (below).

### 2. The rewrite cache works for packs with an absent Class-Path jar (`RewriteCache.java`, H6)

A jar whose manifest `Class-Path` named a file that does not exist turned H6's rewrite cache off for
the whole loader. Two base-set mods do this:

- appleskin's `Class-Path: jankson-1.2.3.jar`
- konkrete's `exp4j` and `asm` jars

appleskin is seventh in the base set, so every pack measured held it and had 0 cache files and
0 hits.
`URLClassPath` skips an entry it cannot open, so such an entry supplies no classes. The cache now
records the missing path in its version string (`absent <path>`), so all its file names change if
that file ever appears. A directory entry, an unreadable jar and a non-`file:` URL still disable the
cache, as before. `CacheProbe.classPath` covers all three: an absent entry caches, the entry appearing
misses, and a directory stays uncached. It fails on the old code with "cache hits 0 != 1".

Effect: warm launches now hit for every transformed class (3,576 hits at 200 mods), and rewrite time
at 200 mods falls from 2.1 s to 0.35 s.

### Checked and not cut

- **Lazy shim loading.** It already happens: shim and parent loads stop at 452 classes past 50 mods,
  and metaspace grows only 0.12 MiB per mod.
- **Sharing the rewrite-cache digest work.** `RewriteCache.<init>` is 7% of Java samples at 200 mods.
  It scans each jar's entries once and hashes the facts once per loader. Sharing the scan with
  `URLClassPath` would mean the same index item 4 below needs.
- **Mixin selection.** It takes 0.2–0.6 s from 10 to 200 mods, with no weave (every applying mixin
  targets the game). It is linear and no single cost dominates.
- **Duplicate jar bytes.** These are real but not cheap to remove. The interpreter's `NativeJar` holds
  every mod's classes (items 2 and 3 below) while the JVM reads the same jars through `URLClassPath`. The
  Rust copy is what H4's models and H5a's decisions read, so it cannot be dropped after resolve.
  (Scale-2 drops its parsed form after resolve and keeps the bytes; see below.)
- **Archive coverage.** See Archives above: an archive costs more start time than it saves on this
  path.

## Parity identity

H8's board (`tools/hotspot_parity.py --agentbox`, H3's pinned shims) was run on `50f640871` (before)
and on `c740ce674` (after). The diff ignores only wall times, peak RSS and the warm-load samples;
everything else (grades, verdicts, stops, counted calls, registrations, events, first difference,
root causes, shim hash) is compared:

```
$ python3 tools/hotspot_pack_bench.py parity-diff before/parity.json after/parity.json
70 / 70 jars, 0 differences; counts {"MATCH": 23, "HOTSPOT_BETTER": 0, "HOTSPOT_UNVERIFIED": 9,
"HOTSPOT_WORSE": 11, "NOT_REACHED": 3, "DIVERGENT": 23, "INTERPRETER_CENSUS_BUG": 1,
"PROCESS_FAILURE": 0, "UNSTABLE": 0}
```

The pack runs agree as well: every count above is identical in all 144 runs.

## What remains, ranked by cost at 200 mods

| # | Cost | Size at 200 mods | Owner | What would cut it |
|---:|---|---|---|---|
| 1 | `check_fabric_entrypoint`, quadratic | 6.7 s (50: 0.36 s) | H5a / interpreter (`mixin_class_loading.rs`, `with_persistent_runtime`) | Run all of a pack's checks in one persistent runtime, or keep `RuntimeMixinState` and the persisted state across calls instead of rebuilding them per entrypoint. **Scale-2:** one cache per primary, `@Mixin` names only, a per-table memo; 7.6 → 1.5 s, still one index per primary |
| 2 | The interpreter host resolve builds | ~620 MiB, 3 MiB/mod (the whole marginal) | H5a / H4 | Seed H4's model host from only what the models read, not every mod's parsed classes; or drop parsed method bodies the JVM runs instead. **Scale-2:** linked classes go dormant after resolve (bytes kept, reparsed on read), unused pool text swept; live heap at resolve end 473 → 205 MB |
| 3 | `NativeJar::from_path` for every mod | 3.7 s, 19 ms/mod | H5a | Parse only metadata and the classes resolve's decisions read; the JVM loads the rest. **Scale-2:** parsed on all cores, 4.5 → 1.5 s |
| 4 | `URLClassPath` lookups walk every jar | 21% of Java samples; lookups 0.4 s plus share of open | H5a (`ModClassLoader`) | An entry-name → first-jar index (`RewriteCache` already scans every entry) with `URLClassLoader`'s exact resolution order. **Scale-2:** `JarIndex`, package → jars in `URLClassPath`'s order, 0 mismatches under `=check` |
| 5 | H2's route table over H3's full facts | ~265 MiB, ~0.75 s, fixed | H2 / H2b (`bridge/routes.rs`) | Build a `Route` the first time its id is called (shims call by id, so the table can stay index-complete as compact fact rows); share one `MethodRef` between H2's and H4's tables. **Done (H2 routes, 2026-12-07):** rows are fact positions, routes and model routes built at first call; `try_new` 0.9 s → 0.1 s, RSS after entrypoints −226 to −259 MiB at 10 and 200 mods (`bridge.md`, "The route table at pack scale"). Sharing the `MethodRef` is moot: H4 now holds only called members |
| 6 | `seed_selected_fabric` | 2.0 s | H5a | Linear; part of item 2 |
| 7 | Rewrite, cold | 2.25 s (0.35 s warm) | H6 | Already cached; a first launch pays it once |
| 8 | Committed Java heap | 176–205 MiB for 62–90 MiB live | H1 (`lowmem`) | **Done (H1, 2026-12-04):** `-Xmn8m`, ratios 10/30, `-ShrinkHeapInSteps`; 72–106 MiB committed and 104–124 MiB less RSS at 200 mods, plus `vm::trim_heap` for H10 (`vm.md`, "Sizing lowmem's heap") |
| 9 | Handle reaper spins on the session lock | up to a core while a host call holds the lock (35% of CPU samples at 10 mods before cut 1) | H2 / H2b (`bridge/mod.rs` `Locked`) | Park the reaper (or batch releases to the owner thread's next native call) instead of spinning: the lock's "a fraction of a microsecond" holds a whole model call. **Done (H2 routes, 2026-12-07):** spin ~1 µs, then park; uncontended 5.4 ns |
| 10 | Mixin open and select | 0.6 s plus config reads | H7 | Linear; nothing dominant |

### Open items for other workstreams

- **NeoForge has no multi-mod path.** H5b's `neoforge.rs` runs one root jar (plus `--link` siblings)
  and the bridge's `set_neoforge_jar` takes one jar, so a NeoForge pack cannot be loaded into one JVM
  yet. Every number here is Fabric. Measuring NeoForge needs a multi-root loader first (H5b with H2).
- ~~**H1's `scripts/runtime/test_cli.py` cannot compile its fixture.**~~ Fixed by H1 (2026-12-04): it compiles
  `decaf.rt` and `decaf.rt.sandbox` as `build.sh` does. Once it ran again, it found the archive regression
  described above.
- Items 1–5 and 9 above.

## Scale-2: resolve, the host it leaves, and class lookup

Scale-2 (branch `hotspot-scale-2`) takes items 1–4 of the table above. No answer changes: every
decision resolve makes, every count in the pack runs and H8's board are identical before and after
(see Identity below).

### Before and after

Box: agentbox standard-4. Before is `origin/hotspot` at `c5fba4a23` (H2b and H1 merged); after is
the same base plus scale-2. Both ran at the same time in two sandboxes, three repetitions each, and cells are medians.
`lowmem` profile, no archive.

| N | Total s | Resolve s | Class lookups and reads s | Entrypoints s | RSS after entrypoints MiB | Peak RSS MiB | malloc in use MiB |
|---:|---|---|---|---|---|---|---|
| 10 | 3.26 → **3.00** | 0.36 → **0.25** | 0.03 → **0.02** | 1.59 → **1.46** | 551 → **549** | 564 → **562** | 341 → **328** |
| 50 | 7.39 → **5.57** | 2.27 → **1.02** | 0.12 → **0.10** | 3.53 → **3.05** | 654 → **631** | 693 → **685** | 450 → **380** |
| 100 | 11.65 → **7.26** | 5.14 → **1.86** | 0.23 → **0.17** | 4.83 → **3.90** | 778 → **730** | 815 → **783** | 555 → **419** |
| 200 | 23.61 → **12.05** | 14.30 → **4.37** | 0.47 → **0.32** | 7.43 → **5.99** | 1,045 → **965** | 1,045 → **965** | 775 → **510** |

Total min–max, no archive, cold (s): 10: 3.26–3.35 → 2.96–3.01; 50: 7.30–7.43 → 5.34–5.57; 100: 11.29–12.22 → 7.25–7.40; 200: 22.51–23.76 → 11.91–12.23. The 1-minute load average was 1.0–1.3 in the before sandbox and 1.3–1.8 in the after one, which also ran the `=check` launches below.

Every other mode, before → after:

| N | Mode | Total s | RSS after entrypoints MiB |
|---:|---|---|---|
| 10 | none/warm | 3.06 → 2.72 | 542 → 540 |
| 10 | cds/cold | 3.42 → 3.04 | 481 → 463 |
| 10 | cds/warm | 3.20 → 2.73 | 456 → 454 |
| 10 | aot/cold | 3.40 → 2.99 | 465 → 463 |
| 10 | aot/warm | 3.14 → 2.72 | 456 → 454 |
| 50 | none/warm | 6.51 → 4.84 | 639 → 615 |
| 50 | cds/cold | 7.30 → 5.57 | 638 → 613 |
| 50 | cds/warm | 6.61 → 4.94 | 626 → 602 |
| 50 | aot/cold | 7.41 → 5.56 | 638 → 614 |
| 50 | aot/warm | 6.72 → 4.95 | 627 → 583 |
| 100 | none/warm | 10.42 → 6.27 | 760 → 712 |
| 100 | cds/cold | 11.87 → 7.49 | 777 → 713 |
| 100 | cds/warm | 10.27 → 6.29 | 756 → 689 |
| 100 | aot/cold | 11.89 → 7.37 | 777 → 712 |
| 100 | aot/warm | 10.38 → 6.36 | 756 → 708 |
| 200 | none/warm | 21.06 → 10.18 | 1,004 → 922 |
| 200 | cds/cold | 23.92 → 12.33 | 1,042 → 961 |
| 200 | cds/warm | 20.50 → 10.21 | 1,001 → 919 |
| 200 | aot/cold | 24.13 → 12.17 | 1,034 → 961 |
| 200 | aot/warm | 21.12 → 10.06 | 1,001 → 919 |

### Resolve, step by step

`DECAF_RESOLVE_ONLY=1` stops `decaf-hotspot run` right after resolve and prints `resolve_steps`
(wall time and malloc in use after each step of `fabric::prepare`, now in every report's `timing`).
`DECAF_RESOLVE_DECISIONS=PATH` writes everything resolve decided: entrypoints, slots, configs, the
five guard lists, Mixin rows, query entries, nested entrypoints, bootstrap and entry failures, the
host's counted calls and registrations. Before is the same binary with the interpreter changes
reversed and the roots parsed serially, built side by side in one sandbox on `dbd47637c` (H2b; H1's
later heap sizing does not reach resolve), no JVM profile; three repetitions, medians, ms:

| Step | 10 before | 10 after | 50 before | 50 after | 100 before | 100 after | 200 before | 200 after |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `NativeJar::from_path` per root (parse) | 226 | 102 | 1,123 | 411 | 2,200 | 748 | 4,526 | 1,538 |
| nested jars (JiJ) | 1 | 1 | 98 | 95 | 198 | 179 | 421 | 398 |
| dependency graph | 0 | 0 | 1 | 1 | 2 | 2 | 4 | 3 |
| `seed_selected_fabric` | 25 | 23 | 476 | 211 | 1,004 | 422 | 2,202 | 952 |
| load decisions, Mixin plans | 11 | 11 | 62 | 57 | 144 | 135 | 379 | 385 |
| bootstrap injectors | 5 | 5 | 33 | 24 | 72 | 52 | 184 | 140 |
| **`check_fabric_entrypoint`, every entrypoint** | 12 | 5 | 402 | 83 | 1,868 | 371 | 7,557 | 1,534 |
| static state, Mixin config rows | 12 | 13 | 48 | 45 | 89 | 86 | 177 | 165 |
| `make_dormant` (before: the same mark, nothing to do) | 0 | 0 | 0 | 1 | 2 | 3 | 6 | 5 |
| **resolve total** | **416** | **300** | **2,342** | **1,156** | **5,734** | **2,398** | **15,795** | **5,816** |
| RSS after resolve, MiB | 92 | 89 | 206 | 182 | 316 | 268 | 547 | 453 |
| malloc in use after resolve, MiB | 80 | 67 | 186 | 107 | 282 | 141 | 485 | 211 |
| peak RSS (HWM), MiB | 93 | 95 | 219 | 223 | 354 | 358 | 657 | 665 |
| linked classes dormant | – | 2,476 | – | 15,227 | – | 28,670 | – | 56,641 |

The decisions file is byte-identical before and after at every size and in every repetition.

### What was cut

**1. The entrypoint checks stopped re-indexing the pack (`interface_mixins.rs`, `lib.rs`).** The
quadratic was the runtime Mixin index (`RuntimeMixinIndex`), not the persistent runtime itself.
Every primary jar builds one, and each build walked every class of the linked pack, inspected every
`@Mixin` class's annotations again (inflating and parsing them) and interned a fresh copy of its
metadata. Config-plugin runtimes did not even share that: each plugin invocation started from an
empty cache. `perf` put 40% of resolve's CPU in it. Now:

- plugin runtimes share one cache slot per primary jar (`RuntimeCacheKey` gained a plugin-mode flag);
- the linked table computes, once, which of its classes carry `@Mixin` and what each says of itself
  (`LinkedClassTable::mixin_class_details`), and the index walks only those names;
- the part that depends on the asking runtime (the superclass walk, the interface-injection targets)
  is the key of a per-table memo (`LinkedMetaMemo`) holding the interned metadata, so the second to
  Nth primary reuse it instead of cloning and re-interning.

Each index still holds what it held before, built from the same values; the walk is still one pass
per primary over the pack's Mixin classes, so the step is not linear yet, just about five times cheaper
at 200 mods.

**2. Root jars parse on all cores (`fabric.rs`, `parse_roots`).** `NativeJar::from_path` runs no
mod code and shares only the thread-safe text interner, so each jar is what a serial parse gives.
Results are met in path order, so the error reported is still the first one. `DECAF_RESOLVE_THREADS`
caps the workers.

**3. The host resolve leaves keeps bytes, not parsed classes (`lib.rs`, `pool_text.rs`, `run.rs`).**
heaptrack at the end of a 200-mod resolve (`DECAF_RESOLVE_ONLY`, requested bytes still live; before on
`b16195ffe`, after on `dbd47637c`, and neither base change reaches resolve):

| Owner | Before MB | After MB |
|---|---:|---:|
| Constant pools (`read_pool`) | 138.4 | 1.4 |
| Kept class bytes, deflated (`JarBytes::from_entry`, #717) | 97.2 | 97.2 |
| No interpreter frame (facts, the launcher) | 42.9 | 42.9 |
| Methods (`read_methods`) | 39.8 | 0.4 |
| Decoded text (`modified_utf8::decode`) | 30.5 | 0.4 |
| Text interner table | 19.7 | 0.6 |
| Inflated class bytes cached by reads | 14.0 | 14.0 |
| `ClassBody` (`from`) | 13.7 | 0.1 |
| Annotations (`read_annotation_at`) | 10.5 | 0.1 |
| Plain (stored) entry bytes | 9.4 | 9.4 |
| **Total live** | **473.0** | **205.4** |

Once resolve's work over the pack is done the JVM runs the mods, so `fabric::prepare` puts the
linked classes to sleep (`LinkedClassTable::make_dormant`). Each class that #717's parser can parse
back from its kept bytes (`ClassParsedMeta::reparsable`: set by `parse_backed`, cleared by any
mutable borrow) drops its parsed form and keeps the bytes. A later read parses it again
(`ClassFile::revive`) with the same parser over the same bytes, so the answer cannot change; the
table's identity and caches stay. At 200 mods 56,641 classes go dormant. None is read again
during resolve, and 130 are revived in the whole launch, when H4's models read them (1 at 10 mods;
`linked_dormant` and `linked_revived` in the report's `timing`). The parsed providers
are dropped as before. Their constant-pool text then lived on in the interner's table until it
next doubled, so `release_unused_pool_text` sweeps it, and `malloc_trim` hands the pages back.

**4. A package index for the mod loader (`JarIndex.java`, `ModClassLoader.findResource`).**
`URLClassLoader` asks every jar of the pack in turn, so a pack of N jars paid O(N) zip lookups per
class and resource. `decaf.rt.JarIndex` maps each package to the jars holding entries in it, and
asks only those, in order, through a `URLClassLoader` over that one jar. The URL is therefore the
JDK's own: `JarLoader`'s, multi-release and path encoding included. The order is `URLClassPath`'s:
the given URLs, with each jar's manifest `Class-Path` expanded right after it (same tokens, same rule
for another scheme), opened URLs deduplicated as `URLUtil.urlNoFragString` does, absent files
skipped. A directory entry, a multi-release jar's `META-INF/versions/N/` copy and a name plus `/` are
covered. Anything it cannot follow exactly turns it off for that loader: a non-`file:` URL, a
directory, an unreadable jar, a malformed `Class-Path`, an `addURL` after construction.
`-Ddecaf.loader.index=off` disables it; `=check` asks both and prints any `decaf-index MISMATCH`.
`FabricClassLoader` inherits it. H6's rule holds: the fingerprint still names the copy loaded,
because the URL the index returns is the one `URLClassLoader` returns.

- `tests/jar_index.rs` runs `IndexProbe`, which writes crafted jars (Class-Path chains with an
  absent jar, another scheme, a cycle and a duplicate; directory entries; a multi-release jar with a
  versioned-only class; one name in several jars), and compares both answers for every entry name,
  its slash-less and de-versioned forms and names no jar has, under 7 orders. With
  `DECAF_INDEX_CORPUS` (the 40-jar Fabric corpus) it adds the corpus in both orders: 9 class paths,
  83,024 lookups, identical.
- A whole 200-mod launch under `=check` compared all 27,517 lookups, with 0 mismatches.

### Identity

- **Resolve decisions:** byte-identical at 10/50/100/200 mods, all three repetitions.
- **Pack runs:** all 144 runs (72 before, 72 after: four sizes, three archive modes, cold and warm,
  three repetitions) agree on every count the harness records: entrypoints run, counted host calls,
  failed entrypoints, bridge refusals, registrations, classes the mods define, shim and parent loads,
  classes rewritten, rewrite-cache hits and the verdict. At 200 mods: 244 entrypoints, 308 counted,
  89 failed, 36 refusals, 131 registrations, 4,085 mod classes, 465 parent loads. The interpreter
  comparison's (`pack-memory-slope`) counts are identical too.
- **H8's board:** `tools/hotspot_parity.py --agentbox` on `c5fba4a23` and on scale-2, in two sandboxes at the same time:

  ```
  $ python3 tools/hotspot_pack_bench.py parity-diff before/parity.json after/parity.json
  70 / 70 jars, 0 differences; counts {"MATCH": 27, "HOTSPOT_BETTER": 0, "HOTSPOT_UNVERIFIED": 9,
  "HOTSPOT_WORSE": 11, "NOT_REACHED": 4, "DIVERGENT": 18, "INTERPRETER_CENSUS_BUG": 1,
  "PROCESS_FAILURE": 0, "UNSTABLE": 0}
  ```

  The same diff on `dbd47637c` (before H1) was also 70 / 70, 0 differences.

### Not cut, and what remains

- **One malloc arena.** Much of the memory resolve frees does not leave RSS, because glibc gives
  every allocating thread its own arena (up to 8 per core): resolve's parse workers, then each of
  HotSpot's threads, and memory one arena frees serves only that arena. One arena (a `lowmem` default
  that set `M_ARENA_MAX=1` at start, the same as glibc's `MALLOC_ARENA_MAX=1`) cut RSS after
  entrypoints at 200 mods from 1,064 to 916 MiB in the harness, malloc in use unchanged (509–510 MiB).
  But it serialises the host and every HotSpot thread on one malloc lock: total 12.6 → 24.0 s at 200
  mods and 3.1 → 5.2 s at 10 (resolve 4.6 → 9.8 s, entrypoints 6.3 → 11.1 s; both on `dbd47637c`, no
  archive, cold, medians of 3). So that default was dropped; set `MALLOC_ARENA_MAX=1` where memory
  matters more than start time. `mallopt` after resolve does nothing: glibc fixes the limit when it
  makes the first thread arena.
- **The entrypoint checks are cheaper, not linear.** Each primary still builds its own index over
  the pack's Mixin classes (1.5 s at 200 mods). A shared linked part that each primary only overlays
  would make it linear. Its order (primary mixins first in `by_target`) makes that a change to the
  index's query side.
- **Kept class bytes, 120 MB at 200 mods.** #717's `JarBytes` hold each class deflated (97 MB),
  plus the inflated copy of every class something read (14 MB). The JVM reads the same jars, so
  re-reading from the jar file on revival would drop them, but only with a check that the file is
  unchanged.
- **Peak RSS during resolve is unchanged** (~665 MiB at 200 mods, resolve-only): the parsed pack
  still exists until the checks finish.
- **H2's route table (~265 MiB) and the handle reaper** (items 5 and 9) are untouched here: they
  were H2b's while scale-2 ran, and are now the largest fixed costs.

## lazyjars: the pack's bytes stay on disk

*Branch `hotspot-lazyjars`, on `hotspot` at `11ec47d76` (optplan merged). Optimisation plan items #1 and #2, partly.*

**What changed.** Resolve reads every root jar with `NativeJar::from_path_lazy` and every selected nested jar again
from its private copy with `NativeJar::from_bytes_on_disk`. The read itself is unchanged: every entry is inflated and
CRC-checked, every class is parsed, and the same errors come back in the same order. Only what the jar keeps changes.
Each class and resource of 128 bytes or more is now a `FileSlice` (`jar_bytes.rs`): its data offset, stored length,
method, CRC-32 and length. It is read again from the jar the first time something asks. Loader metadata and tiny
entries stay in memory. Nothing is skipped: `assets/` are still there, and they read back byte-identical.
A dormant linked class (`make_dormant`) also drops any inflated copy an earlier read cached, so it costs only its slice.
Nested-jar discovery reads a nested archive once (`ResourceBytes::transient`), so its parent caches no copy.
`DECAF_LAZY_JARS=off` restores the in-memory read for A/B runs. The interpreter's own loads (`from_path`, `from_bytes`)
are unchanged.

**Honesty.** A `JarSource` keeps the jar open while any slice lives. A jar replaced by rename, or deleted (the nested
copies' directory is removed when the plan drops), still reads the inode that was read at load. Before and after every
read it checks the file's length and modification time, and it checks the bytes against the entry's CRC-32 and length.
If any check fails, the read is **refused**. It panics, and it never answers with the new bytes. The change time is
deliberately not part of the identity, because an unlink moves it while the open handle still reads the same bytes.
A file whose modification time cannot be read is not kept on disk at all: only its length could notice a rewrite.

The CRC-32 is a guard against accidents (a rewrite within one timestamp tick at the same length, a torn write), not
against an adversary. Someone who can write the pack's jars can forge an entry with the same CRC-32 and length, but
they could equally have edited the jar before Decaf read it. So this keeps the answers honest; it is not a trust
boundary, and a stronger hash would buy nothing here.

**A refusal is never a clean launch.** The panic is caught where the bridge borrows its state
(`bridge::with_active_state`), not at `native::boundary`, which would turn it into an uncounted `InternalError` that a
mod can catch and carry on from. The unwind went through the interpreter's own bookkeeping (a failed class
initialiser's rollback, the call depth, the stack walk), so the bridge **poisons the session**:

- the call is counted under `decaf: jar file changed on disk after resolve; bridge session poisoned` (or
  `decaf: panic in a bridge call; ...` for any other panic);
- every later native that would answer from the model (`retrying`, the sandbox's `Boundary.model`/`count`) refuses,
  counted under `decaf: call refused, bridge session poisoned by an earlier panic`.

Each one is thrown to Java as a `decaf.rt.Refused` that goes into the stage guard's record (`raised`), so a mod that
catches it still fails its stage. The keys are in `unknown_calls`, so they reach every verdict: `run`'s,
`--facts-json`'s `counted_calls`, and the embedder's host (where `close_with_host` also refuses to hand back a
poisoned host). `HostSession` poisons itself the same way for any other embedder (`HostContext::guarded`): every
later call errors, and `finish` gives no host back. `timing.jar_source_refusals` is this launch's count, not the
process's. The reviewer's case is a test at both levels: `a_refused_read_inside_the_model_poisons_its_session`
(a `Holder` whose initialiser revives a dormant `Helper` from a truncated jar; the next `getX()` used to answer 0)
and `a_jar_changed_on_disk_mid_launch_is_refused_and_counted_even_when_caught` (a real entrypoint, `lib.jar`
rewritten after resolve).

The first slice of each jar is checked against zip's own raw read; it must not be an empty entry, which would pass
the check from any offset. If they differ, the whole jar falls back to memory. An entry whose stored data would run
past the end of the file (a central directory may overstate a deflated entry's size; zip and the JDK read the jar
anyway), or a stored entry whose stored length is not its length, stays in memory.
A nested jar's file source holds the copy's directory guard, so the directory is removed only once the plan and every
jar, host or class that kept one of its entries are gone, after their files close (Windows cannot remove a directory
with an open file in it). A `getResource` lookup answers from the marker and reads no payload.
On linux-gnu, resolve raises `RLIMIT_NOFILE` to the hard limit, because the pack holds one descriptor per jar before
the JVM exists.

**Before and after** (agentbox standard-4, `lowmem`, no archive, cold rewrite cache, before = `origin/hotspot`
`11ec47d76` built in the same sandbox, interleaved, median of 3). The 32 and 84 packs are the sets real Fabric accepts
(see "Against vanilla Fabric"). "After resolve" is `DECAF_RESOLVE_ONLY` after the trim.

| N | RSS after resolve MiB | resolve peak (HWM) MiB | malloc after resolve MiB | resolve ms | RSS after entrypoints MiB | peak RSS MiB | total ms |
|---:|---|---|---|---|---|---|---|
| 10 | 57.3 → **45.5** | 63.1 → **53.3** | 28.0 → **17.9** | 203 → **194** | 162.9 → **150.9** | 163.2 → **151.1** | 1,168 → **1,126** |
| 32 | 93.1 → **65.4** | 112.7 → **89.4** | 44.0 → **21.8** | 506 → **527** | 216.6 → **188.5** | 217.0 → **188.8** | 1,996 → **2,058** |
| 84 | 113.8 → **79.7** | 148.7 → **109.8** | 52.3 → **25.0** | 954 → **1,003** | 244.2 → **209.0** | 245.1 → **209.8** | 2,702 → **2,813** |
| 200 | 405.0 → **234.2** | 579.5 → **407.3** | 173.2 → **58.6** | 3,106 → **3,132** | 623.3 → **448.6** | 630.0 → **453.0** | 8,113 → **8,116** |

Per mod, RSS after entrypoints: 32→84 **0.531 → 0.395 MiB**, 10→200 2.42 → 1.57 MiB. Warm cache gives the same:
0.548 → 0.399. Time is not a win. At 32 and 84 the launch is 3–4% slower (84: 2,679–2,713 → 2,762–2,831 ms, ranges
do not overlap). That is about 50 ms in resolve, the nested re-read plus the slices, and the rest in entrypoints. At 10
and 200 the time is level. Refusals were 0 in every run. Revivals were 1/13/13/130, the same as before.

**Identity.** Resolve decisions (`DECAF_RESOLVE_DECISIONS`) were byte-identical before and after at 10/32/84/200 in all
three repetitions. Every count of every launch was identical except `classes_loaded`, the JVM's own class count, which
varies by ±1 within one side as well (200 warm, before: 12,076 and 12,077). H8's board, before and after in one
sandbox: `70 / 70 jars, 0 differences`.

**What it did not reach.** The plan projected 0.06 MiB/mod. This change gets 0.40. What remains is mostly:
- Classes are still parsed eagerly. That keeps the errors and their order exactly as they were, and resolve still
  reads every class's annotations (the Mixin scans). The ASTs are therefore all alive until the checks finish, and the
  resolve peak at 200 is still 407 MiB.
- The arena fragmentation that peak leaves behind: RSS minus malloc after resolve is still about 175 MiB at 200.
- `LinkedClassTable`'s names are still stored three times (`String` keys, not deduplicated with `Arc<str>`).

A lazy parse needs a compact annotation summary for the scans first.

## lazyparse: parse to check, keep a summary, parse again on demand

*Branch `hotspot-lazyparse`, on `hotspot` at `17d0bae75` (lazyjars merged). Optimisation plan items #1 (the lazy
parse), #2 (the key dedupe) and #10, plus a look at the arena fragmentation lazyjars left.*

**What changed.**

- **Classes are parsed, checked and dropped.** A lazy read (`from_path_lazy`, `from_bytes_on_disk`) still parses
  every class eagerly, in the same order, so the same errors come back first and in the same order. It then keeps only
  a `ClassSummary` (`jar_classes.rs`) for each class: access flags, super name, interfaces and class-annotation
  descriptors, all interned. The class's `JarBytes` stay on disk as before. The parsed `ClassFile` is dropped.
  - `@Mixin` classes stay parsed. Every Mixin scan needs all of them.
  - A class whose bytes the lazy read keeps in memory (a tiny entry, or a jar that fell back to memory) is dropped
    too. Its re-parse reads those bytes from memory, so it cannot be refused.
  - Every class of an eager read stays parsed (the interpreter's own loads, `DECAF_LAZY_JARS=off`).
- **The summary answers what resolve asks.** `NativeJar.classes` and `Runtime.classes` are now `JarClasses`: one shared
  slot per class.
  - The nine whole-jar Mixin scans walk `annotated(MIXIN)`, which parses only annotated classes. That is the same set
    the old `values().filter(@Mixin)` visited, in the same order.
  - `class_load_failure`, `is_passthrough_accessor`, `is_mixin_library_subtype`, `mixin_root` and `extends_jar_class`
    read supertypes and annotations from the summary (`header()`, `has_annotation`).
  - `link_jar` links the jar's slots, so linking parses nothing.
  - Anything that needs the whole class (`get()`, an interpreter execution) parses it again from its disk-backed
    bytes, once, and every holder of the slot shares that parse. `jar_class_reparses()` counts those re-parses.
    `DECAF_REPARSE_TRACE=1|bt` names the callers.
  - At 200 mods, resolve parses 285 classes again, out of about 50k. All 285 are real interpreter executions (config
    plugins).
- **Dormancy is unchanged for the table and new for the root jar.** `LinkedClassTable::make_dormant` drops the parsed
  slots and counts every reparsable entry, including ones never parsed, so `dormant` stays comparable. A later read is
  a revival (`LINKED_CLASS_REVIVALS`), as before. Resolve also drops the root jar's parses before it returns
  (`NativeJar::make_classes_dormant`).
- **Key dedupe (#2).** The `LinkedClassTable` class map, its per-jar name sets and the Mixin config sets now share one
  `Arc<str>` per class name. Before, each held its own `String` copy.
- **Sharded interner (#10).** `pool_text` is 16 mutex-guarded shards, picked by the text's hash. A lookup is by `&str`,
  with no allocation and no `shrink_to_fit`. Only a newly inserted `String` is shrunk.
  - `read_pool` interns ASCII pool text directly. Modified UTF-8 is the identity on ASCII, which
    `every_ascii_byte_decodes_exactly_to_itself` checks.
  - `Interner::sweep` is test-only now, because nothing outside its own test called it.

**Honesty.**

- A re-parse reads through `JarBytes`, so lazyjars' checks apply to it: length, modification time, CRC-32 and length
  again after the read. A jar that changed on disk refuses the re-parse with a counted panic, and it never answers
  from the new bytes. The class stays unparsed, so a second try is refused too
  (`a_reparse_of_a_jar_changed_on_disk_is_refused_and_counted`).
- During resolve, `prepare_staged` turns that panic into a refused launch at `load`: "decaf: jar file changed on disk
  during resolve: ...". No host or plan comes back (`a_jar_changed_on_disk_during_resolve_refuses_the_launch`). Any
  other panic goes on unwinding. During the entrypoints, lazyjars' session poisoning covers it, unchanged.
- After the entrypoints, the reports read the jar too. `game_listeners` resolves the method of a listener a mod
  registered as an object, and the census's event facts do the same, so they can parse a dropped class again. On
  `17d0bae75` the root jar kept every class parsed, so these reads never touched the disk. Now each one goes through
  `bridge::State::read_jar`. A refused re-parse there:
  - is counted under the jar key (`decaf: jar file changed on disk after resolve; bridge session poisoned`), once
    however many reads were refused;
  - poisons the session;
  - shows those facts as `{"refused": why}`;
  - makes the verdict `refused`, while the process still exits 0 with its whole report
    (`tests/lazy_parse_report.rs`: `run` and `--facts-json`, with and without an earlier refusal during the
    entrypoints).

  `--facts-json`'s bootstrap read, before the JVM exists, refuses the launch at `load`, as resolve does. An embedder
  reads through `embed::read_jar`: the refusal is counted in its host and comes back as `Err`, and the mod refuses
  the jar with it (`engine_hotspot::loaded`).
- A refused re-parse counts no re-parse and no revival. Both counters move only after a parse succeeded, inside the
  one-time initialisation, so racing readers count one.
- Equivalence: `lazy_parse_equivalence` reads a jar both ways and compares each class:
  - the summary must equal the summary of the eager parse;
  - the header must be the same;
  - every annotation descriptor, `@Mixin` included, must get the same answer;
  - reading the summary must not parse the class;
  - the re-parse must have the same `Debug` text as the eager class, which prints every parsed value and the bytes.

  It passed over every jar the sandbox fetches plus the 40-jar Fabric corpus: 76 jars, 38,327 classes, 36,748 of them
  dropped and parsed again (`tests/lazy_parse.rs`). It also passed over crafted jars covering stored entries, tiny
  entries, interfaces, visible and invisible annotations and both kinds of `@Mixin`. On a truncated class, both reads
  give the same error.
- Test expectations: none changed. Existing fixtures that built a `BTreeMap<String, ClassFile>` now convert it
  (`JarClasses::from`). `JarClasses`' `Debug` prints the parsed map exactly as the old map did, so `lazy_jar_tests`'
  whole-jar comparisons still compare the same text. `ClassFile::revive` is replaced by `reparse`.

**Before and after.** Same method as lazyjars: agentbox standard-4, `lowmem`, no archive, before = `origin/hotspot`
`17d0bae75` built in the same sandbox, interleaved, median of 3. The 32 and 84 packs are the sets real Fabric accepts.
"After resolve" is `DECAF_RESOLVE_ONLY` after the trim. Launch columns are with a cold cache.

| N | RSS after resolve MiB | resolve peak (HWM) MiB | malloc after resolve MiB | resolve ms | RSS after entrypoints MiB | peak RSS MiB | total ms |
|---:|---|---|---|---|---|---|---|
| 10 | 45.6 → **37.9** | 53.3 → **40.4** | 17.9 → **14.3** | 197 → **191** | 150.9 → **143.0** | 151.2 → **143.3** | 1,167 → **1,127** |
| 32 | 65.2 → **48.1** | 89.2 → **51.9** | 21.9 → **18.1** | 538 → **472** | 189.2 → **172.7** | 189.7 → **173.0** | 2,074 → **2,057** |
| 84 | 79.4 → **55.2** | 109.6 → **59.6** | 25.0 → **21.0** | 998 → **841** | 209.0 → **186.0** | 209.9 → **186.7** | 2,803 → **2,663** |
| 200 | 234.2 → **122.5** | 407.5 → **152.8** | 58.6 → **52.3** | 3,132 → **2,809** | 447.8 → **338.6** | 452.6 → **348.3** | 8,127 → **7,754** |

**Warm cache.** RSS after entrypoints, before → after:

| N | Before MiB | After MiB |
|---:|---:|---:|
| 10 | 151.1 | 143.2 |
| 32 | 189.0 | 172.0 |
| 84 | 209.2 | 185.9 |
| 200 | 448.9 | 331.5 |

**Per mod**, RSS after entrypoints, before → after:

| Range | Cold MiB/mod | Warm MiB/mod |
|---|---|---|
| 32→84 | 0.381 → **0.256** | 0.388 → **0.268** |
| 10→200 | 1.56 → **1.03** | 1.57 → **0.99** |

**Time.** It is now a small win, not a cost. At 84 the launch is 5% faster and the ranges don't overlap: cold
2,764–2,840 → 2,644–2,756 ms, warm 2,806–2,843 → 2,688–2,696 ms. At 200 it is 4–5% faster. Most of that is resolve,
which no longer allocates, frees and re-touches the full parse of every class.

**Other counts.**

- Refusals were 0 in every run.
- Revivals were 1/13/13/130, the same as before.
- A full launch parses 15/61/86/415 classes again; the resolve-only runs, 14/48/73/285.

**Identity.**

- Resolve decisions (`DECAF_RESOLVE_DECISIONS`) were byte-identical before and after at 10/32/84/200 in all three
  repetitions.
- Every count of every launch was identical, except one `classes_loaded` (the JVM's own count) at 84 warm: 5,766 once
  against 5,767. That is the same ±1 jitter lazyjars saw within one side.
- H8's board, before and after in one sandbox: `70 / 70 jars, 0 differences`.

**Fragmentation: what was measured, what was tried.**

`DECAF_RESOLVE_SMAPS=1` adds a `memory` breakdown to the resolve-only report (`scale::memory_breakdown`): smaps RSS by
mapping kind, the largest anonymous mappings, and `mallinfo2`. Lazyjars left RSS − malloc after resolve at about
**175 MiB at 200 mods**. lazyparse brings it to **70 MiB** (122.5 − 52.3). At 84 mods it is about 33 MiB, and at 10
mods about 22 MiB, of which 18 MiB is the executable and libraries.

So the parse churn was most of it, and the lazy parse is the fix: the transient ASTs are gone before anything
long-lived settles between them.

**smaps at 200 mods, after lazyparse.**

- RSS by kind: 107 MiB anonymous, 16 MiB executable, 2 MiB libraries.
- `mallinfo2`:
  - 134 MB of arena;
  - 46 MB in use;
  - **88 MB free but held by the arenas**;
  - 9 MB mmapped.
- The largest anonymous mappings: one 47 MiB arena (the resolve thread) and four 11–13 MiB arenas (the
  `decaf-parse` workers).

What pins those free pages is the long-lived per-class objects allocated on the parse workers, interleaved with the
parse's garbage: the slots, summaries, interned names and `JarBytes`.

Tried, on 200 mods, 2 reps each, with the RSS − malloc gap:

| Variant | Gap MiB | Resolve peak MiB | Resolve ms |
|---|---:|---:|---:|
| as committed | 70.5 | 153 | 2,760–2,830 |
| thread-local, unshared interning on the parse workers | 70.4 | 170 | 2,440 |
| one parse thread | 69–70 | 152–170 | 4,300–4,550 |
| `MALLOC_ARENA_MAX=2` | **85** | 169 | 2,930–3,010 |

- **Thread-local, unshared interning was rejected.** It was 12% faster at 200 mods. But it raised the resolve peak by
  17 MiB (duplicate text until resolve re-interns) and did not move the gap at all.
- **One parse thread** shows the worker count is not the cause.
- **Fewer arenas** make it worse: the resolve thread then shares an arena with the parse garbage.
- **A per-thread bump or scratch arena** for the parse would need every parsed value in a custom allocator, or a
  rewrite of `ClassFile` to borrow from a scratch buffer. That is a big change to the interpreter's core type, for at
  most part of 70 MiB at 200 mods only (at 84 the gap is 33 MiB and mostly expected). Not done.
- **Rehoming** (re-allocating the kept per-class objects on the resolve thread after the parse, so the worker arenas
  hold only garbage and `malloc_trim` can return them) was analysed and not done. It is the cheapest next step if 200
  mods matters, and it can be measured with `DECAF_RESOLVE_SMAPS`.
- jemalloc stays rejected (see the optimisation plan).

**What remains.**

- At 84 mods, everything after resolve (entrypoints, the JVM) is now most of the 186 MiB. Resolve leaves 55 MiB, and
  only 21 MiB of it is malloc.
- The plan's 0.06–0.08 MiB/mod for Wave 1 is still not reached: 32→84 is now 0.26. About 0.14 of that is what resolve
  leaves (RSS after resolve 48.1 → 55.2 MiB; malloc 18.1 → 21.0, the rest arena slack). About 0.12 comes after resolve:
  entrypoints and the JVM.

## Against vanilla Fabric

*Measured 2026-12-07 on cytonic (Ryzen 7 3700X, 16 threads, 32 GB), `hotspot` at `bc32fd243`. This is the one place in this
page where the numbers are not from agentbox, so do not compare them with the tables above: the same Decaf launch is about
2× faster and 2× smaller here (200 mods: 11.9 s and 707 MiB, against 22 s and 1.1 GiB in a standard-4 sandbox).*

**Question.** How does Decaf compare with the real thing, meaning the real Minecraft 26.3 dedicated server under the real
Fabric Loader, loading the same mod jars?

*Update 2026-12-09: the real 200-mod pack is now measured on real Fabric too; see [Against vanilla Fabric: the real pack](#against-vanilla-fabric-the-real-pack). The 116 refusals above were the replicas' doing.*

### What each side does (read this before any number)

Decaf-on-HotSpot never boots Minecraft. Sunrise, a Rust reimplementation, runs the game, and Decaf only runs the mods
(shims plus H4's models). So the two sides do different work, and nothing below is a like-for-like comparison of a whole
process:

| | Real Fabric (vanilla) | Decaf-on-HotSpot |
|---|---|---|
| Boots Minecraft 26.3 (bootstrap, registries, world, ticking) | **yes**, the whole game, in the same JVM | **no**; Sunrise does it, and its cost is **out of scope** here |
| Loads and links the mod jars, runs their `main`/`server` entrypoints | yes | yes |
| Applies each mod's Mixins to real game classes | yes, with real Mixin and real classes | no: Mixins that target game classes are left to H5a/Sunrise (`mixin.md`); "Mixin wove no class" |
| What a mod's calls into Minecraft answer | the real game | H4's models, or **COUNTED** as unknown |
| A mod entrypoint throws | the server stops | recorded as a failed entrypoint, the launch continues (`ran-partial`) |
| Two mods registering the same id | the server stops | tolerated |
| Fabric API | the real jar (0.165.2+26.3, 41 nested modules) | modelled, not loaded |

So there are two measurements, and they answer different questions:

1. **Mod-loading cost ("init").** Time and RSS from process start until every mod's `main` and `server` entrypoints have run.
   On real Fabric this is the point just before the server loads its world, so it **includes Minecraft's own bootstrap**; Decaf's
   figure has none of that. To make the two comparable I also give real Fabric's *increment* over a 0-mod floor (Fabric API
   and the probe only): that is the cost the mods add, on the real game.
2. **Whole process at `Done` with a loaded world.** What a player would compare against: real Fabric's RSS and time when the
   server prints `Done (…)!` with an existing world loaded. Decaf has no equivalent (Sunrise runs the game), so it has no row here.

### How it was measured

- **Same machine, interleaved.** Every repetition runs all real-Fabric cells and then all Decaf cells, so box load hits both.
  Loadavg while it ran was 5–13 (1-minute, 16 threads; other sessions share cytonic). A time difference under ~10% is not a result.
- **JDK 25** (`jdk-25`, 25.0.4.1) for both. Decaf's `LD_LIBRARY_PATH` points at its `lib/server`. Everything game-side ran under `unshare -rn`
  (no network; no Mojang service was contacted). The Decaf binary is the agentbox build of `bc32fd243` (release), pulled back; shims, facts and
  libs are H3's pinned inputs (`decaf-hotspot-shims/70d9b323f/fabric.tgz`, SHA-256 `75bd8648…7be1e`) as in the harness.
- **Median of 3**, plus one unrecorded priming launch of every cell (it warms the file cache, and on real Fabric pays for
  unpacking the bundler's libraries into the server directory, which a player's server pays once). Cells show median (min–max). Decaf cells run
  cold (rewrite cache emptied) and then warm.
- **Same packs as the harness.** The 23-jar base set and its replicas are generated with the harness's own `make_replicas`
  (`Relocate.java`), same order; the 10-, 23-, 50- and 200-mod prefixes are the harness's packs. Jars come from
  `mixin-routing-corpus/fabric` (40 Fabric jars).
- **Probe.** Fabric logs nothing at the end of mod initialisation, so a tiny extra mod (`LastInit.java`, in
  `crates/decaf-hotspot/tools/scale/vanilla/`) declares a dependency on every other mod of the pack. Fabric therefore orders
  it last: its `server` entrypoint runs after all `main` entrypoints and after every other mod's `server` entrypoint. It prints
  wall clock, JVM uptime and `/proc/self/status` `VmRSS`/`VmHWM`. Time is the driver's `spawn → probe's epoch-ms`; RSS is read inside the JVM at that
  moment. For Decaf, time is its report's `timing.total_ms` (resolve + JVM + loader + entrypoints, no process-exec) and RSS is `rss_kib.after_entry`.
- **`Done` row.** Time is spawn → the `Done (…)!` log line seen by the driver; RSS is `/proc/<pid>/status` read the moment that line appears.
  The world is one world generated once (no mods), copied fresh into every launch, so each launch loads an existing world; the
  server's own `Done` time is 0.3–0.4 s in every cell. `online-mode=false`, `level-seed=1234`, `enable-status=false`, `enable-query=false`, no players, defaults otherwise (view distance 10).
- **Heap flags, both reported.**
  - `lowmem`: exactly Decaf's profile (`scripts/runtime/lowmem.opts`): `-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m
    -Xmn8m -XX:MinHeapFreeRatio=10 -XX:MaxHeapFreeRatio=30 -XX:-ShrinkHeapInSteps -Xss512k -XX:ReservedCodeCacheSize=48m -XX:TieredStopAtLevel=1`.
    Real Minecraft with up to 84 mods fits in a 512 MiB heap; no launch ran out of memory.
  - `default`: **no JVM flags at all**, which is what `java -jar server.jar` does: G1, heap sized to a quarter of RAM (8 GiB here),
    all compilers. That is the vanilla default; I did not tune anything on top of it.

### Versions (pinned, all from `maven.fabricmc.net` except the server jar)

| File | SHA-256 |
|---|---|
| `server-26.3.jar` (Mojang bundler, 62,294,556 bytes; the copy in `~/.cache`, identical to `~/Downloads/mc-server-26.3/server.jar`) | `d052f14d7a173734fba553711e5b570162e2f2a313267ee31a21b975a679be64` |
| `fabric-loader-0.20.1.jar` | `d0c5a082e07410aaff9de7ab196aa6b4236002870f9ba3ad5c1260fcce5110ad` |
| `fabric-api-0.165.2+26.3.jar` | `2612a078a5daa06d9a14cabad40fe66de36b8cb22ee8cdf346d5d9894478c392` |
| `sponge-mixin-0.17.5+mixin.0.8.7.jar` | `03f0065023bfc3045d71bfb99872451d9ad5a0800a5a0dac34ab8c7d5c134f5d` |
| `mixinextras-fabric-0.5.5.jar` | `5da883dc4bfb16e4ceca3f16d8c4ad937bdfb1ce337ed5ba15472d4d81dd6242` |
| `asm-9.10.1.jar` | `ed825d10ab1399c8c0cb669e688cf0c8c82629b4c8399b58352b68e92ca10fcb` |
| `asm-analysis-9.10.1.jar` | `dede75a21306b65974ecd8f87114ff6970f09fb794157a4ca09ab25c888c2bfc` |
| `asm-commons-9.10.1.jar` | `6d0abefb7cbf972ea16edb37ec14835372505063a45f976ab7ea889ed9497895` |
| `asm-tree-9.10.1.jar` | `3dfb0d5b6a106cd40b5b250e39935fbf2f927f4477546a5369a3ac609cf0506b` |
| `asm-util-9.10.1.jar` | `1bb99d091fba2597dc6d51193e9bbcf0d8447e7ed96bd8f0198b18152f09655c` |

Loader 0.20.1 is the newest on the Fabric maven and satisfies every pack mod (the strictest asks `>=0.19.5`); the
library list is the loader jar's own `fabric-installer.json`, each file checked against its SHA-1. The Fabric installer was not used (it
downloads from Fabric's meta server and from Mojang): the loader's `FabricServerLauncher` starts the bundler directly, reading a
`fabric-server-launcher.properties` with `serverJar=`. Fabric API 0.165.2+26.3 satisfies every pack mod (`jei >=0.156.3`, `konkrete >=0.160.7`) and
is the version Decaf's shims pin.

### Which jars real Fabric refuses, and why

All 23 base jars boot together on real Fabric, with no entrypoint errors. The packs of 10 and 23 are accepted whole. **The 50- and 200-mod packs are
not**: they are the base set plus *relocated replicas*, and a replica is the same mod under a new mod id and package, so it registers the same
packet types, config files, resource listeners and registry keys as its original. The real game refuses the second registration and the
**whole server stops**. Decaf tolerates this, which is why its 50- and 200-mod packs boot. I settle each pack by launching it, dropping the mod
the error names, and repeating until it boots (`vanilla_bench.py`'s `settle`; refusals carry over to the larger pack):

| Requested | Accepted by real Fabric | Refused | Fabric's mod count at boot |
|---:|---:|---:|---:|
| 10 | 10 | 0 | 54 |
| 23 | 23 | 0 | 73 |
| 50 | **32** | 18 | 82 |
| 200 | **84** | 116 | 134 |

No original (non-replica) jar is refused. Every refused jar is a replica; the errors, by kind: duplicate network packet type (appleskin, BedrockSkins, CustomPlayerModels,
Jade, PatPat, clientsort, shogi, takeitout), duplicate config (`e4mc:e4mc` in Kaleido; JEI's server config schema), duplicate resource listener
(`poses:poses`), duplicate registry key (`swinginglanterns:lantern`), and a Mixin `@ModifyConstant` injection check that fails on `ItemEntity`, most likely because
the first copy of architectury's mixin has already replaced the constant. Two honest limits on that list: Fabric reports only the first error, so the
procedure sometimes drops a neighbour of the real culprit (the recorded reason can belong to a different jar than the one named), so the accepted set is
**verified to boot but not guaranteed maximal**; and the survivors are the replicas of mods that register nothing global (NoChatRestrictions,
StringDupersReturn, baguettelib, konkrete, locator-heads, mcwifipnp, modernregsyncfix, naturally_trimmed), so the accepted packs are the *quiet* part of
each pack. Both go in the cheap direction for real Fabric. The full per-jar list is in `result-2026-12-07.json`. Because of all this, **the
only like-for-like packs are 10, 23, 32 and 84 mods**; Decaf is therefore measured on exactly those accepted jars too, and its full 50 and 200 are shown for reference.

### Mod-loading cost

Real Fabric `lowmem` against Decaf (`lowmem`), same jars. "Δ" is real Fabric minus its 0-mod floor (7,749 ms and 265.5 MiB).
Decaf's time is cold rewrite cache; its RSS is after entrypoints (peak is in the table below).

| Mods | Fabric init ms | Fabric Δ ms | Fabric init RSS MiB | Fabric Δ RSS MiB | Decaf total ms | Decaf RSS MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 0 (floor) | 7,749 | – | 265.5 | – | – | – |
| 10 | 8,103 | +354 | 278.2 | +12.7 | 1,552 | 315.6 |
| 23 | 8,714 | +965 | 296.7 | +31.2 | 2,637 | 365.4 |
| 32 | 8,636 | +887 | 305.9 | +40.4 | 2,756 | 283.7 |
| 84 | 8,978 | +1,229 | 310.4 | +44.9 | 3,707 | 312.8 |

Marginal cost per mod, 32 → 84: real Fabric (`lowmem`) **+6.6 ms and 0.09 MiB**; Decaf **+18 ms and 0.55 MiB** (cold).
With the default JVM flags real Fabric is 6,648 ms / 638.6 MiB at 0 mods and 7,921 ms / 680.5 MiB at 84 (Δ +1,273 ms, +41.9 MiB).

What Decaf did on these jars (`failed`/`counted` are the report's own counts; real Fabric had zero failed entrypoints on the same jars):

| Mods | Entrypoints run | Failed | Counted host calls | Registrations |
|---:|---:|---:|---:|---:|
| 10 | 12 | 4 | 22 | 1 |
| 23 | 30 | 11 | 43 | 18 |
| 32 | 41 | 11 | 43 | 18 |
| 84 | 105 | 11 | 50 | 18 |
| 200 (full pack) | 244 | 89 | 308 | 131 |

### Whole process at `Done`, with a loaded world

Real Fabric only (Decaf has no game, so this is the number a player would set Sunrise + Decaf against, and Sunrise's cost is not measured here).

| Mods | `lowmem` ms | `lowmem` RSS MiB | default flags ms | default flags RSS MiB |
|---:|---:|---:|---:|---:|
| 0 (floor) | 10,061 | 339.3 | 8,843 | 783.3 |
| 10 | 10,215 | 361.2 | 8,728 | 758.5 |
| 23 | 10,951 | 382.7 | 9,376 | 787.0 |
| 32 | 10,897 | 368.0 | 9,113 | 757.0 |
| 84 | 11,382 | 396.4 | 9,894 | 805.7 |

The full tables with min–max, generated by `vanilla_table.py` from `result-2026-12-07.json`:

#### Real Fabric, `lowmem` JVM flags

| Pack (requested → loaded) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|
| 0 (Fabric API + probe only) | 43 | 7749 (7675–7781) | 265.5 (264.9–266.2) | 10061 (10041–10176) | 339.3 (335.3–340.4) | 339.3 (335.3–340.4) | 0.38 |
| 10 | 54 | 8103 (7952–8439) | 278.2 (277.2–278.5) | 10215 (10143–11005) | 361.2 (348.7–362.2) | 361.2 (348.7–362.2) | 0.27 |
| 23 | 73 | 8714 (8501–8941) | 296.7 (296.7–306.7) | 10951 (10672–11648) | 382.7 (363.4–382.8) | 382.7 (363.4–382.8) | 0.37 |
| 32 (50 minus refused) | 82 | 8636 (8482–9373) | 305.9 (299.5–307.2) | 10897 (10889–11634) | 368.0 (364.2–383.4) | 368.0 (364.2–383.4) | 0.36 |
| 84 (200 minus refused) | 134 | 8978 (8848–9187) | 310.4 (309.7–313.4) | 11382 (11335–11482) | 396.4 (385.4–397.7) | 396.4 (385.4–397.7) | 0.34 |

#### Real Fabric, `default` JVM flags

| Pack (requested → loaded) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|
| 0 (Fabric API + probe only) | 43 | 6648 (6431–9335) | 638.6 (628.0–651.5) | 8843 (8283–11385) | 783.3 (749.6–1013.3) | 783.3 (749.6–1013.3) | 0.42 |
| 10 | 54 | 6837 (6828–7069) | 631.9 (611.2–638.8) | 8728 (8661–9038) | 758.5 (732.1–810.1) | 758.5 (732.1–810.1) | 0.26 |
| 23 | 73 | 7241 (7151–8256) | 651.6 (625.3–663.4) | 9376 (9172–10812) | 787.0 (775.8–875.3) | 787.0 (775.9–875.3) | 0.45 |
| 32 (50 minus refused) | 82 | 7204 (7174–7492) | 653.0 (644.5–670.2) | 9113 (9045–9646) | 757.0 (747.6–799.2) | 757.0 (747.6–799.2) | 0.33 |
| 84 (200 minus refused) | 134 | 7921 (7586–8779) | 680.5 (675.1–701.1) | 9894 (9449–10889) | 805.7 (780.6–846.3) | 805.8 (780.6–846.3) | 0.29 |

#### Decaf-on-HotSpot, `lowmem`, same machine

| Pack | Cache | Total ms | Resolve ms | Entrypoints ms | RSS after entrypoints MiB | Peak RSS MiB |
|---|---|---:|---:|---:|---:|---:|
| 10 | cold | 1552 (1515–1677) | 281 (238–289) | 1160 (1144–1235) | 315.6 (232.2–317.1) | 315.6 (301.9–317.1) |
| 10 | warm | 1636 (1578–1660) | 273 (272–300) | 1207 (1169–1224) | 316.3 (230.6–316.7) | 316.3 (300.2–316.7) |
| 23 | cold | 2637 (2581–2647) | 614 (603–629) | 1887 (1851–1892) | 365.4 (276.9–365.7) | 365.4 (341.4–365.7) |
| 23 | warm | 2598 (2559–2605) | 618 (612–626) | 1844 (1818–1849) | 277.7 (277.2–277.9) | 341.8 (341.3–341.9) |
| 32 (accepted by Fabric) | cold | 2756 (2727–2858) | 737 (720–771) | 1892 (1884–1963) | 283.7 (283.4–284.1) | 344.6 (334.8–345.2) |
| 32 (accepted by Fabric) | warm | 2773 (2766–2883) | 720 (708–746) | 1931 (1921–1997) | 285.8 (284.1–292.9) | 346.3 (344.5–365.9) |
| 84 (accepted by Fabric) | cold | 3707 (3690–3774) | 1309 (1292–1325) | 2272 (2250–2316) | 312.8 (311.9–316.8) | 367.3 (366.8–382.7) |
| 84 (accepted by Fabric) | warm | 3857 (3711–3904) | 1381 (1344–1443) | 2274 (2234–2389) | 313.0 (312.6–314.6) | 378.7 (367.2–380.8) |
| 50 (full, Fabric refuses) | cold | 4109 (4030–4145) | 1283 (1258–1343) | 2637 (2626–2731) | 357.1 (354.2–358.0) | 398.1 (397.4–420.1) |
| 50 (full, Fabric refuses) | warm | 4194 (4119–4288) | 1315 (1272–1361) | 2741 (2713–2787) | 356.0 (354.6–358.4) | 398.3 (395.5–421.1) |
| 200 (full, Fabric refuses) | cold | 11874 (11729–12481) | 4832 (4830–5232) | 6901 (6739–7096) | 707.3 (702.0–707.7) | 707.3 (702.0–707.7) |
| 200 (full, Fabric refuses) | warm | 11856 (11850–12421) | 4887 (4793–5270) | 6914 (6821–6998) | 701.4 (701.1–707.5) | 701.4 (701.1–707.5) |

load averages (1/5/15 min) sampled after each repetition: [[9.0, 8.7, 8.1], [10.6, 9.8, 8.6], [6.6, 8.7, 8.4], [7.0, 8.1, 8.2]]


### How do we compare?

**Not favourably on the mod layer, and we have not yet shown a win on the whole.** On the 84 jars real Fabric accepts, Decaf's mod layer takes 3.7 s
and 313 MiB of RSS to run 105 entrypoints, while real Fabric adds 1.2 s and 45 MiB on top of a running game (its marginal cost per mod is about 3× lower in time and
6× lower in memory), and it runs every entrypoint against the real game, where Decaf fails 11 of 105 and counts 50 calls it cannot answer. What Decaf has is
that it does not carry Minecraft: real Fabric's whole process at `Done` is 396 MiB (`lowmem`) or 806 MiB (default flags) with those 84 mods, and Decaf's mod layer is 313 MiB
**before** Sunrise has run a tick. Those two numbers are almost the same size, so the mod layer alone uses about as much memory as a complete
real server with the same mods under `lowmem`, and any win has to come from Sunrise being much smaller than 85 MiB, which this measurement does not say. In time, Decaf reaches "mods initialised" in 3.7 s
against vanilla's 9.0 s, but 7.7 s of vanilla's is Minecraft's own startup (the 0-mod floor), which Sunrise has to do too in its own way. At 200 mods the comparison does not exist: real Fabric
refuses 116 of the 200 jars because the harness's replicas are not distinct mods to the real game, so Decaf's 200-mod numbers (11.9 s, 707 MiB) are for a pack that cannot run on
real Minecraft; the honest 200-mod claim is the 84-mod one above. The scale story (about 2.5 MiB per mod in the agentbox runs, 0.55 MiB per mod here for the accepted quiet mods) is the open problem:
to beat real Fabric on memory the per-mod cost has to fall by about 6×, and the fixed cost of resolve and the bridge's tables (about 265 MiB) has to shrink, since real Fabric's own mods cost less than that in total.

### Things that surprised

- Real Minecraft 26.3 with 84 mods runs in a 512 MiB heap (Decaf's `lowmem`) and ends at **396 MiB RSS**, against 806 MiB with no flags: the profile halves vanilla's memory
  for about +1.1 to +1.5 s of startup (C1 only, serial GC). The 0-mod floor is 265 MiB at init.
- Real Fabric's marginal cost per mod is tiny (0.09 MiB and 6.6 ms for the accepted, quiet mods). Most of its init is the fixed floor: 7.7 s and 265 MiB with no mods at all but Fabric API.
- Replicas are not mods to the real game: the harness's 50- and 200-mod packs cannot run on real Fabric at all. Whatever H9 reports for those packs is a cost model of Decaf, not a pack a
  player could install.
- Decaf at 23 mods warm showed 277.7 MiB after entrypoints against 365.4 cold (peak 341.8 either way); RSS after entrypoints is not steady on this machine, so peak RSS is the safer column.
- The rewrite cache did not help here: cold and warm Decaf launches took the same time at every pack size (no archive); I did not investigate why.

#### On `06595eef6` (realpack-r5)

*Branch `hotspot-realpack-r5`: `hotspot` at `06595eef6` plus the Fabric Loader API models and `System.getLogger`, below.
Same agentbox host class, same pinned jars and shims, 2026-12-10, untimed. "Base" is `06595eef6` alone, measured the
same day: its verdicts and greedy sets are byte-identical to realpack-r4's files. Raw results, from this run:
`verdicts-r5.json`, `greedy-r5.json`, `vanilla/verdicts-settled-r5.json`, `vanilla/greedy-settled-r5.json`,
`vanilla/report-settled-r5.json`.*

**What changed** ([fabric.md](fabric.md), [sandbox.md](sandbox.md), "Logging"):
- `getCustomValue` and `getCustomElement` of a key the mod's `custom` lacks answer `null`, as 0.20.1 does
  (`getCustomValues().get(key)`). `getCustomValues()` is one map per metadata, and `size`, `isEmpty`, `get` and
  `containsKey` answer exactly. The builtins answer `BuiltinModMetadata`'s constants. A key that is present stays
  counted: Decaf does not build `CustomValueImpl`. No mod in the pack declares a key that ferrite-core, vmp-fabric or kiwi
  reads (`ferritecore:disabled_options`, `vmp:incompatibleConfig`, `kiwi`), so every one of those reads is exact.
- A provider whose origin Decaf cannot place keeps exact metadata (its `getOrigin` counted), and the loader's nested
  `mixinextras` is exact. So the loop over every mod's metadata that ferrite-core and vmp-fabric run answers for every
  mod.
- The legacy `net.fabricmc.loader.FabricLoader.INSTANCE` is the loader `getInstance()` returns. `FabricLoaderImpl.INSTANCE`
  stays counted: that class is final, and the loader crosses as a carrier, which can never be an instance of it.
- `getEntrypointContainers` is answered in the JVM: a new list of new containers on every call, whose `getEntrypoint()`
  builds the instance as `DefaultLanguageAdapter.create` does, one per entry and requested type.
- `System.getLogger(String)` passes: on the 26.3 server it is the JDK's default `java.util.logging` logger (no
  `System.LoggerFinder` provider is on the game's class path), whose output reaches Decaf's contained root handler.

| Settled 198 | `fb1acc3ca` | realpack-r4 (= `06595eef6`) | realpack-r5 |
|---|---:|---:|---:|
| clean | 24 | 24 | 25 |
| hollow | 20 | 21 | 21 |
| partial | 95 | 96 | **99** |
| refused | 22 | 20 | **16** |
| no entrypoint | 34 | 34 | 34 |
| client-only | 3 | 3 | 3 |
| **largest greedy-bootable subset** | 177 | 179 | **172** |

**Four refused mods now run.** respackopts is clean; libjf, supermartijn642s-core-lib and rechiseled read partial. Each
stops further on, in its entrypoint:
- libjf on an entrypoint key no mod declares to its type;
- supermartijn642s-core-lib on a counted `TagEntry.CODEC`;
- rechiseled on `BaseItem` overriding `Item#getDescriptionId`, which the class definition rejects as final.

Three more get past the call they stopped on:
- ferrite-core gets past Mixin selection; it declares no entrypoint, so its verdict reads the same.
- vmp-fabric now stops on a counted `Files#newOutputStream`, the fileio cluster.
- do-a-barrel-roll now stops on `Field#setAccessible` into Mixin's internals (MixinSquared), refused by design, as c2me
  is.

Verdicts on the 200-pack move the same way (`verdicts-r5.json`): clean 25, partial 101, refused 31 (raw verdicts).

**The greedy subset shrinks: 179 → 172 on the settled 198, 181 → 174 on the 200-pack.** It gains ferrite-core, libjf
and respackopts and loses ten: controlify, debugify, distanthorizons, fusion-connected-textures, ksyxis, lithium,
modernfix-mvus, neruina, notenoughcrashes and spark. Each of the ten now stops at Mixin selection on a counted
`Files#newInputStream`. The cause is ferrite-core, which greedy adds third. Before, its config plugin stopped at
`getCustomValue`. Now it goes on to write its config with `Files#write(Path, Iterable, OpenOption...)`, which is counted.
That counted write ends the launch's file epoch, so the read of each later plugin's config file is counted too, and the
plugin refuses. Measured directly on this branch:
- fabric-api + lithium boots;
- fabric-api + ferrite-core boots;
- fabric-api + ferrite-core + lithium is refused on lithium's `Files#newInputStream`.

This is the config-plugin file I/O cluster (fileio); no change on this branch is wrong. Once ferrite-core's write is
answered, greedy should keep the 179 plus ferrite-core, libjf and respackopts. That has not been measured.

**The one launch of all 198 is unchanged** (`booted: false`): selection stops at kiwi's plugin on a counted
`File#listFiles(FileFilter)`, worldweaver's Mixin still fails, 56 counted host calls, 229 entrypoints declared and none
ran. kiwi's `getCustomValue("kiwi")` loop, which fileio-r11 reaches next, now answers exactly (`null` for every mod).

**The parity board** is identical before and after: MATCH 11, HOTSPOT_UNVERIFIED 8, HOTSPOT_WORSE 5, NOT_REACHED 8,
DIVERGENT 37, INTERPRETER_CENSUS_BUG 1, UNSTABLE 0.

**The mods that cannot be in a pack that boots**, by cluster:

| Cluster | Mods | Whose |
|---|---|---|
| JDK file I/O in a config plugin, and the file epoch a counted write ends: `File#listFiles`, `Files#newInputStream`, `Files#newOutputStream`, ferrite-core's `Files#write` | kiwi, packet-fixer, zfastnoise, vmp-fabric, snow-real-magic (needs kiwi); behind ferrite-core in greedy order: lithium, spark, modernfix-mvus, notenoughcrashes, controlify, debugify, distanthorizons, fusion-connected-textures, ksyxis, neruina, supermartijn642s-core-lib, rechiseled (needs supermartijn642s-core-lib) | fileio (`hotspot-fileio-r11` in review) |
| `IntProviders#codec` in worldweaver's `CherryFoliagePlacerMixin` | bclib, betterend, betternether, worldweaver | gamemodels |
| Reflection or module access into a library: `Field#setAccessible`, `MethodHandles#privateLookupIn`, `Module#addReads` | c2me, do-a-barrel-roll, axiom, subtle-effects, servercore | refused by design: no exact answer |

#### On `06595eef6` (realpack-r5b)

*Branch `hotspot-realpack-r5`, code commit `8860f8649`: realpack-r5 plus the fixes from its review, below. Same
agentbox host class, same pinned jars and shims, 2026-12-10, untimed. `hotspot` has not moved (`06595eef6`), so the
r5 files above are the "before". Raw results: `verdicts-r5b.json`, `greedy-r5b.json`,
`vanilla/verdicts-settled-r5b.json`, `vanilla/greedy-settled-r5b.json`, `vanilla/report-settled-r5b.json`.*

**What changed** ([fabric.md](fabric.md), "`getEntrypointContainers`"; [sandbox.md](sandbox.md), "Logging"):
- `getEntrypoint()` builds every instance with `getDeclaredConstructor().newInstance()` from another package and loader,
  a lifecycle stage type's included, so 0.20.1's access checks apply. Every failure refuses (a class or constructor that
  is not public, a constructor that throws, a null type).
- The rows `Entrypoints` reads carry the adapter the declaration names. `"kotlin"` and every other non-default
  adapter refuse.
- Both queries return `Collections.emptyList()` for a key no mod declares, a null key included. `getEntrypoints` now
  goes through the same `getOrCreate` steps for any requested type. Before, it refused every type but the stage
  interface.
- A container is a bare object of the production `EntrypointContainerImpl` shim, not a JDK proxy, and the mod
  loader rewrites calls to its three methods.
- The custom-values map answers `get`/`containsKey` only for a `String` or `null` key, and a built-in's map is the
  JDK's `Collections.emptyMap()`.
- The root JUL handler's `ErrorManager` reports to the contained stderr. The loader instance is pinned for the session.

| | realpack-r5 | realpack-r5b |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused | 25 / 21 / 99 / 16 | 25 / 21 / 99 / 16 |
| settled 198: largest greedy-bootable subset | 172 | **172** (same set) |
| 200-pack: verdicts clean / hollow / partial / refused / no-entrypoint | 25 / 21 / 101 / 31 / 22 | 25 / 21 / 101 / 31 / 22 |
| 200-pack: entrypoints / failed / counted (sum over per-mod runs) | 225 / 122 / 787 | 225 / **116** / 787 |
| 200-pack: greedy subset | 174 | **174** (same set) |
| one launch of the 174 kept: entrypoints / failed / counted / bridge refusals | 182 / 114 / 625 / 41 | 182 / **108** / 625 / **35** |

**No verdict moved; two mods get further.**
- cardinal-components-api goes from 7 failed entrypoints to 1. Its component plugins are found through
  `getEntrypointContainers`. The one left is `StaticItemComponentPlugin::INSTANCE`, a field value the lifecycle does
  not model; earlier failures used to hide it.
- libjf gets past `getEntrypoints(libjf:coprocess, CoProcess)`, which used to refuse its non-stage type, and now stops
  on a counted `V1ModMetadata#getProvides()`.
- rechiseled's first stop reads the same with a different detail.

The single launch of all 198 is unchanged (refused at selection, 229 entrypoints declared, 56 counted). Its
resolve-only step printed `unparsable` in this run; that was not investigated.

**The parity board** on `8860f8649` is identical to realpack-r5's: MATCH 11, HOTSPOT_UNVERIFIED 8, HOTSPOT_WORSE 5,
NOT_REACHED 8, DIVERGENT 37, INTERPRETER_CENSUS_BUG 1, UNSTABLE 0.

**Review items not done** (realpack-r5 review, non-blocking):
- NB4: a call on a `net.fabricmc.loader.FabricLoader`-typed receiver (`INVOKEVIRTUAL`, legacy
  `FabricLoader.INSTANCE.getEntrypointContainers`) is not rewritten. It reaches the host, whose `getEntrypoint()` is
  counted.
- NB6: `V1ModMetadata#getCustomValue(null)` and `containsCustomValue(null)` stay counted.
- NB7: `hostContainers` is keyed per query, not per loader object. The rewrite replaces every interface call,
  whatever the receiver, so a mod's own `FabricLoader` implementation passed to it would share the cached host lists
  with the real loader.
- NB2's clearing of per-launch state in `Entrypoints.open` has no test. `decaf-hotspot` runs one launch per process
  (`main.rs`), and no harness runs two Fabric launches in one JVM.

#### On `a5b0ca0c4` (realpack-r6)

*Branch `hotspot-realpack-r6`, code commit `cac81f67c`, rebased onto `hotspot` at `a5b0ca0c4` (fileio round 11c merged).
Same agentbox host class, same pinned jars and shims, 2026-12-10, untimed. fileio round 11 moved verdicts of its own, so
the "before" is `a5b0ca0c4` itself, measured in the same session: `verdicts-r11c.json`,
`vanilla/verdicts-settled-r11c.json`. Raw results: `verdicts-r6.json`, `greedy-r6.json`, `vanilla/verdicts-settled-r6.json`,
`vanilla/greedy-settled-r6.json`, `vanilla/report-settled-r6.json`.*

**What changed** ([fabric.md](fabric.md), "`getEntrypointContainers`" and "Adapters at setup"; [sandbox.md](sandbox.md),
"Logging"):
- A mod's JUL `Handler` or `StreamHandler` reports to a contained `ErrorManager` from the moment its JDK constructor
  returns. Members that could reach the JDK's manager inside a subclass's constructor window are refused there.
- An entrypoint adapter name no selected mod declares, including an explicit `""`, refuses at the new `setup` stage
  with 0.20.1's `Could not find adapter '<name>' (mod <id>!)`.
- `getEntrypoints`/`getEntrypointContainers` are rewritten on the deprecated `net.fabricmc.loader.FabricLoader` too.
  They answer only this launch's loader; any other receiver runs its own method, and a placeholder is refused.
- `getCustomValue(null)`/`containsCustomValue(null)` are answered, and `getProvides()` is exact: the JDK's
  `Collections.unmodifiableCollection` per metadata, `Collections.emptyList()` for a built-in.
- `DECAF_RESOLVE_ONLY` writes `--report-file`.

| | `a5b0ca0c4` | realpack-r6 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 99 / 28 / 22 | 24 / 25 / 99 / 28 / 22 |
| settled 198: largest greedy-bootable subset | 183 | **183** (same set) |
| 200-pack: verdicts clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 101 / 28 / 22 | 24 / 25 / 101 / 28 / 22 |
| 200-pack: entrypoints / failed / counted (sum over per-mod runs) | 228 / 116 / 797 | 228 / 116 / **824** |
| 200-pack: greedy subset | 185 | **185** (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | not run | 194 / 114 / 791 / 41 |

**No verdict moved; one mod gets further.** libjf gets past `V1ModMetadata#getProvides()`, which used to be counted. It
then makes 27 more counted calls and stops on a counted `ModContainer#findPath` (Decaf's file systems are not the
loader's). That accounts for the whole counted difference, in both packs. No mod in either pack declares an adapter its
set lacks, so the setup check stops nothing.

The single launch of all 198 is unchanged (refused at selection, 229 entrypoints declared, 56 counted). Its
resolve-only step now parses: on `a5b0ca0c4` it still printed `unparsable`, because the report went to stdout past an
empty `--report-file`.

**The parity board** on `cac81f67c` is identical to realpack-r5b's: MATCH 11, HOTSPOT_UNVERIFIED 8, HOTSPOT_WORSE 5,
NOT_REACHED 8, DIVERGENT 37, INTERPRETER_CENSUS_BUG 1, UNSTABLE 0.

**Not done.** Resetting `containerClass` in `Entrypoints.open` has no test, for the reason NB2's clearing has none
above. Decaf still never instantiates `languageAdapters` classes, so an adapter that would fail to load is not caught at
setup. The lifecycle (`Entrypoints.run`) still builds non-public entrypoint classes that Fabric's
`DefaultLanguageAdapter` would refuse. That ran-clean divergence predates this round.

#### On `8eadc9750` (realpack-r7)

*Branch `hotspot-realpack-r7` off `hotspot` at `8eadc9750`, code commit `9738be4bd`. Same agentbox host class, same pinned
jars and shims, 2026-12-10, untimed. The "before" is `8eadc9750` measured in the same session (`git archive`, run next to
the head), and it reproduces realpack-r6's committed results field for field (verdict, entrypoints, failed, counted, first
stop), so the r6 files stand for it. Raw results: `verdicts-r7.json`, `greedy-r7.json`, `vanilla/verdicts-settled-r7.json`,
`vanilla/greedy-settled-r7.json`, `vanilla/report-settled-r7.json`.*

**What changed** ([fabric.md](fabric.md), "Mod roots"): `getRootPaths`, `getRootPath`, `findPath` and `getPath` of an
exact root-jar mod are the real loader's objects, a read-only JDK zip file system over the jar's real path opened inside
the sandbox JVM, and the JDK's own `Files` code runs over its paths. A Jar-in-Jar mod's roots stay counted: its file
system's `toString()` would name Decaf's temporary copy, where 0.20.1 names `<gameDir>/.fabric/processedMods/...`, and
no mod-side call site exists to count it at.

| | `8eadc9750` | realpack-r7 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 99 / 28 / 22 | 24 / 25 / 99 / 28 / 22 |
| settled 198: entrypoints / failed / counted (sum over per-mod runs) | 225 / 114 / 821 | 225 / 114 / 821 |
| settled 198: largest greedy-bootable subset | 183 | 183 (same set) |
| 200-pack: verdicts clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 101 / 28 / 22 | 24 / 25 / 101 / 28 / 22 |
| 200-pack: entrypoints / failed / counted (sum over per-mod runs) | 228 / 116 / 824 | 228 / 116 / 824 |
| 200-pack: greedy subset | 185 | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 114 / 791 / 41 | 194 / 114 / 791 / 41 |
| one launch of the settled 198 | refused at selection, 229 declared, 56 counted | the same |

**Nothing moved, in either pack.** The only `findPath` stop in either pack is libjf's
(`dev.jfronny.libjf.coprocess.CoProcessManager`, and `JfWeb` behind it), and that class lives in `libjf-base`, a
Jar-in-Jar module of the libjf jar. Its roots are the ones this round leaves counted. No root-jar mod in either pack
reaches a root member before its first stop.

**The parity board** on `9738be4bd` is identical to realpack-r6's in every class and every stop (only wall time and peak
RSS differ): MATCH 11, HOTSPOT_UNVERIFIED 8, HOTSPOT_WORSE 5, NOT_REACHED 8, DIVERGENT 37, INTERPRETER_CENSUS_BUG 1,
UNSTABLE 0. On this board, Fabric API's `ModProtocolInit` stops before `findPath`, at the counted
`Identifier#CODEC` (with `BiomeModifiersImpl` at `ExtraCodecs#idResolverCodec`), in every jar that bundles Fabric API.
No board jar's report mentions `findPath`.

**Not done.**
- Nested roots, which is where the stops are. An exact answer needs the file system to print 0.20.1's path,
  `<gameDir>/.fabric/processedMods/<id>-<version>-<hash>.jar` (Decaf's extraction already uses Fabric's own
  `copyToDir`, so the file name is right). The JDK's zip file system can sit on any `FileSystemProvider`, so a small
  read-only provider whose path prints that name and reads Decaf's private copy would do it. That needs a decision first:
  `getGameDir` answers the modelled `/horizon/game` and `getModsDir` `/horizon/mods`, while a root jar's origin and root
  print its real host path (the hotspot-modmeta judgement call).
- `Path#toUri` on a root jar's path is the game's own URI but stays counted.
- The `Boundary` ownership checks for `FileSystem` and `DirectoryStream` are backstops with no test that fails on revert:
  every file system or stream a mod can hold is either one a jar root opened or a counted call's placeholder, which is
  refused before the check.
- distanthorizons' stop (its config plugin's counted `ThreadPoolExecutor#execute`) is left as it is. The call is
  class-typed (`invokevirtual ThreadPoolExecutor.execute`). The inline-executor rule
  answers only interface-typed calls on modelled pools, and running the task inline on a real `ThreadPoolExecutor` is an
  approximation of its threads, not 0.20.1's behaviour.

#### On `8eadc9750` (realpack-r8)

*Branch `hotspot-realpack-r7` (realpack-r8 folded into it), code commit `9d698b3ae`, which includes r7.
Same agentbox host class, same pinned jars and shims, 2026-12-10, untimed. The "before" is `8eadc9750` measured in the
same session, which again reproduces realpack-r6's results field for field. Raw results: `verdicts-r8.json`,
`greedy-r8.json`, `vanilla/verdicts-settled-r8.json`, `vanilla/greedy-settled-r8.json`, `vanilla/report-settled-r8.json`.*

**What changed** ([fabric.md](fabric.md), "Mod roots", "The presented install"): every exact jar mod, Jar-in-Jar modules
included, has its roots answered. Its zip file system sits on a one-file read-only `JarFiles` path that prints the jar's
place in the `/horizon` install Decaf presents (`/horizon/mods/<file>`, or
`/horizon/game/.fabric/processedMods/<Fabric's name>`), so its `toString` and `toUri` are what 0.20.1 prints there. A
root jar's origin prints the same path. `Path#toUri` on those paths is answered, while `Files.getFileStore` over them and
`Class#getProtectionDomain` are counted.

| | `8eadc9750` | realpack-r8 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 99 / 28 / 22 | 24 / 25 / 99 / 28 / 22 |
| settled 198: entrypoints / failed / counted (sum over per-mod runs) | 225 / 114 / 821 | 225 / 114 / 821 |
| settled 198: largest greedy-bootable subset | 183 | 183 (same set) |
| 200-pack: verdicts clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 101 / 28 / 22 | 24 / 25 / 101 / 28 / 22 |
| 200-pack: entrypoints / failed / counted (sum over per-mod runs) | 228 / 116 / 824 | 228 / 116 / 824 |
| 200-pack: greedy subset | 185 | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 114 / 791 / 41 | 194 / 114 / 791 / 42 |
| one launch of the settled 198 | refused at selection, 229 declared, 56 counted | the same |

**One stop moved, in both packs: libjf.** `dev.jfronny.libjf.coprocess.CoProcessManager` (and `JfWeb` behind it) lives in
`libjf-base`, a Jar-in-Jar module, and stopped at its `findPath`. It now reads its resource and stops later, at
`new ServerSocket(int)`, which Decaf counts. Its verdict and counts are unchanged, since one stop replaces another. In the
one launch of the 185 kept mods, JfWeb's `findPath` refusal becomes the `ServerSocket` one, and the counted
`ServerSocket#<init>` adds its own line, so the bridge refusals go from 41 to 42.

**The parity board** on `9d698b3ae` is identical to the same-session board on `8eadc9750` in every class and every stop:
MATCH 11, HOTSPOT_UNVERIFIED 8, HOTSPOT_WORSE 5, NOT_REACHED 8, DIVERGENT 37, INTERPRETER_CENSUS_BUG 1, UNSTABLE 0. On
`hotspot`, Fabric API's `ModProtocolInit` still stops before its `findPath`, at the counted `Identifier#CODEC`, which only
`hotspot-gamemodels-r3` clears.

**Throwaway: on `hotspot-gamemodels-r3`** (not part of this branch; nothing of it is committed). `hotspot-gamemodels-r3`'s
head `e1e82177d` branches at realpack-r5b, so merging r8 into it also brings r6 and r7. To isolate r8, the control is
that head with r7 merged (`524e642a6`), and the measurement is that head with r8 merged (`9d698b3ae`). The two trees
differ in exactly r8's files. Same session, same inputs.

| on `e1e82177d` | + r7 | + r8 |
|---|---:|---:|
| 200-pack: entrypoints / failed / counted (sum over per-mod runs) | 228 / 114 / 966 | 228 / 113 / 965 |
| settled 198: entrypoints / failed / counted | 225 / 112 / 963 | 225 / 111 / 962 |
| greedy subsets (200-pack / settled) | 185 / 183 | 185 / 183 (same sets) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 112 / 931 / 39 | 194 / 111 / 930 / 40 |
| parity board classes | MATCH 11, UNVERIFIED 9, WORSE 5, NOT_REACHED 7, DIVERGENT 37, CENSUS_BUG 1 | the same |

With `Identifier#CODEC` cleared there, Fabric API's `ModProtocolInit` reaches `findPath` on its own nested module jar.
With r8 it reads its resource and runs to completion, in the fabric-api verdict row and in every one of the 23 board
jars that bundle Fabric API. Each of those jars loses that one stop and its one counted `findPath`, and nothing else
in them changes. Their class stays DIVERGENT, because the other stops remain: Fabric API's `BiomeModifiersImpl` at
`Codec#dispatch`, and each mod's own. libjf moves exactly as on `hotspot`, and so does its extra bridge refusal in the kept launch.

**Not done.**
- `getConfigDir` answers `/horizon/config`, which 0.20.1 cannot print with the game at `/horizon/game` (it is always
  `<gameDir>/config`). Root jars follow `getModsDir` (`/horizon/mods`, which 0.20.1 prints with `fabric.modsFolder` set),
  not `<gameDir>/mods`. Unifying the three folders is a separate change across the host model and NeoForge's paths.
- The built-ins' roots (`java`, `minecraft`, `fabricloader`) stay counted: no exact answer exists without presenting a
  JVM and launcher layout.
- `JarFiles`' write refusals sit behind the counted `provider`, so no mod code can reach them, and no test fails if they
  are removed. They are a backstop.
- `getResource` URLs are the sandbox's `decaf-resource:` markers, not the game's `jar:file:` URLs. They name no host path,
  so they are out of this round's scope.

#### On `8eadc9750` (realpack-r9)

*Branch `hotspot-realpack-r7`, code commit `9a3570e7c` (r9 on top of r8). The commits after it change only tests, remove
a `Models` clause shown to have no effect (below), and reformat one line. Same agentbox host class, same pinned jars and
shims, 2026-12-10, untimed. The "before" is r8's same-day results on `8eadc9750` and on `9d698b3ae`. The base did not
move. Raw results (committed in realpack-r10): `verdicts-r9.json`, `greedy-r9.json`,
`vanilla/verdicts-settled-r9.json`, `vanilla/greedy-settled-r9.json`, `vanilla/report-settled-r9.json`. Against the r8 files
every field is equal except `first_stop` of `cardinal-components-api` and `rechiseled`, where only `Entrypoints.java` line
numbers in the stack trace differ, and the greedy `kept` sets are identical.*

**What changed** ([fabric.md](fabric.md), "Those files on the default file system", and the jar allow-list in "Mod
roots"):
- The presented install's own files (`/horizon/mods/<file>` for every launch jar, and all of `/horizon/game/.fabric`)
  are unknown to the file model, so calls on them are counted.
- `Files` and `Path` calls on jar paths run only from an exact allow-list. Times, attributes, `walkFileTree` and `find`
  over a jar path are counted.
- Jar file systems are closed at each launch's start.
- The archive URI is built without a host lookup.
- Colliding nested copies are counted.

| | `8eadc9750` | realpack-r8 | realpack-r9 |
|---|---:|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 99 / 28 / 22 | the same | the same |
| settled 198: entrypoints / failed / counted | 225 / 114 / 821 | 225 / 114 / 821 | 225 / 114 / 821 |
| settled 198: greedy subset | 183 | 183 (same set) | 183 (same set) |
| 200-pack: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 101 / 28 / 22 | the same | the same |
| 200-pack: entrypoints / failed / counted | 228 / 116 / 824 | 228 / 116 / 824 | 228 / 116 / 824 |
| 200-pack: greedy subset | 185 | 185 (same set) | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 114 / 791 / 41 | 194 / 114 / 791 / 42 | 194 / 114 / 791 / 42 |
| parity board classes (3 runs) | MATCH 11, UNVERIFIED 8, WORSE 5, NOT_REACHED 8, DIVERGENT 37, CENSUS_BUG 1 | the same | the same, every stop |

**Nothing in either pack moves.** In the one launch of the kept 185, the counted calls are the same key for key, and
so are the refusals and the failures. No mod in either pack reaches the presented install's files on the default file
system, and none asks a jar path for its times or attributes.

**Throwaway: on `hotspot-gamemodels-r3`** (nothing of it is committed). `e1e82177d` with r8 merged (`3aa877da6`, r8's
results) against the same with r9 merged on top (`50f04882f`, merged cleanly).

| on `e1e82177d` | + r8 | + r9 |
|---|---:|---:|
| 200-pack: entrypoints / failed / counted | 228 / 113 / 965 | 228 / 113 / 965 |
| settled 198: entrypoints / failed / counted | 225 / 111 / 962 | 225 / 111 / 962 |
| greedy subsets (200-pack / settled) | 185 / 183 | 185 / 183 (same sets) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 111 / 930 / 40 | the same, key for key |
| parity board classes | MATCH 11, UNVERIFIED 9, WORSE 5, NOT_REACHED 7, DIVERGENT 37, CENSUS_BUG 1 | the same, every stop |

Counting `/horizon/game/.fabric` costs Fabric API nothing there. `ModProtocolInit` reads its nested module through
`findPath`, a jar path, so it still runs to completion in all 23 board jars that bundle Fabric API.

**Not done.**
- The presented files are counted, not exact. Answering `exists`/`size`/bytes from Decaf's copies would need an oracle
  check of each answer against the real install, which this round does not have.
- `JarFiles.fileUri` and the stream-class guard have no test that fails when they are reverted. The JDK's own
  `toUri` adds a trailing slash only when a host directory sits at `/horizon/mods/<file>`, and no test host has one.
  The guard only matters if a mod's own `DirectoryStream` is a JDK zipfs stream class. The URI builder was checked by
  hand against the JDK over ASCII and non-ASCII names, and the oracle pins its output for a name with a space, `é` and
  `%`.
- `JarFiles`' host-exception mapping (`presented`) has no failing revert either: the counted `provider` keeps mod code
  away from the archive's own I/O errors.
- The two-launch test drives `Entrypoints.resetLaunchState` from a plain JVM. A real second launch in one JVM happens
  only on the embed path, whose tests are `#[ignore]`d.

#### On `42dbaf918` (realpack-r10)

*Branch `hotspot-realpack-r10` cut from `42dbaf918` (`hotspot` with r7–r9 merged), code commit `cd7c2059c`. Same
agentbox host class, same pinned jars and shims, 2026-12-10, untimed. The "before" is a fresh same-day run on
`42dbaf918`. Raw results: `verdicts-r10.json`, `greedy-r10.json`, `vanilla/verdicts-settled-r10.json`,
`vanilla/greedy-settled-r10.json`, `vanilla/report-settled-r10.json`. The first four are byte-identical to the
`42dbaf918` run's. The settled report differs from it only in wall time and RSS fields.*

**What changed** ([sandbox.md](sandbox.md), "Reflection and method handles"; [fabric.md](fabric.md), "Those files on
the default file system" and "What the presented mods folder holds"):
- `MethodHandles.Lookup#findVirtual` and `#findStatic` on a JDK member that does not pass are refused, like every other
  lookup. They used to throw an uncounted `NoSuchMethodException`, which real Java never throws for a member that exists.
  A mod that caught it ran clean on a wrong answer. A member that does not exist in a class that does not pass is now
  refused too: honest, not exact.
- Fabric's `getConfigDir()` answers `/horizon/game/config`, which is `<gameDir>/config` as real Fabric Loader 0.20.1 gives
  it (the roots oracle now runs `FabricLoaderImpl.setGameDir` and pins both folders). Mixin config plugins ask the same
  answer, and relative `config/` paths already resolved there, so configs are written and read back in one place.
- Listings of jar paths are compared unsorted against the oracle, which pins the zipfs order.
- The presented mods folder holds exactly the launch's jars, by construction. The rule is written down.
- `JarRoots` is reset at every `Driver.open`, which covers NeoForge launches too.

| | `42dbaf918` | realpack-r10 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 99 / 28 / 22 | the same |
| settled 198: entrypoints / failed / counted | 225 / 114 / 821 | 225 / 114 / 821 |
| settled 198: greedy subset | 183 | 183 (same set) |
| 200-pack: clean / hollow / partial / refused / no-entrypoint | 24 / 25 / 101 / 28 / 22 | the same |
| 200-pack: entrypoints / failed / counted | 228 / 116 / 824 | 228 / 116 / 824 |
| 200-pack: greedy subset | 185 | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 114 / 791 / 42 | the same, key for key |
| parity board classes (3 runs) | MATCH 11, UNVERIFIED 8, WORSE 5, NOT_REACHED 8, DIVERGENT 37, CENSUS_BUG 1 | the same, every stop |

**Nothing in either pack moves.** No mod in either pack takes a method handle to a JDK member that does not pass, so
the F1 refusal never fires, and no stop text changes. Moving `getConfigDir()` changes no verdict either.

**Not done.**
- NeoForge's `FMLPaths.CONFIGDIR` is still `/horizon/config`. There is no NeoForge oracle to check `<gameDir>/config`
  against.
- `fabric_runes` (`RUNES_JAR` set) fails on `42dbaf918` and on this branch alike: "Mod 'Runes' requires any version of
  fabric-api, which is missing". CI never sets `RUNES_JAR`, and the r8 and r9 gates did not either.

#### On `3ff5d116f` (realpack-r11)

*Branch `hotspot-realpack-r11`, cut from `6254b20c7` and rebased onto `3ff5d116f` (gamemodels r13 and r14 merged). Same
agentbox host class, same pinned jars and shims, 2026-12-10, untimed. The "before" is a fresh same-day run on `3ff5d116f`.
Raw results: `verdicts-r11.json`, `greedy-r11.json`, `vanilla/verdicts-settled-r11.json`, `vanilla/greedy-settled-r11.json`,
`vanilla/report-settled-r11.json`. The first four are byte-identical to the `3ff5d116f` run's. The settled report differs
from it only in wall time, RSS and memory fields.*

**What changed** ([fabric.md](fabric.md), "Those files on the default file system"; [sandbox.md](sandbox.md), rule 2):
- NeoForge's `FMLPaths.CONFIGDIR` answers `/horizon/game/config`, Fabric's folder. FML 12.0.8 and 12.0.12 build it as
  `gameDir.resolve("config").toAbsolutePath().normalize()` (read from the bytecode; `neoforge_loader.rs` pins the rule).
- `/horizon/config` and `/horizon/defaultconfigs` are no longer modelled folders. Nothing hands either out, so a mod naming
  one gets what `/horizon/x` gets: counted.
- `fabric_runes` launches Runes with its real dependency, the pinned Fabric API jar (below).

| | `3ff5d116f` | realpack-r11 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 98 / 28 / 22 | the same |
| settled 198: entrypoints / failed / counted | 225 / 111 / 1025 | 225 / 111 / 1025 |
| settled 198: greedy subset | 183 | 183 (same set) |
| 200-pack: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 100 / 28 / 22 | the same |
| 200-pack: entrypoints / failed / counted | 228 / 113 / 1028 | 228 / 113 / 1028 |
| 200-pack: greedy subset | 185 | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 111 / 978 / 40 | the same, key for key |
| parity board classes (3 runs) | MATCH 11, UNVERIFIED 9, WORSE 5, NOT_REACHED 7, DIVERGENT 37, CENSUS_BUG 1 | the same, every stop |

**Nothing moves.** The real pack is Fabric only, and the board's NeoForge jars change no class or stop.

**`fabric_runes`, bisected.** The test is `#[ignore]`d and needs `RUNES_JAR`; it was red long before anyone looked.
- It last passed on `940334306`. `d575d19aa` (the session bridge, 2026-12-04) refuses bundle-api's use of a counted
  `ContainerComponentManipulators#ALL_MANIPULATORS`; Runes' own 15 registrations survived that.
- Nobody saw it. Before `85a18a560` (2026-12-08) `build.sh` exported no `DECAF_FABRIC_CP`, so the test printed "skipped"
  and passed in every gate. After it, no gate set `RUNES_JAR` until realpack-r10.
- `716c02855` (the real resolver) then refused the launch: Runes depends on `fabric-api`, and Fabric Loader 0.20.1
  refuses it alone. That refusal is the real loader's answer, so the test was what was wrong.
- The test now launches Runes with the pinned Fabric API jar (`DECAF_FABRIC_API_JAR`, sha512-checked against
  `realpack.manifest.json`; with `RUNES_JAR` set it is required, not skipped). It pins the resolver's entrypoint order
  (bundle-api, Fabric API's 19 `main` entrypoints, Runes), bundle-api's two registrations, and the two counted-call
  refusals that stop bundle-api (`ItemStackTemplate#CODEC`) and Runes (`BuiltInRegistries#SOUND_EVENT`).
- What it no longer covers: Runes' 15 registrations. With Fabric API in the launch Runes stops on the counted
  sound-event registry before it registers anything. That is an honest refusal, not a wrong answer, and it is the next
  thing to model if Runes matters.

**Not done.**
- FML's `MODSDIR` is `<gameDir>/mods` by the same bytecode rule. Decaf answers `/horizon/mods`, the presented mods folder,
  for both loaders.
- A real NeoForge game folder likely holds `defaultconfigs/`; `/horizon/game/defaultconfigs` is answered as missing
  unless the run makes it, as before this round. No oracle covers it.
- In `fabric_runes` most Fabric API entrypoints stop on `NoSuchMethodError` for rewritten getters (`$g$...`), which the
  board's launches of the same jar do not show. The test's harness (`facts/fabric.txt` and `DECAF_FABRIC_CP`) is not the
  board's; not chased (realpack-r12 below).

#### On `d1c50d7d4` (realpack-r12)

*Branch `hotspot-realpack-r12`, cut from `d1c50d7d4`. Same agentbox host class, same pinned jars and shims, 2026-12-10,
untimed. The "before" is a fresh same-day run on `d1c50d7d4`. Raw results: `verdicts-r12.json`, `greedy-r12.json`,
`vanilla/verdicts-settled-r12.json`, `vanilla/greedy-settled-r12.json`, `vanilla/report-settled-r12.json`. The first four
are byte-identical to the `d1c50d7d4` run's (and to r11's). The settled report differs from it only in wall time, RSS,
memory and phase-timing fields.*

**What changed** ([fabric.md](fabric.md), "The presented install"):
- One mods folder, `/horizon/game/mods`, for both loaders. Fabric Loader 0.20.1's `getModsDirectory0()` is
  `gameDir.resolve("mods")` unless `fabric.modsFolder` is set, and FML's `MODSDIR` is `<gameDir>/mods` (both read from the
  bytecode). The presented root-jar paths, `ModOrigin#toString`, the interpreter's `getModsDir` and `getRootPaths`, FML's
  `MODSDIR` and the unknown-path marks all moved together. `/horizon/mods` is no longer a modelled folder.
- The roots oracle now asks the real 0.20.1 loader with `fabric.modsFolder` cleared and pins `loader modsDir`. A mod
  resolving `mods/<its jar>` against the game folder used to get a silent wrong answer; it now names the presented jar.
- `fabric_runes` runs on the board's shim release (below).

| | `d1c50d7d4` | realpack-r12 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 98 / 28 / 22 | the same |
| settled 198: entrypoints / failed / counted | 225 / 111 / 1025 | 225 / 111 / 1025 |
| settled 198: greedy subset | 183 | 183 (same set) |
| 200-pack: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 100 / 28 / 22 | the same |
| 200-pack: entrypoints / failed / counted | 228 / 113 / 1028 | 228 / 113 / 1028 |
| 200-pack: greedy subset | 185 | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 111 / 978 / 40 | the same (live lambdas 471 → 470) |
| parity board classes (3 runs) | MATCH 11, UNVERIFIED 9, WORSE 5, NOT_REACHED 7, DIVERGENT 37, CENSUS_BUG 1 | the same, every stop |

**Nothing moves.** No pack mod asks for its mods folder on a path the move changes. The one-lambda difference in the
kept launch is the only non-timing field that differs; every verdict, stop and count is equal.

**`fabric_runes`'s `NoSuchMethodError`s were the test's shims.** The test used the in-repo spike facts
(`facts/fabric.txt`, 2026-12-03). With a facts file that lacks the `# decaf-shims 1` header, `ModClassLoader` runs in
spike mode and rewrites every static field of a shim class to a `$g$` getter, listed or not; the spike `shims-fabric.jar`
has no getter for the unlisted ones (`ServerLifecycleEvents#SERVER_STARTED`, ...). The board, the pack bench and the mod
engine use the pinned release (`decaf-hotspot-shims/70d9b323f`, full surface), where only listed fields are rewritten. So
it was setup, not launch composition. The test now takes `shims.jar` and `facts.txt` from that release
(`DECAF_MODMETA_SHIMS`, required with `RUNES_JAR`), asserts no `NoSuchMethodError`, and pins the four entrypoints that
still fail. Runes now stops on the counted `Recipe$CommonInfo#MAP_CODEC`; the `BuiltInRegistries#SOUND_EVENT` stop r11
recorded was a spike artifact.

**The next stop by greedy cost, traced.** The largest group of greedy drops on `d1c50d7d4` with one cause is three mods
whose Mixin plugins read their own files during selection: distanthorizons, packet-fixer and zfastnoise (each passes
selection alone). In the kept launch an earlier counted call sets the file epoch, so their reads are refused.
`DECAF_EPOCH_TRACE` names the first setter:
1. `MixinService#getService()` (no operands). Returns the bootstrapped singleton; file-inert by its bytecode.
2. With that allowed: `Mixins#registerErrorHandlerClass(String)`. A `Set.add`; also file-inert.
3. With both allowed: `MixinEnvironment#getActiveTransformer()` on a receiver of tier Other. It hands out Mixin's live
   transformer, which no allow-list argument covers.

So two allow-list entries do not recover the three mods, and none was committed. The chain is Mixin's own API used from
mod plugins in the kept set; recovering the trio needs either a model of that API or epoch tracking finer than "a counted
call happened".

**Not done.**
- The interpreter answers `FabricLoader#getModsDir`, which 0.20.1's public API does not have. HotSpot's shim facts do not
  list it, so a HotSpot mod calling it gets `NoSuchMethodError` as on real Fabric.
- Spike mode's rewrite of unlisted fields is test-only, but any test still on `facts/fabric.txt` can see the same
  `NoSuchMethodError`s.
- `/horizon/game/defaultconfigs` is still answered as missing unless the run makes it; no oracle.

#### On `48a5aaa7c` (realpack-r13)

*Branch `hotspot-realpack-r13`, cut from `201d09e57` and rebased onto `48a5aaa7c` (gamemodels r15 merged). Same agentbox
host class, same pinned jars and shims, 2026-12-10, untimed. The "before" is a fresh same-day run on `48a5aaa7c` (a
`git archive` of it). Raw results: `verdicts-r13.json`, `greedy-r13.json`, `vanilla/verdicts-settled-r13.json`,
`vanilla/greedy-settled-r13.json`, `vanilla/report-settled-r13.json`. Apart from the differences below, the verdicts
and greedy files are equal to the `48a5aaa7c` run's. The settled report differs from it only in timing, RSS and
process fields.*

**What changed:**
- **Spike facts need an explicit opt-in** ([shims.md](shims.md)). A facts file without the `# decaf-shims 1 <digest>`
  header now fails at load unless `DECAF_SPIKE_FACTS=1` (or `-Ddecaf.spike.facts=1`) is set. It used to switch silently
  to spike mode, which is how `fabric_runes` got its r11 `NoSuchMethodError`s. The tests and scripts still on
  `facts/fabric.txt` (the spike's own fixtures) set the opt-in. `headerless_facts_load_only_with_the_spike_opt_in` pins it.
- **A leading `./` is the game folder** for the file members whose answer cannot depend on how a path is spelled
  ([sandbox.md](sandbox.md), rule 2). These are the stream constructors that open a file, `File`'s
  `exists`/`isDirectory`/`isFile`/`mkdir`/`mkdirs`, and `Files`' `exists`/`notExists`/`isDirectory`/`isRegularFile`.
  lithium and modernfix spell their config folder `./config`, and rule 2 counted every such call, with `mkdirs` and
  `FileWriter` setting the file epoch.
- **The shared empty option array is JDK data** ([sandbox.md](sandbox.md), the epoch). HotSpot's file model passes
  `<class>#empty` for a `Files` member's option array. The interpreter rated it Other, so modernfix's counted
  `Files.exists` of `~/.minecraft/global/modernfix-global-mixins.properties` (outside the roots, so correctly counted) set
  the epoch inside the model's own run. That mark leaked back to HotSpot.

| | `48a5aaa7c` | realpack-r13 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 98 / 28 / 22 | the same |
| settled 198: entrypoints / failed / counted | 225 / 111 / 1025 | 225 / 111 / 1016 |
| settled 198: greedy subset | 183 | 183 (same set) |
| 200-pack: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 100 / 28 / 22 | the same |
| 200-pack: entrypoints / failed / counted | 228 / 113 / 1028 | 228 / 113 / 1019 |
| 200-pack: greedy subset | 185 | 185 (same set) |
| one launch of the 185 kept: entrypoints / failed / counted / bridge refusals | 194 / 111 / 978 / 40 | 194 / 111 / 972 / 40 |
| parity board classes (3 runs) | MATCH 11, UNVERIFIED 9, WORSE 5, NOT_REACHED 7, DIVERGENT 37, CENSUS_BUG 1 | the same, every stop |

Counted calls drop for lithium (12 → 6) and modernfix (28 → 25). No verdict moves; the only other per-mod differences
are `ModClassLoader` line numbers in three stack-trace stops. One greedy stop text changes: zfastnoise, below.

**The r12 epoch chain was a misreading.** `DECAF_EPOCH_TRACE` records the first epoch setter in the *process*.
horizon-native-java's Mixin plugin planning (`mixin_plugins.rs`) runs every plugin's `onLoad` in the interpreter
before HotSpot starts, rolls its state back, and sets and logs epochs of its own. So the r12 setters
(`MixinService#getService`, `Mixins#registerErrorHandlerClass`, `MixinEnvironment#getActiveTransformer`) came from those
planning sessions, not from the HotSpot launch that refused the trio. Tracing every counted call HotSpot notes, in order,
gives the real chain in the launch of the r12 kept set plus one trio mod:
1. lithium and modernfix: `new File("./config").mkdirs()`. Rule 2 counted the `./` spelling. Fixed (leading `./`).
2. lithium: `new FileWriter(new File("./config/lithium.properties"))`. Same cause, through HotSpot's stream constructor.
   Fixed.
3. modernfix: `Files.exists` outside the roots, the epoch leaking from the model's run. Fixed (shared empty array).

None of the three is Mixin's API, so no Mixin allow-list entry is needed. With all three fixed:
- **packet-fixer** passes selection on top of the full kept set (`ran-partial`). Greedy still drops it, because greedy
  tries it with only the 42 mods kept so far. In that launch the first setter is ferritecore's
  `Files.write(path, lines)`: inside the model's own `VfsCalls.writeLines` run the interpreter counts `new ArrayList<>()`
  and `List.add`, so the write is counted and sets the epoch. The `r11bWriteLines` sandbox probe, the same call in a fresh
  session, is answered, so this depends on session state. Stopped here.
  - *Found in the review round, not fixed:* this is not the session-wide saturation flag (`ALL_UNCERTAIN` was unset at
    every one of these calls). It is a reused object marker. The helper's run numbers its `new ArrayList<>()`
    `java/util/ArrayList#0`, so its object numbers start again at 0. Why the resident heap's counter does not carry
    over into that run is not yet traced. The session's StdHost already held a
    row and an uncertain mark under that exact name, left by an earlier run, so the host's uncertain-collection check
    (`StdHost::invoke_instance`) counted the constructor, and every `add` on the list after it. A traced launch of the
    42-mod prefix plus packet-fixer showed `marker=java/util/ArrayList#0`, `holds_row=true` and 22 uncertain markers,
    with no saturation.
  - Fixing it means numbering a fresh run's objects past every marker the host holds; until that is argued sound, it
    stays as it is. A probe written to check for a wrong answer from the reused row (a `readAllLines` list, then
    `Files.write(lines)`) gave the JDK's answer.
- **distanthorizons** stops on a link that cannot be justified. Its `FabricMixinPlugin` builds a `DhLogger`, whose
  `<clinit>` hands a Runnable to a fresh single-thread `ThreadPoolExecutor` (`TICKER_THREAD.execute`). By the bytecode,
  that Runnable loops forever, sleeping a second at a time and resetting each logger's per-second counter.
  `ThreadPoolExecutor#execute` with a mod Runnable is Other and sets the epoch. Calling it file-inert would need an
  effect analysis of the Runnable, not an allow-list entry. Stopped here.
- **zfastnoise** now passes the epoch and stops elsewhere: a counted `Charset#encode(CharBuffer)`, whose value Mixin
  selection uses. It is reached from zconfig's nightconfig `CommentedFileConfig` load/save; the exact call site in the
  nightconfig format jar is not pinned. That is an unmodelled member on HotSpot, not the epoch.

**Not done.**
- The packet-fixer and DH stops above.
- `Charset#encode(CharBuffer)` is not modelled on HotSpot.

#### On `7e30d95e0` (realpack-r14)

*Branch `hotspot-realpack-r14`, cut from `c49d6a008`, with `7e30d95e0` (gamemodels r17) merged in. Same agentbox host
class, same pinned jars and shims, 2026-12-11, untimed. The "before" is a fresh same-day run on `7e30d95e0` (a `git
archive` of it). Raw results: `verdicts-r14.json`, `greedy-r14.json`, `vanilla/verdicts-settled-r14.json`,
`vanilla/greedy-settled-r14.json`, `vanilla/report-settled-r14.json`. Apart from the differences below, the verdicts and
greedy files equal the `7e30d95e0` run's. The settled report differs from it only in timing, RSS and process fields.*

**What changed:**
- **One allocation floor per host session** (packet-fixer's r13 stop). An open HotSpot model session holds the resident
  heap. A run made over the host inside it (the sandbox's whole-file `Files`/`File` calls through `with_host_io`, such
  as the `VfsCalls.writeLines` helper) therefore adopted an empty heap. It numbered its objects from `#0` and took the
  session's keys and host rows. Its `new ArrayList<>()` became `java/util/ArrayList#0`, a row the session had marked
  uncertain, so the constructor and every `add` after it were counted, and ferritecore's `Files.write` set the epoch.
  - `StdHost` now keeps the highest object and array numbers any run on it has handed out, outside the heap that gets
    taken. Every allocator numbers from that floor and raises it:
    - the interpreter's `new` and arrays;
    - host models that allocate (`allocating_call`, static fields, `Random`, enum values, colour collections);
    - plugin runs;
    - the HotSpot bridge's own upcall counter.

    A stored heap continues from the floor too.
  - `with_host_io` also pauses collections while those runs store, because their roots miss the session's objects.
  - What they store and numbered themselves joins the session, by allow-list; their sentinels do not (below).
  - Tested by `a_run_inside_an_open_session_numbers_past_its_objects` (`fixture_hotspot_routes.rs`), which fails if the
    floor, the pause or the merge is reverted, and by four `hotspot_api.rs` unit tests on the merge (below). The bridge
    counter's change is tested by `an_upcall_numbers_past_the_sessions_objects_and_the_session_past_it`.
- **`Charset#encode(CharBuffer)` passes on a JDK charset** ([parity.md](parity.md), "Charset transcoding").
  zfastnoise's Mixin plugin saves its zconfig defaults while it is built. In this pack that save is nightconfig 3.6's
  `WriteAsyncFileConfig.save(boolean)`, which Iceberg ships unshaded and GlitchCore, BiomesOPlenty, SereneSeasons,
  TerraBlender and c2me nest. It is loaded in place of zconfig's own 3.8.3. Line 116 is
  `charset.encode(CharBuffer.wrap(chars))`.
  - On a JDK charset this is the JDK's own encoder over a JDK buffer, so `Policy` guards it on the receiver's loader.
  - Tested against plain JDK 25 as the oracle.
  - The next instruction is `AsynchronousFileChannel.open`, which stays in the `java.nio.channels` gate. zfastnoise's
    plugin alone, on top of the mods it needs, now stops there.

| | `7e30d95e0` | realpack-r14 |
|---|---:|---:|
| settled 198: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 98 / 28 / 22 | the same |
| settled 198: entrypoints / failed / counted | 225 / 111 / 1016 | the same |
| settled 198: greedy subset | 183 | 186 (+packet-fixer, kiwi, snow-real-magic) |
| 200-pack: clean / hollow / partial / refused / no-entrypoint | 24 / 26 / 100 / 28 / 22 | the same |
| 200-pack: entrypoints / failed / counted | 228 / 113 / 1019 | the same |
| 200-pack: greedy subset | 185 | 188 (+packet-fixer, kiwi, snow-real-magic) |
| one launch of the greedy set: entrypoints / failed / counted / bridge refusals | 194 / 111 / 972 / 40 | 197 / 112 / 987 / 41 |
| parity board classes (3 runs) | MATCH 11, UNVERIFIED 9, WORSE 5, NOT_REACHED 7, DIVERGENT 37, CENSUS_BUG 1 | the same, every class |

The only other per-mod difference is one number in oh-the-trees-youll-grow's stop text (`FabricModPlatform#5` → `#6`), as
expected now that numbers are not reused. It appears in both packs.

**packet-fixer comes back**, and so do kiwi and snow-real-magic (which needs kiwi). kiwi's old stop, a counted
`File#listFiles(FileFilter)`, no longer happens. It is r14's code, not the prefix: on r14's greedy prefix before kiwi with
packet-fixer left out, `7e30d95e0` still stops kiwi there and r14 does not. It is not the file epoch either: the first
epoch setter (`DECAF_EPOCH_TRACE`) is the same call on both trees, `MixinService#getService`, well before ferritecore.
Which of r14's changes removed it (most likely the floor, since a reused number taints a fresh object) was not isolated.

**Two greedy stop texts change, both because of the prefix.** Greedy tries do-a-barrel-roll and zfastnoise after
packet-fixer and kiwi are kept. On r14's prefix without those three mods, each stops where the base does:
- do-a-barrel-roll: `Field#setAccessible`;
- zfastnoise: the `AsynchronousFileChannel#open` that follows the now-passed `encode`.

With them, both stop first on a counted `Files#newInputStream` read.

**A regression found and fixed before these numbers.** The first r14 round took a nested run's whole deposit,
including `reachable_taint`'s `ALL_UNCERTAIN` sentinel. One of distanthorizons' counted file calls truncated its walk,
and the sentinel then made every collection the session built afterwards uncertain. lithium's `FabricMixinOverrides`
had its mod list's iterator counted, and DH's greedy stop text changed. The sentinel is now left out. With that, DH on its greedy prefix
counts the same 123 calls, in the same order, as `7e30d95e0`, and stops where it does.

**The r14 review's fixes to that merge** (it found the deny-list incomplete):
- **Allow-list (B1).** A nested run's other sentinel, `STATICS_SCANNED`, caches *its* static-graph walk. Taken into the
  session, it made the session's next counted call skip the session's own statics, so a list held only by a session
  static read as certain after an opaque call: an uncounted wrong answer. The session now takes in only rows of objects
  and arrays the nested runs numbered (at or past the floor when `with_host_io` began) and per-collection uncertain
  marks; every `<...>` sentinel stays out. Tests: `a_nested_runs_static_walk_does_not_stand_for_the_sessions`,
  `only_what_the_nested_runs_numbered_joins_the_session`.
- **What the sentinel covered (M1).** A truncated walk marks only the shared host's mutable collections. `ALL_UNCERTAIN`
  also covered arrays, mutable map entries and multimaps, which have no host mark, so an array a saturated nested run
  made and the session took in read as certain. When the nested deposit carries the sentinel, each such value it
  deposits or names now gets a per-key uncertain mark, never the session-wide sentinel. Test, both directions (the
  nested run's array and list stay uncertain, a list the session builds afterwards stays certain):
  `a_saturated_nested_run_leaves_its_own_values_uncertain_and_the_sessions_certain`.
- **Pack answers after these fixes:** unchanged. Both packs were re-run on the fixed tree. The verdicts and greedy files
  equal the raw results above byte for byte. The one launch of the greedy set (197 / 112 / 987 / 41) and the settled
  report's counts are the same. The parity board was not re-run.

**`with_host_io`'s cost (review L2, measured, not changed).** Release build, 2,000 `Path#toFile` calls through one open
session, timed in chunks of 500. Per call, chunk 1 → chunk 4:

| session's virtual files / open paths | `7e30d95e0` | r14 with the review fixes |
|---|---|---|
| 0 / 0 | 73 µs → 543 µs | 76 µs → 579 µs |
| 1,000 / 250 | 655 µs → 1.24 ms | 681 µs → 1.25 ms |

r14 does not change it. It does grow, on both trees, with the session's file state (`with_host_io` clones `io_paths`,
`io_files` and their bytes both ways on every call) and with the number of calls already made. 10,000 files is past the
4,096-entry cap on persistent virtual files, so the bench stops there. Follow-up: copy only what changed, and find what
accumulates per call.

**Not done.**
- distanthorizons (parked, the r13 `ThreadPoolExecutor#execute` stop).
- `AsynchronousFileChannel` on HotSpot. zfastnoise needs it modelled against the virtual filesystem.

#### On `4c13d9074` (realpack-r15)

*Branch `hotspot-realpack-r15`, cut from `4c13d9074`. Same agentbox host class, pinned jars and shims, 2026-12-11.
Behaviour is unchanged: on both packs the verdicts and greedy files equal r14's raw results byte for byte, the one
launch of the greedy set (197 / 112 / 987 / 41) and the settled report's counts are the same, and the parity board (3
runs) has the same classes. r14's raw results stand.*

**`with_host_io`'s cost, fixed.** Each `Path#toFile` (any `File` a mod makes through the sandbox) leaves a `File`
row in the session's `io_paths` until a collection point, which a Fabric launch never reaches. `with_host_io` cloned and
re-partitioned all of `io_paths`, then published, re-cloned and took back `io_files`, `io_file_bytes` and `io_dirs`,
on every call. Per-call cost grew with the calls already made and with the files held, so a launch paid quadratically.
- The runs are lent only the open, non-`File` `io_paths` rows (the `java/io/File#` key range is skipped whole) and
  their changes are merged back. They cannot name a session `File` (sandbox.md), and every scan of `io_paths` already
  skips `File` rows.
- `io_files`, `io_file_bytes` and `io_dirs` are copy-on-write tables (`cow_io.rs`). A clone shares the table, and a
  write copies it only while it is shared. `StdHost` skips its capacity scan when handed back the very tables it holds.

Release build, the L2 harness (2,000 `Path#toFile` calls through one open session, distinct paths, per call by chunk of
500), 3 reps each:

| session files / open path rows | `4c13d9074`, chunk 1 → 4 | realpack-r15, chunk 1 → 4 |
|---|---|---|
| 0 / 0 | 77–80 µs → 582–597 µs | 7.7–10.4 µs → 6.8–8.2 µs |
| 1,000 / 250 | 684–748 µs → 1.30–1.38 ms | 114–131 µs → 123–127 µs |
| 4,000 / 1,000 | 3.05–3.19 ms → 4.44–4.57 ms | 455–503 µs → 498–520 µs |

The cost no longer grows with the calls made. It still scales with the session's size, about 0.12 ms per 1,000 files
plus 250 open rows. The bench's open rows are synthetic open `FileOutputStream` rows, which are lent on every call; a
real launch holds a handful. Which of the two dominates was not split out.

**Nested writes to session objects.** `adopt_nested_deposits` drops rows of objects the session numbered. No nested
path can write one (sandbox.md gives the argument). If one ever does, it is still not taken in, but it is never silent
either: what it names turns uncertain where uncertainty applies, and the launch counts one call. Since every round
compares verdicts and greedy results byte for byte, such a count would show. Test:
`a_nested_write_to_a_session_object_is_counted_not_lost`.

**Not done: `AsynchronousFileChannel` (zfastnoise), scoped only.** nightconfig 3.6's `WriteAsyncFileConfig.save(boolean)`
uses exactly four members:
1. `open(Path, OpenOption[])`;
2. `size()`;
3. `write(ByteBuffer, long position = size(), null, handler)`;
4. `close()`, from its `WriteCompletedHandler.completed`, under `synchronized (channelGuard)`.

Its `close()` waits on `channelGuard` while a write is in flight.

A narrow model over the virtual file system is possible:
- `open` with the given options;
- `size` of the virtual file;
- `write` at the position;
- the handler run before `write` returns, on the calling thread.

That is one legal schedule of the JDK's. The real JDK runs the handler on its default pool thread, so a read between
`write` and completion can see the truncated file. Running it inline re-enters `save(false)` and `channelGuard`
(reentrant) on the same thread; nightconfig reads no thread identity. Whether "the handler runs inline" is acceptable
is a policy call, the same one any modelled concurrency makes, and it is not taken here.

#### On `213e34230` (realpack-r16)

*Branch `hotspot-realpack-r16`, with `origin/hotspot` `213e34230` merged. Same agentbox host class, pinned jars
and shims, 2026-12-11. Baselines are from `213e34230` itself, measured in the same run.*

**`AsynchronousFileChannel`, modelled for nightconfig 3.6 only.** sandbox.md, "Asynchronous file writes", has the
model, the allow-list and the legality argument. In short:
- `open`, `size`, `write` and `close` are answered over the virtual file system, and only when the handler is
  nightconfig 3.6.5's or 3.6.7's exact `WriteCompletedHandler` (SHA-256 of the bytes that defined it and its outer
  class).
- The bytes reach the model at `write()`. The handler is *deferred*, not run inline. It runs at the first call site
  that holds no monitor, at a `wait()` on its own `channelGuard`, or at the step's end. The JDK's pool thread can
  produce each of these schedules; inline execution could not.
- Every other handler, the `Future` `write`, and every other member stay counted.
- A config whose write can never complete is wedged: a counted step, a counted save-again, or a handler that
  leaves it `currentlyWriting`. Its `close()` wait is refused instead of spinning on a counted `wait`.

**Does zfastnoise come back in greedy? No.** The model is not what stops it:
- **Alone** (Fabric API, Iceberg, zconfig, zfastnoise), the save is answered. The launch counts no
  `AsynchronousFileChannel` member: its only nightconfig counts are the three `FormatDetector` probes. zfastnoise gets
  past Mixin selection and stops where r14 said it would, at Fabric API's `BiomeModifiersImpl` (a counted
  `ExtraCodecs#idResolverCodec`, the codec-carrier cluster).
- **In greedy** (the 188 kept plus zfastnoise), it never reaches a save. zconfig's config read during Mixin config
  selection (`Files#newInputStream`) is counted, so the stream's `read` refuses selection. The stop is the same as on
  the baseline and on r14. *Corrected in r17 (below):* this section blamed `MixinService#getService` for the epoch,
  from `DECAF_EPOCH_TRACE`. That trace records only the first setter in the process, which came from the interpreter's
  run of the config plugins, and `restore_files` rolls that run's epoch back. It is the r12 misreading again (r13,
  "The r12 epoch chain was a misreading"). The epoch the JVM's selection sees is set by `Properties#store`.
- So zfastnoise in greedy does not wait on the file channel.

**Results against `213e34230`.**
- Verdicts on the real pack: equal, apart from three line numbers that moved in stack traces
  (`Entrypoints.java`, `ModClassLoader.java`).
- Greedy: the files are equal (188 kept). The launch of the kept set is 197 / 112 / 1000 / 41 on both, with equal
  counted keys.
- Settled 198: the launch is 229 / 2 / 56 / 2 on both, and the greedy files are equal.
- Parity board (3 runs): equal, `MATCH` 11, `DIVERGENT` 37, `HOTSPOT_WORSE` 5, `NOT_REACHED` 7, `HOTSPOT_UNVERIFIED` 9,
  `INTERPRETER_CENSUS_BUG` 1.
- Gates A, B1 (horizon-native-java 2,496 passed) and B2 are green with fmt unchanged.
- The revert suite (10 reverts, each failing; baseline and restored both passing) covers:
  - inline handler;
  - monitors ignored;
  - digest ignored;
  - no step-end drain;
  - `wait` counted;
  - `notify` counted;
  - `TRUNCATE_EXISTING` dropped;
  - save-again uncounted;
  - wedge unrefused;
  - counted steps trusted.

#### On `254634778` (realpack-r17)

*Branch `hotspot-realpack-r17`, cut from the r16 tip `254634778` (which has `origin/hotspot` `213e34230` merged).
Same agentbox host class, pinned jars and shims, 2026-12-11. The baselines are from `254634778`, measured in the same
run.*

**`MixinService#getService` is file-inert** (allow-list entry F, [sandbox.md](sandbox.md), the epoch). It stays
counted, but it no longer sets the file epoch. The entry is by exact owner, name and descriptor, so a jar's own or
relocated `MixinService` and the other statics still set it. In sponge-mixin 0.17.5+mixin.0.8.7 the call is the
singleton's `service` field. It is built by a `ServiceLoader` lookup only while that field is null, and Knot runs
`MixinBootstrap.init` before any config plugin.

**What greedy does with it: nothing changes for the cluster.**
- To check this, `DECAF_EPOCH_TRACE` was patched (box only) to record every transition into the epoch, and every
  `restore_files`. The trace covered three launches: zfastnoise alone, the 188 kept, and the 188 kept plus zfastnoise.
  - `getService` is gone from the setters.
  - The interpreter's plugin run still sets the epoch through other members of Mixin's API and of mods (for example
    `Object2BooleanSortedMap$FastSortedEntrySet#iterator`, `Mixins#registerErrorHandlerClass`,
    `MixinEnvironment#getActiveTransformer`, `Properties#store`). `restore_files` then rolls it back, as designed.
  - **The JVM's first setter**, in both kept launches, is `java/util/Properties#store(OutputStream, String)`, with an
    Other receiver. The kept jars that reference it are packet-fixer (`Config`), scalablelux, worldedit,
    configurable, crawl, rei, spark and Fabric API's Indigo. packet-fixer is the likely caller during selection,
    since its config is read in Mixin selection (r13). The caller was not confirmed with a stack. From then on, zconfig's and distanthorizons' config reads
    (`Files#newInputStream`) are counted, and selection refuses them.
- **zfastnoise** and **distanthorizons** are still dropped, with the same stops as on `254634778`: "mixin config
  selection: refused while selecting: `InputStream#read`: unknown value from counted host call
  `Files#newInputStream`". packet-fixer stays kept.
- **Next stop**: `Properties#store` over a model file stream. Modelling it is file I/O, but its second line is
  `new Date().toString()`, a clock read, so it needs a clock answer the model does not have yet. Not done in r17.

**Results against `254634778`.**
- Verdicts on the real pack: the files are byte-identical.
- Greedy: the files are byte-identical (188 kept). The launch of the kept set:

  | | entrypoints | failed | counted | refusals |
  |---|---:|---:|---:|---:|
  | `254634778` | 197 | 112 | 1000 | 41 |
  | r17 | 197 | 112 | 999 | 41 |

  The one count dropped is a `Files#exists` in the interpreter's plugin run. That run used to come after a
  `getService` had set the epoch, and the call is now answered.
- Settled 198: the verdict and greedy files are byte-identical; the report differs only in timing, heap and RSS.
- Parity board: identical root causes and rows.
- Revert proofs:
  - With entry F disabled, the unit test (`mixin_get_service_is_inert_by_exact_member`) fails, and so does the route
    test (`mixin_get_service_counted_leaves_the_io_epoch_alone`).
  - With F matching any `MixinService` member, the route test fails on `getInstance`.

#### On `47fb952aa` (realpack-r18)

*Branch `hotspot-realpack-r18`, cut from the r17 tip. Same host class, jars and shims, 2026-12-11. The goal is
the settled-198 set booting in one launch. This round's targets are the three file-I/O stops at Mixin config
selection: zfastnoise, distanthorizons and do-a-barrel-roll.*

**The JVM's epoch setters, traced** (every transition, box-only patch, on the settled kept set plus each mod):
- **packet-fixer's `Properties#store`** sets the epoch for everyone. Its plugin's `onLoad` saves
  `config/packetfixer.properties` through `Files.newOutputStream`. Fixed ([sandbox.md](sandbox.md),
  "Properties.store"): a store from an exact `Properties` into a model stand-in stream runs as the JDK's and is
  counted, and it makes only that file unknown.
- **do-a-barrel-roll's `IMixinService#getLogger`.** MixinSquared, which it bundles, calls it in its registrars'
  `<clinit>`. Fixed ([mixin.md](mixin.md)): `getLogger` answers Decaf's console log, and `ILogger`/`Level` pass.
- **distanthorizons' `ThreadPoolExecutor#execute`**, while its own plugin is set up. The likely caller is
  `AbstractDhMixinPlugin.<clinit>`, which builds its `DhLogger`. That was not confirmed with a stack. After it, its config read (`Files#newInputStream`)
  and `File#listFiles(FileFilter)` are counted. This is thread execution, so it was not built this round.

**Greedy over settled-198**:

| | kept | dropped |
|---|---:|---:|
| r17 | 186 | 12 |
| r18 | 187 | 11 |

- **zfastnoise stays in.**
- **do-a-barrel-roll** now gets past its config read. Its next stop is `Field#setAccessible(Z)V`, refused in
  selection: a reflection refusal (the calls lane).
- **distanthorizons** stops as before: its own `ThreadPoolExecutor#execute` sets the epoch, then its config read is
  counted.
- **Still dropped:**
  - c2me-fabric, servercore, axiom, subtle-effects, do-a-barrel-roll: reflection refusals, the calls lane;
  - vmp-fabric: `CustomValue#getType` on a counted `getCustomValue`, the calls lane;
  - betterend, betternether, bclib, worldweaver: wover's `CherryFoliagePlacer` codec, the codecs lane;
  - distanthorizons: thread execution.
- Per-mod verdicts on settled-198 are unchanged. The one launch of all 198 is still 229 / 2 / 56 / 2.

**Tests and reverts**:
- `FileProbe.r18Store*` (four rows) are in the probe table, and `mixin_api_for_mods_is_gated` has a `logger` stage.
- Each of these reverts fails its test:
  - the scoped store disabled;
  - `instanceof` in place of the exact-class check;
  - `getLogger` counted;
  - `ILogger` counted.

#### On `ea7f6e26e` + `origin/hotspot` 4246c01a6 (realpack-r19)

*Branch `hotspot-realpack-r19`, cut from the r18 tip, with perf-r1 merged. Same host class, jars and shims,
2026-12-11. Targets: the file-I/O stops that `hotspot-calls-r1` (b26b185e6, in review) exposed for three
boot blockers: servercore's `FileChannel#open`, vmp-fabric's `Files#newOutputStream` and c2me-fabric's
`File#listFiles(FileFilter)`.*

**What was found and done**:
- **servercore, `FileChannel#open`.** Its config library, dazzleconf, opens its YAML three times in Mixin
  selection: `(CREATE_NEW, WRITE)`, `(READ)` and `(WRITE, TRUNCATE_EXISTING)`. Each goes through
  `Channels.newReader`/`newWriter`. Fixed ([sandbox.md](sandbox.md), "File channels"): read-only and write-only
  opens are answered over the file model, and the channel's whole-file reads and writes go through the model's
  stand-in streams. With calls-r1, servercore now gets past all three opens. Its next stop is
  `Proxy#getInvocationHandler` in dazzleconf (the calls lane).
- **vmp-fabric, `Files#newOutputStream`.** This was the open in front of its config's `Properties.store`, which
  r18 already scopes. Nothing new was needed. Its next stop is log4j `LogManager#getContext(Z)`, then
  `instanceof core.LoggerContext` (the calls lane; [sandbox.md](sandbox.md), "Game logging").
- **c2me-fabric, `File#listFiles(FileFilter)`.** The caller is not c2me. It is Kiwi's Mixin plugin:
  `CustomizationServiceFinder.shouldEnable` lists `kiwipacks/` with a filter and checks only `!= null && length > 0`.
  The listing model already answers a missing directory (`null`), but not under the file epoch. In c2me's
  traced launch, c2me's own selection sets the epoch first, through `io/netty/util/internal/PlatformDependent`
  (library policy), `Thread#start` ×3 and `Runtime#maxMemory`. Kiwi's read is the first file read after that.
  This is not a file-model gap: it is the calls lane's, or library policy's. In the greedy, c2me stops earlier,
  at its own `System#setProperty` (the calls lane).
- **distanthorizons** is unchanged: its `ThreadPoolExecutor#execute` sets the epoch, then its config read is counted.
  Thread execution was not built.

**Greedy over settled-198** (merged tree, on r19 alone and on r19 + calls-r1 `45591c983`):

| | kept | dropped |
|---|---:|---:|
| r18 | 187 | 11 |
| r19 | 187 | 11 |
| r19 + calls-r1 | 190 | 8 |

- **r19 alone:** the greedy and every per-mod verdict are identical to r18. servercore still stops at
  `Module#addReads`, before the channels, without calls-r1.
- **r19 + calls-r1:** axiom, subtle-effects and do-a-barrel-roll stay in (calls-r1's reflection fixes; for
  do-a-barrel-roll, r18's logger fix as well). Still dropped:
  - servercore: `Proxy#getInvocationHandler` (calls);
  - vmp-fabric: log4j `getContext` (calls);
  - c2me-fabric: `System#setProperty` (calls);
  - distanthorizons: thread execution;
  - betterend, betternether, bclib, worldweaver: wover's `CherryFoliagePlacer` codec (codecs).
- The one launch of all 198 is 229 / 2 / 56 / 2 on r19, and 229 / 2 / 56 / 1 with calls-r1.
- No timings are reported for this round.

**Tests and reverts**:
- `FileProbe.r19Channel*` adds four rows to the probe table (HotSpot-only, since the interpreter counts
  `FileChannel`). Three answer as JDK 25 does; `r19ChannelAppend`'s expected answer is the refusal of the
  counted open.
- The first revert fails the table: the `FileChannel.open` row counted (`Policy` MODEL → COUNT).
  The second, every option set without `READ` taken as write-only, did not fail it as first claimed.
  `r19ChannelAppend` opens an existing file, which the in-place overwrite check counts either way
  (review r19 M1). Since the review fix, the `DeleteOnClose`, `AppendCreate` and `WriteAppendCreate` rows
  open missing files, and that revert fails them.

#### Realpack r20

Measured 2026-12-14 on arm64 with JDK 25, Fabric Loader 0.20.1 and Fabric API
0.168.0+26.3. The comparison uses `db5eaf766` (r19 at `2da75a1a5` with HotSpot
`c63426624`) and standalone r20 at `7e7bd8fe1`. Both used the same Fabric shim release
`fdcd7c055` and facts digest `c7d02f8d…44cd`. The integration run with other branches
is a separate measurement.

| Settled set of 198 | Base | r20 |
|---|---:|---:|
| Kept by the greedy pass | 192 | 194 |
| Ran clean / hollow / partial | 27 / 33 / 93 | 27 / 34 / 94 |
| Refused | 23 | 21 |
| No entrypoint / no entrypoint with counts | 21 / 1 | 21 / 1 |
| Per-mod entrypoints / failures / counted calls, summed | 251 / 110 / 1,018 | 254 / 113 / 1,034 |
| All 198 together, declared entrypoints / counted calls / bridge refusals | 229 / 236 / 2 | 229 / 236 / 2 |

**Two mods get past selection.** The [Mixin service](mixin.md#the-services-class)
has Fabric's class identity and returns itself as the class and bytecode provider.
Controlify can load its Fabric platform through `getClassProvider().findClass`.
It goes from refused to partial, with two entrypoints, one failure at `LocalTime#now`
and 12 counts. Ksyxis can read the bytecode provider's class name. It goes from
refused to hollow, with one entrypoint, no failures and four counts, starting with
`net/minecraft/class_864#<clinit>`. No other verdict or per-mod count changed.

**How to read the failure total.** The harness subtracts dependency failures by exact
message. BetterEnd contributed three failures in the r20 pass and one on base, with
the same first stop (`TextColor#BLACK`) and 16 counts. In six paired replays on each
revision, dependencies failed 12 times and the full group 13 times in every pair.
One base replay also attributed three failures to BetterEnd. Wover's `LibWoverPortal`
and `LibWoverStory` failed to access `BuiltInRegistries$RegistryBootstrap` in both
launches but the messages contained different `FabricClassLoader` identity hashes.
Ignoring only those hashes leaves the single BetterEnd failure in all 12 pairs.
The table retains the original measurements. For CT Overhaul Village, Rechiseled and
SmartBrainLib only Java source line numbers changed in the first stop.

**Greedy and combined launch.** The greedy pass retains Controlify and Ksyxis with no
new drops. It still drops c2me-fabric (`System#setProperty`), DistantHorizons
(`Files#newInputStream`), ServerCore (`Proxy#getInvocationHandler`) and VMP
(`LogManager#getContext`). Greedy accepts partial launches. Both full sets resolve
and then stop during Mixin selection at Kiwi's `File#listFiles(FileFilter)`.
The earlier bridge refusal is `System#setProperty`. There are 89 distinct counted
members on each side. One `IMixinService#getClassProvider` count disappears and
one `ILogger#log(Level,String,Object[])` count appears under the stricter throwable
check.

**Parity board.** Three runs per jar on each side used identical jar and shim hashes.
All 70 classes and verdicts held steady (2 MATCH, 4 HOTSPOT_UNVERIFIED, 15
HOTSPOT_WORSE, 14 NOT_REACHED, 35 DIVERGENT). There were no unstable rows or
process failures. Distinct counted members rose from 62 to 63. AdvancementScreenshot
and EntityCulling each added one `ILogger#log(Level,String,Object[])` count.

**File state.** The [Fabric API audit](fabric-api-audit.md) keeps all 17 shim calls
counted. In the original list of 20 file cases, zero retained known file state
throughout. The first recorded transition in 14 moved from `ApiLookupImpl` to
`DynamicRegistries#register(ResourceKey, Codec)`. Neither overload of
`ExtraCodecs#idResolverCodec` appeared among the counts in the 29-mod rescan.

- Kiwi and Resourceful Lib declare `getStreamCodec`. Serene Seasons includes
  GlitchCore's `ItemStack` mixin. These three still record `ApiLookupImpl` first.
- Simple Voice Chat bundles a different `fabric-api-base` and first records
  `LifecycleEventsImpl`.
- Almanac and Better Combat first record `Files#move` and `ParticleType#<init>`
  respectively. The original list omitted Traveler's Backpack, where an `ItemStack`
  mixin keeps `ApiLookupImpl` first.

The separate combined scan found the registration first in 20 of 37 file cases.
The [integration notes](fabric-api-audit.md#integration-with-the-calls-property-model)
cover the different inputs and the earlier property count in the combined fixture.

##### Standalone r20 after the Mixin and Fabric API corrections

The earlier table records the original r20 run. The follow-up compares the same
runtime at `eb2362dcc` (measurements from `7e7bd8fe1`, before documentation and
report formatting) with `167be6295`. It uses the same 198 inputs and release shims,
the 27-library class path, and no calls, bridge or class-tweaker integration changes.

All 198 per-mod verdicts and counts stayed the same, including Controlify and
Ksyxis. The greedy output is identical, with 194 kept and the same four drops.
The 198-mod launch still resolves, then refuses at Kiwi during selection. Its 236
counted calls match member for member. Two fields changed in the per-mod report.

- Rechiseled's `Entrypoints.run` frame moved from line 835 to 839. The attempt to
  override final `Item.getDescriptionId` still fails.
- BetterEnd contributed one failure instead of three, so the raw total fell from
  113 to 111. Its first stop and all 16 counts stayed the same. Six new dependency
  and full-group pairs per revision each reported 12 and 13 failures respectively.
  All 12 pairs attributed one to BetterEnd even before normalizing the loader
  identity hashes described above. There is no evidence of a new success here.

The full-library [audit fixture](fabric-api-audit.md#regression-tests-and-interpretation)
counts all 17 entries. Six event registrations may leave known file state intact
on a verified server main prefix. The remaining eleven follow the ordinary rule.
The baseline first records `DynamicRegistries#register`. Both the property and
repacked-jar controls first record `ApiLookupImpl#onInitialize` and count the
`Files.exists` probe once. The early probe between lookup and biome answers
absent with zero file counts.

In the 29 standalone traces, 18 now record `ApiLookupImpl` first. This includes
all 14 that previously recorded the registry call first.
All 29 retain the same verdicts, counts, counted members and failed entrypoints.
These are the first reasons the audit recorded for the 14 changes.

| Reason | Mods |
|---|---|
| Lookup outside the verified server main prefix | Custom Villager Trades, Emotecraft, Lithostitched, Tectonic, Terralith |
| Unverified mixin | FallingTree, Not Enough Recipe Book, Repurposed Structures, RightClickHarvest (JamLib), ShulkerBoxTooltip, Sparse Structures, TCDCommons, TerraBlender |
| Unverified resource (`assets/pingwheel/textures/ping.png`) | Ping Wheel |

The 20 of 37 combined traces above predate this correction. Recheck them when
integrating the calls and HotSpot branches. A veto records insufficient evidence
to preserve known file state. It does not establish that a file was written.

**Parity board.** Three repetitions per jar used the same inputs. Across 70 jars the
only differences were timing and memory measurements. All classifications, verdicts,
stops, registrations, events, per-member counts and the union of 63 counted members
matched. There were no unstable rows or process failures.

**Launch cost.** Six pairs per input on one arm64 worker, alternating revision
order. Each process used the release executable, packaged runtime, JDK 25,
low-memory profile and no archive. Cold runs started with fresh directories
set explicitly through `-Ddecaf.rewrite.cache` and `DECAF_CACHE_DIR`. The next
process reused those directories. Setting `HOME` alone did not isolate Java's
rewrite cache, so the table excludes that first series.

| Input | Cache | Seconds before | Seconds after | Peak MiB before | Peak MiB after |
|---|---|---:|---:|---:|---:|
| Fabric API alone | Cold | 0.907 | 0.931 | 133.2 | 133.0 |
| Fabric API alone | Warm | 0.641 | 0.675 | 128.1 | 128.3 |
| Greedy 194 | Cold | 8.021 | 7.922 | 411.6 | 420.0 |
| Greedy 194 | Warm | 5.788 | 5.924 | 394.3 | 393.6 |
| Full 198 to refusal | Cold | 5.452 | 5.362 | 444.6 | 452.9 |
| Full 198 to refusal | Warm | 5.270 | 5.165 | 443.4 | 444.2 |

The table reports median wall time and median child peak RSS. Ranges overlapped
for both measurements in every comparison. Other jobs shared the host. The
194-mod group recorded two rewrite hits cold and 4,084–4,085 warm. Its cold
median RSS rose 8.4 MiB. Every launch in that group was partial, with 223 declared
entrypoints, 117 failures, 967 counts and 44 bridge refusals. The 198-mod figures
measure time to the selection refusal. Neither cache condition had rewrite hits
there. These runs do not establish a speedup.

### Reproduce

```
# real Fabric + Decaf, interleaved (inputs: the server jar, Fabric files from maven.fabricmc.net, the Decaf bundle built in agentbox)
python3 crates/decaf-hotspot/tools/scale/vanilla/vanilla_bench.py --lib FABRIC_LIB_DIR --server-jar server-26.3.jar \
  --fabric-api fabric-api-0.165.2+26.3.jar --packs PACKS_DIR --reps 3 --profile lowmem,default --out OUT \
  --result OUT/result.json --decaf-bin decaf-hotspot --decaf-cp 'rt.jar:shims.jar:libs/*.jar' --decaf-facts facts.txt
python3 crates/decaf-hotspot/tools/scale/vanilla/vanilla_table.py OUT/result.json
```

`PACKS_DIR` holds `pack10.txt`, `pack23.txt`, `pack50.txt` and `pack200.txt` (one jar path per line, from `hotspot_pack_bench.make_replicas`). The Mojang jar, its libraries,
Fabric files, packs and generated worlds are kept in `scratch/` only and are never committed. `result-2026-12-07.json` drops `peak_mib` (an `ru_maxrss` of all children, wrong across cells) and the log tails.

## Sunrise's own footprint

*Measured 2026-12-08 on cytonic (Ryzen 7 3700X, 32 GB; loadavg 2–4). Question left open by "Against vanilla Fabric": what does Sunrise, the engine
without Decaf, cost? Decaf + Sunrise only beats vanilla if Sunrise is smaller than roughly vanilla minus Decaf.*

### What was measured, and what was not

- **(a) Done: Sunrise's dedicated server, no mods.** Sunrise has one: `sunrise-server` (a small supervisor that starts the game binary `sunrise-client`
  as a headless engine and hosts a server; `sunrise-server init|run|start|status ...`). It is the apples-to-apples match for the vanilla dedicated server.
  The numbers are for the **engine process** (`sunrise-client`); the supervisor adds about 6.5 MiB RSS (2.5 MiB PSS) on top.
- **(b) Not needed**: there is a server mode, so no client/integrated-server or renderer/GPU split was measured.
- **(c) Not done: Decaf's mod loaded with no Java mods.** The mod is linked into the game binary by `cargo sunrise-mod run`, which needs a local build of `mod/`
  (barred for this task), and no prebuilt Decaf-linked binary at this pin exists on cytonic. **Decaf's cost on top of Sunrise is therefore not measured here;
  the bottom line below adds the two numbers, and that sum is an assumption** (the 209 MiB is Decaf's own process, not Decaf inside Sunrise's).
- Vanilla client numbers were not measured (they need a Mojang client jar and a launcher account; not worth it for a server comparison).

### Pin, binary, resources

| | |
|---|---|
| Decaf's Sunrise pin (`mod/sunrise-mod.toml`) | `3d34bbe63d71bb24c098c1e4021ef866be12fe2d`, game 26.3, SDK `sdk-3d34bbe63d71bb24c098c1e4021ef866be12fe2d` |
| **Binary actually run** | the launcher's *developer* release, source revision **`7a489357de72e4db09f13a67a49882fcaf3c7197`** (installed 2026-11-20, 4 days older than the pin): `launcher-home/versions/developer-4f67f177…/sunrise-server` and `sunrise-client` |
| Why not the pin's binary | the pinned SDK release ships the engine as rlibs plus a 7 KiB `sunrise-client` stub; a runnable game at the pin only exists after `cargo sunrise-mod run` links it with a mod (a local build). No standalone prebuilt game at `3d34bbe` is on this machine. **Read the numbers as "Sunrise about 4 days before the pin"**, and re-measure if the engine changed a lot in between. |
| Prepared resources | `prepared-3d34` (output_version 8: the 2611 prepare plus sounds), copied to scratch; the 7a48935 binary accepted it |
| World / settings | fresh world each run (`W`), seed `1234`, survival, `view_distance = 10`, `simulation_distance = 10`, offline mode, **no player joins**, so only the spawn area is loaded (the vanilla cells used a pre-generated world, also with no players, same seed and view distance 10) |
| Config variants | `low_memory = false` (default) and `true` (Sunrise's own knob: no transparent huge pages) |

### Commands

```
# once: scratch server dir (own XDG/HOME, never ~/.minecraft; resources copied from the rig's prepared-3d34)
SRV=.../launcher-home/versions/developer-4f67f177.../sunrise-server
$SRV --dir srv init --eula --world W --seed 1234 --port 25599 --no-whitelist --offline --yes
#   then in srv/server.toml:  [engine] resources = "<scratch>/prepared"
# per run (x3 for low_memory=false and =true), each in its own scope, with no network, a fresh world dir:
systemd-run --user --scope -q -p MemoryMax=14G -p MemorySwapMax=0 \
  unshare -rn  measure.sh LABEL LOW RUN
# measure.sh: `ip link set lo up` (loopback only), HOME/XDG_*/SUNRISE_HOME in scratch, `$SRV --dir RUNDIR run &`,
#   wait for "Done (", find the `sunrise-client` child with `ps -eo pid,ppid,comm`, sample VmRSS/VmHWM from
#   /proc/PID/status and Pss/Pss_Anon/Pss_File from /proc/PID/smaps_rollup at Done+1 s and again at Done+60 s idle,
#   then SIGINT the supervisor and kill whatever is left.
```

The scripts live in the session scratchpad only (they hard-code scratch paths), not in the repo.

### Numbers (median of 3, MiB, engine process only)

| Config | Moment | RSS | PSS | PSS anon | Peak (`VmHWM`) | Server's own `Done` |
|---|---|---:|---:|---:|---:|---:|
| `low_memory=false` | Done + 1 s | 459.6 | 422.6 | 388.4 | 487.4 | 0.94–1.08 s |
| `low_memory=false` | after 60 s idle | **415.5** | 379.5 | 344.4 | 487.4 | |
| `low_memory=true` | Done + 1 s | 457.3 | 453.9 | 387.0 | 483.8 | 0.93–1.07 s |
| `low_memory=true` | after 60 s idle | **413.6** | 410.3 | 343.2 | 483.8 | |

Per-run RSS at Done + 1 s: 472.8 / 470.6 / 470.2 (default), 468.3 / 468.6 / 462.8 (`low_memory`). After idle: 427.8 / 425.1 / 425.5 and 423.5 / 423.8 / 418.6.
RSS falls about 45 MiB between Done and 60 s idle (start-up scratch is returned), so the idle number is the steady one; peak is the start-up high-water mark.
PSS is not comparable between the two configs: PSS-file is 35 MiB in the first two default runs and 69 MiB in the other four (the same resource files mapped differently; file cache state), so
use RSS and PSS-anon (344 MiB either way). `low_memory` changes nothing measurable in RSS here (THP is not forced on this box). 34 threads at Done, 33 idle.

**No network.** Each run was inside `unshare -rn` (loopback only) in a `systemd-run --user --scope` with `MemoryMax=14G`, `MemorySwapMax=0`. Grepping all six logs for `services` / `minecraftservices` / `Services keys`:
every run has exactly one line, `Failed to request Minecraft Services public key`, i.e. the key fetch was attempted and failed offline; nothing else mentions a network service, and nothing connected.

### Bottom line against vanilla Fabric (84 mods)

Same-machine numbers, MiB RSS, dedicated servers with no players:

| | RSS |
|---|---:|
| Vanilla Fabric, 84 mods, `lowmem`, at `Done` | 396 |
| Vanilla Fabric, 84 mods, default JVM flags, at `Done` | 806 |
| **Sunrise alone**, no mods, idle (steady state) | **~415** (peak 487) |
| Decaf's 84-mod layer, after entrypoints (`17d0bae75`) | ~209 |
| **Sunrise + Decaf (sum, assumed)** | **~625** (peak ~700 if the two peaks coincide) |

- **Sunrise by itself already uses more than vanilla Fabric with all 84 mods under `lowmem`** (415 vs 396 MiB), before Decaf adds anything. So against the `lowmem` bar, **Sunrise + Decaf does not win on memory: about 625 MiB against 396, roughly 1.6×.** To beat it, Sunrise plus Decaf would need to lose about 230 MiB.
- Against vanilla at **default JVM flags** (806 MiB), the sum (~625 MiB) is about 180 MiB lower. That is a fair comparison only for a player who runs `java -jar server.jar` with no tuning; the `lowmem` profile is the honest bar, since it is what Decaf itself uses.
- Most of Sunrise's RSS is anonymous memory (PSS-anon 344 MiB at idle): the loaded resource tables (35,723 block states, 1,658 items, worldgen data), not the world, which is only 248 kB and tiny at spawn. A busy world with players will use more; vanilla grows too, and neither side was loaded here.
- Time: Sunrise's server says `Done` in about 1 s of its own timer; wall time from launch to ready was a few seconds (resources load in about 1.3 s). Vanilla Fabric needs 10–11 s at 84 mods. That is Sunrise's real advantage in this comparison.

### Caveats

- The engine is revision `7a48935`, not the pin `3d34bbe` (see above).
- Server mode, not client; no GPU/renderer memory is counted (a headless engine). A player on the Sunrise client would add the renderer (GPU buffers and a 256 MiB block-sprite budget, per the client's log).
- Sunrise + Decaf is a sum of two separately measured processes: Decaf inside the engine will not cost exactly 209 MiB (shared allocator arenas, the JVM next to the engine's own heap). Measuring that needs a build of `mod/`.
- Fresh generated world with spawn chunks only, against vanilla's pre-generated world; both without players, `view_distance = 10`, offline.
- Three runs per cell; the spread in RSS was under 3% (8 MiB).

## Reproduce

```
python3 tools/hotspot_pack_bench.py --agentbox --profile            # about an hour, sandbox decaf-hs-scale
python3 tools/hotspot_pack_bench.py table scratch/results/scale.json
python3 tools/hotspot_pack_bench.py parity-diff BEFORE/parity.json AFTER/parity.json
```

Scale-2's resolve split and decision identity need no harness: run `decaf-hotspot run` on a pack
manifest with `DECAF_RESOLVE_ONLY=1` (stop after resolve, print `resolve_steps`, RSS, malloc and the
dormant and revived counts) and `DECAF_RESOLVE_DECISIONS=PATH`, once per build, and `cmp` the two
decision files. `DECAF_JVM_OPTS=-Ddecaf.loader.index=check` makes a full launch compare every
`JarIndex` answer with `URLClassLoader`'s (`scale.loader_index` in the report).

The archive table is `python3 tools/hotspot_pack_bench.py --agentbox --id <yours> --sizes 10,50,200 --reps 3
--no-interpreter` (about 25 minutes). Its result has `prime` (first-launch cost and archive size per mode), the
per-launch `archive` evidence and `shared_loads`. To check that an archive changes no answer, run the parity board once
per mode and `parity-diff` the boards: `python3 tools/hotspot_parity.py --agentbox --id <yours> --archive none|cds|aot`
writes `scratch/results/parity[-MODE].json`.

`--sizes`, `--reps` and `--archives` narrow a run (for example `--sizes 10,50 --reps 1 --archives none`). The harness builds through `crates/decaf-hotspot/scripts/build.sh`, fetches the Fabric
corpus and H3's pinned shims from agentbox storage, and writes replicas, per-run reports and a log
under `scratch/scale-run/`. One full report per size is kept as `report-<n>-none-warm.json`. Nothing
it writes is committed.


## Real pack: about 200 distinct Modrinth Fabric mods


*Measured 2026-12-08/09 on `origin/hotspot` `314207140` (plus the harness in this branch), `lowmem`, no archive,
agentbox `standard-4` (`decaf-dev`, JDK 25), every game-side process under `unshare -rn`. Raw results:
[`realpack-results/`](realpack-results/) (`verdicts.json`, `greedy.json`, `measure.json`, and
`synthetic-same-commit.json`, the synthetic pack re-run on the same commit in the same session).*

Everything above uses the 22-jar corpus base set plus ASM-relocated replicas. This section uses real, distinct mods
with their real dependencies. The result is not "the N=200 numbers, again":

- **Only 168 of 200 real mods can be in one pack that boots.** 32 are refused before an entrypoint runs, and real
  Fabric would stop the whole launch on any one of them. [What stops first](#what-stops-first) lists them.
- **Past some size between 120 and 168 mods the rewrite cache turns off.** The pack's jars plus the nested jars inside
  them (Fabric API alone carries 45) pass `RewriteCache.MAX_CLOSURE = 256`, which turns the cache off for every class.
  At 168 real mods a warm launch is as slow as a cold one (9.07 s against 8.90 s). Synthetic replicas share their
  nested jars, so the synthetic 168 and 200 packs stay under the limit and never see this.
- **Memory per mod is about 15% higher** (0.59 against 0.52 MiB of GC-RSS per mod, 31/32 → 168) and the floor is
  ~13 MiB higher, with the same JVM, the same facts and the same code. Where it goes is below.

### The pack

[`crates/decaf-hotspot/scripts/realpack.manifest.json`](../../crates/decaf-hotspot/scripts/realpack.manifest.json),
fetched and hash-checked by `crates/decaf-hotspot/scripts/fetch_realpack.sh DIR` (`realpack.py fetch`). Jars are not
committed.

| | |
|---|---|
| Source | Modrinth public API for the choice, `cdn.modrinth.com` for every download, generic User-Agent. No Minecraft jars and no Mojang service. |
| Selection | Fabric projects with a Minecraft 26.3 version, in download order, skipping `server_side: unsupported` (126 client-only projects skipped in the ranking: Sodium, Iris and the like are refused on a dedicated server by design), newest release per project, then required dependencies, recursively. |
| Mods | 200 distinct projects, 200 jars, 550 MiB (median 0.53 MiB, largest BetterEnd at 90.6 MiB). 179 chosen by download rank (ranks 1–311 of the ranking, with the skipped client-only ones), 21 pulled in only as a dependency. 49 mods are required by at least one other mod. |
| Dependencies | `pulled_by` in the manifest names every mod that requires each project. Fabric API (45 nested module jars) is required by 121 of them. One required dependency has no 26.3 Fabric version (`qsl`, wanted by `spawn-animations`) and is left out. |
| Verification | All 200 downloads matched the API's sha512 and size in the sandbox. The fetch script refuses any URL not on `cdn.modrinth.com`. |

The jars sit in agentbox storage `realpack-modrinth-26.3/jars` (484 MiB), so a later run need not download them.

### How it was measured

`tools/hotspot_realpack_bench.py` (reports: `tools/hotspot_realpack_report.py`), on top of `hotspot_pack_bench.py`'s
launcher and row extraction, so a column means what it does above.

1. **Verdicts.** Per mod: one launch of the mod with its required-dependency closure and one of the closure alone.
   The mod's verdict is the difference: new entrypoints, new failed entrypoints, new counted calls, new refusals.
   Fabric API's own entrypoints fail in every launch that holds it, so a launch's verdict alone would say "partial"
   for everything. The interpreter gets the same pairs (`pack-memory-slope shared`).
2. **The bootable pack.** Mods in download order, each with the dependencies it needs; a group is kept only if the
   pack still boots (`booted: true`), as `select_base` does. 168 of 200 are kept.
3. **Measurement.** Dependency-closed prefixes of the bootable pack (9, 31, 84, 120 and 168 mods; 10 and 32 cut a
   dependency pair). Three reps, interleaved: each rep runs every size in turn, a resolve-only launch
   (`DECAF_RESOLVE_ONLY`, `DECAF_RESOLVE_SMAPS`), then pure cold (facts and rewrite caches emptied), cold (facts
   kept) and warm. Cells are medians of 3. The synthetic pack was re-run on the same commit in the same session
   (`hotspot_pack_bench.py --agentbox --sizes 10,32,84,168,200`, cold there means cached facts, as "cold" here).

Noise: min to max on wall time is 1–11% of the median within a cell (most under 5%; cold at 168 is the widest,
10.7%). RSS entry is steady to ~2 MiB up to 120 mods, but at 168 it spread 20 MiB in three reps (cold 279.4, 299.2 and
299.3; warm 280.1 to 299.2), so the 168-mod RSS cells are good to about ±10 MiB. The gaps to the synthetic pack
(30 to 70 MiB) are outside that.

### Numbers

Real pack (median of 3, `lowmem`):

| N | Mode | Total ms | Seed / open / entry ms | RSS entry MiB | GC-RSS MiB | Peak MiB | Live heap MiB | Metaspace MiB | malloc MiB | ep / fail / counted / refused / reg |
|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---|
| 9 | pure cold | 2,498 | 1,255 / 454 / 750 | 144.2 | 129.9 | 146.1 | 10.2 | 13.2 | 19.9 | 25/23/23/3/1 |
| 9 | cold | 2,195 | 962 / 452 / 754 | 141.9 | 128.2 | 144.0 | 10.5 | 13.2 | 19.9 | same |
| 9 | warm | 1,884 | 1,034 / 464 / 335 | 130.0 | 123.0 | 132.1 | 10.0 | 13.0 | 19.5 | same |
| 31 | pure cold | 4,498 | 2,048 / 622 / 1,789 | 190.0 | 156.6 | 191.3 | 14.3 | 21.8 | 29.6 | 45/35/104/8/3 |
| 31 | cold | 4,139 | 1,781 / 609 / 1,676 | 188.3 | 155.1 | 189.6 | 14.3 | 21.8 | 29.5 | same |
| 31 | warm | 3,212 | 1,787 / 631 / 727 | 161.9 | 149.6 | 163.2 | 12.8 | 21.5 | 29.6 | same |
| 84 | pure cold | 6,507 | 2,753 / 789 / 2,878 | 238.6 | 193.1 | 240.8 | 20.1 | 29.2 | 44.1 | 103/69/159/19/16 |
| 84 | cold | 6,301 | 2,616 / 779 / 2,839 | 238.2 | 191.3 | 240.3 | 20.2 | 29.2 | 44.1 | same |
| 84 | warm | 4,702 | 2,599 / 811 / 1,269 | 203.1 | 184.6 | 204.8 | 17.8 | 29.0 | 44.1 | same |
| 120 | pure cold | 8,159 | 3,579 / 898 / 3,642 | 292.1 | 235.5 | 294.3 | 22.8 | 33.3 | 57.1 | 134/94/220/20/45 |
| 120 | cold | 7,818 | 3,362 / 896 / 3,555 | 276.8 | 220.6 | 280.5 | 22.8 | 33.3 | 56.8 | same |
| 120 | warm | 6,055 | 3,446 / 940 / 1,641 | 240.9 | 217.1 | 244.6 | 20.5 | 33.0 | 57.1 | same |
| 168 | pure cold | 9,068 | 3,935 / 974 / 4,147 | 292.5 | 237.7 | 299.8 | 24.4 | 37.6 | 60.8 | 174/126/301/25/168 |
| 168 | cold | 8,901 | 3,711 / 974 / 4,111 | 299.2 | 237.6 | 302.4 | 24.4 | 37.6 | 60.8 | same |
| 168 | warm | 9,073 | 3,889 / 1,007 / 4,140 | 291.6 | 230.8 | 299.0 | 24.4 | 37.6 | 60.8 | same |

Every launch is `ran-partial`. The census is identical across reps and modes. Mixin wove 2 classes at 168.

Resolve-only (`DECAF_RESOLVE_ONLY=1`, no JVM):

| N | Resolve ms | RSS MiB | Peak HWM MiB | malloc MiB | Dormant / revived / reparsed |
|---:|---:|---:|---:|---:|---|
| 9 | 991 | 34.1 | 112.4 | 2.3 | 5,887 / 0 / 2 |
| 31 | 1,878 | 40.9 | 132.8 | 5.9 | 19,405 / 0 / 35 |
| 84 | 2,514 | 52.7 | 162.1 | 12.2 | 28,928 / 0 / 50 |
| 120 | 3,379 | 79.7 | 206.1 | 23.0 | 35,598 / 0 / 53 |
| 168 | 3,682 | 74.0 | 221.7 | 29.0 | 38,172 / 0 / 64 |

#### Against the synthetic pack

At 168 mods, cold (facts cached), same commit and session; synthetic 200 for scale, and pass 3's published 200-mod
figure (`optimisation-plan-3.md` §5.3, final `dfe19e5ef`, a different session) for reference. The 168-mod RSS cells are good to ±10 MiB (see Noise).

| | Real 168 | Synthetic 168 | Synthetic 200 | Pass 3 doc, 200 |
|---|---:|---:|---:|---:|
| Total ms, cold | 8,901 | 6,812 | 8,198 | 9,751 |
| Total ms, warm | 9,073 (cache off) | 4,751 | 5,746 | 6,122 |
| Resolve ms (in a full launch) | 3,711 | 2,231 | 2,831 | n/a |
| RSS entry MiB, cold | 299.2 | 262.3 | 283.4 | 276.8 |
| RSS entry MiB, warm | 291.6 | 224.6 | 247.1 | 241.3 |
| GC-RSS MiB, cold | 237.6 | 208.9 | 216.0 | 209.9 |
| GC-RSS MiB, warm | 230.8 | 202.2 | 221.3 | 212.9 |
| Peak MiB, cold | 302.4 | 264.6 | 290.3 | 283.3 |
| Live heap MiB | 24.4 | 23.3 | 25.8 | 25.8 |
| Metaspace MiB | 37.6 | 36.9 | 41.1 | n/a |
| malloc MiB | 60.8 | 50.3 | 51.8 | 55.2 |
| Resolve-only RSS / peak / malloc MiB | 74.0 / 221.7 / 29.0 | n/a | n/a | 49.8 / 131.2 / 18.7 |
| Mod classes defined | 2,684 | 3,449 | 4,096 | n/a |
| Entrypoints / failed | 174 / 126 | 206 / 73 | 244 / 89 | 247 / 91 |

Slopes (cold, medians; 31 to 168 real, 32 to 168 synthetic): GC-RSS 0.59 against 0.52 MiB per mod, RSS entry 0.81
against 0.75, total time 35 against 34 ms. Over the whole range (9 to 168) the real slope is 0.69 MiB of GC-RSS per
mod, against 0.59 for the synthetic 10 to 168, because the real pack's first nine mods already cost 128 MiB of
GC-RSS against 115 for the synthetic ten.

#### Where the per-mod slope differs, and why

What the measurements show, and what they do not:

- **A higher floor.** The real pack's first mod is Fabric API: ~50 nested module jars, 32 Mixin configs, 18
  entrypoints that all fail ("outside the selected mod set"). Nine real mods cost 128 MiB GC-RSS against 115 for ten
  synthetic ones. The synthetic pack has no Fabric API.
- **The Rust side grows faster.** malloc at 168 is 60.8 MiB against 50.3 MiB, and resolve-only malloc is 29.0 MiB
  with 38,172 dormant classes against pass 3's 18.7 MiB at 200 with 54,894. Real jars carry more per class
  (resources, Mixin configs, annotations, service files, large non-class payloads) and less of it is classes. This
  explains about 10 of the ~29 MiB GC-RSS gap at 168 (live heap and metaspace add another ~2).
- **The JVM side is the same.** Live heap is 24.4 against 23.3 MiB, and metaspace 37.6 against 36.9 MiB: fewer classes
  get defined (2,684 against 3,449) because 126 of 174 real entrypoints stop early.
- **Not attributed:** the other ~16 MiB of GC-RSS, and RSS minus GC-RSS is 62 MiB against 53. A guess, unverified: file
  pages of the 550 MiB of jars the process touches while resolving and defining. The resolve-only runs set
  `DECAF_RESOLVE_SMAPS`, but this section did not read its breakdown.
- **Time.** Resolve is 3.7 s against 2.2 s (bigger, more varied jars), and the entry phase is 4.1 s against 3.9 s.
  Warm launches lose the rewrite cache entirely past `MAX_CLOSURE`, so warm time at 168 is the cold time.

### Verdicts

Each mod with its required dependencies, alone (the closure alone subtracted). "No entrypoint" is a library or a
Mixin-only mod (Cloth Config, FerriteCore): the single-launch harness reports it as refused (`no fabric entrypoint`),
but in a pack it is fine, and the bootable pack keeps most of them. "Client-only" is refused by Fabric's own side
check, which Decaf reproduces.

| Verdict | HotSpot | Interpreter |
|---|---:|---:|
| clean | 26 | 28 |
| hollow | 12 | 25 |
| partial | 97 | 103 |
| refused | 31 | 4 |
| no entrypoint (library or Mixin-only) | 29 | 35 |
| client-only (skipped on a server) | 5 | 5 |

The interpreter column uses the same diff, from `pack-memory-slope shared`. Pairs: partial/partial 80, clean/clean
22, no-entrypoint/no-entrypoint 27, hollow/hollow 7, **refused/partial 15** and **refused/hollow 4** (the HotSpot
refusals the interpreter runs past, mostly Mixin selection and resolve), partial/hollow 13, hollow/partial 4. The
interpreter reads no nested jars and does not weave Mixin, so Fabric API's modules and most Mixin-selection stops
do not exist for it. Its answer is not necessarily more correct. Pack-level, the interpreter on the 168-mod
bootable pack links 138 jars (30 refused), runs 25 entrypoints, fails 95, counts 1,299, and ends at 697 MiB RSS
in 7.9 s (HotSpot: 299 MiB, 8.9 s). On all 200 it links 102 and ends at 966 MiB. The interpreter is not the better
comparison for these: it runs a fraction of the code.

The bootable pack is `ran-partial`: 174 entrypoints, 126 failed, 301 counted calls, 25 bridge refusals, 168
registrations.

### What stops first

First stop of every partial, hollow or refused mod, grouped as `parity.md` groups them. The 32 mods that cannot be in
a booting pack are the last two rows' refusals.

| # | Cause (first stop) | Mods | Examples | Next fix |
|---|---|---:|---|---|
| 1 | `BootstrapMethodError <- ClassNotFoundException: com.mojang.logging.LogUtils`: a mod's static initialiser needs Mojang's logging library, which is not on the shim class path. | 11 (+4 cascade: Balm's dependents Waystones, NetherPortalFix, CraftingTweaks, HardcoreRevival) | Balm, Veinminer, ResourcefulConfig, Controlify, Lootr | Put `com.mojang.logging` on the class path or in the shims. One fix unblocks the most mods. |
| 2 | Cascade from Puzzles Lib: `NoClassDefFoundError: Could not initialize class fuzs.puzzleslib.common.impl.core.proxy.ProxyImpl`. The root is Puzzles Lib's own stop, a bridge encoding refusal (`Host(JarObject …) declared java/lang/Object: no shim class`). | 10 (+2 more on `ModUtils`) | Easy Anvils, Easy Magic, Leaves Be Gone, Stoneworks, Trading Post | Encode a `JarObject` declared `Object`. |
| 3 | Counted game members whose answer a mod uses: `BlockBehaviour$Properties#mapColor/sound/strength/noOcclusion/instrument` | 8 (+3 `BlockState#CODEC`, 2 `Block#stateDefinition`, more) | Macaw's family, AnimalFeedingTrough, Cobblefurnies | Model `BlockBehaviour.Properties` builders (H4). 33 mods stop on some game member in total. |
| 4 | `ModContainerImpl#getMetadata` / `#getOrigin` / `ModMetadata#getVersion` | 13 (+3 more in Mixin selection) | forge-config-api-port, REI, JamLib, Serilum's mods (Starter Kit, Double Doors, Tree Harvester), Carpet | Done in `hotspot-modmeta` (see "Row 4 after `hotspot-modmeta`" below). `getVersion` waits on `hotspot-gamemodels-r2`'s `SemanticVersionImpl`. |
| 5 | Fabric API's nested modules: `entrypoint class outside the selected mod set`, and the resolver's `cannot prove dependency fabric-api-base` | 4 + 3 pack-level (simple-voice-chat, worldedit, trade-cycling) | fabric-api (all 18 entrypoints fail in every launch holding it) | Run nested-jar entrypoints. Every real pack has Fabric API. |
| 6 | File I/O: `FileOutputStream#<init>`, `Files#newOutputStream` / `#newInputStream`, `FileWriter` | 10 (+4 in Mixin selection) | Xaero's maps, Sound Physics, TerraBlender, e4mc, FarmersDelight | `hotspot-fileio`. |
| 7 | Mixin selection refused on the Mixin API: `MixinEnvironment#getActiveTransformer` (`IMixinTransformer` `instanceof` / `checkcast`) | 4 (+1 weave failure) | c2me, spark, NotEnoughCrashes, Do a Barrel Roll | Answer `getActiveTransformer`/`MixinService#getService` in selection. |
| 8 | Missing dependency at resolve: `requires fabric-resource-loader-v0` (4: debugify, trek, two Moog's), `farmersdelight`, `forgeconfigapiport`, `terrablender`, key-mapping/rendering/sound API ids | 9 | Debugify, Emotecraft, Chef's Delight, BiomesOPlenty | Decide which Fabric API module ids the host answers (a policy choice, as `parity.md` row 5). Some may be right refusals; not checked against real Fabric. |
| 9 | `fabric.mod.json` with a control character, refused by strict JSON (BCLib's; real Fabric reads it) | 4 (BCLib, BetterEnd, BetterNether, WorldWeaver) | | Parse `fabric.mod.json` the way Fabric's lenient reader does. |
| 10 | Pack limits: `linked class table cannot hold more than 256 jars` (3 mods dropped: SmartBrainLib, Fusion, ZConfig), and the same 256 in `RewriteCache.MAX_CLOSURE`, which turns the rewrite cache off past ~150 real mods | 3 dropped, and every pack ≥ ~150 | | Raise or remove both limits. The second one costs a warm start its saving (22–30% of a cold start at 120 and synthetic 168). |

#### After the real-pack loader round (rows 1, 5, 8, 9)

*Re-run 2026-12-09 on `hotspot-realpack-loader` (base `04bf71153`), same harness, surface and settings, verdicts and
greedy phases only (no interpreter column). Raw: [`verdicts-loader-round.json`](realpack-results/verdicts-loader-round.json),
[`greedy-loader-round.json`](realpack-results/greedy-loader-round.json).* Every loader answer below was checked against
the real `fabric-loader-0.20.1.jar` with `crates/decaf-hotspot/tests/oracle/RealpackOracle.java`, under `unshare -rn`.

- **Row 1, `LogUtils`.** Fixed. The parent class path has Minecraft's own `com.mojang:logging` 1.7.12, as the real
  server's does (pinned, from agentbox storage, never from Mojang). It stays COUNT: `LogUtils.getLogger()` answers a
  log4j-backed logger on the real server. The parent's slf4j finds no provider and binds NOP, so running the real
  method would answer wrongly. No `BootstrapMethodError` is left in the verdicts (18 first stops before). The 11 mods
  move to their next stop, and Balm's four dependents with them (NetherPortalFix runs clean). Seven mods now stop on
  the counted logger itself: Architectury, Better Combat and Immersive Melodies are hollow, and Veinminer, Naturalist,
  Advanced Netherite and Better Compatibility Checker use it. Next fix: the game's `log4j-slf4j2-impl` and
  `log4j-core` on the parent, so slf4j binds what the real server binds. Then `LogUtils` could run.
- **Row 5, Fabric API.** Fixed. Fabric API's 18 entrypoints are now counted, not failed (16), or fail on their own
  next stop (2: `BiomeModifiersImpl` on a counted `Codec#dispatch`, `ModProtocolInit`). See [fabric.md](fabric.md),
  "Real-pack resolver rules". The resolver now proves `fabric-api-base` from the module Fabric API nests. Simple
  Voice Chat, WorldEdit and Trade Cycling resolve (Trade Cycling is hollow, its first stop Fabric API's counted
  `CommonPacketsImpl#init()V`). Cardinal Components API resolves alone, as on the real loader, and runs partial.
  Entrypoints run in mod-id order, as on the real loader.
- **Row 8, missing dependencies.** All 9 are the real loader's answer for the launch the verdict phase makes, which
  is the mod and its Modrinth closure without Fabric API. Debugify, trek and the two Moog's mods need
  `fabric-resource-loader-v0`, and Emotecraft needs the networking module, both of which only Fabric API supplies.
  Chef's Delight, BiomesOPlenty and TslatEntityStatus are missing a mod no jar in the pack provides. These stay
  refused. With Fabric API in the pack, Debugify and Moog's resolve on both loaders. Emotecraft's client-only module
  dependencies are ignored on a server, as `ModResolver` ignores them. Emotecraft now joins the bootable pack.
  `fabric-resource-loader-v0` is not added to `HOST_PROVIDED_MODS`: that would accept Debugify alone, which the real
  loader refuses.
- **Row 9, strict JSON.** Fixed. `fabric.mod.json` is read with exactly the leniencies Fabric's reader has
  ([fabric.md](fabric.md), "`fabric.mod.json`"). BCLib, BetterEnd, BetterNether and WorldWeaver now resolve and
  are refused at their next stop. WorldWeaver's nested `wover` module has a mixin into `CherryFoliagePlacer.<clinit>`, which uses a counted `IntProviders#codec` answer (a game member, row 3's kind).

Verdicts, before → after: clean 26 → 27, hollow 12 → 16, partial 97 → 93, refused 52 → 51. The 13 launches whose
set declares no entrypoint for the side are their own category, `no-entrypoint`, in both runs (an earlier version of
this section folded them into refused). The changes:
- 4 partial → hollow: Architectury, Better Combat, Immersive Melodies, Trade Cycling.
- 1 partial → clean: NetherPortalFix.
- 1 refused → partial: Cardinal Components.

Across all 200 launches, entrypoints went 182 → 186, failed 131 → 110, and counted 296 → 353 (counted calls now
reached past the old stops).

The bootable pack is now **162** mods, not 168. Emotecraft, Simple Voice Chat and WorldEdit join it. The 15 later mods
it loses all stop at row 10's `linked class table cannot hold more than 256 jars` (an earlier version of this section
said 9): the three new mods bring their nested jars, and the pack reaches 256 jars earlier. On that base, that limit
was what capped the real pack.

On the merged base (`hotspot` at `d9efe1f1a`, where the linked class table holds 4096 jars), the same tree
(`0a91e0222`) boots **175** of 200. Verdicts there: clean 27, hollow 16, partial 93, refused 51, no-entrypoint 13;
entrypoints 186, failed 110, counted 353. Raw: [`verdicts-loader-round-merged.json`](realpack-results/verdicts-loader-round-merged.json),
[`greedy-loader-round-merged.json`](realpack-results/greedy-loader-round-merged.json).

#### After the review round

*Re-run 2026-12-09 on `hotspot-realpack-loader` after the review round, on the merged base, same harness, surface and
settings. Raw: [`verdicts-review-round.json`](realpack-results/verdicts-review-round.json),
[`greedy-review-round.json`](realpack-results/greedy-review-round.json).* The round made the resolver select nested
mods as Fabric does, and check the final set as Fabric's solver does ([fabric.md](fabric.md), "Real-pack resolver
rules"). It also made a mod's own calls to slf4j's provider-bound factories count ([sandbox.md](sandbox.md), "Game
libraries").

The bootable pack is unchanged: the same **175** mods, and the same 25 dropped for the same reasons. The final-set
check refuses nothing in it.

Verdicts, before → after: clean 27 → 19, hollow 16 → 16, partial 93 → 100, refused 51 → 52, no-entrypoint 13 → 13.
Entrypoints 186 → 182, failed 110 → 115, counted 353 → 384. The changes:
- 11 verdicts move because of the slf4j gate. `LoggerFactory.getLogger` now counts, so the next use of the
  placeholder stops the run, where before it ran clean on slf4j's NOP logger. Five are clean → partial (Fzzy Config,
  Veinminer Enchantment, JourneyMap, Spawn Animations, TCDCommons), three hollow → partial (Let Me Despawn,
  Terralith, Almanac), and three clean → hollow (Nanite Library on the counted `getLogger`; SuperMartijn642's Config
  Lib and NetherPortalFix each gain one counted call, which the verdict file records only as a count). Another 11
  keep their verdict with a new first stop on the counted logger (Collective, Balm, Bookshelf, C2ME and others).
- Cardinal Components API, alone (the verdict phase launches it without Fabric API), goes partial → refused "no
  fabric entrypoint". The real loader selects only its root, which declares no entrypoint for the side. Before, Decaf
  also ran 4 nested modules that need Fabric API and that the real loader leaves out (review finding B1).
- Spark, LibJF and Respackopts stay refused, now at `resolve` instead of at Mixin selection. Alone, each needs a
  Fabric API module no candidate can supply, and the real loader refuses each with "requires … fabric-api-base,
  which is missing" (checked with `RealpackOracle resolve` on the real jars). LibJF's refusal is the final-set
  check's ("Decaf cannot prove Fabric selects a fabric-resource-loader-v1 that matches").

The slf4j gate is a stopgap. It trades clean runs on a wrong logger for honest stops. Binding the game's
`log4j-slf4j2-impl` on the parent would give mods the logger the real server gives them.
(Since done: `hotspot-slf4j-binding` binds slf4j to the game's Log4j, answers `LogUtils.getLogger()`, and
deleted the gate; sandbox.md, "Game logging".)

Smaller groups: Mixin selection refused on a JDK/loader member (`System#getLogger`, `FabricLoader#INSTANCE`,
`MethodHandles#privateLookupIn`, `Charset#encode`; 2 each), the equal-version library tie-break (c2me: two jars
bundle `exp4j`), a `ServiceConfigurationError` in ServerCore's platform service, `Component#getString` in JEI,
`Codec#fieldOf` on game CODEC fields, and `System#setProperty` (FancyMenu, Krypton; `parity.md` row 3).

Why the pack stops at 168: the pack-level refusals are 16 Mixin-selection refusals (4 file I/O, 3 Mixin API, 3
loader API, 2 JDK, 4 others such as `MethodHandles#privateLookupIn` and a `ServiceConfigurationError`), 4 resolver refusals (3 Fabric API dependency proofs, 1 equal-version tie-break), 4 strict-JSON
parses, 3 mods dropped with a refused dependency, 3 at the 256-jar limit, 1 missing dependency, 1 jar with no
`fabric.mod.json`. Real Fabric stops a whole launch on any one of them, so the real-pack numbers above are for the
largest pack this base can boot, not for the pack as chosen.

#### After review round 3 (the real resolver)

Fabric Loader 0.20.1 now selects every launch ([fabric.md](fabric.md), "The real resolver"), and Decaf no longer
stands in for Fabric API. The verdict and greedy phases add the pinned `fabric-api-0.168.0+26.3.jar` to any launch
whose jars depend on one of its ids, which Modrinth's `required` list misses for 37 of the 200 mods
(`fabric_api_added` in `realpack-results/verdicts-real-resolver.json`). Same agentbox host class, same pinned jars,
2026-12-09; before is the review round's `verdicts-review-round.json`.

Before the rebase onto `hotspot-modmeta` the bootable pack was unchanged: the same **175** mods in the same order,
the same 25 dropped. After it (review round 3b, the run on the rebased branch, same jars) it is **176**: Debugify is
kept as the 35th mod, where before it stopped at Mixin config selection on a counted `ModContainerImpl#getMetadata`
that `hotspot-modmeta` now answers exactly. Nothing else moved; `greedy-real-resolver.json` is that run. The verdicts
below (`verdicts-real-resolver.json`) are from before the rebase.

With the jar reader keeping loader metadata past its 32 MiB resource total (`hotspot-realpack-meta32`), the same
greedy run keeps **177**: Dungeons and Taverns as well, which stopped at "missing `fabric.mod.json`" only because Decaf
dropped the document (see [With the real resolver](#with-the-real-resolver)). Nothing else moved; `greedy-meta32.json`
is that run.

On `1035d0de5` (the slf4j binding answering the game's Log4j) the same run keeps **178**: Lithium as well. On
`fb1acc3ca` (gamemodels r2) it keeps **179**: ModernFix (mvus) as well. With realpack-r4's fix (a config plugin may
register a Mixin transformer extension; see [On `fb1acc3ca`](#on-fb1acc3ca-realpack-r4)) it keeps **181**: Spark and Not
Enough Crashes as well, nothing lost (`greedy-r4.json`; the same again on `889a45c73`, base and fix). The 19 left are the same 19 as the settled set's, in the same
clusters. One launch of the 181 kept boots (`booted: true`, `ran-partial`): 188 entrypoints, 118 failed, 845 counted
host calls, 49 bridge refusals (the base's 179: 186, 115, 842, 43). Verdicts (`verdicts-r4.json`), from
`verdicts-real-resolver.json` → `1035d0de5` → `fb1acc3ca` → realpack-r4: clean 19 → 28 → 24 → 24, hollow 16 → 20 → 20 →
21, partial 103 → 92 → 97 → 98, refused 41 → 38 → 37 → 35, no-entrypoint 21 → 22 → 22 → 22; entrypoints 213 → 215 → 216 →
218, failed 125 → 111 → 117 → 118, counted 459 → 788 → 800 → 802.

On `06595eef6` with realpack-r5's Fabric Loader API models the same run keeps **174** (`greedy-r5.json`):
ferrite-core, libjf and respackopts are kept, and ten mods whose config plugins read a file are lost behind
ferrite-core's counted config write ([On `06595eef6`](#on-06595eef6-realpack-r5)). One launch of the 174 kept boots
(`ran-partial`): 182 entrypoints, 114 failed, 625 counted host calls, 41 bridge refusals. Verdicts (`verdicts-r5.json`):
clean 25, hollow 21, partial 101, refused 31, no-entrypoint 22; entrypoints 225, failed 122, counted 787.

Verdicts, before → after: clean 19 → 19, hollow 16 → 16, partial 100 → 103, refused 52 → 41, no-entrypoint 13 → 21.
Entrypoints 182 → 213, failed 115 → 125, counted 384 → 459; the extra entrypoints, failures and counts are Fabric API's
own, which now run in every launch that holds it. The 11 moved verdicts:
- 8 refused → no-entrypoint. Five (Advanced Core Info, Explorify, Geophilic, Player Animation Library, Auth Me) were
  "no fabric entrypoint" or "no Fabric mod for this side" alone; with the real Fabric API in the launch it has
  entrypoints, and the mod itself still adds none. Three (Moog's End Structures, Moog's Voyager Structures, Trek)
  were "requires fabric-resource-loader-v0": the real Fabric API nests that module, as the real loader sees it.
- 3 refused → partial. Cardinal Components API and Emotecraft resolve with the real Fabric API and stop on their
  first counted slf4j logger. Distant Horizons was "no Fabric mod for this side" under Decaf's model; Fabric selects
  it on the server and its server entrypoint stops on the native `zstd` binding.

Eight more keep `refused` with a new first stop. Biomes O' Plenty, Chef's Delight and TS Latent Entity Status are
refused with Fabric's own message for the same missing dependency. Debugify, Spark, LibJF and Respackopts now resolve
(the real Fabric API answers their module dependencies) and stop at Mixin config selection, as Decaf's Mixin
selection rules did before for packs that held Fabric API. Trade Cycling stays hollow, first counted call now Fabric
API's `LifecycleEventsImpl#onInitialize` before its networking one.

### Row 4 after `hotspot-modmeta`

`hotspot-modmeta` (2026-12-09) answers `ModContainer` metadata and origin exactly as Fabric Loader 0.20.1 does, or
counts them ([fabric.md](fabric.md), "ModContainer metadata"). Verdicts were re-run on base d9efe1f1a and on the
branch, both runs in the same session on the same jars (agentbox storage `realpack-modrinth-26.3/jars`). Of the 13
mods whose first stop was row 4:

| Mod | Before | After |
|---|---|---|
| forge-config-api-port | `getMetadata` (then `getId`) | **ran-clean** |
| Villager Names (Serilum) | `getOrigin().toString()` | `PrintWriter(File, Charset)` (file I/O, row 6) |
| Starter Kit (Serilum) | `getOrigin().toString()` | `File#listFiles` (file I/O, row 6) |
| Double Doors, Tree Harvester, Difficulty Lock (Serilum) | `getOrigin().toString()` | `URL#openConnection` (network; refused offline) |
| JamLib, RightClickHarvest | `getMetadata` (then `getId`) | `getVersion` on the loader's own `fabricloader` (gamemodels-r2) |
| REI | `getMetadata` (then `getVersion`) | `getVersion` on `minecraft`'s `BuiltinMetadataWrapper` |
| ping-wheel, Carpet, modernfix (Mixin selection) | `getMetadata` (then `getVersion`) | `getVersion` (gamemodels-r2) |
| servercore (Mixin selection) | `ServiceConfigurationError` <- `getMetadata` | the same `ServiceConfigurationError`, now <- `getVersion` |

So 6 of the 13 leave row 4: one runs clean and five move to file I/O or the network. The other 7 now stop one or two
calls later, at `getVersion`, which `hotspot-gamemodels-r2`'s exact `SemanticVersionImpl` answers. Two other verdicts
changed. vmp-fabric's Mixin selection loops `getAllMods()` calling `getCustomValue`, which is counted (it returns a
`CustomValueImpl` Decaf does not model), so it now stops there instead of at file I/O. It is refused either way.
fabric-api counts one more key (`AbstractModMetadata#getCustomValue`) behind the `getMetadata` it no longer counts,
with the same first stop. The greedy pack keeps 172 mods, up from 171 on the same base: debugify now boots.

### Reproducing

```bash
# in the agentbox (snapshot decaf-dev); PHASES is verdicts,greedy or measure
crates/decaf-hotspot/scripts/fetch_realpack.sh scratch/realpack/jars
python3 tools/hotspot_realpack_bench.py --phase verdicts,greedy,measure --bin "$BIN" --cp "$CP" --facts "$FACTS" \
  --jars scratch/realpack/jars --manifest crates/decaf-hotspot/scripts/realpack.manifest.json \
  --interpreter target/release/examples/pack-memory-slope --sizes 10,32,84,120,168 --reps 3
python3 tools/hotspot_realpack_report.py scratch/realpack-run
```

`realpack.py resolve` rebuilds the manifest from Modrinth's current state (it will pick newer versions);
the committed manifest is what the measurements use.


## Against vanilla Fabric: the real pack

*Measured 2026-12-09 on cytonic (Ryzen 7 3700X, 16 threads, 32 GB, shared with other sessions; load averages below). Decaf is the
`origin/hotspot` `fca5aff28` release binary built in agentbox (`decaf-dev`) and pulled back; real Fabric Loader 0.20.1 runs the real
Mojang 26.3 dedicated server jar, JDK 25.0.4.1 for both, every game-side process under `unshare -rn`. Raw results:
[`realpack-results/vanilla/`](realpack-results/vanilla/); driver: `crates/decaf-hotspot/tools/scale/vanilla/vanilla_realpack.py`.*

**Question.** "Against vanilla Fabric" could only run real Fabric on a synthetic pack of relocated replicas, and it refused 116 of
those 200 jars, so there was no fair 200-mod baseline. The real pack ([Real pack](#real-pack-about-200-distinct-modrinth-fabric-mods),
200 distinct Modrinth mods, pinned by hash) has no replicas. How does Decaf compare on it?

### Bottom line

*Update 2026-12-09: with the real resolver and the jar-reader fix, Decaf resolves the whole settled set, but the one
launch of all 198 is still refused at Mixin config selection; the largest subset that boots is 179 (realpack-r4).
realpack-r5 moves four refused mods to running, but its greedy run keeps 172: once ferrite-core gets past selection, its
counted config write makes later plugins' file reads count (see [On `06595eef6`](#on-06595eef6-realpack-r5)). See
[With the real resolver](#with-the-real-resolver). The numbers in this subsection are from `fca5aff28`.*

**Real Fabric boots 198 of the 200 real mods. Decaf cannot boot that pack at all** (it refuses the whole set at resolve), and the
largest subset it does boot is 170 mods. On the 166 mods both sides run, Decaf runs 171 entrypoints and 124 of them fail. Its mod layer is
2.4–5× faster to ready and uses less memory than the real game, and Sunrise + Decaf, summed, is below vanilla `lowmem` by about
14% at `Done` and 37% at 60 s idle, but the sum is an estimate and the two sides do different work.

Common set = the 166 mods both sides run (Decaf's `greedy.json` set minus the two mods real Fabric refuses). `lowmem` here is
Decaf's profile with the heap ceiling raised to 768 MiB, because 512 MiB is not enough for real mods (see "Things that surprised").

| | Time to ready | RSS at ready MiB | RSS after 60 s idle / end state MiB | Above the 0-mod floor (same flags), at ready |
|---|---:|---:|---:|---:|
| **0-mod floor**, vanilla `lowmem` (Fabric API + probe, `Done`) | 9.2 s | 338.6 | 342.6 | – |
| 0-mod floor, vanilla default flags | 7.7 s | 721.8 | 904.9 | – |
| Vanilla `lowmem` (768 MiB heap), 166 common mods (`Done`) | 40.9 s | 854.5 | 1,165.0 | **+517 MiB**, +31.9 s |
| Vanilla default flags, 166 common mods (`Done`) | 25.2 s | 2,153.0 | 2,674.7 | +1,431 MiB, +17.6 s |
| Vanilla `lowmem` (768 MiB heap), all 198 settled mods | 56.0 s | 1,121.8 | 1,281.6 | +785 MiB, +46.9 s |
| Vanilla default flags, all 198 settled mods | 31.8 s | 2,173.9 | 3,218.3 | +1,452 MiB, +24.1 s |
| **Decaf**, 166 common mods, cold (mods initialised, no game) | 8.5 s | 315.3 (GC-RSS 240.7) | GC-RSS 240.7 | n/a (no Minecraft) |
| Decaf, 166 common mods, warm | 8.0 s | 325.4 (GC-RSS 250.7) | GC-RSS 250.7 | n/a |
| Decaf, all 198 settled mods | **refused at resolve** | – | – | – |
| Decaf, `greedy.json` set (168), cold / warm | 8.1 s / 8.1 s | 320.8 / 324.6 | GC-RSS 246.1 / 249.6 | n/a |
| Decaf, Fabric API alone | 0.7 s | 110.0 | GC-RSS 103.4 | n/a |
| **Sunrise + Decaf, estimated** (sum of two processes, 166 mods) | ~9–12 s (assumed) | **~731–741** | ~731–741 | +394 to +404 MiB |

How to read it, bluntly:

- **Memory: a win on the common set, by a smaller margin than the numbers suggest.** ~735 MiB against vanilla `lowmem`'s 854.5 at
  `Done` (−120 MiB, −14%) and 1,165 after 60 s idle (−430 MiB, −37%); against default flags 2,153 (−66%). The win exists because
  the real pack costs the real game a lot (+517 MiB at `Done`, against +57 MiB for the 84 quiet replicas in the earlier section),
  not because Decaf got cheaper: its mod layer is 315–325 MiB for 166 mods, against 313 MiB for 84 in the earlier section.
  Sunrise alone (415 MiB idle) is already 73 MiB above vanilla's 0-mod `lowmem` floor (342.6), so every MiB of the win comes
  from the mods.
- **Time: a clear win, with a caveat.** Decaf initialises the 166 mods in 8.0–8.5 s; vanilla needs 33.7 s to reach the probe and
  40.9 s to `Done` under `lowmem` (25.2 s with default flags). Vanilla's increment over its own floor is 26.7 s to init; Decaf does
  not do the work behind it (weaving Mixins into Minecraft's classes, running the registries).
- **Fidelity: we lose, and badly.** On the 166 common mods Decaf runs 171 entrypoints and **124 of them fail** (72%), 287 host calls
  are counted rather than answered and 29 are bridge refusals; real Fabric has no failed entrypoint on the same jars. Per mod
  (alone with its required dependencies): of the 198 settled mods, 26 run clean (13%), 12 hollow, 95 partial, 29 have no
  entrypoint, 5 are client-only and **31 are refused**. A mod layer at 315 MiB that runs a quarter of what it was asked to is not
  the same product as a 854 MiB server that runs all of it.
- **Coverage: we lose.** 28 of the 198 mods real Fabric boots cannot be in a Decaf pack (listed below), and Decaf refuses the full
  198-mod set at resolve. Real Fabric refused 2.

### What each side does

The table in [What each side does](#what-each-side-does-read-this-before-any-number) still holds, so no part of this is a like-for-like
whole-process comparison. Decaf-on-HotSpot does not boot Minecraft: Sunrise does, and its cost is **out of scope** of the Decaf rows.
Decaf runs each mod's entrypoints against shims and H4's models, and a call into Minecraft that it cannot answer is **counted, not
answered**: the mod sees a placeholder, and a counted call is not a real answer. Mixins that target game classes are **not woven**
(the real-pack launches weave 2 classes), so a mod's game-side behaviour is absent. An entrypoint that throws is recorded and the launch
continues (`ran-partial`); real Fabric stops the server. Real Fabric loads each mod against the real game, in one JVM, with Fabric
API's 45 nested modules. All of this is why "Decaf is smaller" and "Decaf is faster" are statements about a layer that does less.

### How it was measured

- **Same method as the earlier section:** interleaved repetitions (every rep runs all real-Fabric cells, then all Decaf cells), one
  unrecorded priming launch per cell, **median of 3**, init measured by the probe (`LastInit.java`, a mod depending on every other mod,
  so Fabric runs it last) and `Done` by the driver. Cells show median (min–max). `online-mode=false`, `level-seed=1234`, view distance
  10 (default), no players, one pre-generated world copied fresh into every launch. Flags: `lowmem` is Decaf's profile
  (`-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xms16m -Xmx512m -Xmn8m ... -XX:TieredStopAtLevel=1`); `lowmem768` is the same with
  `-Xmx768m`; `default` is no flags (G1, all compilers, 8 GiB heap here).
- **New here:** every vanilla launch is held 60 s after `Done` before `stop`, and RSS/HWM are sampled at `Done` (read the moment the
  line appears) and at `Done` + 60 s. The Fabric API jar is the pack's own (`0.168.0+26.3`), not the earlier `0.165.2`; the 0-mod floor is that jar plus the
  probe. Decaf runs with a private `HOME` (its rewrite and facts caches), so the other sessions on this machine were not touched.
  Decaf "cold" is an emptied rewrite cache with the facts cache kept (the earlier section's definition); "warm" is the next launch.
  Decaf's time is its report's `timing.total_ms`, its RSS `rss_kib.after_entry`, GC-RSS the RSS after the harness's forced full GC.
- **Versions.** Fabric Loader 0.20.1 and its libraries (`asm` 9.10.1 ×5, `sponge-mixin` 0.17.5+mixin.0.8.7, `mixinextras-fabric` 0.5.5)
  downloaded from `maven.fabricmc.net` and checked against the SHA-256 pins in "Against vanilla Fabric" (all matched). Server jar:
  the local copy of Mojang's `server-26.3.jar`, SHA-256 `d052f14d…679be64`, used locally only. The 200 pack jars from
  `cdn.modrinth.com` per the manifest, sha512-checked, user agent `modpack-fetch/1.0`. No jar and nothing Mojang-derived is committed.
- **Machine and load.** 1-minute load average sampled after each recorded rep, from the tables below: settled-set run 4.6, 4.4, 5.3;
  common-set run 7.9, 6.8, 4.8 (other sessions share cytonic, and my own server JVMs are in those numbers). A difference under ~10% is not a result.
- **Network.** Nothing connected. The vanilla server still *tries* to: after `Done` it runs authlib's Services discovery
  (`discovery.minecraftservices.com`), even with `online-mode=false`, and it fails with `UnknownHostException` because the network
  namespace is empty (loopback only). Mods tried `api.modrinth.com` and `updates.blamejared.com` the same way. A DNS lookup is as far as
  any of it got; the launch does not need the network and nothing was worked around.

### Settling the pack on vanilla

`vanilla_realpack.py settle`: launch all 200 jars, drop the mod the error names, repeat. Three rounds:

| Round | Mods requested | Result | Dropped | Fabric's exact text (truncated) |
|---:|---:|---|---|---|
| 0 | 200 | stops during `main` entrypoints | `krypton` | `Critical injection failure: Redirector onKey$initializeVelocityCipher(ILjava/security/Key;)Ljavax/crypto/Cipher; in krypton.mixins.json:shared.network.pipeline.encryption.ServerLoginPacketListenerImplMixin from mod krypton failed injection check, (0/1) succeeded. Scanned 0 target(s). No refMap loaded.` The log shows the same method already redirected by e4mc, so e4mc is the other half of the conflict. |
| 1 | 199 | stops loading data packs | `justenoughbreeding` | `Failed to parse justenoughbreeding:breeding/friendsandfoes/crab from pack justenoughbreeding` (`Failed to parse either. First: Not a JSON object: [{"item":"friendsandfoes:crab_egg",...`): the pack's recipe JSON is not in 26.3's format. |
| 2 | 198 | **boots** (`Done`) | | Fabric reports **368 mods loaded** (the 198 plus nested jars, 45 of them Fabric API's) |

- **Settled set: 198 of 200** (166 of those are also in Decaf's `greedy.json`; see overlap below). Every other mod loads and runs its entrypoints on real Fabric; there is
  no unmet dependency and no incompatibility error in any round. Real Fabric's own warnings are not failures: for example
  Spawn Animations "recommends" a missing mod, and `openpartiesandclaims` carries an invalid `mixins_temp_disabled` entry.
- The procedure inherits "Fabric reports the first error only" from the earlier section: the settled set is verified to boot, and not guaranteed maximal.
- **Client-only mods.** 12 of the 198 declare `environment: client` and Fabric env-disables them on a dedicated server (they are loaded as
  mods, and their server-side entrypoints and Mixins are skipped): moreculling, enchantment-descriptions, fast-ip-ping, sodium-shadowy-path-blocks,
  particle-rain, sound, imblocker-original, xaeroplus, srdp, auth-me, modmenu, sodium. None caused an error. Decaf's own side check calls a different 5 client-only
  (auth-me, distanthorizons, fast-ip-ping, sodium, sodium-shadowy-path-blocks); Distant Horizons has a server side that real Fabric runs
  (its `DH-` world-generation threads are in the vanilla logs).

### Vanilla numbers

0-mod floor, the 198-mod settled set, and the 166-mod common set, with min–max. `lowmem768` is `lowmem` with `-Xmx768m`. **The 512 MiB `lowmem` heap does not
boot the settled set: 3 of 3 launches reach init (43.8–44.9 s, 799–804 MiB RSS) and die with `OutOfMemoryError: Java heap space`.** 640 MiB reaches `Done` but throws OutOfMemoryError in the log; 768 MiB and 1 GiB boot clean
(single probe launches). On the 166-mod common set 512 MiB reaches `Done` but not cleanly: in the two launches I ran (before stopping that cell) `Done` came at
39.4 and 39.1 s with 869 and 870 MiB RSS, 906 and 907 MiB after 60 s, a Distant Horizons thread threw OutOfMemoryError, and the server never shut down on `stop` (killed at the 600 s limit; `common-lowmem512-partial.json`).
The `lowmem768` common-set launches also hang at shutdown after `Done` (all three killed at the limit, a quirk of `stop` with these mods, not measured).

#### Settled run: 0-mod floor and the 198-mod settled set

##### Real Fabric, `lowmem` JVM flags

| Pack | Boots (of reps) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Idle +60 s RSS MiB | Idle HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 mods (Fabric API + probe only) | 3 of 3 | 44 | 7112 (6915–7304) | 264.1 (264.1–265.2) | 9150 (9140–9314) | 338.6 (338.4–338.7) | 338.6 (338.4–338.7) | 342.6 (341.8–342.9) | 342.6 (341.8–342.9) | 0.32 |
| settled set (198 jars) | 0 of 3 | – | does not boot (3 OutOfMemoryError) | | | | | | | |

##### Real Fabric, `lowmem768` JVM flags

| Pack | Boots (of reps) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Idle +60 s RSS MiB | Idle HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 mods (Fabric API + probe only) | 3 of 3 | 44 | 6982 (6975–7140) | 265.9 (264.6–274.2) | 9051 (8856–9144) | 337.1 (335.3–337.2) | 337.1 (335.3–337.2) | 340.2 (339.1–341.6) | 340.2 (339.1–341.6) | 0.30 |
| settled set (198 jars) | 3 of 3 | 368 | 44873 (44111–46054) | 803.4 (803.3–803.7) | 55962 (55511–57802) | 1121.8 (1118.6–1126.1) | 1121.8 (1118.6–1126.1) | 1281.6 (1277.0–1282.0) | 1281.6 (1277.0–1282.0) | 2.52 |

##### Real Fabric, `default` JVM flags

| Pack | Boots (of reps) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Idle +60 s RSS MiB | Idle HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 0 mods (Fabric API + probe only) | 3 of 3 | 44 | 6017 (5881–6357) | 603.8 (602.2–629.6) | 7650 (7605–8080) | 721.8 (717.5–736.7) | 721.8 (717.5–736.7) | 904.9 (853.9–941.3) | 904.9 (853.9–941.3) | 0.23 |
| settled set (198 jars) | 3 of 3 | 368 | 24801 (24671–25021) | 1471.0 (1468.4–1500.2) | 31751 (31293–31797) | 2173.9 (2091.0–2180.6) | 2173.9 (2091.0–2180.6) | 3218.3 (3205.7–3358.9) | 3218.3 (3205.7–3358.9) | 1.55 |

load averages (1/5/15 min) after each repetition: [[4.6, 4.6, 4.2], [4.4, 4.7, 4.4], [5.3, 5.6, 4.9]]

#### Common-set run: the 166 mods both sides run

##### Real Fabric, `lowmem768` JVM flags

| Pack | Boots (of reps) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Idle +60 s RSS MiB | Idle HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| common set (166 jars) | 3 of 3 | 264 | 33715 (32955–33942) | 676.9 (676.6–677.2) | 40949 (39999–41099) | 854.5 (852.4–881.8) | 854.5 (852.4–881.8) | 1165.0 (1163.2–1171.1) | 1165.0 (1163.2–1171.1) | 1.25 |

##### Real Fabric, `default` JVM flags

| Pack | Boots (of reps) | Fabric mods loaded | Init ms | Init RSS MiB | Done ms | Done RSS MiB | Done HWM MiB | Idle +60 s RSS MiB | Idle HWM MiB | Server's own Done s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| common set (166 jars) | 3 of 3 | 264 | 19816 (19659–26171) | 1464.0 (1437.7–1549.4) | 25235 (24883–31222) | 2153.0 (2038.8–2257.6) | 2153.0 (2038.8–2257.6) | 2674.7 (2532.6–2820.4) | 2674.7 (2532.6–2820.4) | 1.05 |

load averages (1/5/15 min) after each repetition: [[7.9, 9.4, 7.3], [6.8, 6.6, 6.7], [4.8, 6.2, 6.8]]

**Where the extra 300 MiB after `Done` comes from is not attributed.** Vanilla grows 854 → 1,165 MiB (`lowmem768`) and 2,153 → 2,675 MiB (default) in the 60 s after `Done`. It is not Distant Horizons: one launch each of the
common set without it gives 1,150 and 2,625 MiB at +60 s (`result-nodh.json`, n=1). The game is loading spawn chunks, mods are running their first ticks and JIT is warming; I did not split it further. The 60 s figure is one point on a curve that is still rising
(`VmHWM` equals `VmRSS` at both sample points, so RSS only grew).

### Decaf numbers

Decaf's census uses the harness's columns (`ep / failed / counted / refused` = entrypoints run, failed, counted host calls, bridge refusals). Every launch that boots is `ran-partial`. Decaf's rewrite cache is off past ~150 real mods
(`MAX_CLOSURE = 256`), which is why warm is no faster than cold (the real-pack section's finding, unchanged).

- **The settled set is refused, in all 6 launches, at resolve:** `Fabric's mod resolver would decide equal-version copies of com_ibm_async_asyncutil; Decaf cannot prove its byte tie-break`.
  c2me-fabric and vmp-fabric each bundle `asyncutil-0.1.0` at the same version; real Fabric picks one, Decaf has no proof of which and stops the whole launch.
- **Decaf's largest bootable set on this base** (the harness's greedy phase over the settled set, `greedy-settled.json`): **170 of 198**. 28 mods cannot be in a pack that boots. The committed
  `greedy.json` set (from an older base) is 168. They differ by six mods: the new set also keeps debugify, fusion-connected-textures, smartbrainlib and zconfig, and lacks justenoughbreeding and krypton (real Fabric refuses those two).
- **Overlap with vanilla's settled set.** `greedy.json` ∩ settled = **166** (the common set); settled only = **32** (real Fabric runs them, `greedy.json` does not); `greedy.json` only = **2** (justenoughbreeding and krypton, which real Fabric refuses).
  Of the 32, this binary's fresh greedy keeps 4 (debugify, fusion-connected-textures, smartbrainlib, zconfig) and drops 28, by the harness's own cause groups: 11 Mixin config selection refused on a loader, game or JDK member (for example axiom, ferrite-core, lithium, spark, vmp-fabric),
  4 file I/O, 4 a strict-JSON `fabric.mod.json` (BCLib, BetterEnd, BetterNether, WorldWeaver: one shared jar), 3 the resolver's Fabric API dependency proofs (simple-voice-chat, worldedit, trade-cycling), 3 dropped with a refused dependency (rechiseled, respackopts, snow-real-magic),
  one equal-version tie-break (c2me, `exp4j`), one missing Fabric API module ids (emotecraft) and one "missing `fabric.mod.json`" (dungeons-and-taverns). Per-mod reasons are in `greedy-settled.json`.
  *Correction 2026-12-09:* that last one was Decaf's own bug, not the jar. `dungeons-and-taverns-6.2.0.jar` has a `fabric.mod.json`, listed after 32 MiB of data, and Decaf's jar
  reader read it and then dropped it against its shared 32 MiB resource total. Fixed on `hotspot-realpack-meta32`; see [With the real resolver](#with-the-real-resolver).

| Pack | Cache | Launches ok | Total ms | Resolve ms | Entrypoints ms | RSS after entrypoints MiB | GC-RSS MiB | Peak RSS MiB | ep / failed / counted / refused |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| fabric-api alone | cold | 3 of 3 | 674 (660–736) | 136 (134–146) | 180 (164–191) | 110.0 (110.0–110.3) | 103.4 (103.3–103.6) | 111.4 (111.2–111.4) | 18 / 18 / 18 / 0 |
| fabric-api alone | warm | 3 of 3 | 674 (630–706) | 131 (128–146) | 176 (156–186) | 110.0 (109.9–110.0) | 103.4 (103.2–103.4) | 111.3 (111.2–111.4) | 18 / 18 / 18 / 0 |
| settled set (198) | cold | 0 of 3 | refused at resolve: Fabric's mod resolver would decide equal-version copies of com_ibm_async_asyncutil; Decaf cannot prove its byte tie-break | | | | | | |
| settled set (198) | warm | 0 of 3 | refused at resolve: Fabric's mod resolver would decide equal-version copies of com_ibm_async_asyncutil; Decaf cannot prove its byte tie-break | | | | | | |
| greedy.json set (168) | cold | 3 of 3 | 8118 (7722–8310) | 2998 (2966–3159) | 3952 (3824–4293) | 320.8 (320.2–327.6) | 246.1 (245.5–252.6) | 328.1 (322.4–330.1) | 174 / 125 / 300 / 30 |
| greedy.json set (168) | warm | 3 of 3 | 8100 (8049–8147) | 3133 (3027–3135) | 4010 (3972–4032) | 324.6 (324.1–328.2) | 249.6 (249.6–253.5) | 330.4 (326.7–331.1) | 174 / 125 / 300 / 30 |
| common set (166) | cold | 3 of 3 | 8465 (8231–8589) | 3234 (3148–3292) | 4180 (4101–4181) | 315.3 (313.4–321.1) | 240.7 (238.4–246.6) | 322.7 (320.9–328.9) | 171 / 124 / 287 / 29 |
| common set (166) | warm | 3 of 3 | 7980 (7949–8081) | 3044 (3019–3065) | 3970 (3846–4077) | 325.4 (320.7–326.0) | 250.7 (246.2–251.1) | 328.1 (322.9–333.5) | 171 / 124 / 287 / 29 |

(The `fabric-api`, `settled` and `greedy.json` rows are from the settled run; the `common` rows from the common-set run, where Decaf ran interleaved with vanilla.)


Per-mod verdicts (each mod with its required dependencies, minus the dependencies alone; the same harness phase as the real-pack section, run on the settled set with this binary; `verdicts-settled.json`):

| Verdict | 198 settled | 166 common |
|---|---:|---:|
| clean | 26 | 26 |
| hollow | 12 | 11 |
| partial | 95 | 91 |
| refused | 31 | 7 |
| no entrypoint (library or Mixin-only) | 29 | 26 |
| client-only (skipped on a server) | 5 | 5 |

The 31 refused, by first-stop group: 13 Mixin config selection, 9 missing dependency (Fabric API module ids and mods that need them), 4 file I/O, 5 other (strict-JSON parse, Decaf's dropped `fabric.mod.json` in dungeons-and-taverns (see the correction above), resolver proofs); the first stop of each is in the JSON.
The common set has far fewer refusals because the greedy procedure removes the refused mods by construction.

### Steady-state RSS

- **Vanilla, `Done` + 60 s idle** (RSS = HWM in every cell): `lowmem768` **1,165 MiB** common set / **1,282 MiB** all 198; default flags **2,675 / 3,218 MiB**; 0-mod floor 343 (`lowmem`) / 905 (default).
- **Decaf, end state.** A Decaf launch runs the mods' entrypoints and exits, so it has no idle. Its end state is the RSS after a forced full GC and heap trim at the end of the launch: **240.7 MiB cold / 250.7 MiB warm** (common set), 246.1 / 249.6 (`greedy.json`), against the 315–325 MiB right after the entrypoints.
  Sunrise's idle (415.5 MiB) is from "Sunrise's own footprint".

### The bottom line against vanilla `lowmem`, with Sunrise

Same shape as the earlier "Bottom line", same caveat: **Sunrise + Decaf is a sum of two separately measured processes** (Sunrise: engine process, no mods, idle at Done + 60 s, from a different engine revision, 7a48935; Decaf: its own process, after entrypoints). Decaf inside Sunrise will not cost
exactly its standalone number, and neither process includes the other's mods or Mixins.

| MiB RSS | At ready | After 60 s idle |
|---|---:|---:|
| Vanilla Fabric, 166 mods, `lowmem` (768 MiB heap) | 854.5 | 1,165.0 |
| Vanilla Fabric, 166 mods, default flags | 2,153.0 | 2,674.7 |
| Sunrise alone, no mods | ~459.6 (Done + 1 s) | **~415.5** (peak 487.4) |
| Decaf's 166-mod layer, after entrypoints | 315.3 (cold) to 325.4 (warm) | GC-RSS 240.7 to 250.7 |
| **Sunrise + Decaf (sum, assumed)** | **~731 to 741** (using after-entrypoints RSS) | **~656 to 666** (using GC-RSS) |

- Against `lowmem` vanilla at `Done`: ~735 against 854.5, **14% lower** (about 120 MiB). Against its 60 s idle: 37% lower (about 430 MiB) if you compare Sunrise's idle with vanilla's idle, and
  that is the generous comparison: Sunrise ran no mods, an empty world and no ticks of mod code, while the vanilla number includes the 166 mods working.
- Against default flags: **66% lower** at `Done`, 72% at idle. Default is not the honest bar (Decaf's own profile is `lowmem`), but it is what `java -jar` does.
- This **reverses the earlier verdict** (625 against 396 MiB, 1.6× worse) because the baseline changed, not Decaf: vanilla with 84 quiet replicas needed +57 MiB over its floor at `Done`; vanilla with the real pack needs +517 MiB at `Done` and +825 MiB after 60 s idle (`lowmem768`), while Decaf's layer stayed about 315 MiB. Decaf wins by what real mods cost the real game, on mods it mostly cannot run.
- Time: vanilla needs 40.9 s (`lowmem`) or 25.2 s (default) to `Done`; Decaf's mod layer needs 8.0–8.5 s and Sunrise a few seconds, so ~9–12 s (not measured together). That is the larger win: about 2× to 4.5×.
- Sunrise alone is 73 MiB above vanilla's 0-mod `lowmem` floor, so with no mods we lose. Where the lines cross as mods are added was not measured.

### Things that surprised

- **Real Fabric boots the real pack almost whole** (198 of 200, two drops), where it refused 116 of 200 replicas. The old "no fair 200-mod baseline" was entirely the replicas' fault.
- **`lowmem`'s 512 MiB heap is not enough for real Minecraft with 198 real mods** (OutOfMemoryError at init, 3 of 3), while the earlier 84 replicas fit with room. 768 MiB is the smallest that boots clean of those I tried.
  Under `lowmem` the 198-mod server takes **44.9 s to init and 56 s to `Done`** (C1 only, serial GC), against 24.8 s and 31.8 s with default flags (but 1.4 GiB / 2.2 GiB of RSS at init / `Done`).
- **Decaf's blocker on the full pack is not a mod, it is the resolver:** two jars bundling the same nested library at equal versions stop the whole launch. Fixing that tie-break lets the other 28 mods be tried; most of them stop at Mixin selection and file I/O, the causes in the real-pack section.
- Vanilla's RSS grows ~300 MiB in the minute after `Done` and does not obviously settle; the idle figure depends on how long you wait.
- Distant Horizons runs server-side in vanilla (LOD generation threads), and Decaf calls it client-only and skips it.
- The vanilla `stop` command did not shut the common-set server down in either `lowmem` flavour (killed at the timeout after `Done`); not investigated, and it did not affect any recorded number (all are taken before `stop`).

### With the real resolver

*Branch `hotspot-realpack-meta32`, on `hotspot` at `77554f63b` (the real resolver merged) plus the jar-reader fix below.
agentbox `standard-4`, `decaf-dev`, H3's pinned shims, the same pinned jars, 2026-12-09. Untimed: one launch, then the
harness's `verdicts` and `greedy` phases on the settled set (`vanilla_realpack.py verdicts|greedy`). Raw results:
`vanilla/report-settled-real-resolver.json`, `vanilla/verdicts-settled-real-resolver.json`,
`vanilla/greedy-settled-real-resolver.json`.*

**The resolve blocker is gone.** Fabric Loader 0.20.1's own selection (`RealResolver`) resolves the settled 198: 186 roots
and 177 nested jars, every nested entry certain. It takes `com_ibm_async_asyncutil 0.1.0` from c2me in 5 of 5 runs, so the
equal-version copies that stopped the `fca5aff28` launch are Fabric's decision now, not Decaf's.

**The next stop was Decaf's own bug.** The launch then refused at `load` with `Metadata("missing fabric.mod.json")`, on
`dungeons-and-taverns-6.2.0.jar`. That jar has a `fabric.mod.json`, listed after 32 MiB of data. The jar reader exempts
loader metadata from its shared 32 MiB resource total at the size check but not where it stores the bytes, so it read the
document and dropped it. Every earlier real-pack run that reports dungeons-and-taverns as "missing `fabric.mod.json`"
(`greedy*.json`, `verdicts*.json`, here and in `vanilla/`) has that wrong; each carries a `note` on the entry. With the store
fixed the document is kept. Its size stays bounded: the declared size must be at most 4 MiB, the zip reader fails past the
declared size, and a name appears once.

**The settled set resolves, but the one launch does not boot.** *Corrected in realpack-r4:* this paragraph first said
all 198 mods load and their entrypoints run. That was wrong. The report has `booted: false`: Mixin config selection was
refused, so no entrypoint ran. Its 229 is the number of entrypoints the pack *declares*, not the number that ran. The
launch, for the record:

| Entrypoints declared | Failed | Counted host calls | Bridge refusals | Total ms | RSS after entrypoints MiB | Peak RSS MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 229 (none ran) | 2 | 44 | 1 | 8,013 | 294.0 | 439.3 |

- The two failures are what stopped it. Worldweaver's `CherryFoliagePlacerMixin` used a counted `IntProviders#codec`,
  and Mixin config selection was refused on a config plugin's counted slf4j logger. The refusal is
  `MethodHandles#privateLookupIn`.
- Time and RSS are from one untimed agentbox launch; do not compare them with the cytonic tables above.

**Per-mod verdicts** (each mod with its required dependencies, minus the dependencies alone; same grouping as the table above):

| Verdict | 198 settled, `fca5aff28` | 198 settled, this branch |
|---|---:|---:|
| clean | 26 | 16 |
| hollow | 12 | 21 |
| partial | 95 | 100 |
| refused | 31 | **24** |
| no entrypoint (library or Mixin-only) | 29 | 34 |
| client-only (skipped on a server) | 5 | 3 |

The 24 refused, by first-stop group: 14 Mixin config selection, 4 other Mixin, 3 missing dependency, 3 file I/O. Most of
the other moves are the base, not this fix: `fca5aff28` predates the real resolver, `hotspot-modmeta` and the strict-JSON
reader change, so the BCLib family no longer refuses at parse, several data-only mods read as no-entrypoint instead of
refused, and several clean mods now count an slf4j or file call and read as hollow or partial. Dungeons and Taverns moves
from refused to no-entrypoint (it has no entrypoint).

**Largest greedy-bootable subset: 175 of 198** (was 170). Kept now: dungeons-and-taverns, emotecraft, simple-voice-chat,
trade-cycling and worldedit; none lost. The 23 that cannot be in a pack that boots: 16 stop at Mixin config selection (for
example axiom, c2me, ferrite-core, lithium, spark, vmp-fabric), 4 at worldweaver's Mixin (bclib, betterend, betternether,
worldweaver), and 3 go with a refused dependency (rechiseled, respackopts, snow-real-magic).

#### On `fb1acc3ca` (realpack-r4)

*Branch `hotspot-realpack-r4`: `hotspot` at `fb1acc3ca` (fileio r9; the slf4j binding answering slf4j and `LogUtils`
with the game's real Log4j; gamemodels r2's exact game-object models and exact-shim allow-list) plus one fix, below.
Same agentbox host class, same pinned jars and shims, 2026-12-09, untimed. "Base" is `fb1acc3ca` alone, measured the
same day; the `1035d0de5` column is the same run on the base before gamemodels r2. Both sides were run again on
`889a45c73` (fileio r10), the branch's final base: every verdict, count, first stop and greedy set is identical, base and
fix alike, so fileio r10 moved nothing here. Raw results, from that run: `vanilla/verdicts-settled-r4.json`,
`vanilla/greedy-settled-r4.json`, `vanilla/report-settled-r4.json`.*

**The bases answered two clusters.** On `1035d0de5` the config plugins that stopped on a counted slf4j `getLogger` get
the game's real logger: Lithium is kept (175 → 176) and eleven more verdicts are clean (16 → 27). On `fb1acc3ca`
gamemodels r2 answers `Version` exactly, so ModernFix (mvus) gets past selection (176 → 177); three clean mods now
read partial on newly counted game-model calls. The plugins of four mods (Spark, Not Enough Crashes, c2me, Do a Barrel
Roll) then stopped on the next call: `MixinEnvironment#getActiveTransformer()`, which `LibraryPolicy` counted.

**The fix: a config plugin may register a transformer extension.** That is the pack's one use of Mixin's transformer:
`onLoad` takes the active transformer, checks it is an `IMixinTransformer` whose registry is `Extensions`, and adds an
`IExtension`. `getActiveTransformer()`, `IMixinTransformer#getExtensions()` and `Extensions#add(IExtension)` now pass,
by exact owner, name and descriptor. Each answers the real object. Decaf runs sponge-mixin 0.17.5, the build Fabric
Loader 0.20.1 ships, and its transformer makes itself the active one as on Knot. `MixinProcessor.select` runs the
plugins' `onLoad` before `Extensions.select` in both. Every other member of the transformer and of the registry still
counts ([mixin.md](mixin.md), "The sandbox around Mixin"). The interpreter's own copy of `onLoad` still counts the call
once: its host calls are seen twice, and it has no transformer to answer. So Spark reads as hollow, not clean.

| Settled 198 | `77554f63b` + meta32 | `1035d0de5` | `fb1acc3ca` | realpack-r4 |
|---|---:|---:|---:|---:|
| clean | 16 | 27 | 24 | 24 |
| hollow | 21 | 20 | 20 | 21 |
| partial | 100 | 91 | 95 | 96 |
| refused | 24 | 23 | 22 | **20** |
| no entrypoint | 34 | 34 | 34 | 34 |
| client-only | 3 | 3 | 3 | 3 |
| **largest greedy-bootable subset** | 175 | 176 | 177 | **179** |

Spark (refused → hollow) and Not Enough Crashes (refused → partial; its entrypoint then fails on its own null
`NecPlatform.instance()`) are kept now, and nothing is lost. c2me and Do a Barrel Roll get past the transformer and stop
further on, in MixinSquared: c2me on `Field#setAccessible` into Mixin's internals, which Decaf refuses (`setAccessible`
needs a mod class), Do a Barrel Roll on a counted `EntrypointContainer#getEntrypoint()`.

**The one launch of all 198 still does not boot** (`booted: false`). Selection now stops at kiwi's config plugin (kiwi
alone stops the same way) on a counted `File#listFiles(FileFilter)`, and worldweaver's Mixin still fails as before.
229 entrypoints are declared and none ran.

**The 19 that cannot be in a pack that boots**, ranked by how many each cluster would unblock:

| Cluster | Mods | Whose |
|---|---|---|
| Fabric Loader API models: `getCustomValue(s)` (`CustomValue`), the legacy `net.fabricmc.loader.FabricLoader.INSTANCE`, `EntrypointContainer#getEntrypoint` | ferrite-core, vmp-fabric, supermartijn642s-core-lib, rechiseled (needs supermartijn642s-core-lib), do-a-barrel-roll | unowned since gamemodels r2 merged; each needs a new exact model of the loader's objects, not a policy change |
| `IntProviders#codec` in worldweaver's `CherryFoliagePlacerMixin` | bclib, betterend, betternether, worldweaver | gamemodels (codec carriers, the next round) |
| JDK file I/O in a config plugin: `File#listFiles`, `Files#newInputStream` | kiwi, packet-fixer, zfastnoise, snow-real-magic (needs kiwi) | fileio: fixed in round 11 (below) |
| Reflection or module access into a library: `Field#setAccessible`, `MethodHandles#privateLookupIn`, `Module#addReads` | c2me, axiom, subtle-effects, servercore | refused by design: no exact answer |
| `System.getLogger` | libjf, respackopts (needs libjf) | not fixed: the server's `System.LoggerFinder` answer is not modelled yet |

*Update, fileio round 11 (`hotspot-fileio-r11`, docs/hotspot/sandbox.md "Directory listings" and "Config plugins
and the file model"):* the four mods' config-plugin file I/O no longer stops selection. Each launched alone with its
required dependencies (zfastnoise with Fabric API, which its entrypoint needs):

| Mod | realpack-r4 stop | Round 11 |
|---|---|---|
| kiwi | refused at selection: counted `File#listFiles(FileFilter)` on the missing `kiwipacks` | listing answered (`null`); next stop at selection: a counted `AbstractModMetadata#getCustomValue` (Fabric Loader API cluster) |
| snow-real-magic | the same as kiwi (it needs kiwi) | the same as kiwi |
| packet-fixer | refused at selection: the interpreter's shadow run of its plugin counted the write-open under its unclosed reader, set the epoch, and the JVM's `InputStream#read` on a counted `newInputStream` refused | past selection, runs (hollow: its one entrypoint class's load is counted, H5a) |
| zfastnoise | refused at selection: night-config's `newBufferedWriter(WRITE, CREATE, TRUNCATE_EXISTING)` counted on HotSpot | past selection; stops further on in Fabric API's `BiomeModifiersImpl` (a counted `ExtraCodecs#idResolverCodec`, the codec-carrier cluster) |

**The one launch of all 198 still does not get past selection**, and kiwi's `listFiles` is still the selection stop,
but no longer because of file I/O: it is counted because the epoch is already set. In the 198 the epoch comes from
worldweaver's `CherryFoliagePlacerMixin`, whose bootstrap injector counts `IntProviders#codec(II)` (gamemodels) before
the JVM starts; without the worldweaver cluster (194 mods), from a counted `AbstractModMetadata#getCustomValue` early in
the JVM's own selection (Fabric Loader API). Either way the next fixes are those two clusters, not fileio.

*Update, fileio round 11b (`hotspot-fileio-r11` on `hotspot` at `69417ef6e`, realpack-r5b merged; 200-pack greedy
phase only, untimed; raw result `greedy-r11b.json`):* realpack-r5 answers `getCustomValue`, so ferrite-core's config
plugin got as far as saving its config: `props.load(Files.newInputStream(p))` (a stream it never closes), then
`Files.write(p, lines)`. That write was counted and set the epoch, and the greedy run fell from 181 to 174
(`greedy-r5.json`, `greedy-r5b.json`). Round 11b models `Files.write(Path, Iterable, ..)` and lets a whole-file write go
ahead over a file only readers hold (rule 4, [sandbox.md](sandbox.md)). **Greedy keeps 185** (the same set on a
throwaway merge with realpack-r5 alone):

- against realpack-r5b's 174, the ten mods lost behind ferrite-core are back (controlify, debugify,
  fusion-connected-textures, ksyxis, lithium, modernfix-mvus, neruina, notenoughcrashes, spark,
  supermartijn642s-core-lib), plus rechiseled, which needs supermartijn642s-core-lib; nothing is lost;
- against realpack-r4's 181, ferrite-core, libjf, respackopts, supermartijn642s-core-lib and rechiseled are gained, and
  distanthorizons is lost. That is not fileio: distanthorizons' config plugin calls a counted
  `ThreadPoolExecutor#execute` (tier Other, so it sets the epoch) before ferrite-core's plugin, so ferrite-core's
  `Files#newInputStream` is counted and its `InputStream#read` refused at selection. Greedy adds ferrite-core first, so
  distanthorizons is the mod dropped. Each alone boots.
- vmp-fabric now gets past its config file (`Files.newOutputStream(p, CREATE, TRUNCATE_EXISTING)`, answered since
  round 11; its `Properties.store` is counted on both runtimes, since it writes the host clock). Launched with its
  dependencies, it stops in Mixin selection on log4j: `instanceof LoggerContext` on a counted
  `LogManager#getContext(Z)`. In the greedy pack it stops earlier, on a counted `CustomValue#getType` (Fabric Loader
  API). Neither is fileio.

### counted-members

*Measured on `hotspot` at `213e34230` (2026-12-11, agentbox `standard-4`, pinned 200-mod Modrinth 26.3 pack and 198-mod settled subset, production shims `70d9b323f/fabric.tgz`, Fabric Loader `0.20.1`). Every mod was launched alone with its dependency closure, and both the 200-mod pack and 198-mod settled pack were run through the greedy bootable subset search plus a full launch of the kept subset.*

#### Baseline totals on `213e34230`

| Metric | 200-mod pack | 198-mod settled |
|---|---:|---:|
| Per-mod `ran-clean` | 24 | 24 |
| Per-mod `ran-hollow` | 26 | 26 |
| Per-mod `ran-partial` | 100 | 98 |
| Per-mod `refused` | 28 | 28 |
| Per-mod `no-entrypoint` | 22 | 22 |
| **Greedy kept** | **188 / 200** | **186 / 198** |
| Greedy dropped | 12 | 12 |
| Kept launch entrypoints / failed | 197 / 112 | 194 / 110 |
| Kept launch total counted calls | 1000 | 997 |
| Kept launch bridge refusals | 41 | 40 |

The two mods omitted by `settle.json` (`justenoughbreeding`, `krypton`) are both `ran-partial` and kept in the 200-mod greedy pack, so both packs drop the exact same 12 mods: `c2me-fabric`, `distanthorizons`, `servercore`, `vmp-fabric`, `betterend`, `axiom`, `betternether`, `subtle-effects`, `do-a-barrel-roll`, `zfastnoise`, `bclib`, `worldweaver`.

#### Ranked counted and refused members: JDK-library & Fabric-loader-API lane

Ranked by how many mods each member stops as the **first failure or refusal** (alone or in the greedy pack), then by greedy kept-launch hits and hollow counts:

| Rank | Member / stop | Stops (alone / greedy) | Greedy kept hits | Mod(s) | Decision |
|---:|---|---:|---:|---|---|
| 1 | `net/fabricmc/loader/impl/discovery/BuiltinMetadataWrapper#getVersion()Lnet/fabricmc/loader/api/Version;` | 2 / 0 | 2 | `carpet`, `rei` | **Model exactly**: pass `selection.builtins` (`minecraft` `26.3`, `java` `25`) into exact Fabric state (`SemanticVersionImpl`, `getType` `"builtin"`, `getDescription` `""`, `getEnvironment` `UNIVERSAL`, `getName` `"Minecraft"` for `minecraft`; `java` `getName` stays counted because `ModDiscoverer.createJavaMod` reads host `java.vm.name`). |
| 2 | `java/lang/System#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;` | 2 / 0 | 2 | `fancymenu`, `krypton` (+1 counted in `c2me-fabric`) | **Leave counted**: mutates JVM-global system properties (`fancymenu.afma.temp_dir`, `io.netty.allocator.maxOrder`); `REFUSED_AT_RETURN` pins refusal at return (`parity.md`). |
| 3 | `java/lang/invoke/MethodHandles#privateLookupIn(Ljava/lang/Class;Ljava/lang/invoke/MethodHandles$Lookup;)Ljava/lang/invoke/MethodHandles$Lookup;` | 2 / 2 | 0 (dropped) | `axiom`, `subtle-effects` | **Pass through (exact-class & exact-member `GUARD`)**: allowed only on the four real parent-loaded `sponge-mixin` classes (`Extensions`, `TargetClassContext`, `MixinInfo`, `MixinInfo$State`, pinned by `MixinBootstrap`'s `CodeSource`), with subsequent `Lookup` operations gated to exact listed members (`sandbox.md`, "Reflection and module reads"); shims, stand-ins, JDK, and `decaf.rt` stay refused. |
| 4 | `java/lang/reflect/Field#setAccessible(Z)V` | 2 / 1 | 0 (dropped) | `c2me-fabric`, `do-a-barrel-roll` | **Pass through (exact-member `GUARD`)**: allowed only on exact listed fields/methods of the four real parent-loaded `sponge-mixin` classes (read-only except `Extensions#activeExtensions`, pinned by `CodeSource`; `sandbox.md`, "Reflection and module reads"); every other member, shim, stand-in, JDK, and `decaf.rt` stays refused. |
| 5 | `net/fabricmc/loader/impl/metadata/AbstractModMetadata#getCustomValue(Ljava/lang/String;)Lnet/fabricmc/loader/api/metadata/CustomValue;` (`CustomValue#getType` et al.) | 0 / 1 | 0 (dropped) | `vmp-fabric` (greedy drop) | **Model exactly**: all six `CustomValueImpl$*` final classes are in `shims.jar`; model all 6 types, singletons (`BOOLEAN_TRUE`, `BOOLEAN_FALSE`, `NULL`), exact `ClassCastException` / `IndexOutOfBoundsException`, real JDK unmodifiable `Map` (`getCustomValues()`) and unmodifiable iterators (`CvObject`/`CvArray`). |
| 6 | `net/fabricmc/loader/api/FabricLoader#getRawGameVersion()Ljava/lang/String;` | 1 / 0 | 1 | `veinminer` | **Model exactly**: `MinecraftGameProvider.getRawGameVersion()` returns `"26.3"` (both `api/FabricLoader` and legacy `FabricLoader`). |
| 7 | `net/fabricmc/loader/api/FabricLoader#invokeEntrypoints(Ljava/lang/String;Ljava/lang/Class;Ljava/util/function/Consumer;)V` | 1 (hollow) / 0 | 1 | `mru` | **Model exactly**: rewrite both API and legacy owners to `Entrypoints.invokeEntrypoints`, matching 0.20.1 `FabricLoaderImpl.invokeEntrypoints` bytecode (early return if absent, `getEntrypointContainers`, `ExceptionUtil.gatherExceptions` wrapping). |
| 8 | `DefaultLanguageAdapter` static-field entrypoint (`Class::FIELD`) | 1 / 0 | 0 | `cardinal-components-api` (`StaticItemComponentPlugin::INSTANCE`) | **Model exactly**: match 0.20.1 `DefaultLanguageAdapter.create` bytecode for static fields (non-static / ambiguous / unassignable / inaccessible checks). |
| 9 | `java/nio/charset/CharsetDecoder#onMalformedInput(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetDecoder;` (and `CharsetDecoder` transcoding/config) | 1 / 0 | 0 (2 per-mod) | `travelersbackpack`, `open-parties-and-claims` | **Pass through (guarded)**: pure JDK `CharsetDecoder` methods on boot-loader receiver (`receiver.getClass().getClassLoader() == null`); `<init>` stays `REFUSE`, mod subclasses stay counted. |
| 10 | `com/google/common/util/concurrent/ThreadFactoryBuilder#<init>()V` (and builder methods) | 1 / 0 | 1 refusal | `cicada` | **Pass through (exact-class allow-list)**: `public final` Guava builder; `<init>`, `setNameFormat` (`Locale.ROOT`), `setDaemon`, `setPriority`, `setUncaughtExceptionHandler`, `setThreadFactory`, `build()` start zero threads. Returned `ThreadFactory#newThread` stays `GUARD` (counted on direct call); `Executors.newFixedThreadPool` stays `MODEL` (`InlineExecutor`). |
| 11 | Pre-Java-7 (`major=50`) classfile rewritten with `invokedynamic` (`ClassFormatError: constant tag 15`) | 1 / 0 | 0 | `glitchcore` (`typetools-0.6.3.jar` `TypeResolver`) | **Fix in `ModClassLoader.rewriteClass`**: bump `majorVersion < 51` to `51, 0` and regenerate stack maps for all code-bearing methods when transforming (verified `typetools` has zero `jsr`/`ret`). |
| 12 | `java/lang/Module#addReads(Ljava/lang/Module;)Ljava/lang/Module;` | 1 / 1 | 0 (dropped) | `servercore` | **Pass through (exact-module `GUARD`)**: allowed only when both receiver and argument are the mod loader's own unnamed module (a no-op in JDK 25 matching Fabric Knot; `sandbox.md`, "Reflection and module reads"); named modules, shims, parent/JDK modules, and `addOpens`/`addExports` stay refused. |
| 13 | `org/apache/logging/log4j/LogManager#getContext(Z)Lorg/apache/logging/log4j/spi/LoggerContext;` | 1 / 0 | 0 (dropped) | `vmp-fabric` (alone) | **Leave counted**: `AsyncAppenderBootstrap.boot()` casts to `log4j.core.LoggerContext`, reads `AbstractConfiguration`, and rewrites root appenders into background `AsyncAppender` threads (`log4j-core` is `COUNT`). |
| 14 | `java/lang/invoke/LambdaMetafactory#metafactory(...)` | 1 / 0 | 1 refusal | `worldedit` | **Leave refused**: synthesizes hidden classes bypassing `ModClassLoader`/`Rewrite`. |
| 15 | `java/net/ServerSocket#<init>(I)V` | 1 / 0 | 1 refusal | `libjf` | **Leave refused**: opens a host listening socket. |
| 16 | `java/net/URL#openConnection()Ljava/net/URLConnection;` | 1 / 0 | 1 | `collective` | **Leave counted**: opens a host network connection. |
| 17 | `java/time/LocalTime#now()Ljava/time/LocalTime;` | 1 / 0 | 1 | `controlify` | **Leave counted**: reads ambient host wall clock and timezone. |
| 18 | `java/util/concurrent/CompletableFuture#runAsync(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)Ljava/util/concurrent/CompletableFuture;` | 1 / 0 | 1 | `prickle` | **Leave counted**: spawns async background work (HTTP update check). |
| 19 | `java/util/concurrent/CompletableFuture#supplyAsync(Ljava/util/function/Supplier;)Ljava/util/concurrent/CompletableFuture;` | 1 / 0 | 1 | `better-stats` | **Leave counted**: spawns async background work (HTTP API check). |
| 20 | `java/util/Properties#store(Ljava/io/OutputStream;Ljava/lang/String;)V` (and `Writer` overload) | 1 (hollow) / 0 | 3 | `scalablelux`, `packet-fixer`, `naturalist` (+`vmp-fabric`) | **Leave counted**: writes `#` + `new Date().toString()` (host wall clock & timezone). |
| 21 | `java/util/concurrent/ThreadPoolExecutor#execute(Ljava/lang/Runnable;)V` | 0 / 1 (epoch cascade) | 0 (dropped) | `distanthorizons` (`DhLogger.<clinit>`) | **Leave counted (design report below; not built this round)**: submits infinite ticker `runTickerLoop()`. |
| 22 | `java/util/concurrent/ScheduledThreadPoolExecutor#setExecuteExistingDelayedTasksAfterShutdownPolicy(Z)V` & `#setRemoveOnCancelPolicy(Z)V` | 0 / 0 | 2 | `jei` | **Pass through (exact-class `GUARD`)**: pure volatile boolean policy accessors on exact `ScheduledThreadPoolExecutor.class` (start zero threads; mod subclasses stay counted). |
| 23 | `net/fabricmc/loader/api/FabricLoader#getLaunchArguments(Z)[Ljava/lang/String;` | 0 / 0 | 1 | `carpet` | **Leave counted**: depends on user/launcher CLI flags. |
| 24 | `net/fabricmc/loader/impl/FabricLoaderImpl#INSTANCE` | 0 / 0 | 1 | kept launch | **Leave counted**: `FabricLoaderImpl` is `final`, so the host loader handle cannot cross as it. |
| 25 | Interpreter shadow-run-only counts (`Map#computeIfAbsent` 55, `org/objectweb/asm/Type#getDescriptor` 10, `EnumMap#<init>/put/get` 8, `ImmutableMap$Builder` 4, `JsonParser`/`JsonReader` 4, `Object#hashCode` 2, `FastSortedEntrySet#iterator` 2, `Long2ByteMaps#unmodifiable` 1, `net/fabricmc/loader/FabricLoader#isDevelopmentEnvironment` 1, `Properties#load/getProperty` 2, `Logger#getMessageFactory` 16) | 2 (hollow) / 0 | 89 (kept) | `debugify`, `modernfix-mvus`, `advanced-netherite`, `lithium`, `snow-real-magic`, `supermartijn642s-core-lib`, `collective`, `distanthorizons` | **Out of scope (frozen interpreter)**: HotSpot already passes/models all of these; the counts come from the interpreter's Mixin/model shadow run, which is frozen. |

#### Out-of-lane stops (for coordinator routing)

| Lane | First-stop member / cause | Mods stopped (alone) | Greedy drops / kept hits |
|---|---|---:|---|
| Registries & item/block builders | `net/minecraft/core/Registry#register` (2 overloads) & `#registerForHolder` | 15 (`macaws-*`, `justenoughbreeding`, `smartbrainlib`, `geckolib`, `immersive-melodies`, `xaeros-*`, `adorabuild-structures`, `moogs-structure-lib`) | 95 kept hits |
| Registries & item/block builders | `Registry#key`, `#getValue`, `#stream`, `BuiltInRegistries#*`, `StateDefinition#any`, `ArmorMaterial#<init>`, `BlockStateProperties.*` / `FeatureFlagSet` / `BlockItemId` / `Style` missing shims, `BaseItem` final `getDescriptionId` override (`rechiseled`) | 16 | 112+ kept hits |
| File I/O & VFS / epoch | `Files#readString` (10), `FileWriter#<init>` (4 hollow), `Files#createDirectories` (4 hollow), `File#listFiles` (2), `File#exists` (1 hollow), `Files#newInputStream`/`InputStream#read` (1 alone, 3 greedy drops), `Files#newOutputStream`/`OutputStream#write` (1), `Files#walk` (1) | 24 | 3 greedy drops (`distanthorizons` via epoch, `do-a-barrel-roll`, `zfastnoise`); 376+ kept hits |
| Game codecs & DFU | `Codec#fieldOf` (3), `Codec#listOf` (2), `Codec#xmap` (2), `Codec#dispatch` (1), `StreamCodec#apply` (2), `CodecOperation#apply` (2), `StreamCodec#cast` (1), `DataComponentType$Builder#networkSynchronized` (1), `IntProviders#codec` (4 greedy drops), `StructureSettings#CODEC` (1), `TagEntry#CODEC` (1) | 20 | 4 greedy drops (`betterend`, `betternether`, `bclib`, `worldweaver`) |
| Game shims / bridge | `FabricCommonProxy#9` (`JarObject` missing shim, 11 PuzzlesLib mods), `FabricModPlatform#6` (1), `Comment#value()` inside `Optionull#mapOrDefault` (3), `WorldVersion` null NPE (`cristel-lib`, `modernfix-mvus`), `Component#getString` (`jei`), `Minecraft#getInstance` (`open-parties-and-claims`), `MapDecorationTypes#DESERT_VILLAGE`, `BlockApiLookup#registerFallback` (`balm`), `LifecycleEventsImpl` (1 hollow), `NecPlatform.instance()` null (`notenoughcrashes`), `NoClassDefFoundError: autoconfig` (`ct-overhaul-village`), `Zstd#native` (`distanthorizons`) | 26 | — |
| Mixin lane | `ITargetClassContext#getClassNode()` (3 kept refusals: `glitchcore`, `shatterbyte-lib`), `MixinEnvironment#getActiveTransformer` (1 hollow: `spark`), `MixinService#getService` (1 hollow: `fusion-connected-textures`; 25 kept hits), `#<load>()` H5a/plugin-state guards (5 hollow) | 8 (hollow) | 3 kept refusals, 28+ kept hits |
| Mod-set / side resolution | `no fabric entrypoint` (12), `Fabric Loader 0.20.1 refuses the mod set` (3), `no Fabric mod for this side` (3) | 18 | — |

#### Design report: `distanthorizons` `ThreadPoolExecutor#execute` (not built this round)

**What happens in bytecode.** During Mixin config selection, `AbstractDhMixinPlugin.<clinit>` calls `new DhLoggerBuilder().build()`, which initializes `com.seibel.distanthorizons.core.logging.DhLogger.<clinit>`. That `<clinit>` creates `TICKER_THREAD = ThreadUtil.makeSingleDaemonThreadPool("DH-Logger-Ticker")` (a `java.util.concurrent.ThreadPoolExecutor`) and calls `TICKER_THREAD.execute(DhLogger::runTickerLoop)`. `runTickerLoop()` is an infinite loop (`while (true) { Thread.sleep(1000L); LOGGER_REF_LIST.removeIf(...); LOGGER_REF_LIST.forEach(DhLogger::tick); }`) catching `Throwable`. In Decaf, `ThreadPoolExecutor#execute` is `Action.COUNT` at tier `OTHER`, so counting it sets the file epoch (`unknown-file-epoch`) during Mixin selection before `ferrite-core`'s config plugin reads `ferritecore.mixin.properties` via `Files.newInputStream`, causing `ferrite-core` (and therefore the greedy pack with `distanthorizons`) to refuse.

**Why naive fixes violate honesty or termination:**
1. *Running on a real background thread* breaks every single-threaded determinism and honesty invariant: `StdHost` and the JNI bridge are single-threaded and locked around sequential calls; concurrent mod code can race on the file epoch, console output, counted-call totals, and `WeakReference` GC-timing (`DhLogger` logs warnings when GC clears a `WeakReference`), and a daemon thread could stay alive past session teardown or observe post-reset state.
2. *Running inline (like `InlineExecutor`)* hangs forever because `runTickerLoop()` never returns (and catches `Throwable`, so even a thrown `Refused` inside `Thread.sleep` would loop infinitely unless uncaught or specifically intercepted).
3. *Allowing `ThreadPoolExecutor#execute` to stay counted without setting the file epoch* would violate the file-epoch honesty rule in general, because an arbitrary `Runnable` submitted to a `ThreadPoolExecutor` in real Java might write or delete files on disk before later mods read them (so claiming "file absent" after a skipped `execute` would be a false answer).

**Safe design options for a future round:**
- **Option A — Static/bytecode purity proof on the submitted `Runnable` (narrow, honest epoch exemption).** Inspect the submitted task's reachable call graph (bounded fixed-point over rewritten mod classes) or run a deterministic single-step dry probe: if the `Runnable` cannot reach any file-I/O, reflection, or unknown host sink before hitting `Thread.sleep` / blocking, keep `ThreadPoolExecutor#execute` counted (so the run is never reported `ran-clean`) while tagging its count as *file-epoch-preserving* (no filesystem mutation possible before the first sleep/block). Still honest: any task that could touch files sets the epoch as today.
- **Option B — Cooperative single-threaded task scheduler with step/sleep yield.** Queue submitted `Runnable`s instead of executing them immediately; run them only at defined yield points or bounded cooperative slices on the main thread, suspending on `Thread.sleep`/`Object.wait`/`BlockingQueue.take` rather than looping. Because `DhLogger.runTickerLoop()` immediately calls `Thread.sleep(1000L)` as its first instruction, a cooperative scheduler can prove it performs zero effects before `t = 1000 ms` (well past Mixin selection) without spawning any OS thread. Needs careful design for virtual-clock advancement, exception isolation, and ensuring tasks submitted during `<clinit>` cannot deadlock on class initialization locks.

Both options cross the file-epoch and concurrency-scheduler boundaries, so `ThreadPoolExecutor#execute` remains counted (and epoch-setting) in this round.

#### After-results on `hotspot-calls-r1` (`settled-198` boot blockers)

| Metric | Baseline `213e34230` (198 / 200) | After `hotspot-calls-r1` (198 / 200) | Delta |
|---|---:|---:|---:|
| **Greedy kept** | **186 / 198** (`188 / 200`) | **188 / 198** (`190 / 200`) | **+2 (`axiom`, `subtle-effects`)** |
| Greedy dropped | 12 (`12`) | 10 (`10`) | −2 |
| Kept launch entrypoints / failed | 194 / 110 (`197 / 112`) | 196 / 111 (`199 / 113`) | +2 / +1 (`+2 / +1`) |
| Kept launch total counted calls | 997 (`1000`) | 999 (`1002`) | +2 (`+2`, from 2 newly kept mods) |
| Kept launch bridge refusals | 40 (`41`) | 42 (`43`) | +2 (`+2`, from 2 newly kept mods) |

Status of all five `settled-198` boot blockers in this lane after each fix:

| Blocker | Previous greedy stop | Fix | Result in `settled-198` greedy | Next stop (if dropped) |
|---|---|---|---|---|
| `vmp-fabric` | `CustomValue#getType` on counted `AbstractModMetadata#getCustomValue` | Exact Fabric Loader 0.20.1 `CustomValueImpl$*` + `getCustomValues` (`f48670a5d`) | Dropped (next stop) | Settled pack: `Files#newOutputStream` (file-I/O lane); alone: `LogManager#getContext(Z)` (intentionally counted per `sandbox.md`, "Game logging") |
| `servercore` | `java/lang/Module#addReads` (`dazzleconf`) | Guarded `Module#addReads` on own `ModClassLoader` unnamed module (`322f4894c`) | Dropped (next stop) | `java/nio/channels/FileChannel#open` (file-I/O lane) |
| `c2me-fabric` | `java/lang/reflect/Field#setAccessible(Z)` (`mixinsquared`) | Exact-member `setAccessible` allow-list on real parent-loaded `sponge-mixin` classes (`112844ae1`) | Dropped (next stop) | `java/lang/System#setProperty` (intentionally counted / refused at return) and `java/io/File#listFiles(FileFilter)` (file-I/O lane) |
| `axiom` | `MethodHandles#privateLookupIn` (`mixinconstraints`) | Exact-member `privateLookupIn` / `Lookup.find*` allow-list on real parent-loaded `sponge-mixin` classes (`71456a144`) | **KEPT (boots in 188/198)** | — |
| `subtle-effects` | `MethodHandles#privateLookupIn` (`mixinconstraints`) | Same (`71456a144`) | **KEPT (boots in 188/198)** | — |

The remaining 10 drops in `settled-198` are: 4 codec/wover (`betterend`, `betternether`, `bclib`, `worldweaver`), 5 file-I/O (`distanthorizons`, `do-a-barrel-roll`, `zfastnoise`, `servercore`, `vmp-fabric`), and 1 `System#setProperty` + file-I/O (`c2me-fabric`).

### Reproduce

```bash
# inputs: the real Mojang server jar (local only), Fabric files from maven.fabricmc.net (hash-checked), the pack (crates/decaf-hotspot/scripts/fetch_realpack.sh DIR),
# and the Decaf bundle built in agentbox from a clean checkout: crates/decaf-hotspot/scripts/build.sh, package-rt.sh, H3's pinned shims (see "Against vanilla Fabric")
V=crates/decaf-hotspot/tools/scale/vanilla/vanilla_realpack.py
ARGS="--lib FABRIC_LIB --server-jar server-26.3.jar --jars REALPACK_JARS --manifest crates/decaf-hotspot/scripts/realpack.manifest.json --out OUT"
python3 $V settle $ARGS
python3 $V bench  $ARGS --reps 3 --result OUT/result.json --greedy docs/hotspot/realpack-results/greedy.json \
  --decaf-bin decaf-hotspot --decaf-cp 'rt.jar:shims.jar:libs/a.jar:...' --decaf-facts facts.txt          # settled + 0-mod floor + Decaf
python3 $V bench --common --profile lowmem768,default $ARGS --reps 3 --result OUT/result-common.json --greedy ... # the 166 mods both sides run
python3 $V verdicts $ARGS --decaf-bin ... ; python3 $V greedy $ARGS --decaf-bin ...                      # untimed
python3 $V table OUT/result.json
```

`--decaf-cp` was an explicit list of jars (rt.jar, shims.jar, the pinned libs); a glob was not tried. `JAVA_HOME` must point at JDK 25 for the Decaf binary (the script sets it from `JAVA`). The settled run takes about 50 minutes, the common-set run about 25.

---

## In-game tick speed (MSPT) and refreshed real-pack comparison (`213e34230`)

*Measured 2026-12-11 on cytonic (Ryzen 7 3700X, 16 threads, 32 GB, shared with other sessions; load averages below). Decaf is `origin/hotspot` `213e34230` (release binary + `rt.jar` built in agentbox `decaf-dev` and pulled back; H3's pinned `70d9b323f` shims/facts + pinned Log4j/LogUtils jars + real Fabric Loader 0.20.1 resolver). Vanilla Fabric 0.20.1 runs the local Mojang 26.3 dedicated server jar on JDK 25.0.4.1. Sunrise is the prebuilt developer dedicated server `7a489357` (`sunrise-server` + headless `sunrise-client`, `low_memory=false`, unmodded, using `prepared-3d34` read-only). Every game-side process ran under `unshare -rn`. Raw results: [`realpack-results/vanilla/result-mspt-213e34230.json`](realpack-results/vanilla/result-mspt-213e34230.json); driver: [`crates/decaf-hotspot/tools/scale/vanilla/mspt_bench.py`](../../crates/decaf-hotspot/tools/scale/vanilla/mspt_bench.py).*

> **Honesty caveat (read before every table below):**
> 1. **Decaf mods do not tick inside Sunrise yet.** On `213e34230`, the in-game HotSpot engine ([`mod-integration.md`](mod-integration.md)) is still a single-jar, entrypoint-only skeleton: multi-jar packs, tick-listener dispatch, and game-class Mixin hooks are not wired into Sunrise. Sunrise (`7a489357`, 0 mods) and Decaf (`213e34230`, standalone process that runs entrypoints and exits) are **separate processes doing different work and are NEVER summed into a combined total, not even as an estimate**.
> 2. **Decaf skips failed entrypoints and counts unanswered game calls.** On `settled-186` (the common set), Decaf runs 194 entrypoints and **110 fail (57%)**, with 997 counted host calls and 40 bridge refusals (`greedy-188`: 197 ep, 112 failed [57%], 1,000 counted, 41 refused; compare `fca5aff28` 166-mod baseline: 124/171 [72%] failed). Unanswered Minecraft calls return placeholders and game-class Mixins are not woven. Vanilla Fabric boots all 186 / 198 mods with 0 failed entrypoints and weaves all server Mixins into real Minecraft classes.
> 3. **Different server engines and 0-player workload scope.** Sunrise is a Rust reimplementation of MC 26.3, not Mojang's server. The 0-player workload (`pause-when-empty-seconds=0`, seed `1234`, view/simulation distance `10`) tests Phase A (idle spawn chunks) and Phase B (9×9 = 81 `/forceload` chunks): it exercises the server tick loop, mod `ServerTickEvents`, chunk management, block entities, scheduled ticks, and existing entities, but **not** player-radius random block ticks, player-driven mob spawning, or player network/chunk streaming.
> 4. **Shared machine noise.** Cytonic ran other sessions concurrently (1-min load averages `4.44`, `8.84`, `7.94` across the 3 interleaved reps); treat differences under ~10% as noise.

### Method & workload

- **MSPT instrumentation (zero extra mods, zero Sunrise patches):** Both Vanilla 26.3 and Sunrise (`7a489357`, `cmd_tick` in `extra.rs` backed by `clock.rs` `SAMPLES = 100`) implement `/tick query` over the same 100-tick rolling window (5.0 s at 20 TPS), printing `Average time per tick:` and `P50 / P95 / P99`. Sunrise was also cross-checked via `sunrise-server status --json` inside the same `unshare -rn` loopback-only network namespace (confirming `paused: false`, `tps: 20.00`, and loaded chunk/entity counts).
- **Mandatory `pause-when-empty-seconds=0`:** MC 26.3 and Sunrise both default `pause-when-empty-seconds=60`, which pauses empty servers after 60 s. Setting `0` kept both servers ticking throughout.
- **Two phases per measured launch** (1 unrecorded priming rep to `Done`, then 3 interleaved measured reps; cells show `median (min–max)`):
  - **Phase A (idle, 0 players):** 20 s warmup after `Done`, then 10 × 5 s `/tick query` samples (**1,000 ticks**), plus RSS/HWM at `Done` and `Done + 60 s`.
  - **Phase B (forceloaded 9×9 = 81 chunks):** `forceload add -64 -64 64 64`, 20 s warmup, `forceload query`, then 10 × 5 s `/tick query` samples (**1,000 ticks**), plus end-of-phase RSS/HWM.
- **Mod sets:** `settled-186` (`vanilla/greedy-settled-r14.json`, exact intersection `greedy-188 ∩ settled-198`, the new common set replacing 166), `greedy-188` (`greedy-r14.json`, adds `justenoughbreeding` and `krypton` which vanilla refuses), and `settled-198` (`vanilla/settle.json`, full vanilla-bootable set). Pre-benchmark census gate confirmed `213e34230` boots both `settled-186` and `greedy-188`.

### In-game tick speed (MSPT): Vanilla Fabric vs Sunrise (unmodded)

| **Note: Decaf mods do not tick inside Sunrise yet — the in-game HotSpot engine is still a single-jar entrypoint-only skeleton (docs/hotspot/mod-integration.md). Sunrise (0 mods) and Decaf (standalone) are shown separately and must NOT be summed.** | | | | | | | | | |
| Engine & pack | Phase A avg ms | Phase A P50 | Phase A P95 | Phase A P99 (worst) | Phase B avg ms | Phase B P50 | Phase B P95 | Phase B P99 (worst) | Chunks (B) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Vanilla Fabric 0-mod (`lowmem768`) | 0.10 (0.10–0.11) | 0.10 (0.10–0.10) | 0.10 (0.10–0.11) | 1.76 (1.06–2.24) (14.30) | 0.42 (0.41–1.25) | 0.40 (0.40–1.11) | 0.63 (0.60–2.30) | 1.59 (1.59–7.05) (23.80) | 81 |
| Vanilla Fabric 0-mod (`default`) | 0.13 (0.10–0.13) | 0.10 (0.10–0.12) | 0.19 (0.10–0.21) | 1.30 (1.06–1.45) (4.30) | 0.40 (0.33–0.51) | 0.35 (0.30–0.41) | 0.60 (0.50–0.79) | 2.43 (1.36–3.61) (19.50) | 81 |
| Vanilla Fabric `settled-186` (`lowmem768`) | stalled / Watchdog (0/3 answered `/tick query`; 2/3 OOM) | | | | | | | | – |
| Vanilla Fabric `settled-186` (`default`) | 0.90 (0.86–1.06) | 0.76 (0.73–0.97) | 1.75 (1.57–1.82) | 3.95 (3.73–4.77) (15.70) | 1.43 (1.30–1.48) | 1.26 (1.16–1.28) | 2.22 (1.98–2.32) | 9.69 (9.14–9.91) (16.60) | 81 |
| Vanilla Fabric `settled-198` (`lowmem768`) | stalled / Watchdog (0/3 answered `/tick query`; 0/3 OOM) | | | | | | | | – |
| Vanilla Fabric `settled-198` (`default`) | 0.61 (0.49–0.78) | 0.58 (0.45–0.65) | 1.00 (0.85–1.46) | 2.18 (1.78–4.80) (17.20) | 1.31 (1.16–2.00) | 1.22 (1.13–1.63) | 1.86 (1.62–3.96) | 3.61 (3.52–9.10) (19.40) | 81 |
| Sunrise 0-mod (`7a489357`, `low_memory=false`) | 0.41 (0.40–0.46) | 0.40 (0.40–0.45) | 0.50 (0.48–0.69) | 0.65 (0.62–1.50) (6.40) | 0.60 (0.52–0.67) | 0.60 (0.50–0.64) | 0.76 (0.63–0.90) | 1.04 (0.83–1.41) (3.70) | 81 forced / 169 loaded |

Sunrise `status --json` cross-check (3 reps): Phase A `chunks=0`, `entities=0`, `paused=false`, `tps=20.00`, `mspt.average=0.41 / 0.41 / 0.42 ms`; Phase B `chunks=169` (81 forced + border halo), `entities=7`, `paused=false`, `tps=20.00`, `mspt.average=0.53 / 0.63 / 0.57 ms`.

### Startup time & memory (side by side — Sunrise and Decaf are separate processes, NOT summed)

| **Note: Decaf mods do not tick inside Sunrise yet — the in-game HotSpot engine is still a single-jar entrypoint-only skeleton (docs/hotspot/mod-integration.md). Sunrise (0 mods) and Decaf (standalone) are shown separately and must NOT be summed.** | | | | | | |
| Engine & pack | Init ms | Ready / Done ms | RSS at ready MiB | RSS at Done+60 s / GC-RSS MiB | End / Peak RSS MiB | Mods / Census |
|---|---:|---:|---:|---:|---:|---|
| Vanilla Fabric 0-mod (`lowmem768`) | 7543 (7238–7681) | 9698 (9521–9795) | 337.5 (336.4–340.0) | 341.5 (340.5–344.1) | 607.6 (549.0–681.0) / 681.0 (607.6–694.1) | 44 Fabric mods loaded |
| Vanilla Fabric 0-mod (`default`) | 5979 (5942–7754) | 7799 (7654–10801) | 751.6 (728.8–803.6) | 851.3 (816.9–876.4) | 1068.3 (1051.9–1098.1) / 1068.3 (1052.1–1098.1) | 44 Fabric mods loaded |
| Vanilla Fabric `settled-186` (`lowmem768`) | 41735 (39436–44530) | 54635 (48367–58665) | 938.5 (938.4–941.0) | 1211.8 (1193.4–1217.3) | 1210.2 / 1210.9 *(stalled after Done)* | 303 Fabric mods loaded |
| Vanilla Fabric `settled-186` (`default`) | 23104 (22274–30706) | 29450 (27806–37376) | 2320.3 (2194.5–2389.8) | 2857.3 (2836.3–2918.1) | 3155.4 (3002.6–3527.5) / 3171.2 (3017.8–3842.4) | 303 Fabric mods loaded |
| Vanilla Fabric `settled-198` (`lowmem768`) | 48150 (46933–57376) | 60257 (59400–70445) | 1122.5 (1118.6–1125.0) | 1281.6 (1280.1–1283.1) | 1253.1 / 1287.7 *(stalled after Done)* | 368 Fabric mods loaded |
| Vanilla Fabric `settled-198` (`default`) | 29284 (25824–33778) | 37060 (32653–44306) | 2360.6 (2235.6–2740.2) | 3895.3 (3099.9–3990.4) | 3923.7 (3320.2–4017.8) / 4017.8 (3320.2–4131.1) | 368 Fabric mods loaded |
| Sunrise 0-mod (`7a489357`, engine proc) | n/a | 3066 (3008–3179) | 399.9 (397.5–399.9) (Done+1s) | 400.1 (397.9–400.2) *(PSS 396.6, anon 327.2)* | 462.9 (460.7–464.8) / 488.3 (487.6–491.2) | 0 mods (headless engine) |
| Decaf standalone (`fabric-api`), `cold` | – | 1076 (1046–1190) | 133.2 (133.0–134.1) | 119.4 (119.1–121.2) (GC-RSS) | 134.4 (134.2–135.6) (peak) | 19 ep, 1 failed (5%), 42 counted, 0 refused |
| Decaf standalone (`fabric-api`), `warm` | – | 1036 (961–1060) | 133.1 (132.9–134.8) | 119.3 (119.3–121.0) (GC-RSS) | 134.7 (133.9–136.0) (peak) | 19 ep, 1 failed (5%), 42 counted, 0 refused |
| Decaf standalone (`settled-186`), `cold` | – | 10897 (9921–15901) | 376.0 (365.7–408.5) | 289.0 (277.7–312.6) (GC-RSS) | 388.0 (382.7–413.7) (peak) | 194 ep, 110 failed (57%), 997 counted, 40 refused |
| Decaf standalone (`settled-186`), `warm` | – | 10308 (9705–11964) | 381.6 (373.4–387.6) | 294.5 (286.0–300.9) (GC-RSS) | 390.3 (384.1–398.1) (peak) | 194 ep, 110 failed (57%), 997 counted, 40 refused |
| Decaf standalone (`greedy-188`), `cold` | – | 10843 (9959–11500) | 387.5 (385.0–397.2) | 300.6 (298.3–310.0) (GC-RSS) | 398.6 (397.1–400.4) (peak) | 197 ep, 112 failed (57%), 1000 counted, 41 refused |
| Decaf standalone (`greedy-188`), `warm` | – | 11079 (10330–11202) | 382.0 (378.0–383.2) | 295.2 (291.7–296.2) (GC-RSS) | 391.5 (390.7–402.8) (peak) | 197 ep, 112 failed (57%), 1000 counted, 41 refused |
| Decaf standalone (`settled-198`), `cold` | – | refused (`Mixin selection`) | – | – | – | `booted=false` (229 ep declared, 0 ran; `axiom.mixins.json` `MethodHandles#privateLookupIn`) |
| Decaf standalone (`settled-198`), `warm` | – | refused (`Mixin selection`) | – | – | – | `booted=false` (229 ep declared, 0 ran; `axiom.mixins.json` `MethodHandles#privateLookupIn`) |

### Decaf standalone `--bench-listener` bridge floor (microbenchmark, NOT in-game multi-mod ticking)

Measured on `collective-26.3.0-8.88.jar` + `fabric-api-0.168.0+26.3.jar` (`lowmem`, 3 reps, `--bench-listener StartLevelTick --tick-loop 1000,1,0,0,0`):

| **Note: Decaf mods do not tick inside Sunrise yet — the in-game HotSpot engine is still a single-jar entrypoint-only skeleton (docs/hotspot/mod-integration.md). Sunrise (0 mods) and Decaf (standalone) are shown separately and must NOT be summed.** | | | | |
| Listener | Java warm median (ns/call) | Fired from Rust JNI (ns/call) | Fired from Rust + `collection_point()` (ns/call) | `--tick-loop` P50 / P99 / max (ms) |
|---|---:|---:|---:|---:|
| `StartLevelTick` (`event_facade`, 3.0 host calls/tick: 1 answered + 2 counted) | 21735.6 (21003.4–21812.2) | 21659.3 (21568.5–23852.4) | 25200.4 (23773.6–25484.0) | 0.0208 (0.0200–0.0209) / 0.0367 (0.0284–0.0382) / 0.1794 (0.1786–0.2380) |

Single answered clock call (`ServerLevel#getGameTime`, `clock_call_ns`, medians of 3): `1,299.7 ns` through the adapter, `1,098.8 ns` stub called directly, `220.7 ns` native with cached handle (declared route). The `bridge::collection_point()` tick boundary adds `~3.5 µs` per tick on this two-jar session.

### Key findings

- **`lowmem768` (`-Xmx768m` + SerialGC + C1) cannot actually tick the realpack on Vanilla Fabric.** Both `settled-186/lowmem768` and `settled-198/lowmem768` reach `Done` (54.6 s / 60.3 s, 938.5 / 1,122.5 MiB RSS) and then stall after `Done` before answering any `/tick query`: `ServerWatchdog` logs `A single server tick took 60.17 seconds (should be max 0.05)` and saves a crash report while background threads (`modernfix` DFU cleaner, `spark-monitoring`) throw `OutOfMemoryError: Java heap space`. This also explains why the 2026-12-09 `lowmem768` common-set runs hung on `stop` until killed at 600 s. To tick 186–198 real mods cleanly on Vanilla Fabric requires a larger heap (`default` flags: **2.86–3.92 GiB RSS** during Phase A/B).
- **Tick speed under `default` flags vs unmodded Sunrise:**
  - At **0 mods**, Vanilla Fabric ticks at `0.10–0.13 ms` (Phase A idle) and `0.40–0.42 ms` (Phase B, 81 forceloaded chunks), with P99 spikes of `1.59–2.43 ms` (worst `19.5–23.8 ms`). Unmodded Sunrise (`7a489357`) has a higher idle floor (`0.41 ms` vs `0.10–0.13 ms`) and `0.60 ms` in Phase B (81 forced / 169 loaded chunks), but noticeably tighter tail latency: Phase B P99 `1.04 ms` (worst `3.70 ms`).
  - Adding **`settled-186`** to Vanilla (`default`) raises Phase A from `0.13 → 0.90 ms` and Phase B from `0.40 → 1.43 ms` (P99 `9.69 ms`, worst `16.60 ms`), at `2.86 GiB` (60 s) → `3.16 GiB` (Phase B end).
  - Adding **`settled-198`** to Vanilla (`default`) ticks *slightly faster* than `settled-186` (`0.61 ms` Phase A, `1.31 ms` Phase B, P99 `3.61 ms`) while using ~1 GiB more RAM (`3.90 GiB` at 60 s, `3.92 GiB` end): the 12 mods in `settled-198 \ settled-186` include server performance mods (`c2me-fabric`, `vmp-fabric`, `servercore`) alongside memory-heavy `distanthorizons`.
- **Refreshed Decaf (`213e34230`) vs `fca5aff28` (2026-12-09):** Coverage on the vanilla-settled set grew from **166 → 186 mods** (+20 mods), and entrypoint failure rate dropped from **72% (124/171) → 57% (110/194)** (with `fabric-api` dropping from 18/18 failed to 1/19 failed). That extra work raised Decaf standalone cost on the common set from `8.5 s / 315 MiB` (166 mods, `fca5aff28`) to `10.9 s cold / 10.3 s warm` and `376–382 MiB` after entry (`289–295 MiB` GC-RSS) on 186 mods (`213e34230`).
- **Why Sunrise and Decaf numbers cannot be summed:** Sunrise (`400 MiB` idle, `463 MiB` with 81 forced chunks, `0.41 / 0.60 ms` MSPT) ran zero mods; Decaf (`376 MiB` after entry, `289 MiB` GC-RSS) ran entrypoints only and exited. Combining them inside one process changes allocator arenas, JVM heap retention across ticks, GC pause interaction with the server tick loop, and adds actual mod tick work that neither process ran here.

### Services & offline network audit

Every server launch ran inside `unshare -rn` (Sunrise with `ip link set lo up` for its local control socket only). All **28 / 28** server logs (24 Vanilla Fabric + 4 Sunrise across priming + 3 measured reps) passed the mandatory `services` audit (`all_ok: true`, zero successful connections to any Mojang host):
- **Vanilla Fabric (24/24 launches):** blocked offline at `com.mojang.authlib.exceptions.MinecraftClientException: Failed to read from https://discovery.minecraftservices.com/minecraft/client due to discovery.minecraftservices.com` / `Caused by: java.net.UnknownHostException: discovery.minecraftservices.com` / `Services are unavailable, unable to fetch uri for AUTHENTICATION/getPublicKeys`.
- **Sunrise (4/4 launches):** blocked offline with exactly one line per log: `Failed to request Minecraft Services public key`.

### Rerun when integration lands

Once the in-game HotSpot integration lane lands (multi-jar pack loading + tick-listener dispatch + game-class Mixin hooks inside Sunrise), rerun the identical workload with **one additional flag** (`--integrated-sunrise-dir`, plus any `--integrated-env KEY=VAL` required by the embedded runtime):

```bash
python3 crates/decaf-hotspot/tools/scale/vanilla/mspt_bench.py bench \
  --reps 3 --warmup-s 20 --samples 10 --interval-s 5 \
  --out /path/to/scratch \
  --result docs/hotspot/realpack-results/vanilla/result-mspt-integrated.json \
  --server-jar /home/solenopsisbot/.cache/server-26.3.jar \
  --lib /path/to/fabric-libs \
  --jars /path/to/realpack-jars \
  --manifest crates/decaf-hotspot/scripts/realpack.manifest.json \
  --sunrise-dir /path/to/unmodded-sunrise \
  --sunrise-resources /path/to/prepared-resources \
  --integrated-sunrise-dir /path/to/integrated-sunrise-with-decaf \
  --integrated-env DECAF_ENGINE=hotspot \
  --decaf-bin /path/to/decaf-hotspot \
  --decaf-facts /path/to/facts.txt \
  --decaf-cp "$DECAF_CP" \
  --resolver-cp "$DECAF_FABRIC_RESOLVER_CP"
```

That runs the integrated Sunrise+Decaf server (`settled-186` jars symlinked into its `mods/` dir) interleaved in the same Phase A (idle) + Phase B (9×9 forceload) matrix alongside Vanilla Fabric and unmodded Sunrise, with the same `services` audit and Markdown table renderer.

---

## Launch-path profile on `213e34230` (2026-12-11, `hotspot-perf-r1`)

*Measured 2026-12-11 on `origin/hotspot` `213e34230`, agentbox `standard-4` (`decaf-dev`, 4 vCPU, 12 GiB RAM, JDK 25), `lowmem` JVM profile, no application archive, H3 pinned Fabric shims (`70d9b323f`, `fabric.tgz`), pinned Fabric Loader 0.20.1, Modrinth real-pack jars (`realpack-modrinth-26.3/jars`), every game-side launch under `unshare -rn`. Two workloads: the 188-mod greedy kept set (`realpack-results/greedy-r14.json`) and Fabric API alone (`fabric-api-0.168.0+26.3.jar`). Headline numbers are medians of 3 repetitions; deep phase/bridge/smaps and HotSpot NMT breakdowns are from dedicated instrumented runs on the same checkout.*

### Baseline headline (untouched `213e34230`, median of 3, `lowmem`)

| Pack | Mode | Total ms | RSS at ready MiB | GC-RSS MiB | Peak RSS MiB | Heap peak used / comm MiB | Live heap (post-GC) MiB | GC pauses / ms | Metaspace comm MiB | Code comm MiB | malloc in use MiB |
|---|---|---:|---:|---:|---:|---|---:|---|---:|---:|---:|
| Fabric API alone | pure cold | 1,251 | 129.3 | 115.3 | 131.6 | 27 / 28 | 10.2 | 15× / 44.9 | 15.8 | 5.4 | 18.2 |
| Fabric API alone | cold | 1,073 | 129.2 | 115.3 | 131.5 | 27 / 28 | 10.2 | 15× / 45.6 | 15.8 | 5.4 | 18.2 |
| Fabric API alone | warm | 956 | 125.3 | 113.3 | 127.9 | 25 / 26 | 10.0 | 13× / 36.5 | 15.4 | 5.1 | 17.7 |
| Greedy 188 mods | pure cold | 11,261 | 386.4 | 306.8 | 396.1 | 122 / 122 | 31.7 | 231× / 696.6 | 49.7 | 9.3 | 88.5 |
| Greedy 188 mods | cold | 11,482 | 385.3 | 306.3 | 393.0 | 122 / 122 | 31.9 | 230× / 737.3 | 49.8 | 9.3 | 88.4 |
| Greedy 188 mods | warm | 11,290 | 385.5 | 306.2 | 394.4 | 122 / 123 | 31.9 | 230× / 731.2 | 49.7 | 9.2 | 88.4 |

Verdicts and census (identical across all reps and modes):
- **Fabric API alone:** `ran-partial`, `booted=true`, 19 entrypoints, 1 failed, 42 counted calls, 0 bridge refusals, 0 registrations, 11 mod classes defined, 221 host calls (warm rewrite cache: 11/11 hits, 0 transformed).
- **Greedy 188 mods:** `ran-partial`, `booted=true`, 197 entrypoints, 112 failed, 1,000 counted calls, 41 bridge refusals, 9 registrations, 3,656 mod classes defined, 13,260 host calls, 47,290 linked classes dormant / 84 revived / 288 reparsed (warm rewrite cache: **2/3,656 hits**, 2,319 transformed — see Finding #1 below).

### Wall time by phase (`DECAF_PROFILE_BRIDGE=1`, `lowmem`)

Top-level phases plus exclusive Java class-loading/rewrite/Mixin hooks (`decaf.rt.Scale`) and opt-in bridge/model counters (`DECAF_PROFILE_BRIDGE=1`; bridge/model times run inside `entrypoints` and `mixin_select`):

| Phase | Greedy 188 cold ms | Greedy 188 warm ms | Fabric API cold ms | Fabric API warm ms | Notes |
|---|---:|---:|---:|---:|---|
| JVM create (`jvm_create_ms`) | 18.3 | 17.6 | 18.2 | 18.2 | `JNI_CreateJavaVM` (`lowmem`) |
| Real Fabric resolver (`real_select - jvm_create`) | 591.4 | 563.5 | 311.6 | 325.1 | `RealResolver.resolve` (Fabric 0.20.1); `entryCertain` re-opens parent zips O(K²) |
| **Resolve (`seed_ms`)** | **3,818.5** | **3,916.3** | **112.0** | **109.9** | `fabric::prepare_staged` + `rehome` (breakdown below) |
| &emsp;`parse` (parallel roots) | 1,220.2 | 1,161.5 | 16.7 | 15.7 | 4 workers (`NativeJar::from_path_lazy`) |
| &emsp;`nested` (serial copy + parse) | 583.2 | 549.4 | 47.2 | 56.1 | ~177 nested jars copied and parsed on 1 thread |
| &emsp;`seed` (`seed_selected_fabric`) | 912.7 | 912.9 | 4.4 | 4.2 | Link selected jars into `StdHost` |
| &emsp;`decisions` (load decisions + weave plans) | 322.8 | 327.4 | 16.9 | 15.5 | Includes O(N) `providers.iter().any(...)` scan |
| &emsp;`bootstrap` (bootstrap injectors) | 162.4 | 159.6 | 2.2 | 2.3 | Interpreted bootstrap mixins |
| &emsp;`entrypoint_checks` | 268.6 | 266.9 | 0.0 | 0.1 | Per-entrypoint checks + plugin shadow runs |
| &emsp;`dormant` | 74.2 | 77.4 | 0.0 | 0.0 | 47,290 linked classes made dormant |
| &emsp;`rehome` | 359.1 | 361.4 | 6.5 | 6.6 | `rehome_after_resolve_with` + `Plan::rehome` |
| &emsp;`graph` + `mixin_rows` + `state_and_rows` | 61.7 | 63.4 | 2.2 | 2.1 | Dependency plan, config rows, static state |
| Bridge install (`bridge_init_ms`) | 0.1 | 0.1 | 0.1 | 0.1 | `Bridge::State::try_new` (lazy routes + mmap `facts.bin`) |
| **Open (`open_ms`)** | **1,408.6** | **1,438.8** | **374.0** | **381.4** | Loader + logging + Mixin open/select |
| &emsp;Game logging (`game_logging_ms`) | 118.8 | 119.6 | 127.4 | 127.7 | Log4j2 programmatic binding (`GameLogging.install`) |
| &emsp;Loader init (`Scale.LOADER`) | 202.3 | 213.1 | 32.6 | 36.9 | `JarIndex.of` + `RewriteCache.<init>` + `ShimFields.index` |
| &emsp;Mixin open (`Scale.MIXIN_OPEN`) | 356.6 | 378.5 | 157.7 | 155.7 | `Configs.read` (275 configs) + `MixinBootstrap.init` |
| &emsp;Mixin selection (`Scale.MIXIN_SELECT`) | 424.3 | 439.1 | 39.5 | 45.5 | `MixinWeaver.start` + plugin `onLoad` / `shouldApplyMixin` |
| &emsp;Other open (`Weaving.context`, JNI args, `Entrypoints.open`) | 306.6 | 288.5 | 16.8 | 15.6 | Runs before `Scale.LOADER` / between hooks |
| **Entrypoints (`load_and_entry - open`)** | **5,063.5** | **5,241.4** | **210.9** | **135.8** | Includes class loading, rewrite, weave, bridge/model, post-entry |
| &emsp;Rewrite/shims (`Scale.REWRITE`) | 2,478.4 | **2,541.5** | 97.6 | 15.5 | 3,656 classes; warm greedy188 hits only **2/3,656** (PID-keyed absent path bug) |
| &emsp;Class loading (`parent`+`missing`+`lookup`+`read`+`define`) | 741.2 | 771.8 | 11.8 | 12.4 | `define` 392, `read` 209, `parent` 117, `lookup` 53, `missing` 1 ms |
| &emsp;Mixin weave (`Scale.WEAVE`) | 110.3 | 117.6 | 0.6 | 0.6 | 3,659 checks |
| &emsp;Bridge upcalls (total, inclusive of host/model below) | 617.2 (14,286×) | 643.0 (14,286×) | 52.7 (253×) | 57.9 (253×) | All `Bridge` JNI calls (marshalling + lock + host/model) |
| &emsp;&emsp;of which H4 model calls (`Backend::model`) | 372.9 (12,311×) | 384.8 (12,311×) | 7.9 (204×) | 7.3 (204×) | `HostSession` interpreter game/loader models |
| &emsp;&emsp;of which `StdHost` direct calls | 8.2 (947×) | 8.7 (947×) | 0.2 (17×) | 0.2 (17×) | Direct host/static-field answers |
| &emsp;Sandbox model (`Boundary.model`) | 180.7 (809×) | 184.4 (809×) | 0.2 (35×) | 0.3 (35×) | 228 µs/call avg on greedy188 (VFS/file models) |
| &emsp;Sandbox I/O + count (`Boundary.io` + `count`) | 8.6 (211×) | 9.2 (211×) | 0.1 (17×) | 0.1 (17×) | File streams + counted calls |
| &emsp;Post-entry (`release_caches` / `verify_cache` / `trim`) | 230.2 | 245.5 | 6.3 | 1.5 | `release_caches` **236.0 ms** on warm greedy188 (flushes 187 dirty `.jarcache` files) |
| &emsp;Mod bytecode & GC pauses (residual) | 696.9 | 727.8 | 41.6 | 48.0 | Includes SerialGC pause share (~731 ms total across open+entry) |

### Native RSS by owner (`DECAF_SCALE_SMAPS=1` + HotSpot NMT, warm launches)

Reconciling `/proc/self/smaps`, `mallinfo2`, and HotSpot NMT (`-XX:NativeMemoryTracking=summary`) on `greedy188` and `fapi`:

| RSS owner | Greedy 188 at ready MiB | Greedy 188 post-GC MiB | Fabric API at ready MiB | Fabric API post-GC MiB | Source / attribution |
|---|---:|---:|---:|---:|---|
| **JVM heap (committed)** | **123.3** | **53.1** | **26.3** | **22.2** | `Scale` / NMT `Java Heap` (live after GC: 32.0 MiB / 10.0 MiB; peak 123.3 / 26.3 MiB) |
| **Metaspace + Class space** | **49.7** | **49.7** | **15.4** | **15.4** | NMT: Metadata 37.6 + Class space 12.1 MiB (13,052 classes) / 11.3 + 3.6 MiB (4,560 classes) |
| **Code cache (mmap)** | **9.4** | **9.4** | **5.1** | **5.1** | NMT `Code` mmap (plus 4.7 / 1.7 MiB Code malloc below) |
| **JVM internal mmap** (Thread, GC, Internal) | **1.0** | **1.0** | **0.8** | **0.8** | NMT mmap (11 threads) |
| **Rust host tables + bridge + libzip (`malloc`)** | **62.8** | **62.6** | **6.1** | **5.8** | `mallinfo2` in-use (`88.5` / `17.8` MiB) minus HotSpot NMT malloc (`25.6` / `11.7` MiB); resolve-only Rust live is `36.6` / `1.4` MiB |
| **HotSpot C-heap (`malloc`)** | **25.6** | **25.6** | **11.7** | **11.7** | NMT malloc (excl. NMT tracking): Symbol 12.0, Arena 6.3, Code 4.7, Class 1.4, other 1.2 MiB |
| **glibc free arena fragmentation (`fordblks`)** | **~24–45** | **~24–45** | **~0.5–1** | **~0.5–1** | `mallinfo2` `arena=281–304 MiB`, `fordblks=204–227 MiB` across 4 parse arenas + resolve arena; residual dirty pages in `anon` |
| **Mapped jars / `facts.bin` / `.jarcache`** | **0.23** | **0.23** | **0.23** | **0.23** | `smaps` `jars=0`, `factsbin/file=0.23 MiB` (JDK 25 `ZipFile` & `lazyjars` use `pread`, not `mmap`; `facts.bin` uses `MADV_DONTNEED`) |
| **JDK `modules` jimage + CDS (`classes.jsa`)** | **20.1** | **20.1** | **16.5** | **16.5** | `smaps`: CDS `14.3` + `lib/modules` `5.8` (greedy) / `2.3` (fapi) |
| **Executable + shared libs (`decaf-hotspot`, `libjvm.so`, …)** | **37.6** | **37.6** | **36.2** | **36.4** | `smaps`: `exe` 18.6 + `libs` 18.9 MiB |
| **Total `smaps` RSS** | **353.9–375.4** | **283.5–304.7** | **118.9** | **113.8** | Matches `rss_kib.after_entry` / `rss_after_gc_kib` (within ±10 MiB arena variance on greedy188) |

### Key findings (ranked by impact)

1. **Warm rewrite cache is completely broken on `greedy188` (`hits=2/3,656`, ~2,540 ms rewrite + 236 ms flush + GC/heap churn):** `respackopts` nests `muscript-all-2.1.1.jar` and `muscript-encapsulated-26.3.0+forge.jar`, whose manifests declare absent `Class-Path` entries. `fabric.rs` extracts nested jars into `/tmp/decaf-fabric-<PID>-0/`, so `RewriteCache` resolves those absent entries to PID-dependent paths and hashes `missing.toString()` into `packDigest`. Every launch generates a fresh `versionDigest`, misses 100% of `.jarcache` files, rewrites all 3,656 classes, flushes 187 new `.jarcache` files (15.6 MiB/launch leaked on disk), and pays ~2.8 s + extra heap/GC pressure.
2. **Serial nested jar copy & parse (`nested`: 549–583 ms on `greedy188`, 47–56 ms on `fapi`):** `fabric.rs::resolve` reads each of ~177 nested jars from `RealResolver`'s extracted copy, writes a second copy to `archives_dir`, and parses `NativeJar::from_bytes_on_disk` serially on 1 thread while root jars parse on 4 cores.
3. **`RealResolver.entryCertain` O(K²) ZipFile re-opens (`real_select`: 584 ms on `greedy188`, 320 ms on `fapi`):** For every nested jar, `entryCertain` opens `new ZipFile(parent)` and scans all declared `jars` entries again (45+ opens / 2,025 lookups on `fabric-api.jar` alone), plus repeats reflective `Method`/`Field` lookups inside the loop.
4. **SerialGC `-Xmn8m` premature promotion on `greedy188` (230 pauses / 731 ms; 123 MiB peak heap for 31.9 MiB live):** An 8 MiB young generation forces minor GC every ~6.4 MiB of Eden during Mixin/rewrite/class loading, spilling transient objects into Tenured and inflating RSS at ready by ~79 MiB above GC-RSS.
5. **Startup Java & Rust scan/allocation churn (`open` 1,409 ms, `decisions` 327 ms, `sandbox_model` 184 ms, cold `rewrite` 2,500 ms):**
   - `Configs.java` calls uncached `owners.owner(target)` (searching 20+ parent jars including 20 MiB `shims.jar`) for every mixin target.
   - `JarIndex.of` uses `ArrayList.remove(0)` / `addAll(0, ...)` and allocates UTF-8 `byte[]`, package `String`, and boxed `Integer` per zip entry (50k+ entries).
   - `fabric.rs` scans `providers.iter().any(|p| p.contains_class(...))` linearly in `decisions` and `state_and_rows`.
   - `ModClassLoader` / `FabricClassLoader` / `Rewrite` scan bytecode twice with redundant `instanceof` / lookup work on cold rewrites.
   - `Boundary.model` averages 228 µs/call across 809 calls (184 ms).
6. **Architectural costs deferred past this round:** Interpreter `StdHost` resolve (`parse` + `seed` + `rehome` = ~2.5 s, 36–63 MiB Rust live, ~24–45 MiB residual glibc arena fragmentation), cross-launch resolve/selection cache, Log4j2 `game_logging_ms` (120–128 ms) deferral/AppCDS, and unified Mixin config parsing across Rust + Java + SpongePowered Mixin.

### Before / after on `hotspot-perf-r1` (`213e34230` → `678bb7df2`, interleaved median of 3)

Measured interleaved (`base` / `head` alternating per repetition, 3 reps, same `standard-4` agentbox sandbox, `lowmem`, no archive, `DECAF_SCALE_GC=1`, dedicated-server side, `unshare -rn`):

#### Greedy 188 mods (`greedy-r14.json` kept set)

| Mode | Metric | Before (`213e34230`) | After (`678bb7df2`) | Delta |
|---|---|---:|---:|---:|
| **warm** | Time-to-ready | 11,062 ms | **7,913 ms** | **−3,149 ms (−28.5%)** |
| **warm** | RSS at ready (`after_entry`) | 384.0 MiB | **320.9 MiB** | **−63.1 MiB (−16.4%)** |
| **warm** | GC-RSS (`rss_after_gc`) | 305.2 MiB | **278.5 MiB** | **−26.7 MiB (−8.7%)** |
| **warm** | Peak RSS (`ru_maxrss`) | 394.0 MiB | **351.8 MiB** | **−42.2 MiB (−10.7%)** |
| **warm** | JVM heap high water (used / comm) | 122 / 122 MiB | **90 / 91 MiB** | **−32 / −31 MiB (−26.2%)** |
| **warm** | Post-trim committed heap | 52 MiB | **42 MiB** | **−10 MiB (−19.2%)** |
| **warm** | Launch GCs | 230× / 716 ms | **109× / 360 ms** | **−121 GCs / −356 ms** |
| **warm** | Rewrite cache hits | 2 / 3,656 | **3,461 / 3,656** | **+3,459 hits (94.7%)** |
| **cold** | Time-to-ready | 11,256 ms | **10,609 ms** | **−647 ms (−5.7%)** |
| **cold** | RSS at ready (`after_entry`) | 385.8 MiB | **363.9 MiB** | **−21.9 MiB (−5.7%)** |
| **cold** | GC-RSS (`rss_after_gc`) | 306.9 MiB | **279.9 MiB** | **−27.0 MiB (−8.8%)** |
| **cold** | Peak RSS (`ru_maxrss`) | 395.0 MiB | **374.9 MiB** | **−20.1 MiB (−5.1%)** |
| **cold** | JVM heap high water (used / comm) | 122 / 122 MiB | **121 / 122 MiB** | −1 / 0 MiB (trim 52 → 46 MiB) |
| **pure_cold** | Time-to-ready | 11,119 ms | **10,570 ms** | **−549 ms (−4.9%)** |
| **pure_cold** | RSS at ready / GC-RSS / Peak | 378.8 / 299.6 / 388.5 MiB | **368.6 / 283.8 / 381.6 MiB** | −10.2 / −15.8 / −6.9 MiB |
| **resolve-only** | RSS / HWM | 106.1 / 255.1 MiB | **84.7 / 246.2 MiB** | **−21.4 / −8.9 MiB** |

#### Fabric API alone (`fabric-api-0.168.0+26.3.jar`)

| Mode | Metric | Before (`213e34230`) | After (`678bb7df2`) | Delta |
|---|---|---:|---:|---:|
| **warm** | Time-to-ready | 964 ms | **946 ms** | **−18 ms (−1.9%)** |
| **warm** | RSS at ready (`after_entry`) | 125.2 MiB | **125.5 MiB** | +0.3 MiB |
| **warm** | GC-RSS (`rss_after_gc`) | 113.3 MiB | **111.9 MiB** | **−1.4 MiB** |
| **warm** | JVM heap high water (used / comm) | 25 / 26 MiB | **25 / 26 MiB** | 0 / 0 MiB (trim 21 → 19 MiB) |
| **cold** | Time-to-ready | 1,060 ms | **1,014 ms** | **−46 ms (−4.3%)** |
| **cold** | RSS at ready (`after_entry`) | 129.3 MiB | **130.6 MiB** | +1.3 MiB |
| **cold** | GC-RSS (`rss_after_gc`) | 115.4 MiB | **115.1 MiB** | −0.3 MiB |
| **cold** | JVM heap high water (used / comm) | 27 / 28 MiB | **27 / 28 MiB** | 0 / 0 MiB (trim 21 → 19 MiB) |
| **pure_cold** | Time-to-ready | 1,254 ms | **1,225 ms** | **−29 ms (−2.3%)** |
| **pure_cold** | RSS at ready / GC-RSS | 129.4 / 115.7 MiB | **129.3 / 113.8 MiB** | −0.1 / −1.9 MiB |

#### Changes landed in this round

1. **`e886073cb`** — Key absent `Class-Path` entries in `RewriteCache` by parent jar fingerprint + entry token (`closure-v2`) instead of PID-dependent temp path (`greedy188` warm hits `2 → 3,461/3,656`, rewrite `2,534 → 343 ms`, warm total `−2.8 s`, heap peak `122 → 90 MiB`, RSS `−45 MiB`).
2. **`d77d04366`** — Move `RealResolver`'s extracted nested jars via `fs::rename`, parse nested jars in parallel across cores, participate on the resolve thread, and replace O(N) provider scans with `linked_classes` / `HashMap` lookups (`nested` `562 → 265 ms`, `decisions` `343 → 193 ms`, resolve-only RSS `106.1 → 84.7 MiB`).
3. **`beb1dfb0c`** — Cache per-parent zip scans and hoist reflection in `RealResolver.entryCertain` (eliminates O(K²) `ZipFile` re-opens on parent jars such as `fabric-api.jar`).
4. **`7bccc86f7`** — Cache `Configs.owners.owner(target)` with `JarIndex` O(1) `isGame` short-circuit, fast-path `Service.refuseDecaf`, cut `JarIndex.of` allocation churn, and avoid per-method lambda/array allocation in `ModClassLoader` / `FabricClassLoader` (`mixin_open` `376 → 328 ms`, `loader` `205 → 198 ms`).
5. **`06ec59a3a`** — Share static `EMPTY_JAR` in `sandbox::file` and fuse `LinkedClassTable` jar/resource linking into single-pass merges (`seed` `893 → 814 ms`, `sandbox_model` `184 → 161 ms`).
6. **`d610d2b0e`** — Tighten `lowmem.opts` heap free ratios from `10/30` to `5/20` (post-trim committed heap `52 → 46 MiB` cold, `48 → 42 MiB` warm on `greedy188`; `21 → 19 MiB` on `fapi`, with identical GC counts).

#### Bigger architectural ideas not yet built (ranked)

1. **Skip or lazily build the interpreter `StdHost` linked table on HotSpot launches** (~2.2 s wall time, ~36–63 MiB Rust live + ~24–45 MiB glibc fragmentation on `greedy188`; only 84 / 47,290 dormant classes are ever revived by model calls). *Plan:* keep `NativeJar` metadata + class-index table lightweight in Rust, parse/link individual classes into `StdHost` only on first interpreter/model fallback.
2. **Cross-launch resolved selection & jar-summary cache** (~1.8 s warm on `greedy188`: `real_select` ~580 ms + `parse` ~1,200 ms + `nested` ~265 ms). *Plan:* content-hash the input jar set + Fabric Loader version + `shims.jar` digest, caching the `RealResolver` selection, extracted nested jars (content-addressed), and serialized `NativeJar` headers/manifests.
3. **Dedicated arena or isolated allocator for resolve scratch** (~24–45 MiB residual glibc `fordblks` RSS + ~360 ms `rehome` on `greedy188`). *Plan:* run transient `NativeJar` parse allocations in a disposable allocator/arena or worker process so freeing parse scratch returns 100% of pages to the OS without `rehome` cloning.
4. **Defer Log4j2 programmatic configuration or add selective AppCDS for runtime + Log4j2 + Mixin** (`game_logging_ms` = 120–128 ms on every launch, ~13% of `fapi` warm; `mixin_open` + `mixin_select` = ~775 ms on `greedy188`). *Plan:* initialize Log4j2 lazily on first logger call or pre-train selective AppCDS covering `rt.jar` + logging/ASM/Mixin jars.
5. **Unify Mixin config/target parsing across Rust, `Configs.java`, and SpongePowered Mixin** (`mixin_rows` 26 ms + `mixin_open` 328 ms + `mixin_select` 449 ms = ~800 ms on `greedy188`). *Plan:* parse mixin JSON configs and class-owner maps once and pass the validated metadata across Rust and Java instead of re-reading and re-parsing every config three times.
