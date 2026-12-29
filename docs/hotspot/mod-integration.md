# Decaf-on-HotSpot in the game (H10)

How the Sunrise mod in `mod/` runs a pack's Java on embedded HotSpot instead of Decaf's interpreter, and
what the first skeleton does. The honesty rule doesn't change: every answer a mod gets is exactly what
the real game, loader or JDK gives, or the call is COUNTED. Running a jar's Java on the wrong engine is a
silent wrong answer, so the design is mostly about where that can't happen.

## Status

| Piece | State |
|---|---|
| Engine seam (`mod/src/engine.rs`), interpreter as the default | Done. The default build behaves as before |
| HotSpot engine (`mod/src/engine_hotspot.rs`) | In-game rounds 1 to 3: a whole Fabric pack, its entrypoints, and its server lifecycle and tick listeners on HotSpot, run in Sunrise with greedy-188 ("In-game round 2"). Round 3: idle levels counted, and the six deciding Fabric callbacks dispatched, blocked on a `Player` shim ("In-game round 3"). Every other listener, hook and part is counted |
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
- it embeds the Fabric audit JSON and JVM presets as Rust literals after rewriting source paths.
  Sunrise packages carry only Rust and TOML files under `src/`. The generator uses the same escaping
  as `tools/vendor.py` to preserve the original bytes, including line endings.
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

**Start progress.** Set `DECAF_HOTSPOT_START_PROGRESS_SECONDS` to a whole number from 1 through 60
to have the waiting game thread log a line each time that many seconds pass without an answer
(off by default; a bad value logs a warning and leaves it off):

```
HotSpot start in progress: stage=main completed=57 total=383 elapsed=40s (completed counts failed and refused entrypoints too)
```

`stage` is `preparing` (JVM creation, selection, bootstrap; `total=unknown`), `loading` (the mod
class loader and Mixin), the current entrypoint's kind (`main`, `client`, `server`), or `finishing`.
`completed` is the number of entrypoint slots the start is past, not the number that worked: the
`HotSpot start:` line and the jar rows say that. A repeated `completed` means that slot is still
running. Reading it makes no JVM or host call, and the start budget is unchanged.

**The start budget.** By default the game thread waits up to `START_BUDGET`, the interpreter's per-jar
`JAR_BUDGET` (30 s) for the jar's own code, plus 30 s for the resolver, JVM creation and class loading
on a cold archive. For a large pack, set `DECAF_HOTSPOT_START_SECONDS=180` to give the whole
pack three minutes. Values must be whole seconds from 1 through 600. Use the upper end only
for a large pack that shows continuing progress at five minutes. This setting keeps the game
thread waiting for up to ten minutes if a mod stalls. The default remains 60 seconds.
An invalid value makes
`auto` decline before JVM startup and `hotspot` refuse the pack. Resolution and entrypoints
share one deadline. Listener, shutdown and interpreter time limits stay the same. A longer
deadline can hold up the game thread for that full interval. When it expires the engine
refuses the pack and the game continues. The interpreter's budget is cooperative: it stops the jar between frames. HotSpot has no equivalent.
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
| The block a `BlockItem` places | `link_block_items` | Same, before the row's verdict (`engine_hotspot::loaded`) | Same |
| Component types, attachment types | `declare_component_types`, `register_attachment_keys` | Skipped (`runs_on_interpreter`). Each type counted | Codecs run on the owning engine |
| NeoForge loading stages, IMC | `run_loading_stage`, `ImcBus` | Not applicable (Fabric only) | H5b's lifecycle on HotSpot. The IMC bus spans one engine only (per-pack rule) |

So a HotSpot jar that recorded any of these is `ran-hollow` or worse. It contributes its blocks and
items, and the report says exactly what wasn't bound. A jar that recorded none of them, and made no
counted call, reads `ran-clean`. That's honest: nothing of it was left unbound. The row also carries
what the interpreter's row carries at the start:

- `content_skipped`: blocks and items in namespaces this mod doesn't own, from the same
  `content::note_unowned_content` the interpreter's start calls;
  A content package that names this mod in `served_by` and ships no `data/<ns>/sunrise/` file gives
  its namespace to this mod, so the pack's typed blocks and items there are declared at registration.
  `tools/namespace_packages.py --game-dir GAME --app APP --only MOD_ID` writes one from a jar's own
  assets, for jars `tools/bake.py` cannot run alone. By default it leaves the jar's `data/` out
  (recipes, loot tables, tags): Sunrise refuses to open a world with a recipe that names an
  unregistered item. `--data ID` adds the crafting recipes, block loot table and mining tags of one
  id, unchanged, once a start with the asset packages has registered every id they name
  (`--registrations REPORT --content-root DIR`). `tools/namespace_data.py` lists what it supports.
  Tools, armour and other items that do not stack are refused: they are declared from an inferred
  template and would not work as gear;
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
  Each listener rejected by the dispatch filter is counted once, `listener for <event> not dispatched`.
  On the primary pack row, `listener_omissions.withheld` groups these registrations by event and
  source. For example, both `ServerPlayConnectionEvents.JOIN` and `ServerPlayerEvents.JOIN` map to
  `player_join`. These are registration counts. They do not measure player arrivals or Java invocations.
  `listener_omissions.unsupported_by_source` lists the first 64 distinct unsupported sources the
  runtime recorded before the filter, including client registrations on a server. The diagnostic
  leaves host counts unchanged. A missing section means the pack did not complete that check.
- **`ServerPlayerEvents.LEAVE`** runs at the start of `PlayerList.remove`, where Sunrise reports
  `player_logged_out` (v3). Networking `DISCONNECT` runs at a different point in Fabric. Decaf
  continues to withhold it and both `JOIN` events.
  - Sunrise identifies the player by UUID. `mod/src/logins.rs` checks for one open login and
    a matching player entity. A missing login, overlapping logins, reconfiguration, a missing
    player or a changed entity prevents delivery. Each withheld listener incurs a count.
  - A login still open when its server stops incurs one `sunrise#player_logged_out:not_told`
    count per listener, at the stop, at the next start or at client stopping, whichever comes first.
  - Players log out after `server_stopping` writes the report. `server_stopped` therefore writes it
    again, before a dedicated server's JVM shuts down. A later world's start moves the last world's
    counts from the jar's row to its `earlier_servers`, which sums every earlier server of the
    process. Read both for the process's total; no count is in both. A row's `summary` speaks for
    the current server only. A process killed before `server_stopped` loses what came after the
    last write.
  - This relies on Sunrise reporting every transition. An unreported reconfiguration or a fake
    player using an online player's UUID may be indistinguishable from a normal logout.
- **How a listener runs.** The start records listeners as the JVM holds them
  (`game_listeners_in_jvm`): the callback is the mod's own Java object, whichever of the pack's jars
  declares its class. `embed::run_listeners` calls its interface method through JNI, with each
  argument the bridge's Java object for the game value (`java_for`). A listener that can't be called
  exactly fails, counted, and is never run on a guess. Two such failures are the round's main gaps
  (below).
- **Where.** On the owner thread. `lib.rs`'s `run_listeners_with_sounds` sends each run of consecutive
  slots of a HotSpot jar to `engine::run_listeners` (one slot at a time for an attack on an item frame,
  so its `setInvisible` reaches the game before the next listener: `frame_write.rs`). That swaps the pack's host and the firing to the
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
| ~~No Java object for the `MinecraftServer`~~ (closed in round 2) | `listener for <event>: no Lnet/minecraft/server/MinecraftServer; to hand it` | Was every server tick and lifecycle listener taking the server: 6 per tick, 44 lifecycle firings |
| ~~`register(phase, listener)` isn't pinned by the bridge~~ (closed in round 2) | `listener for <event> not pinned by the bridge` | Was 5 lifecycle listeners in the 188; one per tick in `embed_ticks.rs` |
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

## In-game round 2

Branch `hotspot-ingame-r2`, from round 1's `8975a3819`. It fixes what round 1's review found, closes
round 1's two gaps of its own, classifies every start failure, and runs the 188-mod pack in Sunrise.

### Fixes from round 1's review

The review of round 1 (Neon, 2026-12-11) blocked the merge on two findings and raised three majors and
six minors. All are fixed on this branch, before the round's other work and before the in-game numbers
below. Each blocker and major has a test that fails on an assertion when the fix is reverted
("Tests that fail on revert (round 2)", below).

- **B1: a failed collection point is counted.** `bridge::collection_point` used to return the error
  and count nothing, so a session whose store was refused read clean. It now counts
  `bridge: hotspot: collection point failed: …` (`COLLECTION_POINT_FAILED`) in the session's host.
- **B2: a lost or wedged host keeps its counts.** A window past its budget leaves the host on the owner
  thread. The engine now keeps a mark of the host's counted calls at every hand-back (`Owner::kept`),
  and when the window is lost it rewinds those counts into the empty host the row keeps. On top, it
  counts:
  - each listener of the lost window: `listener for <event> not dispatched: the window was lost with the
    pack's host` (one, for a window that only collected);
  - each listener of every later firing: `…: the pack's host was lost`;
  - each listener of a firing after `shutdown()`, which also refuses the row ("a `<event>` firing came
    after the JVM shut down"): `…: the pack's JVM has shut down`.
  So the report's `counted_since_start` never reads clean for a pack that lost listeners.
- **M1: the client pass runs no Java of a HotSpot pack.** One pack never runs on two engines.
  `client.rs` asks `engine::client_may_interpret` before it parses a jar, and refuses a jar HotSpot
  holds (`CLIENT_ON_HOTSPOT`) without running any of it. The other way round, the HotSpot start reserves
  the pack's files before any Java runs (`reserve`). If the client pass already ran one, HotSpot
  declines the pack (refuses it under `DECAF_ENGINE=hotspot`).
- **M2: `leave` always runs.** `embed::run_one` wraps each listener call in a guard (`Leave`) that runs
  `GameListener::leave` on drop, so a panicking call can't leave the firing installed in the host.
- **M3: no start once the game thread stopped waiting.** The owner thread sends `ready` first, and
  starts the entrypoints only if the game thread still receives it (`start_if_awaited`).
- **m1:** the `ticks` command orders each event's listeners with the recorded phase orderings
  (`dispatch_order`), as the mod does.
- **m2:** only the selected roots' game hooks are counted in the pack's row (`Pack::hooks_of`).
  Round 1 counted every root's, including client-only roots Fabric didn't select.
- **m3:** `vanilla_fires` is checked before the lost-host check, so a tick vanilla skips counts as
  skipped, never as not dispatched.
- **m4:** `register_commands` translates commands only for interpreter jars.
- **m5:**
  - `Session::close` clears a pending Java exception before it looks up `decaf/rt/Bridge`.
  - `parameter_types` refuses any primitive or array parameter. It used to stop at the first one, so
    `(Lx;I)V` read as one reference. `call_listener` counts the refusal.
- **m6:** new tests for round 1's untested paths:
  - consecutive listeners of a HotSpot pack run in one window, and their sounds come back recorded for
    the pack's jar;
  - the pack's row is its first selected root; a member's row is the pack's as it stands;
  - only the eight dispatched events' `void` server-or-level listeners are dispatched.

  Not added: tests for the `drain_counts` watermark and `read_jar`'s refusal.

### The server is the game's own class

The server crosses as an object of the exact shim class the running server is:
`net.minecraft.client.server.IntegratedServer` in single player, `net.minecraft.server.dedicated.DedicatedServer`
on a dedicated server.

- **Which one.** `embed::run_listeners` calls `State::set_server_class(firing.facade.dedicated)` before each
  firing. The class is fixed for the session at the first firing. A later firing that names the other class
  is a conflict: it is counted, and its listeners fail without running.
- **How it crosses.** `encode_value` encodes the `game/server` handle as that class (`exact_server_class`),
  never as a carrier of the abstract `MinecraftServer` shim.
- **Why the shim object is exact.** Checked with `javap` on 26.3: neither class nor `MinecraftServer` overrides
  `toString`, `equals` or `hashCode`. Above them, every class up to `Object` is a shim, apart from two
  interfaces, `Executor` and `AutoCloseable`, which have no default methods. Both classes are on
  `EXACT_SHIM_IDENTITY_OBJECT` with `PinPolicy::Always`, and `B4B5Scanner.auditAllowlist` audits them.
- **One object per session.** The server handle is pinned for the session (`should_session_pin`). Every firing
  hands the same Java object, so `server == lastServer` and the identity hash hold, as in the game, even when
  Java collects between ticks. `embed_ticks.rs` checks this with `--gc-between`: "one object true".

In game, the server crossed as `IntegratedServer`. One listener showed the next gap: mcwifipnp casts the
server to `IUPnPProvider`, an interface its Mixin adds to `MinecraftServer`. The cast fails
(`ClassCastException`), because Mixins aren't applied to the shims. That's the loader/Mixin lane.

### Phase-registered listeners

`Keeps::new` (`bridge/routes.rs`) now keeps a Fabric `Event#register(Identifier, T)`'s second argument, so a
listener registered with a phase is pinned like one registered without. Only that exact shape counts:
`(Identifier, L…)`. Any other two-argument `register` keeps nothing, as before.

### Dual-loader jars

`supported_pack` refused any jar with NeoForge entrypoints. FallingTree-26.3-25 ships `fabric.mod.json`,
`META-INF/neoforge.mods.toml` and `@Mod` classes in one jar, so the whole 188-mod pack was refused in game
("not a Fabric jar"), though the headless path took it. Real Fabric Loader reads only `fabric.mod.json`, and
never loads the NeoForge classes. The check is now Fabric metadata only
(`a_pack_of_fabric_jars_with_a_server_side_entrypoint_is_taken` builds such a jar).

### Start failures, classified

Every start failure now has a cause (`FabricStart::causes`, `embed::FailureCause`):

| Cause | Key | Meaning |
|---|---|---|
| Not run | `not_run` | Decaf didn't run the entrypoint, and said why (bootstrap, plan, adapter) |
| Refused | `refused` | A refusal was raised to Java while it ran (`State::raised` grew): `decaf.rt.Refused`, a counted call's placeholder used, a counted opaque result |
| Refused earlier | `refused_earlier` | The cause chain roots in a `decaf.rt.Refused` raised before this entrypoint ran (`refused_in_chain`) |
| Shim gap | `shim_gap` | A `LinkageError` naming a shim member or a class of the shims' namespaces, or thrown inside a shim or `decaf.rt.` (`shim_gap`). Counted: `bridge: hotspot: shim gap: <the error's text>` |
| Untraced | `untraced`, `untraced_after_counts` | None of these. `_after_counts`: the host counted calls while it ran, which may be the cause but isn't shown to be |

The mod logs the breakdown at the start, and every untraced failure in full. The `ticks` report carries
`start.causes`, `start.failures_by_cause`, and the start's counted gaps as `start_shim_gaps`.

**Refused earlier** is the class-initializer cascade. A library's static initializer is refused in one
entrypoint. The JVM then fails every later user of the class with `NoClassDefFoundError: Could not
initialize class X`, whose cause keeps the original refusal: `ExceptionInInitializerError: Exception
decaf.rt.Refused: … [in thread "…"]`. Greedy-188 has 13:

- 11 under Puzzles Lib's `ProxyImpl`. Its initializer was refused on "encoding an answer:
  `FabricCommonProxy` declared `Object`: no shim class", and every Puzzles Lib mod after it failed.
- Farmer's Delight's `ModBlocks`: a `BlockItemId` with no shim class.
- libjf-web's `JfWeb`: a refused `ServerSocket`. Its `NoClassDefFoundError` is thrown in
  `decaf.rt.fabric.Entrypoints.instance`, so the frame rule alone would call it a shim gap. The cascade
  rule runs first.

`loader/run.rs` (the board's realpack path, loader lane) isn't classified.

### Headless ticks, round 2

`ticks` as in round 1 (agentbox standard-4, release build, greedy-188, 200 ticks, 4 runs: 2 per collect mode),
on the final tree with the review fixes. Every count was equal across the runs, and equal to the runs
before the fixes.

- **Start.** 86 of 197 entrypoints ran. The 111 failures are 95 refused, 13 refused earlier, 2 shim gaps
  and 1 untraced:
  - **The shim gaps** are counted under `bridge: hotspot: shim gap: …`. Both are `LinkageError`s caught
    in `decaf.rt.fabric.Entrypoints.run`, and both have causes in other lanes (below, "In game").
  - **The untraced one** is NotEnoughCrashes (below).
- **Per tick (steady state).** 18 dispatched, 13 ok, 5 failed and 10 counted calls, against round 1's 9
  ok, 9 failed and 15 counted. Of the failures:
  - 1 `START_SERVER_TICK` (JourneyMap);
  - 1 `END_SERVER_TICK` (`game/player-list`: no shim class, game models);
  - 3 `END_WORLD_TICK` on `getGameRules`, which come from the command (below).
- **Still counted.** `Object#hashCode` stays counted, 6 per tick: the game-models lane answers it.
- **Lifecycle.** 49 dispatched, 30 ok, 19 failed. Round 1 had 0 ok.
- **Tick time, p50.**
  - Collecting once per tick (the default): 1.83 and 1.90 ms. Round 1: 1.98 and 2.06.
  - Collecting after every firing: 2.28 and 2.38 ms.
- **Firing time.** Listeners took 110–122 µs per firing at p50, and the hand-over 2.0–2.6 µs.
- **Retained values** stayed flat: 3,731–3,763 after the start, 3,716–3,722 after a collection.

**Synthetic world in the headless command.** The measurements above used an empty
`ServerFacts` and failed at `getGameRules`. Lifecycle and tick callbacks now share
the 58 rules from `ServerFacts::fresh_dedicated_server()`, checked against a fresh
26.3 dedicated world. The headless command places its synthetic world at
`/horizon/game/world`, so `getServerDirectory()` returns `/horizon/game`.
This sets the virtual path only. It creates no files and supplies no registry data.
In game, `mod/src/server_facts.rs` reads the live world path and rules.

### In game: greedy-188 in Sunrise

The first run of the HotSpot engine in the game. The mod (`--cfg decaf_hotspot`) runs greedy-188 in
Sunrise at the mod's SDK pin `814d486`, single player, offscreen, under `unshare -rn`.

**Inputs.** The brief asked for fresh prepared resources from `sunrise-prepare` at `814d486`. That couldn't
be done offline. `814d486` re-pinned the 26.3 version JSON to Mojang's 25 Nov 2026 re-issue (sha1
`8696584e…`, patched `lwjgl-freetype` 3.4.3-mojang-2.15.0). The launcher's copy here is the earlier
one (`5df1795e…`), and `sunrise-prepare --prepare` refuses it. Fetching the new one means contacting
Mojang, so it wasn't fetched. The run instead used `sunrise-prepared-bd3f-snd`:

