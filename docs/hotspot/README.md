# Decaf-on-HotSpot

Run mod bytecode on an embedded HotSpot JVM with the **real JDK 25**. Every Minecraft, Fabric and NeoForge class a mod
references is a **generated shim** whose methods are natives bound to Decaf's Rust host (`horizon-native-java`'s
`StdHost` and the interpreter's game models). Minecraft and NeoForge are never booted, and no Mojang code runs.

The goal is giant Fabric and NeoForge modpacks on low-end hardware, so memory per mod, startup and tick cost decide
every design choice.

The honesty rule is the same as Decaf's: every answer a mod gets is exactly what the real game, loader or JDK gives,
or the call is **COUNTED** as unknown. A silent wrong answer is the worst bug.

## Declared launch

For Fabric, judge every answer against **Fabric Loader 0.20.1 and Minecraft 26.3 running under the same
conditions as Decaf’s embedded JVM**. The reference uses the machine and settings of this run. For example,
if Decaf runs with `-Xmx512m`, C2ME may choose fewer workers. That is the correct result when Fabric would
make the same choice with that heap.

Record every launch input in both the run report and the cache key.

- The exact JDK 25 build and JVM flags, including `-Xmx` and `-XX:ActiveProcessorCount` when set. Record
  the effective maximum heap in bytes and the processor count visible to the JVM, including ergonomic choices.
- The launch system properties and environment as Decaf clears or pins them. Preserve the distinction
  between an absent variable or property and one set to the empty string.
- The working directory and its layout, and the temporary directory the JVM actually uses (`java.io.tmpdir`).

**Assert each input or refuse.** Before dispatch, including Mixin selection, check each declaration against
the running JVM and its environment. A missing, unverifiable or mismatched input requires refusing any
operation that depends on it. An unknown answer stays counted. Check the same inputs before cache reuse.
A change to any of them invalidates the cached result, even if the mod jars and config files are unchanged.

A JVM self-query is exact when the real JVM answers it and the answer depends only on verified launch inputs.
Use `Runtime.maxMemory()` directly, since the effective limit can differ from the requested heap size.
`Runtime.availableProcessors()` qualifies when the count is pinned or recorded and verified.
`Runtime.totalMemory()` and `Runtime.freeMemory()` stay counted because allocation and GC change them during a run.

The same rule applies to an unrewritten parent library running in that JVM. Its inputs must match and its
effects, including class initialization, must be bounded and tracked. For example, Netty’s
`PlatformDependent` can run for real when the temporary directory is verified and its temporary-file
effects are confined to that directory and tracked there. A probe with unaccounted effects stays counted.

