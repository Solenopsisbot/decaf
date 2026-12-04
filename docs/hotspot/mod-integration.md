# Decaf-on-HotSpot in the game (H10)

How the Sunrise mod in `mod/` runs a pack's Java on embedded HotSpot instead of Decaf's interpreter, and
what the first skeleton does. The honesty rule doesn't change: every answer a mod gets is exactly what
the real game, loader or JDK gives, or the call is COUNTED. Running a jar's Java on the wrong engine is a
silent wrong answer, so the design is mostly about where that can't happen.

## Status

| Piece | State |
|---|---|
| Engine seam (`mod/src/engine.rs`), interpreter as the default | Done. The default build behaves as before |
| HotSpot engine (`mod/src/engine_hotspot.rs`) | Skeleton: one Fabric jar, entrypoints only, everything after the start counted |
| Library API in `crates/decaf-hotspot` (`embed.rs`, the crate is a library) | Done |
| Compiling HotSpot into the mod (`tools/vendor_hotspot.py`, `--cfg decaf_hotspot`) | Development builds only |
| Runtime provisioning in Rust, shim generation at install, listener and hook dispatch, NeoForge, multi-jar packs, client pass | Designed below, not built |

## Engine selection

### The switch is a cfg, not a Cargo feature

The brief asked for a `hotspot` Cargo feature. Sunrise refuses one. `cargo sunrise-mod check`, which CI's
`mod` job runs, rejects a native mod whose `Cargo.toml` has any `[features]` table
(`E_NATIVE_FEATURES: … requests Cargo features; use the pinned SDK feature set`). It also rejects a path
dependency, even an optional one (`dependency decaf-hotspot has path ../crates/decaf-hotspot, which leaves
the package`). Both were tried in agentbox against the pinned SDK `814d486`.

So the compile-time switch is a cfg:

```bash
python3 tools/vendor_hotspot.py                       # writes mod/src/hotspot/ (not committed)
RUSTFLAGS='--cfg decaf_hotspot' cargo build --manifest-path mod/Cargo.toml
```

- `mod/Cargo.toml` names HotSpot's crates (`jni` with `invocation`, `java-locator`, `sha2`, `tempfile`,
  `thiserror`, and `windows-sys` on Windows) under `[target.'cfg(decaf_hotspot)'.dependencies]`. The
  default build compiles none of them. `Cargo.lock` lists them, as Cargo does for every target. That
  adds 34 packages and changes no existing one. `check --uses` accepts the manifest and the lock.
- `[lints.rust] unexpected_cfgs` declares the cfg, so `-D warnings` stays clean.
- Without the cfg, `mod/src/hotspot/` and `engine_hotspot.rs` aren't compiled, `engine::preference()` is
  `[Interpreter]`, and `engine::runs_on_interpreter` is a constant `true`.

### Why the HotSpot code is compiled into the mod

The HotSpot engine has to hand the mod hosts of the mod's own type, `crate::runtime::StdHost`. That type
is the vendored interpreter. Then the registrations, listeners and counted calls go through the code
the interpreter already feeds. A separately compiled `horizon-native-java` crate has a different
`StdHost`. The mod can't simply switch to that crate either. It uses `pub(crate)` runtime items
(`observed_registry_entry`, `invoke_persistent`, `game_bus`) and `#[cfg(test)]` runtime modules
(`neoforge_lifecycle::tests`). With the crate, that's 28 compile errors.

`tools/vendor_hotspot.py` does for `crates/decaf-hotspot/src` what `tools/vendor.py` does for the
interpreter:

- it rewrites `crate::` and `decaf_hotspot::` to `crate::hotspot::`;
- it rewrites `horizon_native_java::` to `crate::runtime::`;
- it copies embedded data beside the code;
- it drops unit-test modules, which run in the crate's own workspace.

Unlike `mod/src/runtime/`, the copy isn't committed (`.gitignore`). Several workstreams edit the
crate every day, and the default build never reads the copy. `--check` compares the copy with the
crate, the same way `vendor.py --check` does.

For the shipped mod, the copy becomes committed like `src/runtime/`, and the cfg goes away. HotSpot is
always compiled in, and the runtime switch below decides. Sunrise also has to accept the crate's
dependencies at that point (see Packaging).

