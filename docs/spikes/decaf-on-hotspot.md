# Spike: Decaf-on-HotSpot (an embedded JDK for mod bytecode, Decaf's Rust models for the game)

**Question.** Can Decaf keep its Rust host, its models of Minecraft, Fabric and NeoForge, and still run mod bytecode
on an embedded HotSpot JVM with the real JDK, with no Minecraft or NeoForge bootstrap? If it can, what do memory,
startup and speed look like for giant modpacks on low-end hardware?

**Short answer.** **Yes, it runs, but not yet at the speed or the parity that would justify it.** The parts
that were proven:

- The JVM floor is low. Creating the embedded VM costs **42–55 ms and +35 MiB**. With the shims and four real jars,
  one jar's peak RSS is **78–116 MiB**. The full NeoForge JVM costs 7.1 s and 477 MiB before any mod.
- Real mod jars load unmodified. Fabric and NeoForge entrypoints run and call Decaf's own models.
- The per-mod memory slope is **3.0–3.4 MiB per mod** (marginal, N = 50 → 200, every class of every jar loaded and
  linked).

What stops it today:

1. **Every host call costs microseconds with this bridge.** Collective's `onWorldTick` runs at **9.4–10.2 µs per
   call** warm, against Decaf's 110.6 µs. That is about 11× better, not the ~1,500× of a real JVM (72 ns). Its one host
   call dominates. A bare Java→Rust native crossing is 10 ns, so the cost is in the bridge's value translation and in
   building an interpreter `Runtime` per call (6.1 µs per call without it, 29.8 µs with it).
2. **Half of Decaf's game model lives in the interpreter, not the host.** That half has to be hoisted out, with its
   per-execution state, before a second runtime can share it.
3. **Class loading is slow at pack scale.** It takes **250–400 ms per mod**, and 200 mods took 54–78 s, eagerly.

Parity with Decaf's own run:

