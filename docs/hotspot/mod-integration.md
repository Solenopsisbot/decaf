# Decaf-on-HotSpot in the game (H10)

How the Sunrise mod in `mod/` runs a pack's Java on embedded HotSpot instead of Decaf's interpreter, and
what the first skeleton does. The honesty rule doesn't change: every answer a mod gets is exactly what
the real game, loader or JDK gives, or the call is COUNTED. Running a jar's Java on the wrong engine is a
silent wrong answer, so the design is mostly about where that can't happen.

## Status

| Piece | State |
|---|---|
| Engine seam (`mod/src/engine.rs`), interpreter as the default | Done. The default build behaves as before |
| HotSpot engine (`mod/src/engine_hotspot.rs`) | In-game round 1: a whole Fabric pack, its entrypoints, and its server lifecycle and tick listeners on HotSpot. Every other listener, hook and part is counted ("In-game round 1" below) |
| Library API in `crates/decaf-hotspot` (`embed.rs`, the crate is a library) | Done |
| Compiling HotSpot into the mod (`tools/vendor_hotspot.py`, `--cfg decaf_hotspot`) | Development builds only |
| Runtime provisioning in Rust, shim generation at install, other listeners and game hooks, NeoForge, client pass | Designed below, not built |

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
- it copies embedded data under `hotspot/data/`, at its path relative to the crate, so two files with
  one name can't collide;
- it drops unit-test modules, inline or in their own file (a `#[cfg(test)] mod x;` and its file),
  which run in the crate's own workspace.

Unlike `mod/src/runtime/`, the copy isn't committed (`.gitignore`). Several workstreams edit the
crate every day, and the default build never reads the copy. `--check` compares the copy with the
crate, the same way `vendor.py --check` does, and `--self-test` checks the rewrite rules.

CI's `mod-hotspot` job keeps the cfg path from rotting: it generates the copy, runs `--check` and
`--self-test`, then clippy with `-D warnings` and the engine's unit tests under `--cfg decaf_hotspot`. It
needs no JVM. It's non-blocking (`continue-on-error`) while HotSpot is a development build, like
`mod-horizon`, and should become blocking when the mod ships HotSpot.

For the shipped mod, the copy becomes committed like `src/runtime/`, and the cfg goes away. HotSpot is
always compiled in, and the runtime switch below decides. Sunrise also has to accept the crate's
dependencies at that point (see Packaging).

### Runtime switch

`engine::preference()` lists the engines, best first: `[HotSpot, Interpreter]` with the cfg. The content
phase (`State::ensure_loaded_with`) hands the pack to each in turn. An engine either starts the whole
pack or **declines** it before any of the pack's Java runs on it, and hands the files back untouched.
The interpreter never declines.

`DECAF_ENGINE` picks the mode:

| Value | Mode |
|---|---|
| unset, empty or `auto` | HotSpot when it can take the pack, else the interpreter |
| `hotspot` | HotSpot or nothing. A pack HotSpot can't take is **refused**: one refused row per jar, `DECAF_ENGINE=hotspot, and HotSpot cannot run the pack: <reason>`, and an error in the log. The interpreter never runs it unasked |
| `interpreter` | Never HotSpot |
| anything else | Declines with the reason (a typo is logged, not guessed at) |

A build without the cfg has no HotSpot engine. Asked for one (`DECAF_ENGINE=hotspot`), it logs a
warning that the interpreter runs the pack; it doesn't refuse, because the release build has no way to
honour the request at all.

HotSpot gives up on a pack in this order. Under `auto` each is a decline with the reason; under
`hotspot` each is the refusal above:

1. No runtime. The skeleton reads `DECAF_JAVA_HOME`, then `JAVA_HOME`, and requires a `release` file
   there. An empty value counts as unset. It never asks `java` on `PATH`. The design adds steps 1 to 3 of
   vm.md's provisioning contract in Rust: a bundled image, then `GAME_DATA/decaf/runtimes/<key>` with a
   validated marker, then a verified download and jlink when downloads are allowed. An offline miss
   gives up.