- a copy of the version-9 set `sunrise-prepared-bd3f`;
- with `assets/minecraft/sounds` and `sounds.json` hardlinked from the rig's `prepared-3d34`;
- which `814d486`'s own `sunrise-prepare --check` passes. On plain `bd3f` it reported only the sounds
  missing.

Fresh resources at the pin need Viola's launcher to fetch the re-issued JSON, or leave to download it.

**Build.** `cargo-sunrise-mod` (the signed `814d486` tool) strips `RUSTFLAGS`, so the cfg goes in its own
`CARGO_HOME/config.toml`. The build ran under `flock` and `systemd-run --user --scope -p MemoryMax=8G -p
CPUQuota=400%`: 211 s, peak 4.1 GB. The built `.so` contains the HotSpot engine's strings.

**Run.** `cargo-sunrise-mod sunrise-mod run -- --world … --creative --seed 7 --offscreen --control-socket …`
under `unshare -rn`, with `DECAF_ENGINE=hotspot` and the runtime from `DECAF_JAVA_HOME`,
`DECAF_HOTSPOT_CP` (rt classes, `70d9b323f` shims, libraries) and `DECAF_HOTSPOT_FACTS`. The game was
driven through `ctl.py`: `resume`, then `wait 400`, then `/tick query`, then `quit`.

The numbers below are run 3's, on a new world, with every review fix in. Run 2 had the round's features
but not the fixes; it's quoted only where it differs.

- **Start.** "the pack (188 jar(s)) runs on HotSpot". 86 entrypoints ran and 111 failed: 95 refused,
  13 refused earlier, 2 shim gaps and 1 untraced, as headless. Run 2, before `refused_earlier` existed,
  had 95, 0, 3 and 13: the rule moved 12 untraced failures and libjf-web's "shim gap" into
  `refused_earlier`. The one still untraced:
  - **NotEnoughCrashes.** `NecPlatform.instance()` is null. Only `MixinMain`, a Mixin into vanilla's
    `Main.main`, sets it, and that code never runs in Sunrise. Nothing counts "a selected Mixin whose
    target never runs" yet; that's the loader/Mixin lane. (Since then Decaf runs this hook when
    the launch's Mixin selection is certain: [mixin.md](mixin.md), "The launch class's main".)
- **The 2 shim gaps** are `LinkageError`s thrown inside `decaf.rt.`, so each counts as the coordinator's
  rule says. Their real causes are elsewhere:
  - `IncompatibleClassChangeError`, in Rechiseled: SuperMartijn's `BaseItem` "overrides final method
    `Item.getDescriptionId`". Its access widener says `extendable method net/minecraft/world/item/Item
    getDescriptionId`, which isn't applied to the shims (loader lane).
  - `NoSuchMethodError: 'void org.ladysnake.cca.internal.item.StaticItemComponentPlugin.INSTANCE()'` in
    `Entrypoints.run`. A Fabric `Class::member` entrypoint may name a static field holding the
    entrypoint, which `DefaultLanguageAdapter` reads instead of calling. Decaf looks only for a method
    (loader lane).
- **The client pass ran none of the pack.** All 188 jars were refused on the client side ("the pack runs
  on HotSpot, and its client side is not built there"), with 0 host calls. Run 2 shows what review M1
  was about: its client pass ran GeckoLib's client bootstrap Mixin callback
  (`SpecialModelRenderersMixin`) on the interpreter, on the same jars HotSpot was running, and the
  counted call in it refused 146 client rows.

**Listeners.** Each unpaused server tick fired:

| Event, per tick | Callbacks | Failed | The failure |
|---|---|---|---|
| `START_SERVER_TICK` | 2 | 1 | JourneyMap NPE (`getGlobalProperties()` is null), or counted `Charset#forName` |
| `END_SERVER_TICK` | 2 | 1 | `PlayerList`: no shim class (game models) |
| `START_WORLD_TICK` | 2 | 0 | |
| `END_WORLD_TICK` | 1 | 1 | `GameRule` value: no shim class (game models) |

The same four failures as run 2, the same listeners.

- **Totals.** The engine's own count at the stop: 2,796 windows, 7,029 calls, 2,111 failed, 2,919 counted
  calls, 0 not dispatched, and 2,882 skipped while paused (vanilla skips `tickServer`). 702 collection
  points, one per unpaused tick.
- **Cost per window.** 493 µs round trip, 394 µs of it in the listeners, plus an 80 µs collection point
  per tick. Run 2: 655, 422 and 100 µs.
- **Levels.** Sunrise fired `START/END_WORLD_TICK` for one level per server tick though 3 levels loaded.
  The headless command fires 3. Why is the game's side to answer.
- **Lifecycle.** `SERVER_STARTING`: 10 ran, 7 failed. `SERVER_STARTED`: 8 ran, 5 failed. `SERVER_STOPPING`:
  6 ran, 3 failed. `SERVER_STOPPED`: 8 ran, 2 failed. The same as run 2. Headless round 1 had 0 of 49
  succeed, all on the two gaps closed here.
- **No round-1 gap keys.** The run counted no "to hand it" or "not pinned" keys.

**MSPT** (`/tick query`, 100 samples, after `wait 400`): 9.2 ms average; P50 9.2, P95 11.1, P99 14.0 ms.
For comparison, on the same seed (each a different world, each one sample, on a machine shared with
other lanes):

| Run | Average | P50 | P95 | P99 |
|---|---|---|---|---|
| Run 1: pack refused at the start ("not a Fabric jar"), no Java ran | 8.1 | 7.2 | 11.7 | 25.5 |
| Run 2: the pack on HotSpot, and the client pass running it too | 11.0 | 9.0 | 20.6 | 26.8 |
| Run 3: the pack on HotSpot, review fixes in | 9.2 | 9.2 | 11.1 | 14.0 |

The engine's own timing is firmer than these samples. Its windows take about 2 ms per unpaused tick
(4 × 0.49 ms, plus a 0.08 ms collection point), which is more than the 1.1 ms between run 1's and run 3's
averages, so the samples' noise is at least that large. Run 2's heavier tail isn't explained by these
numbers.

**Shutdown.** Clean: `SERVER_STOPPED` ran on HotSpot, then "client stopping flushed 188 row(s)" and
"HotSpot stopped". The game exited 0, with the scope's memory peak at 2.91 GB (run 2: 3.05 GB).

**Services.** One line, the blocked fetch: `[Services keys/ERROR]: Sunrise: Failed to request Minecraft
Services public key`. `unshare -rn` leaves no network, so nothing reached Mojang.

### Tests that fail on revert (round 2)

Checked by mutation in agentbox, on the final tree. Each mutation reverts one change, and each named
test then fails on an assertion. The unmutated tree passes them all.

**Round 1's review findings:**