- **Collective:** matched (`ran-hollow`, and the 2 counted calls are a subset of Decaf's 6).
- **carryon:** matched (`ran-hollow`, 6 counted, the same registration).
- **Runes:** partial. 12 of Decaf's 17 registrations, identical in order and typing.
- **Nature's Compass:** refused, where Decaf gives `ran-hollow`.

Recommendation: keep Decaf as the runtime. Fund one more stage of this, a cheap boundary plus hoisted models, with a
hard gate (§8) before it goes anywhere near the mod.

Every number here was measured for this spike on agentbox `standard-4` (4 vCPU, 12 GiB), the JDK 25 at
`/opt/jdk25` in the `decaf-dev` snapshot, unless it names another source. Anything not measured says **not measured**. Medians are of 3 runs.
The comparison columns quote `docs/spikes/embedded-jvm.md` (branch `astra/embedded-jvm-spike`, "the embedded-JVM
spike") and the Decaf baseline this spike re-ran on the same sandbox type
(`crates/decaf-hotspot-spike/scripts/decaf_baseline.sh`).

## 1. What was built

`crates/decaf-hotspot-spike/` is a standalone crate with its own workspace. The root workspace excludes it, and
nothing in the mod uses it. It has about 3.3k lines: 1.5k Rust, 1.3k Java and 0.5k Python and shell.

```
Rust process
 ├─ horizon_native_java::NativeJar   reads the jar: metadata, entrypoints, seeds a StdHost (as the probe does)
 ├─ JNI Invocation (jni 0.21)        creates HotSpot in-process from $JAVA_HOME/lib/server/libjvm.so
 ├─ natives: decaf.rt.Bridge.call/callNamed/getStatic/getField  ──►  bridge.rs  ──►  StdHost + runtime models
 └─ HotSpot
     ├─ real JDK 25 + real libraries (Guava, Gson, DFU, Brigadier, fastutil, netty, joml, log4j-api, …)
     ├─ shims.jar: generated net/minecraft/**, com/mojang/** (non-library), net/fabricmc/**, net/neoforged/**
     └─ ModClassLoader per mod set: the jar + its nested jars, two load-time rewrites
```

- **Facts** (`tools/api_census.py`, `tools/api_facts.py`). A constant-pool census of the jars lists every
  external class and member they name. That includes types named only in descriptors or signatures, such as a
  listener's event parameter. The census is resolved against the real API jars: Mojang's server jar (26.3), Fabric
  API 0.161.0, Fabric Loader 0.19.3, and NeoForge 26.3.0.101 with FML, bus and mergetool. That gives the shim classes
  and their supertype closure, the declared types of every member, the abstract methods of shim interfaces, and
  `equals`/`hashCode`/`toString` wherever the real class overrides them. Each member gets a number.
- **Shims** (`java/decaf/rt/ShimGen.java`, JDK 25 `java.lang.classfile`). Each shim class has exactly the referenced
  members. Each body boxes its arguments and calls one native, `Bridge.call(memberId, receiver, Object[])`. Shims
  have these parts:
  - real enums, whose constants are real fields, with `values`/`valueOf`;
  - record members;
  - a marker constructor chain, so Rust can allocate a shim for a host value;
  - `$$Impl` classes for shim interfaces and abstract classes;
  - `$$Impl` subclasses for library interfaces and abstract library classes that are used as declared types (DFU's
    `MapCodec`). Their methods dispatch by name.

  A field on a shim becomes accessor methods.
- **ModClassLoader** (`java/decaf/rt/ModClassLoader.java`) makes two rewrites and changes nothing else. The first
  turns `get/putstatic` and `get/putfield` on a shim owner into `invokestatic` of the accessor. Both are 3 bytes, so no
  offset moves. The second points `LambdaMetafactory` `invokedynamic` sites at `decaf.rt.Lambdas`. That bootstrap
  records Decaf's lambda key (`source#method:site:iface:impl`) the first time an object is created, then relinks the
  call site to the plain target. Verification, linking, string-concat indy, records and switches are all HotSpot's
  own. The loader is also the thread context loader, as Knot and FML set it, so `ServiceLoader` works.
- **Bridge** (`src/bridge.rs`) translates values both ways, by declared descriptor:
  - Primitives and boxes map directly.
  - Strings become `Value::Ref`.
  - Class literals become `HostKind::Class`.
  - Lambdas become Decaf's `@indy:` callback token.
  - Shim enum constants become the host's enum value.
  - Mod objects become `HostKind::JarObject` handles. Mod arrays become `HostKind::Array` handles, which the host never
    reads into.
  - Host values come back as allocated shim instances. Identity is stable, both ways.

  Anything it cannot translate exactly is a **counted refusal**: it throws `decaf.rt.Refused` and adds to the count.
  Host calls go through Decaf's three doors in Decaf's order: `allocating_call` / `allocating_static_field` first,
  then the model call.
- **Runtime models through an empty jar.** A large part of Decaf's game model lives on `impl Runtime` (the
  interpreter), not on `StdHost`. Examples are text components, `StreamCodec`, the content builders,
  `Shapes.or` and `ModConfigSpec`. 91 of the 304 files in `horizon-native-java/src` carry `impl Runtime` blocks. The
  spike reaches those models by calling `NativeJar::default()` (a jar with no classes, so nothing is interpreted)
  through `invoke_virtual_with_args`, which is public, and through `invoke_static_site_with_args`. The second one is a
  15-line `#[doc(hidden)]` door this spike adds to `lib.rs`. It mirrors the first one with the runtime's own
  `call_static`. `DECAF_HOST_ONLY=1` switches back to StdHost's doors alone, and §4 compares the two.
- **Driving** follows the probe's order. The binary seeds the host from the jar with `try_seed_host`, then runs the
  discovered entrypoints:
  - **Fabric:** `onInitialize`.
  - **NeoForge:** the first constructor in class-file order, with `ModContainer` from `neoforge_mod_container`,
    `IEventBus` from the container's `getEventBus`, and `Dist`.

  It reports Decaf's own verdict function over (ran, failures, counted). The counted figure is unknown host calls
  plus bridge refusals. It also reports registrations, listeners and game listeners from `StdHost::game_listeners`.

## 2. The jars

| Jar | Loader | Why |
|---|---|---|
| `runes-fabric-1.3.2+26.3` | Fabric | Clean in Decaf (`ran-clean`, 17 registrations, 0 counted) |
| `collective-26.3.0-8.88` | Fabric | Counted in Decaf (`ran-hollow`, 6 counted). Owns the hot tick listener the earlier spike measured |
| `NaturesCompass-26.3-3.3.1-neoforge` | NeoForge | Counted in Decaf (`ran-hollow`, 7 counted) |
| `carryon-neoforge-26.3-2.12.1` | NeoForge | Counted in Decaf (`ran-hollow`, 6 counted), with a `ModConfigSpec` |

The census of the four jars names **850** Fabric-side and **457** NeoForge-side shim classes. They have **2,539**
and **1,343** members, of which 290 and 96 are absent from the real API jars (other mods' APIs: JEI, REI,
Architectury…). ShimGen turns them into 1,108 and 644 class files (756 KiB and 440 KiB jars). The 40-jar Fabric
corpus (§5) needs 3,094 classes and 11,105 members.

## 3. Measured table

Medians of 3 runs. Times are wall clock inside the process. RSS is from `/proc/self/status`. "Tuned" is
`-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m`. "tuned_all" adds `-Xss512k
-XX:ReservedCodeCacheSize=32m -XX:MaxMetaspaceSize=128m -XX:TieredStopAtLevel=1`. The Decaf columns for Runes and
Collective were re-run for this spike on the same sandbox type (`decaf_baseline.sh`: the probe binary, `--profile
fast`, wall time and peak RSS of the whole process). The full-JVM column is quoted from the embedded-JVM spike, §4.

| | Decaf interpreter | Decaf-on-HotSpot (this spike) | Full NeoForge + MC JVM, tuned (embedded-JVM spike) |
|---|---|---|---|
| **JVM create** | none | 42.7 ms default; 54.9 ms tuned; 111.6 ms with `-Xshare:off` | part of a 7.11 s boot with no mods |
| **RSS of the empty VM** | none | +35.3 MiB over the process (40.2 MiB total default, 37.5 MiB tuned_all) | 477 MiB with no mods |
| **Runes: verdict / counted / registrations** | ran-clean / 0 / 17 | ran-partial / 4 / 12 | not tested (Fabric jar) |
| **Runes: time / peak RSS** | 55 ms / 24.9 MiB | 579 ms / 88.1 MiB tuned; 535 ms / 82.5 MiB tuned_all | not tested |
| **Collective: verdict / counted** | ran-hollow / 6 | ran-hollow / 2 | loads (NeoForge build) |
| **Collective: time / peak RSS** | 420 ms / 40.8 MiB | 931 ms / 112.3 MiB tuned; 791 ms / 105.1 MiB tuned_all | part of 9.60 s / 545 MiB with 12 jars |
| **Nature's Compass: verdict / counted** | ran-hollow / 7 | refused / 14 | loads |
| **Nature's Compass: time / peak RSS** | **not measured** in this re-run | 503 ms / 82.6 MiB tuned; 432 ms / 77.9 MiB tuned_all | part of the 12-jar boot |
| **carryon: verdict / counted / registrations** | ran-hollow / 6 / 1 | ran-hollow / 6 / 1 (the same `carry_on_data` attachment) | not in that spike's 12 |
| **carryon: time / peak RSS** | **not measured** in this re-run | 496 ms / 82.8 MiB tuned; 464 ms / 78.0 MiB tuned_all | not tested |
| **Per-mod slope (§5)** | in-process slope **not measured** (the probe runs one jar per process; 9–80 MiB per jar process, per the embedded-JVM spike) | **3.0–3.4 MiB and 250–400 ms per mod**, marginal from N = 50 to 200 | about 5.7 MiB per jar ((545 − 477) MiB over 12 jars) |
| **Hot tick: Collective `onWorldTick`, warm** | 110.6 µs per call (embedded-JVM spike) | **9.75 µs** tuned (9.44 µs host-only doors, 10.16 µs default, 9.86 µs C1 only), with 1 counted host call per firing | 72 ns |
| **Same, first 1,000 calls** | **not measured** | 34.8 ms tuned; 28.3 ms C1 only; 55.4 ms default | 3.8 ms |
| **One Java→Rust native crossing** | none (in-process Rust) | **9.7–10.0 ns** (`void`), 10.6–11.2 ns (`long`→`long`); a plain Java static call is 1.6–1.9 ns | 10 ns (primitives) |
| **One answered shim call**, `Identifier.fromNamespaceAndPath` (2 Strings → host value) | **not measured** | **6.1 µs** through StdHost's doors; **28.7–31.6 µs** through the runtime-model door | the method runs in Java (**not measured**) |
| **GC pause p99 / max on a tick loop (§6)** | no GC | Serial 22.9 / 156.5 ms; G1 14.9 / 15.7 ms; ZGC 0.068 / 0.88 ms | 15–28 ms (that spike's G1/Serial) |

Breaking one HotSpot run down (Collective, tuned): seeding the host from the jar takes 80 ms, as in Decaf. The VM
takes 44 ms and +35.3 MiB. Loading the shims, libraries and mod, plus running the entrypoint, takes 790 ms and
+52.9 MiB. For Runes the same three steps take 12 ms, 44 ms (+35.2 MiB) and 510 ms (+40.4 MiB).

### JVM flags, per jar (load + entrypoint ms / peak RSS MiB, median of 3)

| config | Runes | Collective | Nature's Compass | carryon |
|---|---|---|---|---|
| default (G1) | 525 / 91.5 | 844 / 116.3 | 438 / 83.8 | 429 / 83.9 |
| `-Xshare:off` (no CDS) | 585 / 85.0 | 810 / 112.6 | 504 / 79.9 | 459 / 78.6 |
| tuned | 510 / 88.1 | 790 / 112.3 | 440 / 82.6 | 431 / 82.8 |
| tuned + `-Xss512k` | 544 / 88.4 | 829 / 113.5 | 428 / 82.3 | 461 / 82.8 |
| tuned + `ReservedCodeCacheSize=32m` | 538 / 88.1 | 777 / 113.0 | 415 / 82.2 | 422 / 82.6 |
| tuned + `MaxMetaspaceSize=128m` | 490 / 88.1 | 772 / 113.8 | 439 / 82.1 | 418 / 83.1 |
| tuned + `TieredStopAtLevel=1` | 440 / 82.6 | 686 / 104.1 | 389 / 78.0 | 368 / 78.0 |
| tuned + all four | 470 / 82.5 | 647 / 105.1 | 372 / 77.9 | 392 / 78.0 |
| **AOT cache** (`AOTMode=record/create`, `AOTCacheOutput`) | **not measured** | **not measured** | **not measured** | — |

- **CDS** halves VM creation (43 vs 112 ms). It costs about 6 MiB of RSS (the mapped archive) and changes per-jar
  time by under 15%.
- **`TieredStopAtLevel=1`** (C1 only) is the one flag that moves both numbers. It cuts 3–6 MiB and 10–20% of load
  time, and halves the cold tick (28 vs 35 ms per 1,000 calls). Warm speed is the same within 2%, because the bridge
  dominates. On pack scale it is the slowest loader (390 vs 265–277 ms per mod, §5).
- **Compact object headers, `-Xss512k`, the code cache cap and the metaspace cap** made no difference above run-to-run
  noise at one jar (±1 MiB, ±30 ms). The metaspace cap matters only as a ceiling: 200 mods use 365–379 MiB of
  metaspace (§5), so `MaxMetaspaceSize=128m` would fail a big pack.
- **AOT cache:** not measured. Two attempts both wrote a **0-byte AOT configuration** from the JNI-created VM:
  - A two-step `-XX:AOTMode=record` run, leaving through `System.exit` in one attempt and through `DestroyJavaVM` in
    the other. `java -XX:AOTMode=create` then refused it: "Must be a valid AOT configuration generated by the current
    JVM".
  - JDK 25's one-step `-XX:AOTCacheOutput`.

  The next attempt would record under the `java` launcher with a Java-side harness. Mod classes from a custom loader
  are not cached anyway (JEP 483), so the most a cache can save is the JDK, libraries and shims.

## 4. Parity against Decaf's own run

The same jar was run through the same seeding, the same entrypoint discovery and the same verdict function. "Counted"
is unknown host calls plus bridge refusals. Bridge refusals were 0 in every run.

| Jar | Decaf | HotSpot, runtime-model door | HotSpot, StdHost doors only (`DECAF_HOST_ONLY=1`) |
|---|---|---|---|
| Runes | ran-clean, 0 counted, 17 registrations | **ran-partial**, 4 counted, 12 registrations | ran-partial, 4 counted, 12 registrations |
| Collective | ran-hollow, 6 counted; game listeners in 12 event kinds | **ran-hollow, 2 counted**; 10 listeners in 8 event kinds | ran-hollow, 14 counted |
| Nature's Compass | ran-hollow, 7 counted; 3 game listeners | **refused**, 14 counted | refused, 44 counted |
| carryon | ran-hollow, 6 counted, 1 registration; 10 game listeners | **ran-hollow, 6 counted, 1 registration**; 0 listeners | ran-hollow, 8 counted |

- **Runes.** HotSpot's 12 registrations are Decaf's registrations 3–14, the same ids, in the same order, with the same
  `typed` flags. The two before them come from BundleAPI's own entrypoint in the nested jar
  (`bundleapi:custom_bundle_contents`), which the spike does not run. The three after them are the rune pouches.
  BundleAPI's `CustomBundleContentsComponent$Builder extends GrowableMutableContainer` (a game class) and reads the
  inherited game field `items` through its own class, so HotSpot throws `NoSuchFieldError` (§7). The 4 counted calls
  are `RecipeSynchronization#synchronizeRecipeSerializer`, `DataComponentType$Builder#persistent`,
  `RecipeSerializer#streamCodec` and `Shapes#or`. `Shapes.or` receives a Java varargs array, which only the
  interpreter's heap could have held.
- **Collective.** Both counted calls (`MapColor.ICE`, `MapColor.WATER`) are in Decaf's 6. Decaf's other 4 are:
  - `URL#openConnection`, which **runs for real on HotSpot** (§7);
  - `Language#loadDefault`;
  - two `AutomaticEventSubscriber#inject` for NeoForge subscribers, which the spike does not run.

  The missing event kinds (`block_break_before`, `level_tick_end`, `player_join`, `server_tick_end`) and the doubled
  ones in Decaf come from that NeoForge-side injection and from bootstrap injectors (`run_bootstrap_injectors`), both
  interpreter-side.
- **Nature's Compass** fails in its constructor: `ModConfigSpec$Builder.comment(String)` answers `null`, and the next
  `define` throws a `NullPointerException`. Decaf models `ModConfigSpec` (`mod_config_spec.rs`), but on the runtime.
  The model keeps its builder state in the `Runtime`'s per-execution heap, and the builder object itself is made by
  `new` through a shim constructor, which reaches the host door, not the runtime's `new`. The other counted calls are
  `DataComponentType$Builder#persistent` ×9, `BlockPos.CODEC`, `IEventBus#addListener` and
  `PermissionTypes.BOOLEAN`. The last three are in Decaf's 7 too.
- **carryon.** The verdict and registration match, but by different routes. Decaf counts 6
  `AutomaticEventSubscriber#inject`. HotSpot counts 6 `ModConfigSpec$Builder` calls for the same reason as Nature's
  Compass, and it doesn't inject subscribers at all, so it has 0 listeners.
- **The runtime-model door matters most:** it cut counted calls from 14 to 2 (Collective) and from 44 to 14 (Nature's
  Compass). For Runes, it answered `withStyle` and `StreamCodec.composite`.

## 5. Per-mod memory slope

`copies` creates the VM, then makes N fresh `ModClassLoader`s, each over the next jar of a 40-jar Fabric corpus taken
round-robin, with corpus-wide shims. It loads every class of each jar and links it (`getDeclaredMethods`, which
verifies). This is the upper bound: Fabric and FML load lazily.

| config | N | load + link | classes loaded (failed) | class bytes | RSS after | metaspace | heap after GC |
|---|---:|---:|---:|---:|---:|---:|---:|
| default | 0 | 3 ms | 0 | 0 | 45.7 MiB | 0.6 MiB | 1.9 MiB |
| default | 10 | 4.5 s | 2,929 (885) | 10.0 MiB | 211.0 MiB | 23.4 MiB | 17.2 MiB |
| default | 50 | 16.1 s | 13,738 (5,225) | 45.4 MiB | 464.9 MiB | 101.1 MiB | 59.4 MiB |
| default | 200 | 54.0 s | 54,045 (21,700) | 176.9 MiB | 973.6 MiB | 364.6 MiB | 193.6 MiB |
| tuned | 200 | 56.2 s | 54,045 (21,700) | 176.9 MiB | 793.5 MiB | 379.3 MiB | 178.6 MiB |
| tuned_c1 | 10 | 4.0 s | 2,929 (885) | 10.0 MiB | 158.8 MiB | 22.7 MiB | 15.7 MiB |
| tuned_c1 | 50 | 18.3 s | 13,738 (5,225) | 45.4 MiB | 300.5 MiB | 100.9 MiB | 53.9 MiB |
| tuned_c1 | 200 | 78.0 s | 54,045 (21,700) | 176.9 MiB | 748.4 MiB | 377.8 MiB | 178.6 MiB |

**Slope.** Marginal from N = 50 to N = 200 (an average mod: 270 classes, 0.9 MiB of class files):

- **RSS:** 3.39 MiB per mod (default), 2.98 (tuned), 2.99 (tuned_c1). A least-squares fit over all four points
  gives 4.28, 3.42 and 3.31 MiB per mod.
- **Metaspace:** 1.8–1.9 MiB per mod.
- **Heap after a full GC:** 0.9 MiB per mod.
- **Load + link:** 253 ms per mod (default), 271 (tuned), 398 (tuned_c1).

So for 200 mods: 0.75–0.97 GiB and 54–78 s if every class loads. Most of the time is not HotSpot's own loading. How
much of the 250–400 ms per mod is the load-time ClassFile transform was **not measured**. The transform regenerates
stack maps with a resource-parsing hierarchy resolver, and 29% of classes fail to resolve against other mods' absent
APIs. Splitting it out is the first thing to measure next.

## 6. GC pauses on a tick-like loop

3,000 ticks. Each tick makes 20 listener calls (Collective's tick lambda with its one counted host call) and allocates
2 MiB of garbage. 1/64 of it is kept in a 200k-slot ring. `-Xmx512m`, compact headers. Pauses come from
`-Xlog:gc*,safepoint` over 3 runs.

| GC | tick p50 | tick p99 | tick max | GC pauses | pause p50 | pause p99 | pause max | safepoint max |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Serial | 0.68 ms | 7.63 ms | 20.9 ms | 354 | 6.02 ms | 22.85 ms | 156.5 ms | 156.6 ms |
| G1 | 0.62 ms | 7.53 ms | 12.5 ms | 108 | 7.56 ms | 14.95 ms | 15.74 ms | 15.8 ms |
| ZGC (generational) | 0.73 ms | **3.15 ms** | **8.6 ms** | 500 | 0.024 ms | 0.068 ms | 0.88 ms | 20.8 ms |

The tick median is about 0.6–0.7 ms. That is 20 × ~10 µs of bridge cost plus the 2 MiB of garbage. ZGC is the only
collector whose GC pauses stay under 1 ms, and its p99 tick is half the others'. One non-GC safepoint per run still
reaches 20.8 ms; its cause was **not measured**. Serial's 156 ms maximum is one full collection.

## 7. What breaks, and how each piece would be fixed

- **The bridge's cost per host call.** This bridge keys its identity tables by formatted `Value` strings. It makes a
  JNI global ref for every new value and never frees one, and it boxes every argument through `Object[]`. Through the
  runtime-model door it also builds a `Runtime` (mixin index, persistent class state) for every call. That puts 6–30 µs
  on top of a 10 ns crossing. During the tick bench, peak RSS reached **1,066–1,088 MiB** after 751,000 calls, each
  making one counted host call. Whether that growth sits in the bridge's tables or in StdHost's unknown-call record was
  **not isolated**. The fix:
  - numeric handles held in a shim field;
  - a weak identity map;
  - per-member natives with primitive signatures;
  - one long-lived model context instead of a Runtime per call.
- **Decaf's models are split between `StdHost` and `Runtime`.** 91 of the 304 source files in
  `horizon-native-java/src` carry `impl Runtime` blocks: text components, stream codecs, content builders, `Shapes`,
  `ModConfigSpec`, level sound, client reload. The spike reaches them through an empty jar. That works for stateless
  models (Collective's counted calls fell from 14 to 2). It does not work for models whose state lives in the Runtime's
  per-execution heap: `fields`, `arrays`, `string_builders` and enum constants. `ModConfigSpec` is the example. Those
  models, and their state, have to move into the host (or into a model context both runtimes share) before this can
  reach parity. That is the largest piece of work here.
- **Game state inherited by mod subclasses.** When a mod class extends a game class and reads a protected game field
  through its own class (BundleAPI's `Builder.items`), the field has to exist. On HotSpot the mod object is a real Java
  object, so the shim for every game class a jar extends needs that class's real protected and public instance fields.
  Today it has accessors only. The census already lists the extended classes (`extended_by_jar`).
- **Arrays.** Mod arrays cross as opaque handles, which the host never reads into. Host-owned arrays (`Host::host_array_values`)
  come back as real Java arrays. Models that need a mod array's elements (`Shapes.or(first, rest...)`) are counted.
  A real port passes the elements across.
- **Mixin.** Mod→mod and mod→library targets are real classes in the `ModClassLoader`, so a real Mixin transformer
  could apply them at define time (not built). Mod→shim targets can be transformed too, but a shim body is a native
  call, so injecting into it changes nothing the game does. **Vanilla targets have nowhere to land**, because the game
  logic is Decaf's Rust. Those mixins have to go through Decaf's existing mixin→hook routing (`MixinPlan`,
  `RegisteredGameHook`, `execute_mixin_at_head/return/invoke`). The Rust game fires the hook, and on HotSpot the hook's
  body is the mixin handler method itself, called from Rust through JNI. The embedded-JVM spike measured that
  crossing at 72 ns (`void`). Not built here.
- **Loader APIs as shims over Decaf's loader models.**
  - **Fabric** works as it is: `Event.register` and the registries reach StdHost, which records the lambda's Decaf
    key, and Rust holds the Java lambda to fire it.
  - **NeoForge's** constructor wiring (`ModContainer`, `IEventBus`, `Dist`) works through StdHost. The bus, the
    `@EventBusSubscriber` injection (`neoforge_inject.rs`, `neoforge_subscribe.rs`) and the loading stages
    (`run_loading_stage`, `run_deferred_work`) are runtime-side. The spike runs none of them, which is why Collective
    and carryon have fewer listeners. They move with the models.
  - **Nested jars** (Fabric `META-INF/jars`) are on the class path, but their own entrypoints aren't run.
- **The honesty and counting story.**
  - **Kept:** every game, Fabric and NeoForge call still goes to Decaf's host. Unknown calls are counted by the same
    `StdHost` counter. A value the bridge cannot translate exactly throws `decaf.rt.Refused` and is counted too. The
    verdict comes from Decaf's own function.
  - **Lost:** JDK calls are no longer modelled or counted. They run for real. Collective's `URL#openConnection`
    (counted by Decaf) is a real network call on HotSpot, and so are file I/O, threads, reflection and
    `System.exit`. Whether it connected inside the sandbox was **not measured**.
  - A product needs a policy layer at the same load-time rewrite. Calls into an allow-listed set of JDK packages run;
    `java.net`, file writes, process and thread creation, and reflection on shims become counted refusals or
    host-mediated calls. The JDK has no `SecurityManager` to lean on any more.
- **Other mods' APIs** (JEI, REI, Architectury) are neither shims nor present. 29% of corpus classes fail to link
  for that reason. Decaf's interpreter fails the same calls lazily. HotSpot fails them at link time, for the whole
  class.

## 8. Staged plan

| Stage | What | Gate (measured, on standard-4) |
|---|---|---|
| 0 (this spike) | Shims from a census, JNI natives into StdHost plus runtime models through an empty jar, four jars | Done: the numbers above |
| 1. Boundary | Numeric handles, a weak identity map, per-member natives with primitive signatures, one long-lived model context | Answered shim call **< 200 ns**. `onWorldTick` with one answered host call **< 1 µs**. Flat RSS over 10⁶ calls |
| 2. Models | Hoist runtime-side models and their state (`ModConfigSpec`, codecs, builders, the NeoForge bus, subscriber injection, loading stages) into a context both runtimes call | Runes, Collective, Nature's Compass and carryon **match Decaf's verdict, counted set and registrations exactly**. Decaf's own tests unchanged |
| 3. Loading | Shims generated once per MC version from the full API jars, with real inherited fields. Lazy loading. An on-disk cache of transformed classes. AOT recorded under the launcher | 200 mods: **< 500 MiB RSS and < 10 s** to entrypoints done |
| 4. Loaders and Mixin | Nested-jar entrypoints. NeoForge lifecycle. Mod→mod Mixin by a real transformer. Vanilla mixins through Decaf's hook routing | The 12-jar set of the embedded-JVM spike loads with ≥ Decaf's verdicts |
| 5. Policy | JDK allow-list at the rewrite; net, file, process, thread and reflection calls counted or mediated | No real network or file write from the test packs. Counted set reported like Decaf's |

**Recommendation.** Do not replace Decaf's interpreter with this yet, and do not wire it into the mod. The shape is
sound:

- It reuses Decaf's models and verdicts.
- It keeps the JVM floor at about 40 MiB and 45 ms instead of 0.5 GiB and 7 s.
- The memory slope (3.0–3.4 MiB per mod, loading everything) is in range for giant packs.

What decides it is stage 1 and stage 2. If an answered host call can't get under ~200 ns, mod code that talks to the
game a lot will run only ~10× faster than Decaf, not 1,000×, and that doesn't pay for a second runtime. If the
runtime-side models can't be hoisted, parity stays where it is today: 2 of 4 jars. Run those two stages as one
bounded follow-up, then decide against the gates.

## 9. Reproducing

```sh
# On agentbox (no local cargo): build, then the full measurement pass, then the tick/GC/AOT pass.
agentbox run --id decaf-hotspot-spike --snapshot decaf-dev --pull scratch/results/measure -- \
  'export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH; bash crates/decaf-hotspot-spike/scripts/measure.sh'
agentbox run --id decaf-hotspot-spike --snapshot decaf-dev --pull scratch/results/measure2 -- \
  'export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH; bash crates/decaf-hotspot-spike/scripts/measure2.sh'
python3 crates/decaf-hotspot-spike/tools/summarize.py scratch/results/measure
```

The mod jars, the real library jars and the 40-jar corpus with its facts come from agentbox storage
(`decaf-hotspot-spike/libs.tgz`, `corpus.tgz`). They are never committed. The facts files in `facts/` are rebuilt by
`tools/api_census.py` and `tools/api_facts.py` from the jars and the real API jars (Mojang's server jar from the
26.3 bundler, Fabric API 0.161.0, Fabric Loader 0.19.3, NeoForge 26.3.0.101 with FML 12.0.12, bus 8.0.5 and
mergetool 2.0.7's API).