### Runtime switch

`engine::preference()` lists the engines, best first: `[HotSpot, Interpreter]` with the cfg. The content
phase (`State::ensure_loaded_with`) hands the pack to each in turn. An engine either starts the whole
pack or **declines** it before running any Java, and hands the files back untouched. The interpreter
never declines.

HotSpot declines in this order, logging the reason:

1. `DECAF_ENGINE=interpreter`. `hotspot`, `auto` or unset continue, and any other value declines.
2. No runtime. The skeleton reads `DECAF_JAVA_HOME`, then `JAVA_HOME`, and requires a `release` file
   there. It never asks `java` on `PATH`. The design adds steps 1 to 3 of vm.md's provisioning contract
   in Rust: a bundled image, then `GAME_DATA/decaf/runtimes/<key>` with a validated marker, then a
   verified download and jlink when downloads are allowed. An offline miss declines.
3. No shims. The skeleton reads `DECAF_HOTSPOT_CP` (Decaf's runtime classes, the generated shim jar and
   the game's libraries) and `DECAF_HOTSPOT_FACTS` (the facts that generated the shims). The design
   reads them from the install's shim cache (Packaging).
4. A pack the engine can't take yet. The skeleton takes exactly one Fabric jar with a `main` or `server`
   entrypoint.
5. The JVM doesn't start (`Vm::create` fails). No Java has run, so the interpreter still can.

Each decline is one log line: `the hotspot engine declined the pack: <reason>`.

## Fallback granularity: per pack

**Recommendation: choose the engine per pack, once, before any mod code runs. Once an engine has run
Java, never fall back.**

Why not per mod:

- **Shared identity.** On real Fabric and NeoForge, mods share one class space. Libraries, Fabric API
  events, NeoForge buses, IMC queues and statics such as a library's registries are all shared. Split
  across engines, a dependent mod on HotSpot and its library on the interpreter would see two copies
  of every static and two event buses. Neither answer is the game's.
- **Ordering.** Bootstrap Mixin callbacks run once, in one global order, before any entrypoint
  (`bootstrap_jars`). Dependency order and the loading stages interleave all mods. Two engines can't
  keep one order without a cross-engine scheduler.
- **Side effects.** vm.md: "Replaying a mod that already made host calls would duplicate side effects."
  With the real JDK, side effects include real files that H6 allows. A mod whose start failed on HotSpot
  can't be retried on the interpreter without running its effects twice.
- **Memory.** A pack on both engines pays both floors: the JVM, plus the interpreter's per-mod heaps
  (9.1 MiB per mod today).

What happens to a mod HotSpot can't run: it stays on HotSpot as a refused or partial row, with the
reason. That's what the interpreter does with a mod it can't run today.

A later escape hatch, only if real packs need it: pin a **dependency-closed island** of mods (no
dependency edges or shared library jars with the rest) to the interpreter. That's still decided before
any Java runs. It isn't in the skeleton.

## A thin Sunrise-facing layer

The README's note applies: "The Sunrise mod API is expected to change drastically soon." Today `mod_api`
is used across `lib.rs`, `content.rs`, `client.rs`, `game_dispatch.rs` and others, so an API break
touches most of the mod. The target is one place:

```
mod/src/
  sunrise/          the only module that imports mod_api (Hooks impl, Registrar calls, event and
                    host translation, content declarations, parts)
  engine.rs         Engine trait, selection, runs_on_interpreter: engine-neutral, no mod_api
  engine_hotspot.rs the HotSpot engine: no mod_api
  hotspot/          Decaf-on-HotSpot (generated): no mod_api
  runtime/          the interpreter (vendored): no mod_api
  content.rs, …     the mod's own engine-neutral state: State, LoadedJar, JarRow, report
```

Rules:

- `engine*.rs`, `hotspot/` and `runtime/` never import `mod_api`. The skeleton keeps to this. Its
  only Sunrise touch points are two lines in the `Hooks` impl that call `engine_hotspot::shutdown`.
- Data crossing the seam is engine-neutral: `StdHost` registrations, `runtime::content` declarations,
  `GameListener`, `EventFiring`, and the rows. Today `LoadedJar` holds `native_commands:
  Vec<mod_api::Command>`, and `JavaPlacementPart` and the menu parts are `mod_api` types defined in the
  engine-side files. Moving those into `sunrise/` is the first refactor. It's mechanical and has no
  behaviour change, so it should be its own PR, not part of an engine change.
- HotSpot, the shims and the host never see Sunrise. A game hook becomes an engine-neutral firing
  (`EventFiring`, `GameObject`) in `sunrise/`, and the engine that owns the jar runs it.

## Threads

**The JVM owner thread.** The engine starts one thread, `decaf-jvm`, with a 32 MiB native stack like the
CLI's worker. HotSpot, JNI and the interpreter's callbacks (bootstrap Mixins and config plugins inside
`loader::fabric::prepare`) share that stack. The thread creates the VM, attaches once, opens the bridge
session (a thread-local installation on `hotspot`), and serves jobs from a channel. The content phase
sends `Start` and blocks for the `FabricStart`. Creation is process-wide, so there is one owner per
process.

**Game hooks after the start (design).** H2's session admits several attached threads under one session
lock (bridge.md, "Native admission"). So:

- The **server thread** attaches once, at `server_about_to_start` (`AttachCurrentThreadAsDaemon`, so a
  game thread never blocks `DestroyJavaVM`). It then calls Java directly for server-side hooks: no
  channel round trip, and one uncontended lock (about 5 ns per bridge.md) per native.
- The **client thread** does the same for client hooks.
- The owner thread keeps the VM's lifetime, the load, archive training and shutdown.

The handoff alternative (every hook a job on the owner thread) costs a cross-thread wake per dispatch,
several microseconds. That's above the < 1 µs collective `onWorldTick` target. It's not measured; H9
measures it before choosing.

Stack: a game thread's native stack is Sunrise's choice. HotSpot measures an attached thread's stack and
places its guard pages there. Runes passed at `-Xss512k` on the release build (fabric.md, "Native stack").
Debug builds need the 4 MiB guard. H10's next step measures the Sunrise server thread's stack and sets
`-Xss`.

**Ticks.** One collection point per server tick:

1. Sunrise's `ServerTickEvent` with phase Post closes the tick. All of the tick's Java dispatch,
   including level ticks, is done by then.
2. On the thread holding the session lock, the bridge drains the reaper's release queue. It then calls
   H4's `HostSession::collection_point()`. That's the bridge's tick boundary (host-context.md).
3. A failed store is a refusal for that tick (counted), never a crash.

There are no collection points between level ticks. A store mid-tick would publish state that the
tick's later listeners are still building.

**Shutdown.** `engine_hotspot::shutdown()` runs on `client_stopping` (the client process ends there,
after its integrated server) and on `server_stopped` when `dedicated` is true. It sends `Shutdown` to
the owner. The owner drops the bridge sessions while still attached, which releases their global refs.
It then detaches and calls `Vm::destroy`, which gives HotSpot five seconds.

- `ShutdownTimeout` (a live non-daemon thread or a stuck hook) is logged: `HotSpot did not stop
  cleanly: …`. The game carries on and the JVM's library stays loaded. The CLI maps this to `_exit(124)`.
  The mod never kills the game.
- `shutdown` is idempotent. After it, a hook that would reach a HotSpot jar is refused and counted.
- Game threads attached for hooks detach before `Shutdown`, at `server_stopped` or `client_stopping`.
  As daemons they wouldn't block destroy anyway.

## Content and hooks

**One content path.** Both engines leave a `LoadedJar` with a `StdHost`. `declare_blocks` and
`declare_items` read `runtime::content::declarations(jar.host.registrations())` the same way for both. No
HotSpot-specific content code exists. The skeleton passes the HotSpot start's host straight in:
`embed::start_fabric` takes the host out of the bridge state after the entrypoints. The bridge's own
counts (its refusals, the constructors it counted, natives called outside the bridge context) move into
the host first, as `bridge: hotspot: …`. The mod's verdict reads only the host.

**What runs Java after the start, and the rule.** Any later call into a jar's Java must run on the
engine that started the jar. On the interpreter, a HotSpot jar's objects don't exist: a listener is a
bridge-minted callback token, and a block is a jar-object handle with no fields. Running them there
would be a silent wrong answer. The later calls are:

| Path | Today (interpreter) | Skeleton, HotSpot jar | Design |
|---|---|---|---|
| Lifecycle, tick, player and level listeners | `run_listeners*` over `LoadedJar::listeners` | Empty list. Each recorded listener counted (`listener for <event> not dispatched`) | `ListenerRunner` per engine. HotSpot fires the Java object the bridge pinned (`pinned_object_for(&value)`) on the attached game thread |
| Commands | Listener-built Brigadier tree | None (no listener ran) | Same as listeners, then the shared translator |
| Game-class Mixin hooks | `game_hooks::register`, `game_dispatch` | Empty registrations. Each hook counted | H7: woven classes on HotSpot. The hook site calls into Java |
| Block placement, block use, menus, item parts | Parts from `content::attachable_registrations` | Not attached (`runs_on_interpreter`). Each block, item and menu counted | Parts call the owning engine |
| Block shapes | `populate_block_shapes` | Not evaluated. Counted with the block | Evaluated on HotSpot at the end of the start |
| Component types, attachment types | `declare_component_types`, `register_attachment_keys` | Skipped (`runs_on_interpreter`). Each type counted | Codecs run on the owning engine |
| NeoForge loading stages, IMC | `run_loading_stage`, `ImcBus` | Not applicable (Fabric only) | H5b's lifecycle on HotSpot. The IMC bus spans one engine only (per-pack rule) |

So a HotSpot jar in the skeleton is always `ran-hollow` or worse. It contributes its blocks and items,
and the report says exactly what wasn't bound.

**Hosts stay with their session (design).** To fire a listener later, the HotSpot jar's host has to be
back in a bridge session, because the models answer from it while Java runs. The next step keeps the
host in the session. `LoadedJar` then holds an engine handle instead of owning a `StdHost` outright.
Content code reads registrations through an accessor that borrows the host from whichever engine owns
it. The skeleton moves the host out because nothing runs after the start.

**Several jars (design).** H5a's launcher puts a whole pack on one class loader with one seeded host.
That's how real Fabric works, and it's what `start_fabric` already accepts (`jars: &[String]`). The mod's
model is one host per jar (`LoadedJar`, one row per file). A multi-jar HotSpot pack needs the start to
attribute registrations, listeners and counts to their providing mod. The host records the registering
class; the launcher maps class to provider. Until then the skeleton declines any pack that isn't one
jar.

## Packaging

**Code.** Three parts:

- The shipped mod commits `mod/src/hotspot/`, generated by `vendor_hotspot.py`, and drops the cfg.
- Sunrise must accept HotSpot's crates in a native mod: `jni` 0.21 and its tree (`jni-sys`, `combine`,
  `cesu8`, `walkdir`, `libloading`), plus `java-locator`, `sha2`, `tempfile` and `thiserror`.
  `check --uses` accepts them today. Whether the launcher's build and the registry accept them for a
  release is an open question for the Sunrise side. The fallback is to drop `java-locator` (the mod never
  needs discovery) and `tempfile` (the mod has its own private folder).