| Finding | Mutation | Fails |
|---|---|---|
| B1 | `collection_point` doesn't count a failure | `a_failed_collection_point_is_counted_in_the_host` (no count) |
| B2 | The lost host's counts aren't rewound into the empty host | `a_lost_host_keeps_its_counts_and_counts_what_the_pack_did_not_get` (mock window count 0, not 1) |
| B2 | The lost window's listeners aren't counted | the same test (`…lost with the pack's host` 0, not 1) |
| B2 | A firing after the loss isn't counted | the same test (`…the pack's host was lost` 0, not 1) |
| B2 | A firing after shutdown neither refuses nor counts | `a_firing_after_shutdown_refuses_the_pack_and_is_counted` (row stays `ran-clean`) |
| M1 | The client pass doesn't ask `client_may_interpret` | `the_client_pass_runs_no_java_of_a_pack_on_hotspot` (the jar is interpreted: `MissingMethod` reasons) |
| M1 | `reserve` ignores what the client pass ran | `hotspot_does_not_take_a_pack_the_client_pass_ran` |
| M2 | `Leave` skips `leave` while unwinding | `a_listener_that_panics_still_leaves_the_host` ("its firing stayed in the host") |
| M3 | Entrypoints start whatever `ready.send` answered | `nothing_starts_once_the_game_thread_stopped_waiting` (`Some(())`, not `None`) |
| m2 | `hooks_of` ignores the selection | `only_selected_jars_count_their_game_hooks` (3 hooks, not 1) |
| m5 | `parameter_types` stops at the first non-reference parameter | `parameter_types_take_only_reference_parameters` (`Some(["La/B;"])`, not `None`) |

m1, m4 and the `Session::close` half of m5 have no revert test. m3 is asserted in the lost-host test (a
tick vanilla skips after the loss reads as skipped, not as not dispatched), but its mutation wasn't run.

**Round 2's own changes:**

| Mutation | Fails |
|---|---|
| `Keeps::new` drops the phase arm | `routes_that_keep_a_callback_name_its_argument`; `a_two_jar_pack_runs_its_tick_listeners_on_hotspot` (the phased listener) |
| `encode_value` ignores the exact server class | `a_two_jar_pack_runs_its_tick_listeners_on_hotspot` |
| The server isn't session-pinned | `the_server_is_the_class_said_first_and_pinned`; `a_two_jar_pack_…` ("one object true") |
| `refused_in_chain` is always false | `a_class_initializer_refused_earlier_traces_to_the_refusal`; `start_failures_trace_to_a_refusal_or_a_counted_shim_gap` (`untraced`, not `refused_earlier`) |
| A shim gap isn't counted | `start_failures_trace_…` (`start_shim_gaps` empty) |
| `shim_gap` finds nothing | `a_linkage_error_in_the_shims_is_a_shim_gap`; `start_failures_trace_…` (`untraced`, not `shim_gap`) |
| `supported_pack` refuses NeoForge entrypoints again | `a_pack_of_fabric_jars_with_a_server_side_entrypoint_is_taken` ("a dual-loader jar is refused") |

## In-game round 3

Branch `hotspot-ingame-r3`, from round 2's `f629192a5`. It does five things:

- counts the level-tick listeners of the levels Sunrise leaves idle;
- classifies the tick listeners' failures;
- adds the revert tests round 2 left out;
- measures where a dispatch window's time goes;
- dispatches the first listeners whose answer decides.

Every number from the game below carries the round-2 caveat: it was measured with the prepared
resources `sunrise-prepared-bd3f-snd`, which a different Sunrise commit than the SDK pin `814d486` built.
This round's own numbers are headless (agentbox), not from the game.

### Levels Sunrise leaves idle

Round 2 saw `START/END_WORLD_TICK` fire for one level per server tick, though three were loaded. That's
Sunrise, not Decaf's wiring:

- **Sunrise.** At `814d486`, `tick_server_body` ticks only the levels `select_tick_levels` picks: one with
  a player, forced chunks, a portal arrival, a viewed ticking area and the like. With none, it ticks the
  Overworld. Every other level runs as `ServerTickPhase::IdleLevel` (its environment and the dragon
  fight only), and Sunrise calls no level tick hook for it.
- **Vanilla and Fabric.** Vanilla's `tickChildren` ticks every level, and Fabric fires `START_WORLD_TICK`
  and `END_WORLD_TICK` around each.
- **Decaf.** `lib.rs`'s `level_tick_pre`/`post` hooks fire the events faithfully for the levels they're
  called for.

Sunrise PRs are paused, so this is counted, not fixed:

- At each server tick's end, when vanilla runs the tick's body, `lib.rs` hands the engine the server's
  levels (`State::levels`, the list `getAllLevels()` answers).
- The engine records which `(event, level)` pairs fired this tick (`Owner::ticked_levels`).
- For every level whose `START_WORLD_TICK` or `END_WORLD_TICK` didn't fire, it counts one call per pack
  listener of that event, under `bridge: hotspot: listener for level_tick_start not dispatched: Sunrise
  left the level minecraft:the_nether idle`.
- The dispatch summary adds `idle_levels`, the listener calls not run for idle levels.
- A tick vanilla skips (`server_ticks` not `Some(true)`) counts nothing.

greedy-188 has 2 `START_WORLD_TICK` and 2 `END_WORLD_TICK` listeners. With the Overworld ticking and two
levels idle, that's 8 counted calls a tick. The cost harness below counted 3,200 over 400 ticks.

### The tick listeners' failures, classified

Failures now name the listener's class: `call_listener` prefixes a Java exception with the callback
object's class. A lambda's class is cut at `$$Lambda`, because the address after it changes from run to
run. In the headless greedy-188 runs, the failures that repeat every tick are:

| Event | Listener | Failure | Lane |
|---|---|---|---|
| `START_SERVER_TICK` | `journeymap.common.event.FabricServerEvents` | Tick 1: a counted `Charset#forName`, which the sandbox counts on purpose (`Policy.java`: `forName`, `isSupported` and `availableCharsets` read the installed providers). Every later tick: an NPE, because `PropertiesManager.getGlobalProperties()` is null after that first load failed | Sandbox policy (routed) |
| `END_SERVER_TICK` | `fuzs.forgeconfigapiport.fabric.impl.ForgeConfigAPIPortFabric` lambda | `game/player-list` (`PlayerList`): no shim class | Game models (routed) |
| `END_WORLD_TICK` | (3 a tick headless) | Headless: `ServerLevel#getGameRules` unknown, the command's synthetic facade. In game: a `GameRule` value with no shim class | Game models (routed) |

None of them is in this lane. The lifecycle failures name their mods the same way. Among them:

- Collective: `level-resource/.`, no shim class;
- yanny's ALI: two NPEs;
- Forge Config API Port: `ConfigTracker`'s initializer;
- fzzy_config: a counted `Thread#ofVirtual`.

### Where a window's time goes (measured only)

The engine now times every leg of a window (`Legs` and `DispatchStats`), and the dispatch summary
prints each per window:

| Leg | What it is |
|---|---|
| `queued` | The job's wait in the owner thread's queue: the hop from the game thread and the owner's wake-up |
| `before` | The owner's work between taking the job and the first listener |
| `listeners` | The listeners |
| `collecting` | The collection point (once per tick by default) |
| `handing_back` | `Session::hand_over` before the reply: the drain of the bridge's counts, and the host swap |
| `returning` | The reply's hop back, and the game thread's wake-up |
| `game_thread` | The rest of the round trip: the game thread's own work in the window |

The game couldn't be rebuilt for this: the host had 1.8 GB free. So `a_real_packs_dispatch_windows_by_leg`
(`engine_hotspot.rs`, ignored) measures headlessly:

- It starts greedy-188 through `HotSpot::start_pack`, as the content phase does.
- It fires 400 ticks through the engine's own window path, as `lib.rs` fires them on a Sunrise server with
  one level ticking.
- It ran in agentbox on a release build, 4 runs.
- Its firings have an empty facade, so the listener time isn't the game's. The legs around the listeners
  are the same code.

| Per window (1,602 windows) | Run 1 | Run 2 | Run 3 | Run 4 |
|---|---|---|---|---|
| Round trip | 424 µs | 343 µs | 285 µs | 307 µs |
| Listeners | 326 | 273 | 240 | 246 |
| Outside the listeners | 98 | 70 | 45 | 60 |
| of which `returning` | 48.7 | 32.0 | 19.3 | 26.9 |
| of which `queued` | 16.9 | 12.6 | 9.3 | 11.5 |
| of which the collection point (per window) | 15.0 | 12.5 | 9.6 | 11.1 |
| of which `game_thread` | 14.0 | 9.8 | 4.1 | 7.2 |
| of which `handing_back` | 2.6 | 2.3 | 2.3 | 2.7 |
| of which `before` | 1.2 | 1.0 | 0.8 | 0.9 |
| Collection point, per collection | 60 | 50 | 38 | 44 |

**The window's overhead is mostly the two thread hops.** `returning` plus `queued` is 29–66 µs, about
two thirds of the time outside the listeners:

- each window wakes the owner thread and then the game thread;
- the drain and the host swap cost 1.5–1.7 µs;
- the owner's work before the listeners costs about 1 µs.

**The collection point.** Runs 3 and 4 split it with timers patched into the frozen interpreter's
vendored copy, in the box only and never committed (`HostSession::collection_point`, µs per
collection):

| Part | Run 3 | Run 4 |
|---|---|---|
| `persistent_runtime`: building the next runtime | 17.5 | 19.9 |
| `persist_io_state` | 16.0 | 18.8 |
| Dropping the stored runtime | 2.4 | 2.5 |
| `persist_class_state`, `persist_resident_heap`, `adopt_resident_heap`, the stream tables | 2.3 | 2.6 |

Rebuilding the runtime and storing its I/O state are nine tenths of it. In game the collection point
took 80 µs; the game's host holds more. This is for the perf lane; nothing here changes either.

### Listeners whose answer decides

The census of the listeners greedy-188 registers that the engine withheld (headless `ticks`):

- `register_commands` 16, `player_join` 8, `player_leave` 6;
- `player_copy` 4, `level_unload` 4, `level_load` 3;
- the six whose answer decides:
  - `use_block` 3 and `block_break_before` 2;
  - `attack_block`, `attack_entity`, `use_entity` and `use_item`, 1 each.

`JOIN` and `DISCONNECT` return nothing. Commands are a separate brigadier job. This round takes the
deciding six (`embed::DECIDING_EVENTS`):

- **Dispatched.** `embed::dispatched` takes a Fabric listener of those events when its interface method
  answers a `boolean` or an `InteractionResult`.
- **Read exactly.** `call_listener` calls with the real descriptor:
  - A `boolean` is the JNI value.
  - An `InteractionResult` is named only by identity (`interaction_name`): the object the bridge handed
    out for `SUCCESS`, `SUCCESS_SERVER`, `CONSUME`, `FAIL` or `PASS`, or a `Fail` made anew (a record
    without components). The bridge's own handle says which (`HostRef::interaction_constant`). The
    shims' static fields can't: ShimGen leaves them null, and a mod's read goes to `$decaf$get$PASS`.
  - Anything else isn't read. That includes a `Success` made anew (a swing source and an item the firing
    can't hold), a `Pass` made anew, and `null`.
  - Fabric's invoker compares with `PASS` by identity, so an unread answer stops it. The engine stops
    too (`Decided::Unread`), cancels, names no result, and counts `listener for <field> answered an
    InteractionResult Decaf can't read`. The interpreter reads an unknown result as `PASS`; HotSpot
    doesn't.
- **Decided as Fabric does.** `Decided::apply` is the interpreter's `GameListener::decide`, after
  `leave`:
  - `false`, and any result but `PASS`, cancel the firing and stop it;
  - the result is the firing's `interaction`.
- **Stopped across jars.** `embed::run_listeners` runs nothing after a stop in its batch, and `lib.rs`'s
  `run_listeners_with_sounds` ends the firing when a HotSpot batch stopped, as it does for an
  interpreter listener.
- **Collected at the tick's end.** A player's use or attack fires inside the tick, so its collection
  point is the tick's (`Collect::after`).

**What a click hands its listeners.**

- **The player** crosses as the exact `ServerPlayer` when the façade names them. An unnamed one doesn't:
  each listener then fails, counted under `listener for UseBlockCallback.EVENT: no
  Lnet/minecraft/world/entity/player/Player; to hand it`, and the firing decides nothing.
- **The hit** is one `BlockHitResult` for every listener of the click, and its `getBlockPos()` is one
  `BlockPos` (`HostRef::event_block_hit`). The next click makes another of each. Their identity is where
  they were made, never their key, so a second click on the same face crosses while a mod still holds
  the first. Before this, the second listener of every click was refused with `unresolved host
  identity`. An equal position from any other producer is still a separate, unproven object.