This is the reference policy. The [sandbox inventory](sandbox.md#runtime-memory-and-background-threads-c2me-fabric)
describes the current implementation while launch checks are being added.

## Where this starts (measured, see `docs/spikes/decaf-on-hotspot.md`)

| | Decaf interpreter | Spike | Target |
|---|---|---|---|
| JVM floor | – | 43 ms, +35 MiB | same |
| Per extra mod, 50→200 mods | 9.1 MiB (memory work running) | ~3 MiB (eager upper bound) | **< 2 MiB** |
| Collective `onWorldTick`, warm | 110 µs | 9–10 µs | **< 1 µs** |
| Answered host call, Java→Rust→Java | – | 6.1 µs (StdHost), 29.8 µs (interpreter models) | **< 200 ns** |
| Parity with the interpreter (4 jars) | – | 2/4 | **all corpus jars** |

The direct `StdHost` call costs 122–604 ns after `astra/host-call-fastpath`, which is merged into this branch.

## Branching

- `hotspot` is the integration branch. Every workstream branches from `origin/hotspot` as `hotspot-<slug>`, and the
  coordinator merges finished work back into `hotspot`. `main` is merged into `hotspot` from time to time.
- The crate `crates/decaf-hotspot/` stays outside the main workspace (its own `[workspace]` and `Cargo.lock`), so it
  never affects main CI until it's ready.

## Workstreams and file ownership

Each workstream owns its files. Touch another workstream's files only through the smallest possible hook, and say so
in your report.

| Id | Workstream | Owns |
|---|---|---|
| H1 | VM lifecycle: create, attach and destroy; the jlink runtime; flag profiles; a working AOT/CDS cache for a JNI-created VM | `src/vm.rs`, `scripts/runtime/`, `docs/hotspot/vm.md` |
| H2 | Bridge: id-based natives, handles and primitive marshalling with no strings on the hot path, under 200 ns per answered call | `src/bridge/`, `java/decaf/rt/Bridge.java`, `docs/hotspot/bridge.md` |
| H3 | Shim generator: the full 26.3 Minecraft, Fabric API, Fabric Loader and NeoForge surface from real signatures; inherited fields and methods; enums; interfaces; unknown members counted | `tools/shimgen/` (ShimGen moved here), `facts/`, `docs/hotspot/shims.md` |
| H4 | Shared host context: the interpreter's game models (and their state, such as `ModConfigSpec`) callable from HotSpot without building a context per call | `crates/horizon-native-java/src/hotspot_api.rs` (new), the smallest hooks elsewhere in that crate, `docs/hotspot/host-context.md` |
| H5a | Fabric loading: every entrypoint kind, nested jars (JiJ), metadata, dependency resolution, mixin configs handed to H7 | `src/loader/fabric.rs`, `java/decaf/rt/fabric/`, `docs/hotspot/fabric.md` |
| H5b | NeoForge loading: mod constructor injection, mod and game event buses, registry events, configs | `src/loader/neoforge.rs`, `java/decaf/rt/neoforge/`, `docs/hotspot/neoforge.md` |
| H6 | Sandbox and honesty: JDK I/O, network, processes, `System.exit`, threads and executors, reflection into shims, `Unsafe`, all COUNTED or denied | `src/sandbox.rs`, `java/decaf/rt/sandbox/`, `docs/hotspot/sandbox.md` |
| H8 | Parity harness: every corpus jar run on the interpreter and on HotSpot, comparing registrations, verdicts and counted calls | `tools/hotspot_parity.py`, `src/bin/parity.rs`, `docs/hotspot/parity.md` |
| H9 | Memory and startup at pack scale: the 10–200 mod harness, phase timers, measured cuts | `tools/hotspot_pack_bench.py`, `tools/scale/`, `src/scale.rs`, `java/decaf/rt/Scale.java`, `docs/hotspot/scale.md` |

Later waves: H7 Mixin on HotSpot (mod and shim targets, plus vanilla targets through Decaf's mixin→hook routing), H9
memory and startup at 200 mods, H10 wiring into `mod/` behind `--cfg decaf_hotspot` (Sunrise refuses Cargo features in a
native mod; `docs/hotspot/mod-integration.md`).

## Design notes from the java-mods author (Sunrise team, 2026-12-03)

- **Component swap for vanilla mixins (H7).** When a mod changes a piece of the game with a mixin into vanilla code that
  Rust runs, replace just that component with the real Java version: load that class from the player's own game jar at
  runtime, apply the mod's mixins to it, and route Sunrise's calls for that component to it. That's how `fork/java-mods`
  handled it, and in practice mostly menus need it. It scales badly if many components are swapped, because game logic is
  duplicated. So swap per component, only where a mod's mixin actually targets it, and keep everything else on shims and
  Sunrise hooks. Mojang classes are never shipped; they're always read from the player's install.
- **Runtime provisioning (H1).** Temurin can be redistributed. If no runtime is present, fetch a pinned and verified
  Temurin and jlink it. With no runtime at all, fall back to Decaf's interpreter.
- **The Sunrise mod API is expected to change drastically soon.** Keep everything that touches Sunrise (H10) behind a thin
  layer in `mod/`. HotSpot, shims and the host stay independent of Sunrise's API.
- Reading the JVM's memory directly from Rust was tried in java-mods and judged not worth it. Don't.

`src/main.rs` and `java/decaf/rt/Driver.java` (the spike driver) are shared. H5a and H5b may split them into
`src/loader/`; everyone else adds modules and the smallest call sites.

## Decision: counted placeholders on HotSpot (2026-12-04)

Interpreter on `main` (#705): a counted call returns a non-null `UnknownValue`. A mod may store it, pass it to jar code
and return it. Any use is refused: a null check, `==`, `instanceof`, `checkcast`, a call on it, field access,
`synchronized`, `throw`, array use, passing it to a host call, `toString`/`hashCode`/`equals`.

HotSpot (next wave, H2):
- **Interface or abstract declared types.** Hand the mod a **non-null Java placeholder that refuses on every use**:
  a generated class that implements the declared type and refuses every method, including `toString`, `hashCode`
  and `equals`.
- **Concrete shim classes.** Allocate the shim class without running its constructor and bind it to an unknown-value
  handle, so every native refuses it as a receiver or argument.
- **String, boxes, arrays and final JDK classes.** Keep refusing at return.
- **Known gaps.** The JVM can't intercept null checks, `==`, `instanceof`, `checkcast` or `synchronized`. Those answer
  silently, but the call is already counted, so the verdict is never clean. Later, a load-time rewrite should refuse
  `instanceof`/`checkcast` on shim types.
- **Never** answer a placeholder's methods from the model's empty collection or opaque codec. That's a guess.
- **Primitive placeholders carry no counted mark.** A counted call with a primitive result answers its neutral `0`
  (`false`, `0.0`), in both runtimes, and nothing on the value says so: arithmetic on it, a branch on it and a
  host call given it all look like known values. The run is counted, so its verdict is never clean, but a model
  that *records* a number must not take it as known. `hotspot-gamemodels-r18` (review17 F1/F2) applies this to
  the item and block builders: once a counted call has answered a number in the session
  (`StdHost::counted_numeric_answered`, set in `record_counted_host_call`), a setter's numeric argument is written
  unknown unless the interpreter proves it is made only of constants and of results of call sites that never
  counted in that frame (`primitive_origin.rs`; a call's result carries its numeric arguments, so
  `getDurability(placeholder)` does not launder one). `hotspot-gamemodels-r19` (review18) tightens the proof:
  a counted `boolean` starts it too; a box at a reference parameter (`component(MAX_DAMAGE, n)`, boxed by
  `Integer.valueOf`) needs the proof as a primitive does; a call's proven receiver and reference arguments are
  part of its result (`Integer.valueOf(n).intValue()`, `Integer.parseInt(String.valueOf(n))`); an argument a
  `@ModifyArg` handler replaced is never proven; and a jar body that returns a number proves its return word in
  its own frame, so a getter, an instance getter or a lambda's capture of a field a counted call filled marks
  the caller's call site counted. `hotspot-gamemodels-r20` (review19) closes the routes that still crossed it: a
  host call given a receiver or reference argument the frame cannot prove (a jar static `Integer`, an
  `AtomicInteger` field, a reference parameter, a `new` object, a lambda, a reference a jar method returned
  that its own frame cannot prove) answers something unproven too, and the
  only reference statics proven are game `static final`s the host models exactly (an enum constant such as
  `ArmorType.BOOTS`, a vanilla `ToolMaterial`; a jar's static or any other game static is not); an unproven return is kept when one call instruction runs several jar frames
  (two `@ModifyArg` handlers; a host callback is already an unproven input); a
  jar member answered without a return instruction (an `@Accessor` getter, a static shadow body, a jar call the
  host answers, a Kotlin facade's cached value) is not proven; a local a `@ModifyVariable` handler replaced voids
  its frame's proofs; and a frame is entered directly (its numeric parameters are its caller's words) only from a
  jar call site whose arguments no `@ModifyArg` replaced, never from a host callback. A field or array read is
  never proven, and neither is a jar method's return of one, nor a host call's answer on one. The interpreter is
  frozen after r20 (HotSpot is the main line), so these limitations stay: the proof cannot see a number that goes
  into a host object and comes back out (`builder.add(n)` on a builder a proven call made, then read back), a
  method parameter at a
  setter in its own frame (always unknown after the first counted number, so exact values are lost there, not
  leaked), implicit flows (a constant picked by a branch on a placeholder), and a level-random draw counted at
  an unknown stream position (`level_random.rs`, which counts without `record_counted_host_call`; there is no
  level at item registration). HotSpot has no such proof (the setter is called from JVM bytecode), so after the
  first counted number every numeric builder argument is unknown there.

Status 2026-12-04: on `hotspot`, the old spike bridge still hands placeholders to Java. After #705 the interpreter
refuses them, so on the H8 board this is now the single biggest gap: 26 jars where the interpreter refuses and HotSpot
answers. H2's fix round refuses an `UnknownValue` at the crossing, and the next wave replaces that with the refusing
placeholder described above.

## The gate environment

The `decaf-hotspot` tests need inputs that are never committed, so CI does not run them. The gates do, in agentbox,
under `unshare -rn`. A missing input must fail, not skip, so every gate sets:

- `. crates/decaf-hotspot/scripts/build.sh`. Through `fetch_inputs.sh` it fetches every pinned input, and exports
  `DECAF_FABRIC_CP`, `DECAF_FABRIC_RESOLVER_CP` and `DECAF_NIGHTCONFIG_JAR`. The last is nightconfig 3.6.5 `core` and
  `toml` from Maven Central, for the asynchronous-file tests in sandbox.md.
- `DECAF_REQUIRE_MIXIN=1`.
- `DECAF_REQUIRE_NIGHTCONFIG=1`. `DECAF_REQUIRE_MIXIN` already implies it for the nightconfig tests.
- The modmeta inputs (`DECAF_MODMETA_SHIMS`, `DECAF_FABRIC_LOADER_JAR`) with `DECAF_REQUIRE_MODMETA=1` (fabric.md).
- `RUNES_JAR` (Runes 1.3.2, pinned in `realpack.manifest.json`) and `DECAF_FABRIC_API_JAR`
  (`tools/fabric_api.py fetch`).
- The format checks, failing on any change: `cargo fmt` (root and `crates/decaf-hotspot`), `rustfmt --edition 2024`
  on `mod/src/*.rs`, and `tools/vendor.py --check`.