- Decaf's Java runtime classes (`decaf.rt.*`, `package-rt.sh`'s `rt.jar`) are Decaf's own code and ship
  with the mod. A native package carries only `.rs` and `.toml` files under `src/`. So the jar is embedded
  the way `vendor.py` embeds data (`pub(crate) const …: &[u8; N]`) and written to the cache on first use.

**Runtime.** This is H1's contract (vm.md, "Provisioning machines without Java"), ported from
`provision.py` to Rust in the mod:

1. Pinned Temurin 25.0.5+8 JDK and JMOD assets per platform, verified by SHA-256 before extraction.
2. jlink with all reference modules, a completion marker, and a cross-process lock.
3. Installed into `GAME_DATA/decaf/runtimes/<key>`.

Downloads happen only when the player allows them. Offline with no runtime, the engine declines and
the interpreter runs the pack. The image is 112.54 MiB on Linux x64. The first download is 217.61 MiB.

**Shims are generated on the player's machine against the player's own game jar.** Mojang classes are
never shipped:

1. Input: the game jar the player's Sunrise install already has (Sunrise's prepared resources read
   `~/.minecraft` read-only, like `sunrise-prepare`). Plus the Fabric API, Fabric Loader and NeoForge
   surfaces H3 generates from, and the pack's class tweakers (Jade's widening needs them, fabric.md).