- **An attack's and a break's position.** Each firing hands all its listeners one `BlockPos`.
  - A break that ends a dig begun in an earlier tick gets its STOP packet's own position
    (`HostRef::dig_stop_pos`), which is never an attack's, so it crosses while a mod still holds the
    attack's. `mod/src/dig_starts.rs` decides it from `left_click_block` and the server tick.
  - An instant or creative break passes the attack's own object in the game. Sunrise's `break_block`
    names no packet, so a break in its attack's tick stays unproven: it is refused with `unresolved host
    identity` while an equal position lives. So is any other equal position beside a finished dig's.
- **`getLocation()`** is refused and counted: the firing has no click point.
- **The clicked block's state.** `level.getBlockState(pos)` answers for the click's level and position.
  - `right_click_block` reads it from Sunrise's loaded level as the click fires (`clicked_state`,
    `LevelRef::block_state`), before any listener and before the block's own use. The server thread waits
    for the listeners and Decaf applies no block write of theirs, so it is the live state throughout.
  - A pack's own block answers the exact state object of its Java definition, so `getBlock()` is the
    object it registered and `instanceof` its interface is Java's. The live properties must be exactly
    the definition's, with values it has. A registered block without a known definition is named by its
    id, and `getBlock()` is still the registered object.
  - A vanilla block is named by its id and properties, and crosses as a plain `Block`. `block instanceof
    SomeInterface` is refused when a filtered game mixin adds that interface to the block's class
    (`GameMixins.unwovenBlock`): SnowRealMagic's `SnowVariant` on vanilla snow, whose real answer is
    `true`. `vanilla_blocks::block_class` knows the class of the 878 blocks `Blocks` has a constant
    for, so a click on leaf litter answers `false`. A block is refused if the mixin's target could be
    its class when that isn't known: the 408 others (wool, beds, copper families), one whose
    registration a selected mixin on `Blocks` may change (`StdHost::game_block_class_exact`), and one
    with a parent whose bytes can't be read. Every
    other question about its class is still counted and answers `false`.
  - Refused: any other position or level, a chunk that isn't loaded, a block no jar registered, and a
    state whose text or properties don't match.
  - Refused for the rest of a listener's run once it made a call that could have changed the block and had
    no answer (`StdHost::note_unanswered_world_call`), or once any call of its was refused
    (`note_refused_call`): it expects a world the live one is not. The next listener reads again.

**The answer's constants.** `InteractionResult`'s six static fields cross as the four exact record shims
(`Carriers.isInteractionResultShim` pins their bytes and their interface's), one object per field, held
for the session. Without them any read of `PASS` was refused. A result the host makes anew
(`SUCCESS.heldItemTransformedTo(stack)`) still has no shim and is refused.

`use_block_listeners_decide_a_click_by_an_online_player` and
`a_click_is_one_hit_for_every_listener_and_the_next_click_another` run this on a JVM.
`use_block_listeners_are_dispatched_and_fail_counted_on_the_player` pins the unnamed player.
`use_block_listeners_read_the_clicked_blocks_live_state` pins the state.

**Not reached yet.** The other positions a firing hands out (`AttackBlockCallback`,
`PlayerBlockBreakEvents`) are still made per listener, so a second listener that is handed one while the
first lives is refused. So are the positions of a block's own `useItemOn`/`useWithoutItem` hit.

`decaf-hotspot ticks --use-block` fires a player's `UseBlockCallback` inside every tick, before
`END_SERVER_TICK`. The player is `--player`'s when that is given, and the clicked block's state is
`--clicked`'s (`minecraft:oak_log[axis=y]`). The report's `use_block` keys each
firing's answer with how many listeners ran.

### Tests that fail on revert (round 3)

Checked by mutation in agentbox. Each mutation reverts one change, and each named test then fails on an
assertion. The unmutated tree passes them all.

**Round 2's review findings, the ones round 2 left out:**

| Finding | Mutation | Fails |
|---|---|---|
| m1 | `ticks` orders the listeners without the pack's phase orderings | `listeners_run_in_phase_order_and_a_failure_names_its_class` (`ab`, not `ba`) |
| m3 | A skipped tick on a lost JVM is checked after the loss | `a_lost_host_keeps_its_counts_…` (an `Err`, not a skip) |
| m4 | `interpreter_commands` translates a HotSpot pack's commands | `a_hotspot_packs_commands_are_never_translated_for_the_interpreter` (`(1, 1, 0)`, not `(0, 0, 0)`) |
| m6 (drain) | The drain's refusal watermark isn't advanced | `a_drain_moves_only_what_was_refused_since_the_last` (4, not 1) |
| m6 (`read_jar`) | Every refused read is counted | `a_refused_jar_read_is_counted_once` (2, not 1) |
| m6 (`read_jar`) | A refused read unwinds | the same test ("unwound past read_jar") |

The `Session::close` half of m5 has no revert test:

- a `Session` needs a full pack start (`fabric::Plan`);
- without the exception clear, the next JNI call with an exception pending is undefined behaviour, not a
  failure a test can assert.

**Round 3's own changes:**

| Mutation | Fails |
|---|---|
| A failure doesn't name its callback's class | `listeners_run_in_phase_order_…` (the failure key) |
| A lambda keeps its address | `a_lambda_callback_is_named_by_its_owner` |
| An idle level's listeners aren't counted | `a_level_sunrise_left_idle_counts_its_tick_listeners` (0, not 2) |
| The levels that ticked aren't forgotten at the tick's end | the same test (0, not 2, on the second tick) |
| No level is recorded as ticked | the same test (2, not 0, for the Overworld) |
| `lib.rs` runs on after a HotSpot listener stopped the firing | `a_deciding_hotspot_listener_stops_the_whole_firing` (the later jar ran) |
| A deciding firing collects right after it | `the_collection_point_runs_once_per_tick_unless_asked_per_firing` |
| A stop doesn't cancel | `an_answer_decides_the_firing_as_fabric_does` |
| The deciding events aren't dispatched | `only_the_events_run_on_hotspot_are_dispatched`; `use_block_listeners_…` |
| A listener whose argument can't cross isn't counted | `use_block_listeners_…` |

## In-game round 4

Branch `hotspot-ingame-r4`, from round 3's `ca71fd9e0`. This round builds command registration on the
JVM:

- the mods register into a real Brigadier dispatcher in the JVM;
- the engine reads that dispatcher back over JNI;
- the tree goes to Sunrise as the usages Sunrise can hold.

Running a command is counted until the `CommandSourceStack` carrier exists. JOIN/DISCONNECT is the
round's second half.

### Registration in the JVM

`embed::dispatched` takes a Fabric `CommandRegistrationCallback` listener (`register_commands`, a
`void` answer). What it's handed:

- **The dispatcher** is the session's own `com.mojang.brigadier.CommandDispatcher`
  (`embed::commands::dispatcher`), made once.
  - Every listener of every jar registers into that one object, so two mods that register the same
    literal are merged by Brigadier itself, as in vanilla.
  - The fixture pins this: `cma` and `cmb` both register `shared`, and the walk reads one node holding
    both children and `cmb`'s command.
- **The `CommandBuildContext`** is the first one the bridge crossed, reused for every later listener
  (`commands::build_context`). The host makes a new, non-canonical handle for each listener, and the
  bridge refuses a second crossing of the same model with "unresolved host identity".
- **The `CommandSelection`** crosses as any enum does (`DEDICATED`).

The vanilla builder factories:

- **`Commands.literal` and `Commands.argument`.**
  - Both shim pins, `70d9b323f` and gamemodels-r21's `fdcd7c055`, give the same facts for
    `net.minecraft.commands`, Brigadier and permissions. Both route these two to the host (route ids
    63968 and 63969).
  - The bridge answers them in the JVM (`bridge::routes::BrigadierBuilder`): it calls Brigadier's
    `LiteralArgumentBuilder.literal` or `RequiredArgumentBuilder.argument` with the mod's operands, so
    the mod holds a real builder.
  - Through a lane entry point the same route is refused, not answered.
- **The `*Argument` factories** (`EntityArgument.player()` and the like) still route to the host. They
  come back as shim objects linked to the host's value, and the walk names them from it.

When it fires:

- `decaf-hotspot ticks` fires `register_commands` before `server_starting`, and walks the tree after
  both.
- `server.getCommands().getDispatcher()` answers the same session dispatcher, under the same gates.
  CreativeCore registers `/cmdconfig` that way from `SERVER_STARTING`.
  - Once the tree was read the ask is refused and counted: a command registered then would reach no
    player. That includes every later single player world of the process, since `lib.rs` registers a
    pack's commands once.
  - A mod may retain the server's dispatcher. Before the engine snapshots the tree,
    `embed::commands::walk` calls `GameCommands.close`. Later `register` calls on this
    dispatcher refuse and count. A new world has its own dispatcher. Mod-owned
    dispatchers and dispatchers from ended worlds keep their ordinary behavior.
  - A command that is registered still can't run: `run_command` counts it and fails it, as for every
    HotSpot command, until there is a `CommandSourceStack` carrier.
    - `embed::commands::JvmCommands::run` is the engine's half: one command, once, with a real
      Brigadier `CommandContext`, for paths of literals and Brigadier string arguments.
    - It needs the original line. The SDK's `CommandInvocation` holds none, so a caller must have it
      from elsewhere or refuse. It must never be rebuilt from the parsed values.
- In game the order is the same: callbacks, `SERVER_STARTING`, one walk.
  - The order decides the tree. For a path registered twice, Brigadier's `addChild` keeps the first
    requirement and argument type and takes the last command.
  - Sunrise tells `server_about_to_start` before it asks `register_commands`. So `lib.rs` runs the
    registration listeners at the end of `server_about_to_start`, just before `SERVER_STARTING`'s
    (`State::fire_registrations`), for interpreter jars too: their façade merges the same way.
  - `register_commands` then reads the tree, in a window of its own (`engine_hotspot::commands`).
    If Sunrise asks before any server started, the callbacks run there, and a later
    `getDispatcher()` is refused.
  - A server that stops before Sunrise asks takes its tree with it. The next one runs the callbacks
    again on a new dispatcher.
  - As a guard, a callback that is handed the dispatcher after a mod already asked the server for it
    marks the tree. The walk refuses it whole, counted as `command tree: not read`, and no usage of
    it is published.

The dispatcher's one difference from vanilla is the next section's subject.

### The dispatcher starts without vanilla's commands

In 26.3, `Commands`' constructor registers every vanilla command, and only then does Fabric fire
`CommandRegistrationCallback`. So the dispatcher a mod gets already holds vanilla's tree. Decaf's game
classes are shims and that constructor never runs, so the JVM dispatcher starts empty. Every answer a
vanilla node would change is then a silent wrong answer, in a listener that can still run clean:

- `getRoot().getChild("teleport")` is null where vanilla's is a node. "Register my own if it's
  absent" is a common pattern.
- `getChildren`, `findNode` and `getPath` see no vanilla nodes, and `parse`, `getAllUsage`,
  `getSmartUsage` and `getCompletionSuggestions` run over half the tree.
- `register(literal("tp"))` makes a fresh node where vanilla merges into its own `tp`.

Round 4 (a2) counts all of them. A counted answer or a refusal is fine; a silent wrong answer is not.

**Reads of the tree, counted per receiver** (`decaf.rt.sandbox.GameCommands`):

- `embed::commands::dispatcher` names the session's dispatcher and its root to the sandbox
  (`GameCommands.game`), and `Session::close` forgets them.
- A mod's call of one of these is planned `MODEL` (`LibraryPolicy`, Brigadier's `TAINT` row). The
  owner is the declaring class, as `Rewrite` resolves it:
  - on `CommandDispatcher`: `getRoot` (r5 re-review B2, below), `parse`, `execute`,
    `getAllUsage`, `getSmartUsage`, `getCompletionSuggestions`, `getPath`, `findNode`,
    `findAmbiguities`;
  - on `CommandNode`: `getChild`, `getChildren`, `getRelevantNodes`, `findAmbiguities`, `equals`,
    `hashCode` (`equals` and `hashCode` compare and hash the children);
  - on `RootCommandNode`: `equals`;
  - on `CommandContext`: `getRootNode`, when its answer is the game's root.
- At each call the receiver decides:
  - **The game's dispatcher or root.** Counted, with the counted call's neutral answer
    (`Boundary.counted`).
    - A `CommandNode` keeps state, so it can have no placeholder (`Placeholders`). `getRoot` and
      `getChild` therefore refuse at return: a listener that branches on `getChild(..) == null`
      stops there, counted, and takes neither branch. Since the r5 re-review it stops one call
      earlier, at `getRoot`.
    - A collection answer is a placeholder or an empty collection, by the host's shape.
  - **Anything else** (a dispatcher the mod made itself, a mod's own node): the call as written. No
    vanilla node is reachable from them.
- **Not gated**, because no vanilla node changes the answer:
  - `register` until the snapshot starts, and `addChild` (the walk counts vanilla names).
  - `setConsumer`;
  - the root's own constants: `getName`, `getUsageText`, `getCommand`, `getRedirect`,
    `getRequirement`, `isFork`, `canUse`, `getExamples`, `listSuggestions`, `compareTo`,
    `toString`.
- **The root never reaches a mod** (r5 re-review B2). Until then `getRoot` passed, and the
  per-receiver gates had a hole: a call that reached the root through `Object` (a JDK collection
  hashing it) or through a dispatcher the mod made around it ran as written. See "The r5
  re-review's fixes" below for the bypasses and why every other way to the root is closed.
- **The file epoch.**
  - Four of the reads reach no mod code and no file, in the game either: `getRoot` (a field), and
    the lookups in the game's in-memory tree by a `String` or Brigadier's own `StringReader`:
    `getChild`, `getChildren` and `getRelevantNodes`. They count through `Boundary.countFileInert`
    (`sandbox.rs`, `count_file_inert`) and leave the file model's epoch alone. `getRelevantNodes`
    with a mod's `StringReader` subclass is not file-inert: its overrides can touch files (r5
    re-review m2).
  - Every other gated read can run a mod's code in the game: an argument type's `parse`, a
    suggestion provider, a requirement, a command, a `Command`'s `equals`. So it sets the epoch, as
    any counted call does.
  - The interpreter models Brigadier itself and never counts these, so the shared `io_epoch`
    allow-list is unchanged.

**A vanilla command's name, left out.**

- `embed::commands::walk` counts a root literal whose name is a vanilla 26.3 root command of the
  server's side: `a root command with a vanilla command's name (/tp), which vanilla merges into its
  own`. A dedicated server's names are `CommandSelection.DEDICATED`'s, a single player world's
  `INTEGRATED`'s (r5 re-review B4).
- It leaves the literal's subtree out of the tree. In game, the engine counts the gap
  (`hotspot: command tree: ..`), and the usage never reaches Sunrise, where it would also meet
  Sunrise's own command of that name.
- **The names are generated, not typed** (`embed/vanilla_commands.rs`: 92 dedicated, 79
  integrated):
  - `tools/generate_vanilla_commands.py` runs `tools/VanillaCommandsExporter.java` against the
    player's own 26.3 server jar and its libraries;
  - the exporter is `new Commands(selection, ..)`, once per selection, reading the root's children
    in the dispatcher's order. The integrated list adds `publish` and `unpublish` and has none of
    the dedicated server's 15 own (`op`, `ban`, `stop`, `whitelist` and the rest).
- **Pinned to a digest.** The file records:
  - `GAME_JAR_SHA256`. `vanilla_commands::tests` checks that it is the `server-game.jar` of
    `facts/26.3-fabric-sources.json`, the jar the shims were built from;
  - `DEDICATED_SHA256` and `INTEGRATED_SHA256`. The same tests recompute them over the lists, so
    a hand edit fails;
  - and `--check` regenerates and compares bytes.

**greedy-188 is unchanged** (headless `ticks --n 2`, with the gate):

- `register_commands` is still 25 dispatched, 20 ran and 5 failed, and the tree is the same 191 nodes
  and 154 commands under the same 8 roots;
- no Brigadier read is counted, and no root has a vanilla name;
- none of the pack's 16 command mods reads the game's tree through a gated call or registers a vanilla
  command's name.

The fixture `the_empty_dispatcher_counts_what_vanilla_would_answer` (`embed_ticks`) pins the
behaviour:

- `getRoot().getChild("teleport")` on the game's dispatcher is counted at `getRoot`, and so is its
  refusal at return. The listener fails there and registers no `teleport` of its own.
- The same reads on a dispatcher the mod made itself answer `true 1`, as written.
- `tp` is counted and left out; the mod's `decafc` is kept.

To regenerate or check the names:

```sh
# the game's 26.3 server jar (the bundler's versioned jar) and the bundler's libraries
unshare -rn python3 tools/generate_vanilla_commands.py \
  --server-jar server-game.jar --libraries-dir libraries/server --check