2. No shims. The skeleton reads `DECAF_HOTSPOT_CP` (Decaf's runtime classes, the generated shim jar and
   the game's libraries) and `DECAF_HOTSPOT_FACTS` (the facts that generated the shims). The design
   reads them from the install's shim cache (Packaging).
3. A bad JVM profile. `DECAF_JVM_PROFILE` and `DECAF_JVM_OPTS` are read with the rest, through
   `VmConfig::with_settings`. Nothing in the engine reads the process environment a second time.
4. A pack the engine can't take yet. It takes a pack of Fabric jars (no NeoForge entrypoint in any of
   them) where at least one has a `main` or `server` entrypoint.
5. **Decaf's resolver refuses the pack** (`embed::prepare_fabric`): a client-only mod on the server, a
   missing dependency, no entrypoint for this side. This runs on the owner thread **before the JVM is
   created**, so `auto` hands such a jar to the interpreter without ever starting a JVM.
6. The JVM doesn't start (`Vm::create` fails).

Steps 5 and 6 run Decaf's interpreter for the bootstrap injectors and config plugins `prepare` evaluates,
against the host `prepare` seeds. A decline drops that host. The interpreter's models keep their state
in the host and write no real files, so nothing of that run is left for the interpreter's own start to
duplicate. None of the pack's Java has run on HotSpot.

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
CLI's worker. In order, it:

1. prepares the pack with Decaf's resolver (`embed::prepare_fabric`) while no JVM exists. The
   interpreter's bootstrap injectors and config plugins run here, on a stack HotSpot hasn't claimed
   (`loader::fabric::prepare` asks for this);
2. creates the VM and attaches once;
3. opens the bridge session (a thread-local installation on `hotspot`) and runs the entrypoints
   (`embed::start_prepared`);
4. serves jobs from a channel until `Shutdown`.

The game thread waits for steps 1 and 2 (`ready`) and then step 3 (`started`), with one deadline for
both. Creation is process-wide, so there is one owner per process.

**The start budget.** The game thread waits at most `START_BUDGET`: the interpreter's per-jar
`JAR_BUDGET` (30 s) for the jar's own code, plus 30 s for the resolver, JVM creation and class loading
on a cold archive. Past it the jar is refused (`the start exceeded its 60 s budget …`) and the game goes
on. The interpreter's budget is cooperative: it stops the jar between frames. HotSpot has no equivalent.
Java offers no safe way to stop another thread (`Thread.stop` is gone), so the owner thread may keep
running the jar's loop. The owner is then marked **wedged**:

- no job is sent to it again;
- `shutdown` returns at once with a warning and doesn't wait for it or destroy the JVM;
- the jar's private folder stays (its class loader may still read it);
- the cost is the core that thread spins on, until the process exits.

A start that times out before the JVM is ready (step 1 or 2) is refused the same way, never declined:
the bootstrap injectors may still be running on that thread.