2. Generator: H3's `tools/shimgen`, run once per input set in a **child `java` process** of the
   provisioned runtime, before the game's VM is created. JNI allows one VM per process, and the shim jar
   has to be on that VM's class path when it's created.
3. Cache: `GAME_DATA/decaf/shims/<sha256 of game jar>/<generator version>/<pack rules digest>/`, holding
   `shims.jar`, `facts.txt` and a completion marker. Facts and shims always come from one generation,
   because route ids are positions in the facts.
4. The VM class path is `rt.jar`, then the shim jar, then the game's libraries in the game's order. The
   AOT/CDS archive (vm.md) keys on all of them. Changing a jar retrains the archive.

## Memory and startup targets at 200 mods

| Measure | Interpreter today | Target on HotSpot | Basis |
|---|---|---|---|
| JVM creation, 200-jar class path, warm CDS | – | ≤ 30 ms | 24.32 ms measured (vm.md, agentbox, lowmem, CDS) |
| JVM floor (empty RSS) | – | ≤ 40 MiB | 35.77 to 38.39 MiB measured (vm.md, lowmem) |
| Memory per extra mod, 50→200 mods | 9.1 MiB | < 2 MiB | README gate, H9 measures |
| Total added RSS for 200 mods | about 1.8 GiB | ≤ 440 MiB (40 + 200 × 2) | The two rows above |
| Pack start to registrations (200 mods, warm archive) | not measured | ≤ 10 s | One mod (Collective): 394.51 ms from launch to entrypoint done, VM creation included (vm.md, lowmem CDS) |
| Shim generation (first launch, per game version) | – | ≤ 60 s, then cached | not measured |
| Runtime provisioning (first launch, online) | – | One 218 MiB download, then cached | vm.md |
| Collective `onWorldTick`, warm | 110 µs | < 1 µs | README gate |
| Tick boundary (reaper drain and `collection_point`) at 200 mods | – | < 50 µs per server tick | not measured |
| Answered host call | – | < 200 ns | README gate (H2) |