```

### The walk

`embed::commands::walk` reads the dispatcher breadth first from `getRoot()`:

- **Identity.** A redirect target or a shared child is one node: nodes are bucketed by
  `System.identityHashCode` and compared with `IsSameObject`.
- **Node kinds, by exact class.** The root, a literal (`getLiteral`) and an argument (`getName`,
  `getType`), each read only when its class is exactly Brigadier's (r5, review B3/M4).
  `LiteralCommandNode` and `ArgumentCommandNode` aren't final, and a subclass can override `canUse`.
  A child of any other class is counted as `a command node of a class Decaf can't read (<class>), left
  out` and left out with its subtree. That covers a subclass, a `CommandNode` of the mod's own, or
  another root. A node of such a class met only as a redirect's target is counted the same way. It's
  held as a node no usage reaches: no children, no command, and a requirement Decaf can't evaluate.
- **Structure, as Brigadier holds it.** Children in insertion order, the command, the redirect, and
  `isFork`. The modifier is read for every node but the root, whose modifier is Brigadier's own.
- **Argument types.**
  - Brigadier's own types are read directly: `bool`, and `integer`, `long`, `float` and `double` with
    their bounds. `string` is read as word, quoted or greedy.
  - A vanilla type is the host value its shim object links to (`bridge::linked_value`), named by the
    interpreter's `ArgumentKind`.
  - Anything else is `Unmodelled` and a counted gap.
- **`requires`.**
  - Brigadier's default `s -> true` is no requirement. It's recognised by its class object, which is
    read from Brigadier itself (`ArgumentBuilder`'s default, `RootCommandNode`'s), not by a
    `com.mojang.brigadier.` name prefix (r5, review m5).
  - `requires(null)` is counted as `a node that requires(null), which no source can use` and held as a
    predicate (r5, review B3). Brigadier takes the null, and `canUse` then throws for every source.
  - For the Fabric `fdcd7c055` shims, the registration bridge recognises
    `Commands.hasPermission(PermissionCheck)` with a check obtained from this host's
    `Commands.LEVEL_GAMEMASTERS`, `LEVEL_ADMINS` or `LEVEL_OWNERS` field. These map to levels
    2, 3 and 4. The typed `PermissionProviderCheck` retains the original check. The walk
    verifies its identity again before recording a level. A matching name or number alone
    gives no level. Each call answers another object, as the game's `new
    PermissionProviderCheck<>(check)` does, so several live results for one check cross. The
    bridge refuses a handle rebuilt from text. It also refuses attempts to evaluate the record
    on a command source or to compare it with `equals`.
  - Any other predicate is never assumed true. It's counted as `a requires predicate Decaf can't
    evaluate (<owner>)` and held as a predicate.
- **Suggestions.** A custom `SuggestionProvider` is counted as `a custom SuggestionProvider (<owner>)`.

A lambda's class is cut at `$$Lambda`, as round 3's failures are.

### Handed to Sunrise

Sunrise's command API holds usages (`decafa <n:integer(0,9)>`), each with an op level. It doesn't hold a
tree, so there are no redirects, forks, predicates or suggestion providers. `engine_hotspot::usages`
walks the tree into them:

- **Usages.**
  - Every node with a command is one usage.
  - Literals and arguments are interleaved in tree order. Two jars' merged literal is one set of usages.
- **Op levels.**
  - A permission level raises the op level for the node and everything under it (`Command::op`), as
    vanilla's `requires` hides it from lower levels.
- **Left out with its subtree, each counted once as `hotspot: command usage left out: <why>`:**
  - a permission level no source has (`NOBODY`, 5). In the game nobody may run it, and an op-4 usage
    would let an owner (r5, review B4);
  - a usage Sunrise's parser would refuse (r5, review B4; see below);
  - a path deeper than 64 nodes. A cycle of children never ends (r5, review m5);
  - a node with a predicate Decaf can't evaluate, with its subtree. Vanilla sends a node only to sources
    that pass its predicate. Decaf can't evaluate one, so it sends the node to no one. That's stricter
    than vanilla, never looser;
  - a redirect, fork or modifier (`/da` → `/decafa`). Vanilla sends the redirect itself; a usage can't
    hold one;
  - an argument whose type has no usage kind (`float`, a bounded `double`, a resource argument, `vec2`,
    `Unmodelled`).
- **Usage kinds** (`usage_kind`) are the parsers vanilla sends:
  - `integer`/`long` carry their bounds, leaving out a bound at the type's extreme;
  - word → `word`, quoted → `string`, greedy → `text`, `bool` → `boolean`;
  - the entity arguments → `player`, `players`, `entity` or `entities`;
  - `block_pos`, `vec3`, `vec3_uncentered`, `column_pos`, `dimension`, `game_profile`, `id` and `item`;
  - none for vanilla's `ResourceArgument` and `ResourceOrTagArgument` (r5, review m6). They check the id
    against the registry as they parse (`minecraft:resource`, `minecraft:resource_or_tag`). Sunrise's
    `resource:` and `resource_or_tag:` are the unchecked key parsers (`minecraft:resource_key`,
    `minecraft:resource_or_tag_key`);
  - none for `vec2`. The interpreter's kind doesn't say whether it centres.
- **Sunrise's grammar** (`engine_hotspot::grammar`). Sunrise drops a usage it can't parse with only a
  warning in its log, so Decaf leaves each one out and counts it. The rules mirror `usage_nodes` in
  `crates/sunrise-gameplay-common/src/game/modding/native_server.rs` at the pin 814d486, and
  `command_word` in `native_server/argument_kinds.rs`:
  - nothing after a `text` argument;
  - a literal is `[a-z0-9_-]` only, with one leading `/` allowed on the first word. Brigadier's
    literals can hold anything, for example greedy-188's `pingwheel:server`;
  - a usage starts with a literal, so an argument directly under the root is refused;
  - an argument name with `:` or whitespace in it would read as another kind or word.

  A literal after a mandatory argument is *not* refused (`decafa <n:integer(0,9)> more`). The review
  read the SDK's docs (`sunrise-mod-vocab/src/command/types.rs`), which put words first. The parser at
  the pin refuses a literal only after an *optional* `[...]` argument, and Decaf never writes one.
- **Suggestions.** Sunrise's usages carry no provider, so an argument completes as its kind does. The
  walk counted that already.
- **Gaps.** Each of the walk's gaps is counted under `hotspot: command tree: <gap>`, once per
  occurrence.

### Running a command

The game passes parsed arguments and the source's permission level to
`engine_hotspot/command_dispatch.rs`. The only supported HotSpot routes are the two
Kiwi 26.3.2 eval callbacks described below. A visible usage can still be refused
when the bridge cannot supply the context its callback reads.

### Fabric registration with 195 inputs

The registration route depends on the order of the field and method rows in the generated
Fabric facts. When updating the release, check the text digest and its deterministic binary
index digest in [`facts.rs`](../../crates/decaf-hotspot/src/facts.rs) together. The reader
falls back to the source text if the mapped index fails the release check. The pinned test
`command_facts_preserve_field_order_with_and_without_cache` checks the three declarations
with the cache disabled, cold and warm. The `typed_registration` bridge test exercises the
factory and the `typed_registration_boxed_shape` test checks argument handling.

In the ARM64 headless replay, 25 of 28 registration callbacks returned, up from 22 with
constant identity alone. The tree gained 28 nodes and 14 bindings. Replaying both trees
through the signed Sunrise SDK at `814d486` preserved the three existing usages and added 11.
The SDK test host dispatched registration twice and dropped the executors both times.

| Added root | Required level | Bound paths | Added Sunrise usages |
|---|---:|---:|---:|
| `vibratecontroller` | 2 | 3 | 0 |
| `configure_update` | 3 | 3 | 3 |
| `uuidfixer` | 4 | 8 | 8 |

All three `vibratecontroller` paths pass through `low_freq_vibration`, a float bounded from
0 to 1. The exporter omits that branch because Sunrise has no matching usage kind.
The walk counts four custom suggestion providers under `uuidfixer`. Jade and Shogi
still encounter ambiguous repeated level-2 results. Collective still needs registry keys.

The 195-input tick run used the greedy order. It completed 110 of 224 startup entrypoints.
In each of three 200-tick runs, 3,799 of 3,800 callback invocations returned. The one failure
occurred on the first tick. Median p50 and p99 across the runs were 0.249 and 0.543 ms for
synthetic listener dispatch. These figures exclude the server game loop. The ordered CLI
control used the same 195 inputs in a different order and completed 109 entrypoints. With
all 198 inputs, Mixin selection stopped before entrypoints at Kiwi's filtered directory listing.

### Headless: greedy-188

`ticks --n 2` on greedy-188, with the `70d9b323f` shims:

- **Listeners.** `register_commands`: 25 dispatched, 20 ran, 5 failed.
- **The tree.** 191 nodes and 154 commands under 8 roots:

| Root | Nodes | Commands |
|---|---|---|
| `chunky` | 76 | 76 |
| `jm` | 41 | 12 |
| `midnightconfig` | 35 | 32 |
| `libjf` | 18 | 17 |
| `pingwheel:server` | 10 | 10 |
| `carryon` | 6 | 5 |
| `fallingtree` | 2 | 1 |
| `modernfix` | 2 | 1 |

- **Gaps.**
  - Requires predicates Decaf can't evaluate: 34 (chunky 24, carryon 3, journeymap 2, and libjf,
    midnightlib, modernfix and pingwheel 1 each).
  - Custom suggestion providers: 21 (chunky 20, pingwheel 1).
- **The five failed listeners.**
  - Three are `Commands.hasPermission(..)` answering a `PermissionProviderCheck`, a final record the
    shims have no class for (`no shim class`). They're controlify (level 2), fzzy_config (level 3) and
    mcwifipnp (level 4).
  - The report counts two more command calls whose listeners it doesn't name in its truncated keys:
    - a `CommandPermission` handle the bridge can't resolve the identity of (`unresolved host
      identity`, level 4);
    - a `CommandDispatcher` asked of the host as a route answer (`BrigadierDispatcher`). It is now
      answered with the session's dispatcher until the tree is read (see "Registration").
  - One `SuggestionProviders.register` call is counted too.

Most of greedy-188's commands use a lambda `requires`, so in game most of the tree is left out. That
holds until a `CommandSourceStack` carrier lets the engine evaluate a predicate exactly:

- the interpreter's `requirement_level` probes a predicate with sources of levels 0 to 4;
- HotSpot could do the same with real sources.

### The running command's source

`embed::command_source::CommandScope` gives the embedder a real `CommandSourceStack` for one command.
The game opens this scope on the owner thread after it verifies the dispatch request.

- **Lifetime.** `CommandScope::enter(&session, env, source, facade)` opens the command, `source()` is
  the Java object for Brigadier's own `CommandContext`, and `exit()` answers `CommandReply { messages,
  clean }`. All of it happens in one dispatch window; the borrow of `Session` stops a `hand_over` in
  between. A dropped scope closes the command and discards its messages. Commands don't nest.
- **Identity.** Each run has a new object of the exact shim class, and one object throughout. Nothing
  pins it. `Carriers.isServerObjectShim` checks the bytes of the class and its four interfaces.
- **What it answers.** `sendFailure(Component)`, and `sendSuccess(Supplier, false)` for the supplier
  `/kiwi eval` makes. Both take a literal without siblings. Failure text must be unstyled.
  Success text may carry a fully represented style. Every other member and every other call
  that is handed the source, is counted and refused. That includes `sendSystemMessage`, `getServer`,
  `permissions` and the `with*` methods.
- **Suppliers.** 26.3 runs a `sendSuccess` supplier only when its text goes somewhere, which the source
  here can't tell. So only a supplier whose run can't be noticed is run: `KiwiEval.supplied` checks
  Kiwi's by the class's SHA-256 and the lambda's target (`aload_0; areturn`). Others are counted.
- **Styled results.** The JVM runs the mod's own `withStyle(UnaryOperator)` callback.
  The bridge keeps the copy action, show-text hover and insertion on the live style.
  Delivery asks Sunrise to decode the whole component. Rejected or incomplete component
  conversions are counted and no text is sent. This does not prove the client handled
  the user's click.
- **After the command** the source is stale: a call on it is counted and refused, and it can't cross
  again. A server stop or start ends the run too, and `exit()` then answers an error.
- **A refused run sends nothing more.** `/kiwi eval` catches `Throwable` and sends the exception's text,
  so it would report Decaf's own `Refused` as its error. Once anything is counted or refused during the
  run, `sendFailure` is refused too and `clean` is false. The embedder must then fail the command, even
  if it returned normally. A `LinkageError` from a shim gap is not counted when it is thrown, so a mod
  that catches one can still report it.
- **Mixins.** `sendFailure` or `sendSuccess` is refused if a selected Mixin runs in it or may store the `silent` or
  `source` fields, or while the selection isn't known. Fabric's own `CommandSourceStackMixin`
  (`fabric-permission-api-v1`) passes: its selector `/^with/ desc=/CommandSourceStack;$/` is decided by
  the description alone (`game_mixin_gate::returns_elsewhere`). As for `PlayerList.isOp`, what a Mixin
  does in the constructor, or a config plugin does to the class, isn't judged.
- **Carpet.** Its `CommandSourceStack_scarpetMixin` opens `silent` and merges `setupPrivates`, which
  stores it. It passes by SHA-256 (`source_silent.rs`), and only while nothing else in the pack can store
  the field by name: the launch's pack scan finds the text `setupPrivates` in Carpet's own three files
  alone (they call it only on a source they are making), and no class that names both the source class and
  `silent`. No other Mixin on the class may open or store `silent` either, in a constructor included.
  Another Carpet build, or an add-on that calls the setter, stays counted.
- **Delivery.** The messages are `MessageKind::Failure`, and `MessageKind::Success` without the
  broadcast. The game's own `sendFailure` adds the red style and asks the source whether it accepts
  failures; its `sendSuccess` asks whether the source is silent and accepts successes.

### What it waits on (routed by the coordinator)

| Need | For | Lane |
|---|---|---|
| `CommandSourceStack` carrier | running a command; evaluating a `requires` predicate | game models |
| `PermissionProviderCheck` shim class; `CommandPermission` identity | the three `hasPermission` failures; the fourth | game models / bridge |
| `CommandBuildContext` | registries for the `*Argument` factories that read one | game models |
| `Component` crossing | `sendSuccess`, `sendFailure` | game models |
| `EntitySelector`, `Coordinates` | reading a parsed entity or position argument | game models |
| `ServerPlayNetworking`, `PacketSender` | — | none yet (counted) |

### Tests that fail on revert (round 4)

Checked by mutation in agentbox (`h10r2/rev4h.sh`, `rev4m.sh`). Each mutation reverts one change, and the
named test then fails on an assertion. The unmutated tree passes them all. The engine's three tests
passed unmutated in the gate box: a bad filter in `rev4m.sh` kept its own unmutated run from running.
Each mutated failure's diff is exactly the change it made.

The fixture test is `command_listeners_build_the_real_brigadier_tree` (embed_ticks):

| Mutation | Fails |
|---|---|
| `register_commands` listeners aren't dispatched | the fixture (dispatched `null`, not 3) |
| Each listener gets a dispatcher of its own | the fixture (`shared` 2 nodes, not 3: the merge is lost) |
| Each listener gets a build context of its own | the fixture (`cmb`'s listener fails on the context's identity) |
| The root's own modifier is read as the mod's | the fixture (the root's `modifier=false fork=false`) |
| A predicate Decaf can't evaluate is assumed true | the fixture (no `requirement=Some(Predicate(`) |
| A custom `SuggestionProvider` isn't counted | the fixture (the gaps lack the provider) |

The engine's tests:

| Mutation | Fails |
|---|---|
| A predicate Decaf can't evaluate is held as a usage | `a_brigadier_tree_becomes_the_usages_vanilla_would_send` (`decafa own` sent) |
| A permission level isn't raised | the same test (`op` at level 0, not 2) |
| A redirect is held as a usage | the same test (`da` not refused) |
| The walk's gaps aren't counted | `a_packs_command_gaps_and_runs_are_counted` (0, not 1) |
| A command run isn't counted | the same test (0, not 1) |

Round 4 (a2), the empty dispatcher (`h10r2/rev4b.sh`). The unmutated tests passed in the same box.

| Mutation | Fails |
|---|---|
| A mod's reads of the game tree aren't gated (`LibraryPolicy`) | `the_empty_dispatcher_counts_what_vanilla_would_answer` (register_commands `ok 2, failed 0`: the listener ran clean on the empty tree's answer) |
| Every receiver is counted, a mod's own dispatcher too (`GameCommands`) | the same test (`ok 0, failed 2`) |
| The engine doesn't name the game dispatcher to the sandbox | the same test (`ok 2, failed 0`) |
| A vanilla command's name isn't left out | the same test (no `/tp` gap) |
| A hand edit of the generated names | `the_names_are_pinned_to_their_digest` |
| A names list from another game jar | `the_names_come_from_the_shims_game_jar` |

There's no revert proof for `countFileInert`. Whether the epoch moved isn't in the `ticks` report, so
no assertion reads it. The argument is in the section above.

### Review fixes (r5)

The Neon review of r2 + r3 + r4 (a) (`hj-scratch/ingame-r4-review-2026-12-11.md`) blocked on five
findings. r5 fixes them, with the review's majors and minors. B5 (dual-loader mixin configs), M2 (a
new `IntegratedServer` per world) and M3 (`client_claim` under `DECAF_ENGINE=hotspot`) have their own
sections. The rest:

- **B1, the empty dispatcher.** Round 4 (a2) above. r5 widens the fixture:
  - `time` is extended with a subcommand and gets a command of its own: one root, counted once;
  - `getChildren`, `getAllUsage`, `findNode` and `parse` on the game's dispatcher are each counted.
- **B2, the server's class at a tick's end.** On a dedicated server, the collection point a tick's end
  runs alone (no `END_SERVER_TICK` listener) used to carry `EventFacade::default()`. That facade names
  an integrated server, so `embed::run_listeners` counted a change of server every tick.
  - It now carries the tick's facade. `lib.rs` builds it only when a jar runs on HotSpot, because it
    clones the players and levels.
  - A firing that runs no listener names no class at all (`embed::server_class`).
- **B3 and M4, node classes and `requires(null)`.** See "The walk". The walk reads only Brigadier's
  own literal and argument classes. A subclass that overrides `canUse` is counted and left out, and so
  is a `CommandNode` of the mod's own. `requires(null)` is counted and never read as no requirement.
- **B4, Sunrise's usages.** See "Handed to Sunrise". `NOBODY` is refused, not clamped to op 4. A usage
  Sunrise's parser would refuse is left out and counted.
- **M1, Java references off the owner thread.** The tree leaves the owner thread as `CommandsRead`,
  which has no `GlobalRef` in it. The `Command` objects are dropped on the owner thread
  (`JvmCommands::into_read`). The review found the game thread attaching once per command on
  greedy-188, 154 times. `shutdown` drops a tree no `commands` call took.
- **Minors.**
  - m1: a `Session` dropped unclosed drops its dispatcher and build context.
  - m2: a firing never sent (the owner thread gone) counts its listeners.
  - m3: a Decaf-side panic in one listener fails only that listener and is counted. The listeners
    before it keep their outcomes.
  - m4: one instant starts both the round trip and the `queued` leg.
  - m5: a path deeper than 64 nodes is counted. Brigadier's default requirements are matched by class
    identity.
  - m6: `with_local_frame`, and no usage kind for vanilla's resource arguments.

**greedy-188, before and after.** `ticks --n 2`, `70d9b323f` shims. The tree and its gaps are
unchanged:

- `register_commands` 25 dispatched, 20 ran, 5 failed;
- 191 nodes and 154 commands under the same 8 roots;
- requires predicates 34, custom suggestion providers 21;
- the same five bridge counts.

No greedy-188 node is a subclass or has `requires(null)`. What changes is the usages, which `ticks`
doesn't report: the `pingwheel:server` root (10 commands) now fails the grammar on its `:`.

Each r5 mutation below (`h10r2/rev5.sh`) fails on an assertion. The unmutated tests passed in the
same box.

| Mutation | Fails |
|---|---|
| R1 (B2): the lone collection point carries a default facade | `a_dedicated_ticks_lone_collection_point_names_the_dedicated_server` (`server_tick_end [] collect=true`, not `... dedicated`) |
| R2 (B2): a firing with no listener names the server class | `a_firing_with_no_listener_names_no_server_class` (`Err("the session's server is a ...DedicatedServer; a firing named a ...IntegratedServer")`) |
| R3 (B3/M4): a child of another class is read | `the_empty_dispatcher_counts_what_vanilla_would_answer` (the mod's own node `decafown` is a root) |
| R4 (B3): `requires(null)` is no requirement | the same test (`decafnull`'s requirement isn't a predicate) |
| R5 (B4): `NOBODY` is held as a level | `a_usage_sunrise_would_refuse_is_left_out_and_counted` (`("forbidden", 4)` registered) |
| R6 (B4): Sunrise's grammar isn't checked | the same test (`pingwheel:server`, `Upper`, `<x:word>`, the words after `text` and `<a:b:word>` registered) |
| R7 (m5): a deep path is cut off uncounted | the same test (no `a path deeper than 64 nodes`) |
| R8 (M1): shutdown keeps a tree nobody took | `shutdown_drops_a_tree_nobody_took` (`walked().is_none()`) |

M1's other half has no mutation. `CommandsRead` holds no reference by its type, so a revert doesn't
compile.

### Dual-loader jars: only Fabric's Mixin configs (r5, review B5)

A dual-loader jar can name Mixin configs in three places besides `fabric.mod.json`:

- for NeoForge, as `[[mixins]]` in `META-INF/neoforge.mods.toml`;
- for Forge, in `META-INF/mods.toml`;
- in its manifest's `MixinConfigs` attribute (for example Serilum's `*_forge.mixins.json`).

Real Fabric Loader reads configs only from `fabric.mod.json`. hnj reads all of them, in every Mixin
path it has, and it's frozen.

So on a Fabric launch, Decaf builds its interpreter-side model of such a jar from a *Fabric view*
(`loader/fabric_view.rs`). That's the same jar with exactly the lines hnj's scan would read as a
non-Fabric declaration removed; every other entry is copied raw. Root jars, nested jars and the mod's
`supported_pack` all use it. The JVM still loads the jar on disk.

Before this, two things went wrong:

- a NeoForge-only config whose package held the Fabric entrypoint refused that entrypoint
  (`IllegalClassLoadError`);
- NeoForge-only Mixins fed bogus game-hook and load counts.

In greedy-188 this affects Collective, DifficultyLock, DoubleDoors, StarterKit, TreeHarvester,
VillagerNames, Distant Horizons and Emotecraft.

**Every mod still reads the real files (r5 re-review).** At r5 (79fd8eef0) the view leaked. hnj
answers resource reads from the same jar models its Mixin scan reads: the interpreter's directly,
and the JVM's too, because the sandbox models `Class.getResource*` and `ClassLoader.getResource*`
on the host (`sandbox/Policy.java`, `Models.resource`). So every mod got the view's copy of
`neoforge.mods.toml`, `mods.toml` and the manifest, without their `[[mixins]]` tables and
`MixinConfigs` attribute. That includes entrypoints on the JVM, not only code run before the launch.
The file was never missing; its lines were. That's a wrong answer, not a gap, and r5 called it
"not counted".

The fix keeps the view in the Mixin scan and takes it out of every read. After the host is seeded,
`loader::fabric::real_metadata` puts the jar's real bytes for each rewritten file
(`fabric_view::real_entries_of_path`) in the host's own resource table, under the marker the host
already answers:

- the host answers its own table first, then the linked jars in order, so the copy it gives is the
  first provider's that holds the name, as on the JVM's class path;
- the file it reads is the one the JVM loads (`Plan::paths`);
- the override is at most three entries, read from at most three jars.

Mixin config selection is unchanged: hnj's scan still reads the view, and the JVM's Mixin gets only
Fabric's configs (`Plan::configs`).

Tests:

- `a_dual_loader_jar_on_fabric_keeps_only_fabric_mixin_configs`;
- `a_dual_loader_jar_on_fabric_weaves_only_its_fabric_mixins`;
- `a_neoforge_only_mixin_config_is_nobodys_on_a_fabric_launch` (in `tests/embed_dual.rs`);
- `a_dual_loader_jar_reads_as_it_is_on_both_sides` (in `tests/embed_dual_reads.rs`);
- `a_plugin_reading_the_real_metadata_weaves_its_fabric_mixin` (in `tests/embed_dual_weave.rs`, r5
  re-review B1; see "The r5 re-review's fixes").

The last one is the review's `ri4` probe, made into a test. Its jar is the probe's own:
`fabric.mod.json` names no Mixin config, and `neoforge.mods.toml` names one that targets
`dual.Target`. The JVM is started in the test's own process, and the test reads the host's counts
directly after the start. It asserts:

- one entrypoint ran, with no failures;
- the console shows `DUAL_SIDE=fabric`;
- nothing was counted.

It gets its own test binary because a process holds only one JVM, and `embed_ticks` already starts
one in-process. With the Fabric view reverted (`if true || changed.is_empty()`), it fails with
`[("dual/Target#<load>()V", 1)]`. That is the count the review saw. The `ticks` command's report
doesn't show it, which is why the `embed_ticks` fixture couldn't catch it.

`a_dual_loader_jar_reads_as_it_is_on_both_sides` uses the same jar plus three things:

- the manifest's `MixinConfigs` line;
- a Fabric Mixin config that has a plugin and no Mixin;
- a reader class.

The entrypoint and the plugin's `onLoad` each read `neoforge.mods.toml` and the manifest, through
both `Class.getResourceAsStream` and `ClassLoader.getResourceAsStream`. The plugin's `onLoad` runs
twice: on the interpreter, then in the JVM's real Mixin. The test asserts that all of these reads,
two lines per run, are the jar's bytes. It also asserts `DUAL_SIDE=fabric` and that nothing was
counted.

With `real_metadata` reverted (r5's behaviour), it fails: "the entrypoint reads the jar as it is".
The toml came back without `[[mixins]]` and the manifest without `MixinConfigs`. It's a separate
binary: once its jar declares a Fabric config, a start without the view no longer counts the
`<load>`, and `embed_dual` must keep its revert check. The same box confirmed each revert fails
only its own test:

- with the view reverted, `embed_dual` fails and `embed_dual_reads` passes;
- with `real_metadata` reverted, it's the other way round.

`ClassLoader.getResource(name).openStream()` isn't read here. The sandbox counts `URL#openStream` on
a modeled resource URL, so a mod that reads that way is counted, not answered wrong.

### One server object per single player world (r5, review M2)

A client hosts each single player world on a new `IntegratedServer`. But its JVM and bridge session
last until the client stops, and the server's handle was pinned for the session, so world 2's
listeners got world 1's object.

### Server attempts, membership and final cleanup (r6b)

Sunrise 814d486 calls `shutdown_started_server` once from `run_server_lifecycle`, even on
an error or unwind. Only orderly runs emit STOPPING. Each run emits one STOPPED after
cleanup (`sunrise-gameplay/src/game/world/server_lifecycle/mod.rs`, lines 22–95).
Integrated startup can fail in `prepare_early_game_rules(opening.world?)` before
`native_server_about_to_start(false)` in `world/integrated.rs`. Dedicated startup can
fail before its matching callback in `interface/dedicated/mod.rs`.

* A real about-to-start resets the report baseline and starts every resident server host
  once, before writing the report. The HotSpot owner returns the bridge's own count through
  `Session::hand_over`. Only interpreter hosts add the reset marker directly. A missed
  stop still leaves one count on the next start. Command registration and listener batches
  never infer a start. The headless producer starts before its first command registration.
* The mod reads `Levels::visit_levels` in SDK order before live callbacks. It saves the first
  complete or unknown STOPPING result before any unload and leaves player reads live at
  STOPPING. An error or interrupted visit discards the entire prefix. Missing clocks do
  not erase membership. A successful zero-row visit proves an empty map, carries the last
  verified epoch of this server or zero if unseen, and never changes the identity evidence.
  Missing STOPPING gives unknown membership.
* `fresh_epoch` in `sunrise-gameplay-common/src/game/modding/native_lifecycle_common.rs`
  (lines 44–49) allocates with a process-wide `NEXT_EPOCH.fetch_add(1, Relaxed)` starting
  at one. Serial attempts use that monotonicity to reject a nonempty visit at or below
  the last retired epoch, including A, B, A reuse. The lower bound survives empty attempts.
  A new server begins with no bound epoch. Within it each dimension must keep the same
  generation and every nonempty visit must agree on the epoch.
* At each top-level SDK STOPPED, before any callback, deliver `begin_server_stopped` to
  every host that observed a start, even with unknown membership or no listeners. With
  no observed start since the preceding attempt, deliver `begin_failed_server_stopped`
  instead. This retires prior evidence and seals unknown without incrementing the start
  counter. Duplicate low-level retirement stays within its attempt. The free JNI update
  functions own the bridge borrow so a cold class initialization can release it and retry.
* During STOPPED the event's server remains available but player collections are uncertain.
  A verified levels view can yield the original objects in order. Ordinary closed-level
  calls and unrelated crossings refuse. After all batches and `java_server_stopped`, an
  explicit integrated-only owner window calls `State::end_server` and
  `embed::commands::forget`. Interpreter hosts end directly. This also runs after listener
  failures and when no listener exists. A dedicated server proceeds to session shutdown.

Tests: `a_second_single_player_world_gets_a_new_server_object`,
`a_stopped_server_leaves_no_handle_for_the_next_world` and
`an_integrated_server_stop_always_reaches_the_owner_thread`.

### A client-first pass under `DECAF_ENGINE=hotspot` (r5, review M3)

Under `DECAF_ENGINE=hotspot` every jar of the pack belongs to HotSpot, started or refused.

- Before, a client pass that ran before the server's start claimed the jar and ran its `main` and
  `client` entrypoints on the interpreter. The HotSpot start then refused the whole pack.
- Now the client pass refuses each jar with `CLIENT_ON_HOTSPOT` even when it runs first
  (`client_claim_in` checks the mode). Nothing is claimed, so the start still takes the pack.
- `auto` and an unknown value keep the old claim.

Test: `under_decaf_engine_hotspot_a_client_pass_that_runs_first_claims_nothing`.

Revert checks, run by the delegate in agentbox:

| Mutation | Fails |
|---|---|
| B5: the Fabric view never strips | `a_dual_loader_jar_on_fabric_weaves_only_its_fabric_mixins`, `dual` variant: ran 0, the entrypoint refused as in a Mixin config's package. Also the unit test: six configs, not `[common, fabric]` |
| M2 (bridge): no release after an integrated stop | `a_second_single_player_world_gets_a_new_server_object` (`WORLD2 ... sameObj=true`) |
| M2 (mod): the stop never reaches the owner thread | `an_integrated_server_stop_always_reaches_the_owner_thread` (`["shutdown"]`) |
| M3: the mode isn't checked | `under_decaf_engine_hotspot_a_client_pass_that_runs_first_claims_nothing` |

The `dual.nfmixin` variant didn't fail under the B5 revert in the delegate's `ticks` fixture. It
stays as the check that Fabric's own Mixin still applies. The revert check for the review's `ri4`
case is `a_neoforge_only_mixin_config_is_nobodys_on_a_fabric_launch`, which fails with
`[("dual/Target#<load>()V", 1)]` under the same revert.

### The r5 re-review's fixes

The Neon re-review of r5 (`hj-scratch/ingame-r5-rereview-2026-12-11.md`, probes in `hj-scratch/ri5/`)
blocked on four findings. They're fixed on top of 79fd8eef0, which stays as it was.

- **B1, every read is the jar's bytes.** The follow-up in "Dual-loader jars" above. The review's
  `probe_b5` is now `a_plugin_reading_the_real_metadata_weaves_its_fabric_mixin`
  (`tests/embed_dual_weave.rs`). Its jar names a Fabric config with a plugin, and a NeoForge-only
  config, in `neoforge.mods.toml` and the manifest. The plugin and the entrypoint read both files
  through the class, the loader and `FabricLoader#getModContainer(..).findPath`, and branch on
  what they read:
  - every read is the jar's length and has its `[[mixins]]` and `MixinConfigs`;
  - the Fabric Mixin the plugin admits because it read them is woven (`TARGET_PING=FABRIC_WOVEN`);
  - nothing is counted.
- **B2, the root never reaches a mod.** At r5 `getRoot` passed and the gates sat on the root's
  receivers. The review's probes got past them: a dispatcher the mod built around the game's root
  (`new CommandDispatcher(root).findNode(..)`), `getSmartUsage`/`getAllUsage` on a dispatcher of
  the mod's own, `Objects.equals`, a `HashSet` and `root.equals(..)` all answered from the empty
  tree, uncounted. Now `CommandDispatcher#getRoot` on the game's dispatcher is counted every time a
  mod calls it, and refused at return: a `RootCommandNode` can have no placeholder. Every other way
  to the root is closed:
  - **calls.** The gate sits at the Brigadier member, not at the call site, so a method
    reference counts like a direct call. `Method.invoke` counts a member whose plan isn't `PASS` and
    refuses, and a `Lookup` refuses a handle to it. Both reach the root with the gate reverted;
  - **fields.** `CommandDispatcher.root` is private. `setAccessible`, `trySetAccessible` and
    `privateLookupIn` refuse a class the mod didn't define (`requireLocal`), and `sun.misc.Unsafe`
    and `jdk.internal` are refused outright;
  - **Mixin.** A Mixin targeting `CommandDispatcher` is a library target: counted, not woven
    (`unwoven_library_targets`, `mixin.md`);
  - **other objects.** No other game object the sandbox hands a mod holds the root.
  - **Gson.** *Corrected by the r5b re-review (B3′).* This said Gson, LibraryGen's one
    `setAccessible` allowance, only wrote the empty tree as JSON and handed out no node. That was
    wrong. Gson's reflection handed a mod's `JsonSerializer<RootCommandNode>` the live root,
    uncounted. It's closed in "The r5b re-review's fixes" below.

  The per-receiver gates stay (`getChild`, `getChildren`, `getRelevantNodes`, the dispatcher's
  reads): they're what a node of the game's tree reached some way not listed above would hit.
  `the_game_root_reaches_no_mod` (`embed_ticks`) runs the review's bypasses and the ways above, 16
  listeners, each printing `root ..` only if it got the root. None does, and all 16 fail. The
  counts are pinned: `getRoot` 10 times directly (the eight bypasses and two method references),
  each refused at return, and once more through the bridge for `Method.invoke`. With `getRoot`
  ungated, ten of them print the root.
- **B3, a stopped world forgets its commands.** On an integrated `SERVER_STOPPED`,
  `embed::run_listeners` now runs `commands::forget` after `State::end_server`, so the next world
  gets a new `CommandDispatcher` and `CommandBuildContext`. The mod drops a walked tree nobody took
  (`engine_hotspot::server_stopped_within`). The review's `probe_m2` is the rewritten
  `a_second_single_player_world_gets_a_new_server_object`: three worlds, each registering
  `worldN_only`, `publish` and `op`. Each world's tree holds only its own root and `op`; the second
  and third registrations see neither an old dispatcher nor an old context.
- **M1, every per-server handle goes.** `State::end_server` releases every handle that ends with
  the server (`bridge::ends_with_the_server`). That's the `game/` services, entities and
  transients, and the Brigadier dispatcher, build context, command context and source. Registry
  objects, client objects and plain values stay. It's one hook shared with gamemodels r22
  (`bridge.md`, "One `end_server` hook"). r22's half of the predicate names the player list,
  every player and the integrated levels, and it resets r22's own bridge state (`player_pins`, the
  list's class). r22 owns the levels, so this branch alone keeps a level across worlds until the
  two merge. The body (`release_server_models`) and the predicate's shape are r22's, so the
  branches merge into one.
- **B4, Sunrise's grammar and vanilla's names.**
  - An `integer` or `long` argument whose maximum is below its minimum is refused and counted.
    Sunrise's `integer(min,max)` parser takes the bounds as written.
  - Vanilla's names are per side (see "The dispatcher starts without vanilla's commands"). On a
    single player world `publish` is vanilla and `op` isn't.
  - A root named `modprofile` or `pregen` is refused and counted: Sunrise holds them as its own
    session tools (`is_session_tool`, `crates/sunrise-command/src/vanilla.rs:613` at 814d486), and
    `native_server.rs:242` refuses a mod usage under either. `pregen` is left out even when the
    server has it off. That's stricter than Sunrise, never looser.
- **Majors M2/M3 of r5, now tested.**
  - `a_window_that_never_left_counts_its_listeners`: a firing whose owner thread is gone counts each
    listener it couldn't dispatch.
  - `a_listener_that_panics_fails_alone_and_is_counted`: the batch logic is `embed::run_batch` now,
    so a unit test can panic in the middle listener. The outer two keep their outcomes, and the
    panic is counted once.
- **Minors.**
  - m1: an empty argument name is accepted. Sunrise's parser at the pin takes `<:word>`.
  - m2: `getRelevantNodes` is file-inert only with Brigadier's own `StringReader`. A mod's subclass
    can override its reads. With B2 no mod reaches a game node, so this has no end-to-end test.
    It has a unit test since r5b (m1′, below).
  - m3: a cycle is counted once, as `a cycle back to a node on its own path`, not unrolled to the
    depth limit.
  - m4: a node with a null name is counted and left out, not read as `""`.

**greedy-188, before and after** (`h10r2/g7.sh`). `ticks --n 2`, `70d9b323f` shims, under
`unshare -rn`, in one box: the fixed tree, then HEAD's files (222ab249d) restored with
`GatedMembers` regenerated from HEAD's policy (10000 pairs). The two summaries are identical:

- `register_commands` 25 dispatched, 20 ran, 5 failed. The other lifecycle events are unchanged too;
- 191 nodes and 154 commands under the same 8 roots, with the same command gaps;
- 54 gaps and 34 failures in all, with the same Brigadier and command keys.

So no greedy-188 command listener calls `getRoot`: a call would be a counted gap and a failed
listener. `ticks` runs a dedicated server, so the vanilla names are the same 92 as before. The
other fixes act outside this report: the usages handed to Sunrise (bounds, session tools, cycles)
aren't in it, and a single player world's stop doesn't happen in it.

Each mutation below reverts one fix, and the named test fails on an assertion. The unmutated
tests passed in the same box. The scripts are `h10r2/rev6.sh`; `rev7.sh` and `rev8.sh` reran the
two tests fixed in between; `rev9.sh` reran M1, once the predicate had r22's name and shape.

Gates: the `decaf-hotspot` suite, 25 binaries, 258 passed, 0 failed, 3 ignored. Also clippy and
fmt for the crate and for the mod with and without `decaf_hotspot`, the mod's tests, the
engine's tests, the py tests and the vendor check. All pass. They ran before
`end_server`'s predicate took r22's name and shape. After it, `rev9.sh` reran the bridge's
test, the engine's tests, both clippies and fmt, and all of them pass.

| Mutation | Fails |
|---|---|
| B1: `real_metadata` reverted, so mods read the Fabric view | `a_plugin_reading_the_real_metadata_weaves_its_fabric_mixin`: both plugin runs read `NF_HAS_MIXINS=false MF_HAS_MIXINCONFIGS=false`, 83 and 54 bytes, not 131 and 94 |
| B2: `getRoot` passes | `the_game_root_reaches_no_mod`: ten listeners print the root (the eight bypasses, `reflect`, `handle`). Also `the_empty_dispatcher_counts_what_vanilla_would_answer` |
| B3: the integrated stop keeps the dispatcher and context | `a_second_single_player_world_gets_a_new_server_object` (`REG2 sameDisp=true sameCtx=true`) |
| B3 (mod): the integrated stop keeps the tree nobody took | `an_integrated_server_stop_drops_a_tree_nobody_took` (`walked().is_none()`) |
| M1: `end_server` releases only the server | `a_stopped_server_leaves_no_handle_for_the_next_world` (1 released, not 9) |
| B4: inverted bounds pass | `a_usage_sunrise_would_refuse_is_left_out_and_counted` (`inverted <n:integer(10,5)>` registered) |
| B4: one vanilla list (dedicated) for both sides | `a_second_single_player_world_gets_a_new_server_object` (each world keeps `publish` and drops `op`) |
| B4: Sunrise's session tools pass | `a_usage_sunrise_would_refuse_is_left_out_and_counted` (`modprofile`, `modprofile start`, `/pregen` registered) |
| r5's m2: a window that never left counts nothing | `a_window_that_never_left_counts_its_listeners` (only `before the window`) |
| r5's m3: a Decaf panic in a listener is not counted | `a_listener_that_panics_fails_alone_and_is_counted` (counted `[]`) |
| m3: a cycle unrolls to the depth limit | `a_usage_sunrise_would_refuse_is_left_out_and_counted` (`deep loop loop ...` registered) |
| m4: a null name reads as `""` | `the_empty_dispatcher_counts_what_vanilla_would_answer`, on its `commands.gaps` assertion |

There's no revert proof for m1 (the empty name is accepted, which the usages test pins as
`emptyarg <:word>`). m2 got its revert proof in r5b (m1′, below).

### The r5b re-review's fixes

The Neon re-review of af1e9d2ba (`hj-scratch/ingame-r5b-rereview-2026-12-11.md`) blocked on
B1′, B2′ and B3′. The fixes sit on top of af1e9d2ba, which stays as it was.

- **B1′ and B2′ belong to gamemodels r22.** The review saw World 1's `ServerLevel` (in
  `START_LEVEL_TICK`) and World 1's `minecraft:enchantment` registry (through
  `registryAccess().lookupOrThrow`) handed to World 2, with nothing counted. Both end with the
  server. Releasing them is one rule shared with r22: r22's `horizon_native_java::ends_with_the_server`
  in `game_object.rs`, which `bridge::ends_with_the_server` delegates to once r22 is under this
  branch. That rule names levels and the per-world registries. The fix lands with r22, not as a
  second copy here.