**Panics.** A Rust panic in step 1 (the resolver, Decaf's code) declines the pack with the panic's text,
and no JVM exists. A panic in step 3 refuses the jar. The thread then goes on to serve jobs, so shutdown
still drops the session and destroys the JVM. Both use the mod's `caught` (the mod unwinds on panic).

**Listeners after the start (round 1).** Built differently from the design below, for now: the owner
thread runs them too. The game thread hands it the pack's host and the firing, waits, and takes both
back ("In-game round 1"). That costs a cross-thread round trip per firing, which the design below
avoids. It needs no game thread attached and no second thread in the session. Measuring the
round trip in the game is the in-game smoke run's job.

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

**Signals.** The embedded JVM starts with **`-Xrs`**. The engine adds it last, after the profile and
`DECAF_JVM_OPTS`, so no earlier option turns it off.

- **What it changes.** HotSpot installs no handlers for `SIGINT`, `SIGTERM`, `SIGHUP` or `SIGQUIT`.
  Without `-Xrs`, a Ctrl-C or a systemd stop would run Java's shutdown hooks and `exit()` from a JVM
  thread, behind Sunrise's back, before the world is saved. With it, those signals stay Sunrise's, and
  the JVM stops through `shutdown` like everything else. `Signal.handle` for those signals also fails in
  mod code, so a mod can't take them over. SIGQUIT thread dumps are off; `jcmd` still works.
- **What it doesn't change.** HotSpot still installs `SIGSEGV`, `SIGBUS`, `SIGFPE` and `SIGILL`
  handlers (and `SIGUSR2` on Linux for thread suspension). It needs them for implicit null checks,
  safepoint polls and stack banging. Rust's standard library installs its stack-overflow handler for
  `SIGSEGV` and `SIGBUS` at startup, before the JVM. HotSpot keeps that handler (signal chaining is on
  by default) and calls it for a fault outside Java code. A guard-page hit on a Rust thread still ends
  the process, but Rust's "has overflowed its stack" message may be lost: HotSpot's handler doesn't
  run on the alternate signal stack. Not verified.
- **No libjsig.** `libjsig` only matters for a handler installed *after* the JVM starts, and it only
  works when preloaded (`LD_PRELOAD`) or linked ahead of libc. A mod loaded into Sunrise's process can
  arrange neither, so the mod doesn't use it. The rule instead: after `Vm::create`, nothing in the
  process may replace the handlers HotSpot needs. A library that does (a crash reporter, say) breaks
  HotSpot at its first implicit null check: a crash, never a silent wrong answer. Whether anything in
  the Sunrise game process installs such handlers late is an open question for the Sunrise side.
- **Checked.** The Runes smoke test reads the `SIGHUP`, `SIGINT` and `SIGTERM` handlers before the start
  and after it, and requires them to be unchanged.

**Ticks.** One collection point per server tick (built in round 1):

1. The tick's `END_SERVER_TICK` firing ends with it, on the owner thread. All of the tick's Java
   dispatch, including level ticks, is done by then. If that firing ran nothing (vanilla skipped the
   tick, or no listener), `server_tick`'s end calls `engine::tick_ended`, which runs a collect-only
   window when the tick dispatched anything.
2. The reaper's releases wait for the session lock while the host is out, and land in the host once it
   is back. The collection point is H4's `HostSession::collection_point()`, the bridge's tick boundary
   (host-context.md).
3. A failed store is a refusal for that tick (counted), never a crash.

There are no collection points between level ticks by default. A store mid-tick would publish state that
the tick's later listeners are still building. `DECAF_HOTSPOT_COLLECT=firing` adds one after every
firing, to measure store-and-reopen against the swap ("Headless ticks" below).

**Shutdown.** `engine_hotspot::shutdown()` runs on `client_stopping` (the client process ends there,
after its integrated server) and on `server_stopped` when `dedicated` is true. It sends `Shutdown` to
the owner. The owner drops the bridge sessions while still attached, which releases their global refs.
It then detaches and calls `Vm::destroy`, which gives HotSpot five seconds. The game thread waits at
most 10 s for the answer, and not at all for a wedged owner.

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
`embed::start_prepared` takes the host out of the bridge state after the entrypoints. The bridge's own
counts (its refusals, the constructors it counted, natives called outside the bridge context) move into
the host first, as `bridge: hotspot: …`. The mod's verdict reads only the host.

**What runs Java after the start, and the rule.** Any later call into a jar's Java must run on the
engine that started the jar. On the interpreter, a HotSpot jar's objects don't exist: a listener is a
bridge-minted callback token, and a block is a jar-object handle with no fields. Running them there
would be a silent wrong answer. The later calls are:

| Path | Today (interpreter) | Skeleton, HotSpot jar | Design |
|---|---|---|---|
| Server lifecycle and tick listeners | `run_listeners*` over `LoadedJar::listeners` | **Run on HotSpot (round 1)**: the 8 events of `embed::DISPATCHED_EVENTS`, Fabric `void` callbacks taking the server or a level, each on the Java object the bridge pinned | Same, on an attached game thread |
| Player, level-load, block, entity and command listeners | Same | Each recorded listener counted (`listener for <event> not dispatched`) | Same, with the argument objects they need (`java_for`) |
| Commands | Listener-built Brigadier tree | None (no listener ran) | Same as listeners, then the shared translator |
| Game-class Mixin hooks | `game_hooks::register`, `game_dispatch` | Empty registrations. Each hook counted | H7: woven classes on HotSpot. The hook site calls into Java |
| Block placement, block use, menus, item parts | Parts from `content::attachable_registrations` | Not attached (`runs_on_interpreter`). Each block, item and menu counted | Parts call the owning engine |
| Block shapes | `populate_block_shapes` | Not evaluated. Counted with the block | Evaluated on HotSpot at the end of the start |
| Component types, attachment types | `declare_component_types`, `register_attachment_keys` | Skipped (`runs_on_interpreter`). Each type counted | Codecs run on the owning engine |
| NeoForge loading stages, IMC | `run_loading_stage`, `ImcBus` | Not applicable (Fabric only) | H5b's lifecycle on HotSpot. The IMC bus spans one engine only (per-pack rule) |

So a HotSpot jar that recorded any of these is `ran-hollow` or worse. It contributes its blocks and
items, and the report says exactly what wasn't bound. A jar that recorded none of them, and made no
counted call, reads `ran-clean`. That's honest: nothing of it was left unbound. The row also carries
what the interpreter's row carries at the start:

- `content_skipped`: blocks and items in namespaces this mod doesn't own, from the same
  `content::note_unowned_content` the interpreter's start calls;
- `game_hooks`: the hook registration tally, with every hook a bound site would take reported as
  `unbound`, because nothing is bound here.

**Hosts stay with their session (round 1: by swapping).** To fire a listener later, the pack's host has to
be back in the bridge session, because the models answer from it while Java runs. Round 1 keeps the
session open after the start and swaps the host in and out (`embed::Session::hand_over`):

- The session's lock is held from before the host leaves until it is back. A reaper release that comes
  in meanwhile waits and then lands in the real host, never in the placeholder.
- Each hand-over first moves what the bridge counted on its own side into the host (`bridge: hotspot:
  ...`), so the row read between firings is complete.
- `LoadedJar` keeps owning a `StdHost`, so the content code is unchanged.

The alternative, store-and-reopen per firing, wasn't needed: no test showed state leaking across the
swap. The leak check is `embed_ticks.rs`: Java drops 60 `Identifier`s while the host is out, and the
host's retained values must not grow. With the lock released during the swap it fails: 75 retained
after the ticks, against 6.

**Several jars (round 1).** H5a's launcher puts a whole pack on one class loader with one seeded host,
as real Fabric does. The mod keeps one row per file, so the pack is one `LoadedJar`: the first root the
real Fabric Loader selected. Each other selected jar is a `PackMember`, whose row is the pack's row
(verdict, counts, hooks) under its own file and id. Its reason says so, and lists the start failures
whose entrypoint class that jar declares. A member never reads cleaner than the pack. A jar Fabric
didn't select for the server is refused ("none of its code ran"). Attributing registrations, listeners
and counts to their providing mod is still open. The host would record the registering class, and the
launcher would map class to provider.

## In-game round 1

Branch `hotspot-ingame-r1`. What runs on HotSpot after the start, and what's still counted.

### Dispatch

- **What runs.** The server lifecycle (`SERVER_STARTING`, `SERVER_STARTED`, `SERVER_STOPPING`,
  `SERVER_STOPPED`) and the server and level ticks (`START/END_SERVER_TICK`, `START/END_WORLD_TICK`):
  `embed::DISPATCHED_EVENTS`.
- **Which listeners.** `embed::dispatched` takes a listener of those events when it is a Fabric `void`
  callback whose parameters are the server or a level (`GameListener::fabric_void_server_or_level`).
  Every other listener the start recorded is counted once, `listener for <event> not dispatched`.
- **How a listener runs.** The start records listeners as the JVM holds them
  (`game_listeners_in_jvm`): the callback is the mod's own Java object, whichever of the pack's jars
  declares its class. `embed::run_listeners` calls its interface method through JNI, with each
  argument the bridge's Java object for the game value (`java_for`). A listener that can't be called
  exactly fails, counted, and is never run on a guess. Two such failures are the round's main gaps
  (below).
- **Where.** On the owner thread. `lib.rs`'s `run_listeners_with_sounds` sends each run of consecutive
  slots of a HotSpot jar to `engine::run_listeners`. That swaps the pack's host and the firing to the
  owner thread (`Job::Fire`) and waits at most `JAR_BUDGET`. Interpreter jars in the same firing run as
  before, in the loaders' order.
- **Budget.** Past the budget, the pack is refused. Its host stays on the owner thread, which Java can't
  stop, and every later firing for it counts its listeners as not dispatched.
- **Lifecycle order.** `SERVER_STOPPED` fires before `engine_hotspot::shutdown()` on a dedicated
  server (`server_stopped_listeners_run_before_the_jvm_shuts_down`).

### A mod that's refused, or fails to start

No mod is ever dropped from a pack that runs: what Java sees (`isModLoaded`, dependencies, the mod
list) is always the set the real Fabric Loader selected.

- **Refused before any Java runs** (the real Fabric Loader refuses the mod set, or Decaf's resolver
  refuses a mod): the whole pack is declined (`auto`: the interpreter gets it) or refused
  (`DECAF_ENGINE=hotspot`).
- **Refused in Mixin's launch or config selection** (`Plan::open`, `bootstrap_failures`): no
  entrypoint runs (`start_prepared`), and `loaded` refuses every jar of the pack (`ran == 0`). Java
  ran, so there's no fallback to the interpreter.
- **Not selected for the server** (a client-only root): refused with "none of its code ran". Real
  Fabric doesn't load it on a server either, so `isModLoaded` answers `false` on both.
- **An entrypoint fails:** the failure is counted, and the remaining entrypoints still run. The mod
  stays in the pack. The pack's row becomes `ran-partial`, and every member's row is the pack's, so
  nothing reads clean. This departs from real Fabric, where the first throwing entrypoint ends the
  launch. Later mods run against a pack state the real game never reaches. Every answer they get is
  still exact for that state or counted.

### Ticks: one discrepancy with the interpreter

Fabric's `START/END_SERVER_TICK` and `START/END_WORLD_TICK` fire inside `MinecraftServer.tickServer`.
`IntegratedServer.tickServer` skips `super.tickServer` while the game is paused or the player list is
empty (checked in the 26.3 bytecode). Sunrise ticks an empty, unpaused integrated server, and the
interpreter path fires the tick listeners there. So:

- `lib.rs` decides per tick whether vanilla runs the body (`tick_open`: dedicated, or someone on the
  player list at the tick's start) and passes it as `EventContext::server_ticks`.
- The HotSpot engine runs no tick listener when it's not `Some(true)`. That includes a client level's
  tick, which the interpreter also fires `LevelTickStart` for. Those firings count as skipped in the
  engine's stats. They aren't counted calls, because not running them is the exact answer.
- The interpreter path is frozen and left as it is. Its extra firings on an empty integrated server,
  and on client level ticks, are a known discrepancy.

Not covered by a test at the hook level: `LifecycleContext` and the event structs are
`#[non_exhaustive]`, so a test can't build a tick hook call. The engine-level rule is tested
(`tick_listeners_do_not_run_when_vanilla_skips_tick_server`). The wiring in `lib.rs` is the smoke run's
to check.

### The gaps, counted

Per the 188-mod run below. Each gap fails the listener exactly, counted under its key:

| Gap | Key | Where it bites |
|---|---|---|
| No Java object for the `MinecraftServer` (`java_for` has no server marker) | `listener for <event>: no Lnet/minecraft/server/MinecraftServer; to hand it` | Every server tick and lifecycle listener taking the server: 6 per tick, 44 lifecycle firings |
| `register(phase, listener)` isn't pinned by the bridge (H2 keeps only `register(listener)`'s argument) | `listener for <event> not pinned by the bridge` | 5 lifecycle listeners in the 188 (none on ticks); one per tick in `embed_ticks.rs` |
| `ServerLevel#getGameRules` not modelled (game models' lane) | `bridge: hotspot: …ServerLevel#getGameRules()…: host: unknown native host call …` | One `END_WORLD_TICK` listener: 3 per tick |
| `Object#hashCode` counted on a host-backed value (game models' lane) | `java/lang/Object#hashCode()I` | 6 per tick, one per `START_WORLD_TICK` firing of the 2 listeners on 3 levels |

Not counted on either engine: `GameListeners.unsupported`, registrations on events the game never
fires (a client event on the server, a mod's own `EventFactory.createArrayBacked` events). Neither are
the game hooks of nested jar-in-jar mods on HotSpot.

### Headless ticks: the 188-mod pack

`decaf-hotspot ticks` starts a pack through `embed` the way the mod does, then fires synthetic ticks
through `embed::run_listeners` with the host handed out and back around every firing. The firing has 3
levels, and each tick is `START_SERVER_TICK`, then (`START_WORLD_TICK`, `END_WORLD_TICK`) per level, then
`END_SERVER_TICK`. The lifecycle fires around the ticks. It reports listeners dispatched, ok, failed
and counted per tick, per-gap counts, and timings.

```bash
# agentbox (decaf-dev), after build.sh, fetch_loader.sh, the 70d9b323f shims and
# fetch_realpack.sh scratch/realpack/jars; JARS is greedy-r14.json's "kept" (188 mods) in order
unshare -rn "$BIN" ticks --kind fabric --facts "$shims/facts.txt" \
  --cp "$OUT/classes:$shims/shims.jar:$(ls scratch/libs/*.jar | paste -sd:)" --n 200 \
  [--collect-per-firing] --report-file out.json "${JARS[@]}"
```

Results (agentbox standard-4, release build, 200 ticks, 4 runs: 2 per collect mode, all equal in their
counts):

- **Start.** The real Fabric Loader selected 176 of the 188 roots. 86 of 197 entrypoints ran; 111
  failed, as in the realpack runs (scale.md).
- **Listeners.** 118 recorded:
  - 59 dispatched: 17 `SERVER_STARTING`, 13 `SERVER_STARTED`, 9 `SERVER_STOPPING`, 10 `SERVER_STOPPED`,
    3 `START_SERVER_TICK`, 3 `END_SERVER_TICK`, 2 `START_WORLD_TICK`, 2 `END_WORLD_TICK`;
  - 59 withheld, counted once each (16 command registrations, 8 player joins, 6 player leaves, …).
  - A further 76 registrations on 64 sources the game never fires are in `unsupported`, 37 of them
    on mods' own array-backed events.
- **Per tick (steady state):** 18 dispatched, 9 ok, 9 failed, 15 counted calls. The first tick counts
  18. The 6 `START/END_SERVER_TICK` firings fail on the server gap, and 3 `END_WORLD_TICK` firings on
  `getGameRules`. All 6 `START_WORLD_TICK` firings run.
- **Lifecycle:** 49 dispatched, 0 ok: 44 fail on the server gap, 5 on the phase gap.

| Per tick, p50 (p99) | Swap, collect once per tick (default) | Swap, collect after every firing |
|---|---|---|
| Whole tick (9 firings) | 1.98, 2.06 ms (2.85, 2.64) | 2.13, 2.23 ms (3.02, 3.07) |
| Hand-over, per firing | 2.2 µs (4.3–4.8) | 2.1–2.2 µs (4.7) |
| Listeners, per firing | 99–104 µs (915–970) | 97–104 µs (928–936) |
| Collection point | 43–46 µs, once | 27–30 µs, 8 per tick |

Store-and-reopen per firing costs about 0.15 ms more per tick on this pack, which has 8 firings per
tick with 3 levels. So the default stays once per tick.

The listeners themselves dominate the tick, and most of their time goes to failing: each failure
builds a refusal and its message. Retained host values were flat across the 200 ticks (3,733 after the
start, 3,736 after the ticks, 3,710 after a collection).

**The hand-over was 100 µs and is now 2 µs.** The first runs measured 97–110 µs per hand-over and
3.0–3.25 ms per tick. Two things caused it:

- `drain_counts` read the bridge's own counts through `State::unknown_calls`, which copies every key
  the host has counted. Twice, on every hand-over. It now reads them directly (`State::bridge_counts`).
- A new placeholder `StdHost` was built and dropped every time. The session now keeps one.

The counts didn't change.

### Tests that fail on revert

Every behaviour change has a test that fails on an assertion when the change is reverted. Checked by
mutation in agentbox:

| Mutation | Fails |
|---|---|
| `vanilla_fires` always true | `tick_events_fire_only_inside_tick_server`, `tick_listeners_do_not_run_when_vanilla_skips_tick_server` |
| Collect after every firing by default | `the_collection_point_runs_once_per_tick_unless_asked_per_firing`, `listeners_run_on_the_owner_thread_and_the_host_comes_back`, `tick_listeners_do_not_run_when_vanilla_skips_tick_server` |
| `shutdown()` before `SERVER_STOPPED` fires | `server_stopped_listeners_run_before_the_jvm_shuts_down` |
| A firing past its budget leaves the row as it was | `a_firing_past_its_budget_refuses_the_pack` |
| Every start failure attributed to every member | `a_start_failure_is_attributed_to_the_jar_declaring_its_class` |
| The session lock released while the host is out | `embed_ticks.rs` (retained values grow: 75 against 6) |
| No drain of the bridge's counts at a hand-over | `embed_ticks.rs` (the refused `System.in` reads never reach the host) |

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

**In-game round 1** didn't run it either, for a different reason. The mod's pin `814d486` checks
prepared resources for output version 9 (`sunrise-core`'s `prepared_profile.rs`: `Full => 9`). The rig's
`prepared-3d34` is version 8. Running it needs new prepared resources: either a fresh
`sunrise-prepare` for the pin, or the existing version-9 set `sunrise-prepared-bd3f`, made by another
Sunrise commit. The round stopped there, without building anything locally. Until it runs, the
`lib.rs` wiring of round 1 (the `tick_open` decision per tick, HotSpot batches in
`run_listeners_with_sounds`, `SERVER_STOPPED` before shutdown on a real server) is covered by the
engine tests and the headless ticks, not by the game.

The smoke test is a **headless harness** instead. It drives the mod's engine API the way the content
phase does: `Engine::start_pack` on the interpreter and on HotSpot, for the same Runes jar, in one
process. The test is `engine_hotspot::tests::runes_starts_on_hotspot_with_the_interpreters_registrations`.
It's ignored by default. Run with `--ignored` or `--include-ignored`, it **fails** when an input is
missing or the engine would decline, naming what's missing. It compares:

- H8's ordered registration facts (registry, id and declaration type), which must be equal and number 17;
- the content declarations the mod would make (ids and block or item), which must be equal;
- `content_skipped` (no namespace is owned in the test), which must be non-empty and equal;
- the HotSpot row: `ran-hollow`, no listeners bound, no game hook bound, withheld bindings counted, and
  `runs_on_interpreter` false;
- the `SIGHUP`, `SIGINT` and `SIGTERM` handlers, which must be the same before and after (`-Xrs`).

It ends by calling `shutdown()` and checking the owner is gone.

A second ignored test, `an_entrypoint_that_never_returns_is_refused_at_the_budget`, starts
`DECAF_SPIN_JAR`: a one-class Fabric jar whose `main` entrypoint loops forever. The harness builds it with
`javac` against the shims. With a 5 s budget, the test requires:

- the jar is refused within the budget plus 2 s, with the budget in the reason;
- the jar is kept off the interpreter;
- `shutdown()` returns at once for the wedged owner.

Each JVM test starts the process's one JVM, so each runs alone, in its own process.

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
bin=mod/target/debug/deps/horizon_java_mod-<hash>   # cargo prints it as "Executable unittests src/lib.rs"
unshare -rn $bin engine_hotspot::tests::runes --include-ignored --nocapture
DECAF_SPIN_JAR=$PWD/scratch/spin.jar unshare -rn $bin engine_hotspot::tests::an_entrypoint --include-ignored --nocapture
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

**`--cfg decaf_hotspot`.** `vendor_hotspot.py --self-test` and `--check` pass. rustfmt and clippy `-D warnings`
are clean. `cargo test --lib`: 947 passed, 0 failed, 8 ignored. The six engine unit tests run without a JVM:
the pack check, `DECAF_ENGINE`'s modes, discovery from the injected environment only, the required mode's
refusal, the resolver's refusal before any JVM, and the engine order. The two JVM tests are the ignored ones.

### Follow-up round (`hotspot-mod-2`)

Same sandbox and inputs. This run's machine was about twice as slow as the first round's: the mod's
whole `cargo test --lib` took 824 s against 412 s. So compare times within a round only.

- **Runes:** 3/3 passed, with every comparison above plus the new ones:
  - `content_skipped` is equal and non-empty;
  - the game-hook tally is all zero (Runes registers no game-class hooks);
  - `SIGHUP`, `SIGINT` and `SIGTERM` are unchanged after the JVM started (`-Xrs`).

  The 26 counted calls are the same as in the first round. Median of 3 for the whole process: 2.98 s wall
  and 271,208 KiB max RSS (runs: 3.09, 2.91, 2.98 s; 273,772, 271,208, 270,396 KiB).
- **Budget:** 3/3 passed. The spinning jar was refused after 5.000 s each time, and the game thread got
  control back. The refusal reads `HotSpot: the start exceeded its 5 s budget in the entrypoints; the
  jar's code may still be running on the JVM's owner thread`. `shutdown()` returned at once, and the test
  process then exited normally with the Java thread still spinning. Median of 3: 5.06 s wall and
  203,200 KiB max RSS.
- **Missing inputs:** the Runes test, run with `--include-ignored` and without `DECAF_RUNES_JAR`, fails
  (exit 101: `DECAF_RUNES_JAR is unset`).

## Files

| File | Owner | What |
|---|---|---|
| `mod/src/engine.rs` | H10 | `Engine`, `Interpreter`, `preference`, `runs_on_interpreter`, `run_listeners`, `tick_ended`, `dispatch_summary` |
| `mod/src/engine_hotspot.rs` | H10 | The HotSpot engine, owner thread, listener dispatch, shutdown, harness |
| `tools/vendor_hotspot.py` | H10 | Generates `mod/src/hotspot/` |
| `crates/decaf-hotspot/src/embed.rs` | H10 | `prepare_fabric`, `start_prepared` (`start_fabric` is both), `FabricStart`, `Session` (`hand_over`, `collection_point`, `with_host`, `close`), `run_listeners`, `DISPATCHED_EVENTS`, `dispatched` |
| `crates/decaf-hotspot/src/loader/ticks.rs`, `tests/embed_ticks.rs` | H10 | `decaf-hotspot ticks` (headless ticks) and its test |
| `crates/decaf-hotspot/src/bridge/mod.rs` (`State::bridge_counts`; `close_with_host` removed, now unused) | shared, smallest hook | The bridge's own counts without the host's keys |
| `crates/horizon-native-java/src/events.rs`, `events/order.rs` (vendored to `mod/src/runtime/`) | shared, smallest hook | `GameListener::registered`/`fabric_void_server_or_level`, `game_listeners_in_jvm`, `EventContext::server_ticks`, `fabric_in_jvm` (tests) |
| `crates/decaf-hotspot/src/vm.rs` (`VmConfig::with_settings`) | H1, smallest hook | `from_env` without reading the process |
| `.github/workflows/ci.yml` (`mod-hotspot`) | shared, new job | The cfg path, non-blocking |
| `crates/decaf-hotspot/Cargo.toml`, `src/bin/launcher.rs`, `src/main.rs` (root declarations) | shared, smallest hook | The crate is a library, and the command is a three-line bin |
| `mod/src/content.rs`, `mod/src/lib.rs`, `mod/Cargo.toml`, `.gitignore` | shared, smallest hook | The engine loop, three `runs_on_interpreter` filters, module declarations, shutdown calls, cfg dependencies; round 1: `PackMember` rows, HotSpot batches in `run_listeners_with_sounds`, `tick_open`/`server_ticks`, `tick_ended` |