The skeleton measures none of these, because it runs one jar. H9 owns the 200-mod numbers.

## Smoke test

The in-game rig (`~/coding/hj-scratch/sunrise-run-main/run-3d34*.sh` and `ctl.py`) was not run:

- Its `build` and `run` steps compile the game and the mod with local cargo on the host. The
  Decaf-on-HotSpot batch rules forbid local cargo.
- It's written for SDK `3d34bbe63d`, while `mod/` is pinned to `814d486`. Its prepared resources
  (output version 8) would need checking against that pin.

The smoke test is a **headless harness** instead. It drives the mod's engine API the way the content
phase does: `Engine::start_pack` on the interpreter and on HotSpot, for the same Runes jar, in one
process. The test is `engine_hotspot::tests::runes_starts_on_hotspot_with_the_interpreters_registrations`.
It's ignored by default, and it skips with a message when its inputs are unset. It compares:

- H8's ordered registration facts (registry, id and declaration type), which must be equal and number 17;
- the content declarations the mod would make (ids and block or item), which must be equal;
- the HotSpot row: `ran-hollow`, no listeners bound, withheld bindings counted, and `runs_on_interpreter`
  false.

It ends by calling `shutdown()` and checking the owner is gone.

```bash
# agentbox, from the repository root; inputs as in fabric.md "Reproduction"
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
out=$PWD/scratch/classes; mkdir -p $out
find crates/decaf-hotspot/java -name '*.java' -not -path '*/fixtures/*' -print0 |
  xargs -0 javac --release 25 -d $out crates/decaf-hotspot/tools/shimgen/*.java
export DECAF_HOTSPOT_CP="$out:$PWD/scratch/h3-fabric/shims.jar:$(ls $PWD/scratch/libs/*.jar | paste -sd:)"
export DECAF_HOTSPOT_FACTS=$PWD/scratch/h3-fabric/facts.txt
export DECAF_RUNES_JAR=$PWD/scratch/corpus/runes-fabric-1.3.2+26.3.jar
export DECAF_JVM_OPTS='-XX:+UseSerialGC -Xmx640m' LD_LIBRARY_PATH=/opt/jdk25/lib/server
python3 tools/vendor_hotspot.py
RUSTFLAGS='--cfg decaf_hotspot' cargo test --manifest-path mod/Cargo.toml --lib --no-run
unshare -rn mod/target/debug/deps/horizon_java_mod-<hash> engine_hotspot::tests::runes \
  --include-ignored --nocapture
```