- **B3′: Gson never reaches Brigadier for a mod.** Gson is a library. It runs untouched, and
  LibraryGen lets it `setAccessible`, so a mod can serialize its own classes. The review's
  serializer showed what that allowance reached:
  `new GsonBuilder().registerTypeAdapter(RootCommandNode.class, s).create().toJson(dispatcher)`.
  Gson read the game's dispatcher reflectively and handed `s` the live root, uncounted. Now
  (`GameGson`):
  - **Every `Gson` a mod makes is filtered from birth.** A `ReflectionAccessFilter` is Gson's
    own switch for this: Gson asks a `Gson`'s filters, in order, before it reads a class's
    fields or calls its constructor. The sandbox's filter refuses `com.mojang.brigadier` and
    `net.minecraft.commands`, counted, and decides nothing about any other class, so the mod's
    filters and Gson's defaults decide as before. It goes first in the mod's `Gson`'s own list,
    so a mod filter that allows everything can't overrule it. A dispatcher anywhere in the
    object graph (inside a mod's own object too) is refused before any adapter sees what it
    holds.
    - `GsonBuilder#create()` is modelled: the filter goes first in the builder's private filter
      list for the call, which then runs as written, and the list is put back exactly as it was.
    - `new Gson()` is constructed as written, and then the rewrite's hook (`Boundary.madeGson`)
      runs before the mod's code continues. Gson's default `Gson`s share one constructor table,
      one `@JsonAdapter` factory and one factory list, all unfiltered. The hook points the new
      `Gson` at one filtered default `Gson`'s, built once. A mod's default `Gson`s then share
      them as the game's do. This writes four of Gson's `final` fields reflectively. JDK 25,
      which Decaf runs, allows that. On a JDK that blocks it (JEP 500), the hook's write fails
      and `new Gson()` is refused, counted.
    - There's no twin. The mod's `Gson` *is* the filtered one, so a `TypeAdapterFactory` it
      registered is handed that same object (`gson == myGson`, as in the game).
    - Nothing public shows the filter. `toString` prints the factories and the instance
      creators, never the filters. `newBuilder()` copies them into the builder's private list.
      `excluder()` and `fieldNamingStrategy()` don't hold them. Two default `Gson`s print the
      same `toString`, as in the game.
    - `GameGson` names no Gson type (the runtime compiles without Gson on its class path). It
      reaches Gson reflectively, from the mod's `Gson`'s class loader, and the filter is a
      `Proxy` of Gson's `ReflectionAccessFilter`.
  - **A `Gson` the sandbox didn't make is refused.** Gson's reflection can construct one: a
    mod-built `ConstructorConstructor` makes an unfiltered `Gson` that writes the dispatcher's
    JSON. A mod's call of a serializing `Gson` member (`toJson`, `toJsonTree`, `getAdapter`,
    `getDelegateAdapter`) on one, or of a factory's `create(Gson, TypeToken)` handed one, is
    refused, counted.
  - **Refused members.** These build Gson's reflection with no filtered `Gson` in the way, and
    are refused, counted:
    - `ReflectionHelper#makeAccessible`/`tryMakeAccessible`;
    - `ReflectiveTypeAdapterFactory`'s constructor, which takes its own filter list;
    - the constructors of `TreeTypeAdapter` and `ArrayTypeAdapter`. They take a `Gson` to
      serialize with later. A filtered one would refuse there, but one the sandbox didn't make
      wouldn't.
  - **Why not drop the allowance?** Every mod that serializes its own config classes with Gson
    would break.
  - **Residual (stricter than the game).** A mod can't serialize its own `CommandDispatcher`, or
    any other Brigadier object, reflectively either: the filter sees classes, not objects.
  - **The test.** `gson_reaches_no_game_command_class` (`embed_ticks`) runs 13 routes, each a
    listener that prints `refused <route> <why>`, or `root <route> ..` if it got the root or the
    dispatcher's JSON. Each route is pinned to what refuses it, so a revert of one gate fails
    that route's own assertion:
    - the filter (8): the review's serializer; `toJson`, `toJsonTree` and `getAdapter` on
      `new Gson()`; the dispatcher nested in a mod object; `ObjectTypeAdapter`'s factory
      `create`d with the serializer's `Gson`; a mod filter that allows everything, on a new
      builder and on `new Gson().newBuilder()`;
    - `ReflectionHelper#makeAccessible` on the dispatcher's field;
    - the constructors of a mod-built `ReflectiveTypeAdapterFactory`, `TreeTypeAdapter` and
      `ArrayTypeAdapter`;
    - a `Gson` from a `ConstructorConstructor`.

    The serializer's `Gson` also writes the dispatcher's other fields (a Brigadier lambda each)
    without reflection. So with a gate reverted, nothing else stands between a route and the
    root. A 14th listener, `observe`, pins what a mod sees of its own `Gson`s:
    - its factory is handed its own `Gson`, and `getDelegateAdapter` works;
    - two default `Gson`s print the same `toString`, and neither shows the filter;
    - `excluder()` and `fieldNamingStrategy()` are Gson's;
    - a `newBuilder()` copy works.

    The gaps are pinned exactly: the filter 8 times, the other five refusals once each.
- **m1′: m2 has a unit test.** `file_inert_takes_only_brigadiers_own_string_reader` (`mixin.rs`)
  runs a Java check (`FILE_INERT_CHECK`, in the test: it needs Brigadier, and the runtime's
  sources compile with no library on the class path) against `GameCommands.fileInert`:
  - `getRelevantNodes` with no reader, or with Brigadier's own `StringReader`, is file-inert. With
    a mod's subclass it isn't;
  - `getChild` and `getRoot` are file-inert. `parse` isn't.

Each mutation below fails the named test on an assertion. The unmutated tests passed in the same
box (`h10r2/rev10.sh`).

| Mutation | Fails |
|---|---|
| B3′: no twin (`GameGson.model` answers false) | `gson_reaches_no_game_command_class`: six listeners print the root or its JSON (serializer, plain, tree, adapter, nested, object-factory) |
| B3′: the twin's filter decides nothing | the same test, the same six |
| B3′: nothing refused (`GameGson.refused` answers false) | the same test: three print the root (helper, tree-adapter, array-adapter). The reflective factory still fails, but only by accident. Building its adapter asks the twin for the adapter of the dispatcher's `consumer` field, and the filter refuses that field's type, Brigadier's `ResultConsumer` |
| m1′: m2 takes any `StringReader` subclass | `file_inert_takes_only_brigadiers_own_string_reader`: `FileInertCheck` ends without `FILE_INERT_OK` |