Results are under "Skeleton results" below.

## Skeleton results

All runs were in agentbox (standard-4, snapshot `decaf-dev`, JDK 25 at `/opt/jdk25`), with H3's Fabric shims
`70d9b323f` and the spike's libraries.

**Runes, headless harness.** 3/3 passed (`unshare -rn`, debug test binary,
`DECAF_JVM_OPTS='-XX:+UseSerialGC -Xmx640m'`). One process runs both engines and the JVM.

| | Interpreter | HotSpot engine |
|---|---|---|
| Registrations (H8's ordered facts) | 17 | 17, equal |
| Content declarations (id, block or item) | — | equal |
| Verdict | `ran-clean` | `ran-hollow` |
| Host calls answered | 313 | 181 |
| Counted calls | 0 | 26 |

The 26 counted calls on HotSpot fall into two groups:

- **13 bindings the skeleton withholds on purpose** (`bridge: hotspot: …`): the block `runes:crafting_altar`
  (parts and shapes), 10 items' parts, the menu `runes:crafting`, and the component type
  `bundleapi:custom_bundle_contents`.
- **13 calls the HotSpot surface counted where the interpreter answers**:
  - `<load>` of 4 classes from the nested bundleapi jar;
  - `ItemLore#CODEC` ×3;
  - `ContainerComponentManipulators#ALL_MANIPULATORS` ×2;
  - one call each to `DataComponentType$Builder#persistent`, `RecipeSerializer#streamCodec`, `Shapes#or` and
    `RecipeSynchronization#synchronizeRecipeSerializer`.

  These are parity gaps for H3 and H4, not engine wiring. They would also show in H8's corpus run of Runes. They're
  why the HotSpot side answers fewer host calls.

Whole test process, both engines and the JVM: median of 3 is 1.19 s wall and 269,828 KiB max RSS (runs: 1.19, 1.19,
1.21 s; 269,828, 268,032, 270,364 KiB). That's a debug build with two engines in one process, so it isn't a cost
estimate for either engine.

**Default build (no cfg).** `cargo sunrise-mod check --uses` passes. rustfmt and clippy `-D warnings` are clean.
`cargo test --lib`: 942 passed, 0 failed, 6 ignored. That's the baseline's 941 passed and 6 ignored, plus
`engine::tests::the_default_build_has_the_interpreter_alone`.

**`--cfg decaf_hotspot`.** `vendor_hotspot.py --check` passes. rustfmt and clippy `-D warnings` are clean.
`cargo test --lib`: 944 passed, 0 failed, 7 ignored. The three engine tests run; the Runes harness is the ignored
one.

## Files

| File | Owner | What |
|---|---|---|
| `mod/src/engine.rs` | H10 | `Engine`, `Interpreter`, `preference`, `runs_on_interpreter` |
| `mod/src/engine_hotspot.rs` | H10 | The HotSpot engine, owner thread, shutdown, harness |
| `tools/vendor_hotspot.py` | H10 | Generates `mod/src/hotspot/` |
| `crates/decaf-hotspot/src/embed.rs` | H10 | `start_fabric`, `FabricStart`, `Session` |
| `crates/decaf-hotspot/Cargo.toml`, `src/bin/launcher.rs`, `src/main.rs` (root declarations) | shared, smallest hook | The crate is a library, and the command is a three-line bin |
| `mod/src/content.rs`, `mod/src/lib.rs`, `mod/Cargo.toml`, `.gitignore` | shared, smallest hook | The engine loop, three `runs_on_interpreter` filters, module declarations, shutdown calls, cfg dependencies |