Gates on the final tree: the `decaf-hotspot` suite, 25 binaries, 260 passed, 0 failed, 3
ignored, plus the crate's clippy and fmt (`h10r2/hs.sh`). `GatedGen --check` passes, and
`GatedMembers` is unchanged. The mod with `decaf_hotspot` (`h10r2/mhs.sh`) passes too: the
vendor check, py tests, `vendor_hotspot` self-test/gen/check, clippy and the engine's tests. That
box ran before m1′'s check moved from `java/decaf/rt/sandbox/fixtures/` into `tests/mixin.rs`,
which no mod gate reads.

A first run failed 57 tests. The runtime's Java must compile with no library on its class path
(`sandbox.rs`, `fabric_entrypoints.rs` and `bridge::bench` build it that way, fixtures included).
`GameGson` imported Gson and the m1′ fixture imported Brigadier. Hence the reflective twin, and
the check living in the test.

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

**In-game round 2 ran it**, on `sunrise-prepared-bd3f-snd` (the version-9 set plus the rig's sounds),
with the mod built by the signed `814d486` tool under memory and CPU caps. Fresh prepared resources at
the pin need Mojang's re-issued 26.3 version JSON, which wasn't fetched. The run and its results are
under "In-game round 2", "In game: greedy-188 in Sunrise".

The **headless smoke test** calls `Engine::start_pack` for the same Runes jar on the
interpreter and HotSpot in one process. The interpreter starts a single root. HotSpot
also needs Fabric API because Fabric Loader enforces the dependency declared by Runes.
Run `engine_hotspot::tests::runes_starts_on_hotspot_with_the_interpreters_registrations`
with `--ignored` or `--include-ignored`. A missing input or declined start fails the test.

- Both engines must report the same 17 ordered registrations, including declaration types.
- Block and item declarations must match. Both engines must report the same nonempty
  `content_skipped` list because the fixture owns no namespaces.
- The HotSpot run must be `ran-partial`, with withheld block bindings counted, no game
  hooks bound and only supported listeners retained. Runes stays on HotSpot.
- The `SIGHUP`, `SIGINT` and `SIGTERM` handlers must remain unchanged (`-Xrs`).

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
out=$PWD/scratch/classes
mkdir -p "$out"
find crates/decaf-hotspot/java -name '*.java' -not -path '*/fixtures/*' -print0 |
  xargs -0 javac --release 25 -cp 'scratch/libs/*' -d "$out" crates/decaf-hotspot/tools/shimgen/*.java
. crates/decaf-hotspot/scripts/fetch_loader.sh
export DECAF_HOTSPOT_CP="$out:$PWD/scratch/h3-fabric/shims.jar:$(ls $PWD/scratch/libs/*.jar | paste -sd:)"
export DECAF_HOTSPOT_FACTS=$PWD/scratch/h3-fabric/facts.txt
export DECAF_RUNES_JAR=$PWD/scratch/corpus/runes-fabric-1.3.2+26.3.jar
export DECAF_FABRIC_API_JAR=$PWD/scratch/corpus/fabric-api-0.168.0+26.3.jar
export DECAF_JVM_OPTS='-XX:+UseSerialGC -Xmx640m' LD_LIBRARY_PATH=/opt/jdk25/lib/server
python3 tools/vendor_hotspot.py
bin=$(RUSTFLAGS="${RUSTFLAGS:-} --cfg decaf_hotspot" cargo test --manifest-path mod/Cargo.toml \
  --locked --lib --no-run --message-format=json | python3 -c '
import json, sys
paths = [r["executable"] for r in map(json.loads, sys.stdin)
         if r.get("executable") and r["profile"]["test"]]
assert len(paths) == 1, paths
print(paths[0])')
unshare -rn "$bin" engine_hotspot::tests::runes --include-ignored --nocapture
DECAF_SPIN_JAR=$PWD/scratch/spin.jar unshare -rn "$bin" engine_hotspot::tests::an_entrypoint --include-ignored --nocapture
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
| `crates/decaf-hotspot/src/embed.rs` | H10 | `prepare_fabric`, `start_prepared` (`start_fabric` is both), `FabricStart`, `Session` (`hand_over`, `collection_point`, `with_host`, `close`), `run_listeners`, `DISPATCHED_EVENTS`, `DECIDING_EVENTS`, `dispatched`; round 3: answers read exactly (`interaction_name`, `Decided`), failures named by class |
| `crates/decaf-hotspot/src/loader/ticks.rs`, `tests/embed_ticks.rs` | H10 | `decaf-hotspot ticks` (headless ticks) and its test |
| `crates/decaf-hotspot/src/bridge/mod.rs` (`State::bridge_counts`; `close_with_host` removed, now unused) | shared, smallest hook | The bridge's own counts without the host's keys |
| `crates/horizon-native-java/src/events.rs`, `events/order.rs` (vendored to `mod/src/runtime/`) | shared, smallest hook | `GameListener::registered`/`fabric_void_server_or_level`, `game_listeners_in_jvm`, `EventContext::server_ticks`, `fabric_in_jvm` (tests) |
| `crates/decaf-hotspot/src/vm.rs` (`VmConfig::with_settings`) | H1, smallest hook | `from_env` without reading the process |
| `.github/workflows/ci.yml` (`mod-hotspot`) | shared, new job | The cfg path, non-blocking |
| `crates/decaf-hotspot/Cargo.toml`, `src/bin/launcher.rs`, `src/main.rs` (root declarations) | shared, smallest hook | The crate is a library, and the command is a three-line bin |
| `mod/src/content.rs`, `mod/src/lib.rs`, `mod/Cargo.toml`, `.gitignore` | shared, smallest hook | The engine loop, three `runs_on_interpreter` filters, module declarations, shutdown calls, cfg dependencies; round 1: `PackMember` rows, HotSpot batches in `run_listeners_with_sounds`, `tick_open`/`server_ticks`, `tick_ended`; round 2: `register_commands` translates interpreter jars only (review m4) |
| `mod/src/client.rs` (`CLIENT_ON_HOTSPOT`) | shared, smallest hook | Round 2 (review M1): the client pass refuses a jar HotSpot holds, through `engine::client_may_interpret` |
| `crates/decaf-hotspot/src/bridge/mod.rs` (round 2) | shared, smallest hook | The server's exact shim class (`set_server_class`, session pin); `COLLECTION_POINT_FAILED` (review B1) |
| `crates/decaf-hotspot/src/bridge/routes.rs` (round 2) | shared, smallest hook | `Keeps::new` keeps a phase-registered listener |
| `crates/decaf-hotspot/src/bridge/mod.rs` (round 3) | shared, smallest hook | `java_for_or_why`: why a value can't cross, for a listener's failure |
| `mod/src/lib.rs` (round 3) | shared, smallest hook | `interpreter_commands` (review m4's guard, testable); the server's levels to `engine::tick_ended`; a HotSpot batch's stop ends the firing |
| `crates/decaf-hotspot/src/embed/commands.rs` (round 4) | H10 | The session's Brigadier `CommandDispatcher` and `CommandBuildContext`; `walk`, the JNI read of the tree (`JvmCommands`) |
| `crates/decaf-hotspot/java/decaf/rt/sandbox/GameCommands.java`, `LibraryPolicy.java`, `Boundary.java`, `src/sandbox.rs` (round 4 a2) | H10 | A mod's reads of the game dispatcher's tree, counted per receiver; `countFileInert` |
| `crates/decaf-hotspot/src/embed/vanilla_commands.rs`, `tools/generate_vanilla_commands.py`, `tools/VanillaCommandsExporter.java` (round 4 a2; per side since the r5 re-review) | H10, generated | The vanilla 26.3 root command names of a dedicated and of an integrated server, from the game jar, pinned to its digest |
| `crates/decaf-hotspot/src/bridge/routes.rs`, `bridge/mod.rs` (round 4) | H10 | `BrigadierBuilder`: `Commands.literal`/`argument` answered with Brigadier's own builders; `linked_value` |
| `crates/horizon-native-java/src/brigadier.rs` (round 4) | interpreter, read-only use | `requirement_of`, `StdHost::command_argument_kind`: the interpreter's names for a host value, reused by the walk |
| `mod/src/engine_hotspot.rs`, `mod/src/engine.rs`, `mod/src/lib.rs` (round 4) | shared, smallest hook | The walk after `RegisterCommands`; `commands` (the tree as usages, gaps counted); `run_command` (counted) |
| `crates/decaf-hotspot/src/main.rs` (round 3) | shared, smallest hook | `ticks --use-block` |

## Command execution with parsed arguments

Sunrise gives an executor the parsed literals and argument values. It does not preserve the original text, quoting, offsets or an enclosing execute command. An earlier player command hook cannot identify a particular execution. One command can reach the executor several times, or another command can intervene. The in-game path never reconstructs a line or consumes a previous hook observation.

The JVM owner keeps the walked Brigadier nodes, commands and dispatcher. At server retirement or a new walk it releases the old tree. Only the tree description goes to the SDK. A command runs in a separate owner-thread window with the usual time limit and host handoff. The game waits for the host to return before delivering a reply. No registration listener runs in this window.

Only the two eval callbacks from Kiwi 26.3.2 have a proof for the available context. The path, required permission level, source permission, live nodes, handler, original class digest and absence of changes to the handler are checked. The expression is the exact greedy argument parsed by Sunrise. The handler can ask for its source and that argument. The helper in the Brigadier source directory is part of the full game build. Standalone JDK tests that omit the game's libraries do not load it.

The running source accepts an unstyled literal failure with no siblings. A caught bridge refusal still fails the command, and later text from that command is discarded. Replies already recorded before a refused operation keep their order. A successful result requires a clean command window. Other handlers without a proven context still refuse. Command execution does not supply a missing registration.
