# Mixin on HotSpot (H7)

H7 lets mods' mixins change mod classes on HotSpot. Without it, H5a ([fabric.md](fabric.md#mixins-and-load-counts))
can only count or refuse the load of a class a mixin targets. Decaf's rule still holds: Java's exact answer, or a
COUNTED unknown, never a guess.

This document covers:
- the weaver decision;
- how phase 1 runs;
- how every kind of target is handled, now and later;
- what H8 should expect per kind of mixin;
- the cost at 200 mods.

## Decision: run the real SpongePowered Mixin

**Recommendation:** run the real Mixin and MixinExtras in the embedded JVM. Do not port Decaf's bounded weaver to
HotSpot. Phase 1 implements this.

The runtime is the exact set a Minecraft 26.3 server on Fabric Loader 0.20.1 runs (its `libraries/`, same SHA-256s):

| Library | Version | Licence |
|---|---|---|
| `net.fabricmc:sponge-mixin` | 0.17.5+mixin.0.8.7 | MIT |
| ASM (`asm`, `-analysis`, `-commons`, `-tree`, `-util`) | 9.10.1 | BSD-3-Clause |
| `io.github.llamalad7:mixinextras-fabric` | 0.5.5 | MIT |

For MixinExtras, the jar Fabric Loader nests at `META-INF/jars/` has the same SHA-256.

**Fabric Loader 0.20.1 (`hotspot-compat`, 2026-12-08).** Until then this was Fabric Loader 0.19.3's set
(sponge-mixin 0.17.3, MixinExtras 0.5.4), while the interpreter, the vanilla comparison and the parity target were
already 0.20.1. `javap -c` of the two loader jars: `FabricMixinBootstrap`, its `MixinConfigDecorator`,
`MixinServiceKnot`, `SemanticVersionImpl` and `VersionIntervalImpl` are the same bytecode. What changed for Mixin is
the nested MixinExtras (0.5.4 to 0.5.5), the sponge-mixin dependency (0.17.3 to 0.17.5) and two new
`FabricMixinVersions` rows, `0.20.0` → 17005 and `0.19.4` → 17004. Before the bump, 12 Fabric board jars that
declare `fabricloader >=0.19.5` or `>=0.20.1` and ship mixins (Lithium, Runes, Architectury, Sodium Extra and eight
more) were decorated `fabric-compat` 17001 where Fabric 0.20.1 gives 17004 or 17005, and every mod requiring
`mixinextras >=0.5.5` (Lithium) was refused. `fetch_mixin.sh` also deletes any other build of these libraries
from its directory, so a reused `scratch/libs` never has two Mixins on the class path.

- **Size and source.** The seven jars total 2.54 MiB (2.53 MiB with 0.19.3's set). None of it is Mojang code.
- **Fetching.** `scripts/fetch_mixin.sh` downloads each jar into `scratch/libs` and checks its pinned SHA-256.
  `scripts/fetch_inputs.sh` sources it, so `scripts/build.sh` and the parity board get it.
- **Never committed.** The jars stay out of the repository, like the game libraries.

### Why not the bounded weaver

1. **It answers with Java's exact bytes, not a model of them.** A woven mod class is the class real Fabric would
   define. It comes from the same weaver, version and config decoration (see [Fabric fidelity](#fabric-fidelity)).
   A second weaver on HotSpot would be one more model of Mixin for H8 to grade. Its gaps would show up as
   divergences, not as counts.
2. **The bounded weaver doesn't cover what mods use.** It is built for the interpreter: load-time `@Inject` at
   `HEAD`/`RETURN`/`TAIL`, plus accessors. `MixinSkipReason` lists the rest:
   - `UnsupportedFamily`: `@Redirect`, `@Overwrite`, `@ModifyArg`, `@ModifyVariable`, and merged members;
   - `NonHeadAnchor`: `INVOKE` and other anchors;
   - `Cancellable`: cancellable `HEAD` on a value-returning method;
   - `SelectorModifier`: slices and shifts;
   - `ConfigPlugin`: config plugins;
   - `TargetOutsideJar`: targets outside the jar.

   In the corpus, 119 injector members target mod classes. They are on own-jar, cross-mod or absent-mod targets;
   see the [census](#target-classes). Of those, 76 are `@Inject` and 4 are `@Accessor`. The other 39 (33%) are
   `@Redirect`, `@ModifyArg(s)`, `@ModifyVariable`, `@Overwrite`, `@ModifyReturnValue`, `@WrapOperation` and
   `@WrapMethod`. The bounded weaver skips all of these, and a cross-mod `@Inject` is skipped as `TargetOutsideJar`.
3. **Config plugins need a JVM.** 66 of the corpus's 127 configs name a plugin.
   - The interpreter evaluates plugins on its own heap.
   - HotSpot would then load the plugin's classes a second time. H5a counts that: `Main#<load>()V` for the
     Whiteout shape.
   - Real Mixin runs the plugin once, in the JVM that runs the mod.
4. **Cost.** The cost is one Mixin boot per launch, plus the weave of each target. See
   [Memory and startup](#memory-and-startup-at-200-mods).

**What the bounded weaver keeps.** It stays the interpreter's weaver. Its game-hook tier still owns game targets:
`GAME_HOOK_SITES`, `JAVA_TIER_SITES` and the interface mixins over host-modelled objects. Phase 1 changes none of
this.

## Phase 1: how it runs

### Boot

`decaf.rt.mixin.Weaving` is the Mixin-free interface that `FabricClassLoader` sees. It opens the weaver
reflectively:
- `decaf.rt.mixin.impl.MixinWeaver` when sponge-mixin is on the parent class path;
- otherwise nothing, and the H5a behaviour is unchanged.

`MixinWeaver.open` replays `FabricMixinBootstrap.init` and `FabricLauncherBase.finishMixinBootstrapping`:

1. **Service.** `mixin.service` and `mixin.bootstrapService` name `net.fabricmc.loader.impl.launch.knot.MixinServiceKnot`,
   Decaf's service under Fabric's name and shape (realpack-r20, "The service's class" below), whose work
   `decaf.rt.mixin.impl.Service` does. It is modelled on Knot's `MixinServiceKnot`:
   - initial phase `PREINIT`;
   - compatibility `JAVA_8`…`JAVA_25`;
   - platform agent `MixinPlatformAgentDefault`;
   - a `ReEntranceLock(1)`;
   - `IFeatureValidator.ALLOW_ALL`;
   - class bytes read through the mod loader.

   The global property service is set directly. Otherwise `ServiceLoader` would only find sponge-mixin's
   LaunchWrapper and ModLauncher blackboards.
2. **`MixinBootstrap.init()`.**
3. **Configs.** `Mixins.addConfiguration` runs for every selected config, in `getModsInternal()` (mod-id) order.
   `src/mixin/mod.rs` reads each `fabric.mod.json` `mixins` entry for this side:
   - a string entry applies on both sides;
   - an object entry applies on the side its `environment` names.

   The host's MixinExtras config, `mixinextras.init.mixins.json`, is added at the place of its mod id,
   `mixinextras`, in that order: after `lithium`, before `sodium`. On Fabric, MixinExtras is a builtin mod, so it
   sorts like any other. Its plugin calls `MixinExtrasBootstrap.init()`.

   **Only MixinExtras 0.5.5.** Fabric resolves `mixinextras` and its alias `com_github_llamalad7_mixinextras` like
   any mod id, choosing among every provider (the loader's own 0.5.5 is a nested mod of the loader jar), and a
   `depends` range without 0.5.5 selects another copy or fails. The host's copy is fixed on the parent class path
   when the JVM starts, and the embedded launch (H10) shares that JVM, so Decaf cannot swap it per mod set. Since
   real-pack review round 3 the real Fabric Loader 0.20.1 makes that choice ([fabric.md](fabric.md), "The real
   resolver"), and Decaf refuses at stage `resolve` whenever Fabric's selection does not hold the loader's own
   MixinExtras 0.5.5: another provider won (a root `mixinextras`, or `fake_mx` providing it at 0.9.0), a `breaks`
   left it out, or a `depends` range wanted another copy. A selected mod that is itself a MixinExtras, by `id` or
   `provides`, refuses too (`mixin::mixinextras_matches`).

   **Nested older copies.** Bundling MixinExtras by Jar-in-Jar is common (`konkrete` nests 0.5.4). Fabric usually
   keeps the loader's 0.5.5 and drops the older nested copy, and Decaf takes Fabric's answer as it is: the older
   copy is simply not in the selection. Where Fabric keeps the older copy instead (it prefers a set with more mods,
   so an older copy that nests jars of its own, or whose extra `provides` a mod depends on, wins; so does a range
   only the older copy answers), the selection has no builtin 0.5.5 and Decaf refuses. Until round 3 Decaf decided
   this itself with an allow-list checked against `tests/oracle/JijOracle.java` (`mixin::dropped_for_builtin`); the
   table, Fabric's answer per case, is `loader::fabric` `jij_cases`, and
   `nested_mixinextras_table_is_fabric_loaders_answer` asks the real loader through `RealResolver` again.

   `compat::admits`, the range reader the hand model used for MixinExtras, is test-only now: its grammar and
   interval reading are the ones `compat::level` uses for the `fabric-compat` level, and
   `admits_gives_fabric_loader_0_20_1_answers_for_mixinextras` and the ignored
   `the_predicate_oracle_table_is_fabric_loaders_answer` (`tests/oracle/PredicateOracle.java`,
   `DECAF_FABRIC_LOADER_JAR`) check that grammar against Fabric Loader 0.20.1. It reads a strict subset of
   `SemanticVersionImpl` (tokens split on ASCII space only; components `0|[1-9][0-9]*` below `i32::MAX`; a wildcard
   only as the last component and with no pre-release; pre-release and build identifiers `DOT_SEPARATED_ID`), and a
   `fabricloader` range outside it gives no level, so that mod's configs weave nothing.
4. **Decoration.** Each config gets `fabric-modId` and `fabric-compat`, as Fabric's decorator sets them.
   `src/mixin/compat.rs` computes `fabric-compat` with Fabric Loader 0.20.1's `FabricMixinVersions` table and its
   version-interval algebra:

   | Minimum `fabricloader` | `fabric-compat` |
   |---|---|
   | ≥ 0.20.0 | 17005 |
   | ≥ 0.19.4 | 17004 |
   | ≥ 0.19.0 | 17001 |
   | ≥ 0.18.4 | 17000 |
   | ≥ 0.17.3 | 16005 |
   | ≥ 0.16.0 | 14000 |
   | ≥ 0.12.0- | 10000 |
   | older, or no lower bound (no `fabricloader` dependency, `*`, `<0.20`) | 9002 |

   The minimum is taken from the `depends` interval AND NOT the `breaks` interval.
   - **Unknown level.** If Decaf cannot compute the level, the config weaves nothing. All its mixins are left to
     H5a, because the compatibility level changes how injectors apply.
   - **Duplicate paths.** Two mods naming the same config path stop the launch with Fabric's message.
5. **Phases.** `gotoPhase(INIT)`, then `gotoPhase(DEFAULT)`. The transformer is taken from
   `offer(IMixinTransformerFactory)`.
6. **Selection.** `Entrypoints.open` calls `start()` once the loader exists. `start()` transforms a probe class no
   config names. Mixin then selects and prepares every config, so plugin `onLoad` runs before the first mod class
   loads, as on Fabric.

Mixin is a JVM-wide singleton. A second open in the same JVM (a second Fabric launch, two mods naming one config
path, an unreadable config) does not throw: `Weaving.open` answers a `FailedWeaving` whose failure becomes a
bootstrap failure, and whose every weave refuses and counts.

### For launchers (H10)

Every launcher that runs Fabric mods with Mixin goes through `loader::fabric::Plan::open(&mut self, env, facts)`.
It does the whole H7 handshake itself:
1. `crate::mixin::register(env)` registers `decaf.rt.mixin.Counted.total`, the counted-call total the weaver
   reads (below). The weaver calls it once while opening, so a launcher that skipped it fails closed. It reads the
   bridge state of the calling thread, so a call from a thread without one throws loudly rather than answering 0.
   H10's engine runs every mod load on its one owner thread, so the weaver never calls it from another;
2. `Entrypoints.open` builds the loader, opens Mixin and runs selection;
3. `crate::mixin::start_failure(env)` is pushed onto `plan.bootstrap_failures`: a failed open (a second launch in
   the JVM included) or a failed selection.

So a launcher only has to do what it already does: call `plan.open`, then take `plan.bootstrap_failures` and run no
entrypoint when it is non-empty. `loader::run` does exactly that. H10's `embed.rs::start_fabric` (on `hotspot-mod`)
already takes `bootstrap_failures` after `plan.open` from a `mut` plan, so it gets the Mixin handshake with no
change: it needs no call of its own to `register` or `start_failure`. A second `start_fabric` in one JVM gets a
recorded bootstrap failure ("Mixin is already running for another mod set in this JVM"), not a crash. Afterwards,
`fabric::record_refused_loads` (which calls `crate::mixin::record_loads`) counts the weave's loads, and
`crate::mixin::summary(env)` gives the report's `mixin` object.

### Load path

`ModClassLoader.findClass` has one marked H7 hook:
1. read the class bytes;
2. **weave** (`FabricClassLoader.weave` → `transformClassBytes`);
3. apply H6's sandbox policy to the **woven** bytes;
4. define the class.

Every mixin handler therefore goes through the same sandbox as mod code. That includes code a mixin merges into a
target.

- **Generated classes.** Some classes have no resource, for example `org.spongepowered.asm.synthetic.*` argument
  carriers. These come from `generateClass` and are then rewritten the same way.
- **Rewrite cache.** A weave changes the bytes every rewrite reads, not only the woven class's own, so the cache
  covers it in three places:
  - **The file name** (`RewriteCache`'s version string) includes the weave context, `Weaving.context`: the side, the
    Mixin, MixinExtras and ASM jars on the parent class path, and a digest of the selected config rows. A launch
    without Mixin, or on the other side of a client-only mixin, reads and writes another file
    (`rewrite_cache_never_serves_another_weave`). With no config selected the context is empty, as before H7.
  - **A woven class's own entry** is keyed `RewriteCache.key(url) + "\nmixin " + ClassInputs.digest(woven bytes)`, so
    a cached rewrite of a woven class is never served for unwoven bytes, and the reverse
    (`rewrite_cache_key_includes_the_weave`). Mixin draws a random session id per launch and writes it into woven
    bytes (`md<id>$` names for renamed `@Unique` members and mixin lambdas, `@MixinMerged(sessionId)`), which made this
    key miss on every launch. `MixinWeaver.pinSession` replaces it, in the processor and its accessor coprocessor, with
    a version 4 UUID derived from the side and the selected rows, so the same weave gives the same bytes and warm
    launches hit (`warm_launches_hit_for_a_jar_whose_rewrites_read_a_weave`). One fixed draw is a value Fabric could
    have drawn.
  - **A dependency on a mixin target.** Every target of a mixin Mixin will apply (`Weaving.keptTargets`) is recorded
    as `kept:<its fingerprint>:<digest of the mixins targeting it>`, never as implied by the jar fingerprint. The value
    is the same before and after the class is woven, so validation needs no weave and warm launches hit
    (`warm_launches_hit_for_a_jar_whose_rewrites_read_a_weave`); if a shim change moves a mixin out of the weave,
    the value changes and the entry is dropped.
  - **The selection itself.** Plugins choose part of the weave at run time (`getMixins()`, `shouldApplyMixin`), and a
    class no selected mixin targets is still recorded as implied by its jar. So every rewrite made while Mixin runs
    also records `~mixin-selection`, a digest of the whole kept-target map: a plugin that answers differently on the
    next launch invalidates the file (`rewrite_cache_follows_a_plugin_that_changes_its_answer`). **Known cost:** the
    digest covers the whole map, so any change to any mod's mixin set invalidates every jar's file, not only the files
    whose rewrites read an affected target. Rewriting a class again costs about 0.9 ms, once per loaded class.
    Follow-up: a per-jar digest scoped to the targets that jar's rewrites actually read.
- **Selection and the kept targets.** `Weaving.keptTargets` is read from Mixin after `start()`, not from the config
  files: each config's prepared `MixinInfo`s, which include a plugin's `getMixins()` and leave out the targets its
  `shouldApplyMixin` rejected (`plugin_get_mixins_targets_are_kept`). The configs come from Mixin's own registry, the
  processor's selected list (`Mixins.getConfigs()` lists only configs Mixin has not consumed), so a config a mod adds
  itself with `Mixins.addConfiguration` is read too. Until then (`ModClassLoader.weaveSelecting`) the loader bypasses
  the rewrite cache, and `Rewrite` treats every local class as a possible mixin target, so a class a plugin's `onLoad`
  loads is rewritten fail-closed and never cached.
- **Late configs.** Mixin 0.8.7 selects a config added with `Mixins.addConfiguration` at its next transformation, as
  long as no mixin has applied yet (`MixinProcessor.checkSelect`); after that it ignores it. Fabric does the same, so
  Decaf lets the real Mixin decide and reads the result:
  - added in a plugin's `onLoad`: `start()` transforms its probe class again while `Mixins.getUnvisitedCount() > 0`.
    Mixin would select the config at the next class load anyway, and no class loads in between, so it becomes part of
    the selection: exact, and cached as usual (`late_config_from_a_plugin_onload_is_part_of_the_selection`);
  - added later (an entrypoint): after every transformation the weaver checks whether Mixin's selected list grew, and
    if so reads the selection again before H6 rewrites the class just transformed (`MixinWeaver.reselect`). The loader
    gets the new kept targets (`Weaving.Owners.reselected`). A class rewritten before the config existed may have
    been rewritten against a target's raw hierarchy, and that cannot be undone, so every newly kept target counts on
    every load, a library target Knot would weave counts once, and the rewrite cache is bypassed for the rest of the
    launch, since its entries were made for the first selection
    (`late_config_from_an_entrypoint_is_read_before_the_next_rewrite`).

  A late config never passed `Configs`' ownership filter. Like a plugin's `getMixins()` mixin, a late mixin that also
  targets a game or library class has its mod targets woven and counted on every load, and a library target counted
  once.
- **Mixin's own classes.** The parent loader supplies `org.spongepowered.` and `com.llamalad7.mixinextras.`. The
  prefixes are parent-first, so a mod's bundled copy never shadows the running weaver.

### Failure model

A transformation that throws mirrors Knot's `"Mixin transformation of <class> failed"`. Examples: an injector with
`require` that finds no target, an invalid mixin in a required config, or `IllegalClassLoadError` for a direct load
of a mixin class.
- The class is counted: `Owner#<load>()V`, read once by `src/mixin/mod.rs`.
- The load is refused with `Refused("Mixin transformation of X failed: <cause chain>")`.

Real Fabric crashes at that point. Decaf refuses and counts instead, and never defines the unwoven class.

**Early loads.** A plugin's `onLoad` can load a mod class before selection finishes. Mixin checks the targets of
the mixins it was given itself (a `required` config fails with `MixinTargetAlreadyLoadedException`, as on Fabric).
For a mixin Decaf left out of the weave (next section), `MixinWeaver` does the same: a target of a `required`
config loaded before selection finished is refused and counted, which fails selection; any other such target loads
unwoven and counts on every load.

Config selection can fail too: a plugin's `onLoad` may throw, or may hit a host answer HotSpot refuses. On the
corpus, CrashAssistant's plugin reads `FabricLoader.getLaunchArguments`, a counted `String[]` that H2's placeholder
decision refuses at return. The plugin and Mixin's state are then unknown, so:
- the launch stops like a failed bootstrap: no entrypoint runs, the verdict is `refused`, and the reason is
  `mixin config selection: …`;
- every later weave refuses and counts.

An `Exception` from a plugin's `onLoad` is different. Mixin's `selectConfigs` catches it and drops that config
with a warning, as on Fabric. Only errors, Decaf's refusals among them, reach this path.

Mixin swallows some failures outright. For example, `PluginHandle`'s constructor catches any `Throwable` while it
instantiates a plugin, logs it and runs the config without the plugin. If a Decaf refusal were swallowed that way,
the result would be a silent guess: mixins the plugin would veto get applied. So `MixinWeaver` reads H6's refusal
counter around selection and around every weave:
- a refusal during selection fails selection, as above;
- a refusal during one class's weave refuses and counts that class.

**Counted calls inside the weave.** A plugin can also decide from a counted call's neutral placeholder without any
refusal: a `shouldApplyMixin` that returns `Integer.getInteger(…) != null`. Only `Integer#getInteger` would be
counted, while the weave it decided is the real uncertainty. `MixinWeaver.countedHere` sums every count made on this
thread: the bridge's counted calls (`decaf.rt.mixin.Counted.total`), the counted class loads that still run
(`Weaving.Owners.countedLoads`) and the weaver's own load counts. It reads that sum around selection and around each
weave:
- if selection grew it (`selection_counted` in the report), every class a mixin of the plugins the counts are
  attributed to may target becomes uncertain (M1: every class any mixin may target when they cannot be attributed;
  "Plugin decisions" below): the listed mixins' targets and the selected ones, since a placeholder may have
  rejected a target
  (`plugin_decision_from_a_counted_call_counts_the_targets`, and `a_counted_load_during_selection_counts_the_targets`
  for a counted load in `onLoad`);
- if one class's weave grew it (a `preApply`/`postApply` or a class initializer it ran), that class becomes
  uncertain.

**Uncertain classes** count on every load: `FabricClassLoader.loadClass` calls `Weaving.loaded(name)` after every
load it answers, parent-first ones included. A class that was already loaded when it became uncertain counts once
then. The set holds:
- mod classes a left-out mixin also targets (`unwoven_targets`);
- game library classes a left-out mixin targets (`unwoven_library_targets`, see "Target classes"). These count once
  when selection ends too, since the library can use the class without any mod loading it;
- the counted-call cases above.

### Fabric fidelity

| Matches Fabric Loader 0.20.1 | Differs, and how it is handled |
|---|---|
| Mixin, ASM and MixinExtras versions and bytes | Mixin receives mixins whose targets are all mod (or absent) classes, plus the two [client accessor proxies](#target-classes). Each config is served with its `mixins`/`client`/`server` lists filtered (`Configs.java`). Everything else in the config is unchanged: package, plugin, refmap, priority, `required`, injector defaults. **Consequence:** a plugin's `acceptTargets` sees the reduced target set. |
| Config order, `fabric-modId`, `fabric-compat` | A mixin that targets a mod class *and* a game class is left to H5a. Every load of its mod target counts (`unwoven_targets`); a `required` config's target loaded during selection is refused, as Fabric fails it. A mixin into a game library (Gson, Guava, fastutil, netty, JOML, LWJGL) is left out too, and its target counts (`unwoven_library_targets`): phase 2b. |
| Side selection of configs and of `client`/`server` lists | A plugin's `getMixins()` extras bypass the filter. Their mod targets are kept targets. A game target there is inert: no game class is ever defined by the mod loader. When such a mixin also targets a game or library class, Decaf weaves only its mod targets, so those count on every load, and a library target Knot would weave counts once. |
| Builtin MixinExtras 0.5.5 config at its mod-id place, compat 10000 | A mod set in which Fabric would resolve another MixinExtras (a newer nested copy, a `depends` range without 0.5.5) is refused before the JVM starts. |
| Plugin `onLoad` before the first mod class | Plugins run in the JVM. The interpreter still runs them too, for its own checks. Any host calls they make are seen twice. Since M1 a plugin's `shouldApplyMixin` is asked about every mixin its config lists on this side, as on Fabric ("Plugin decisions" below); its `acceptTargets` still misses the targets of mixins left to H5a, so state the interpreter's plugins set stays counted unless that body is a bare `return` ("Plugin state" below). |
| No refmap remapper | Fabric installs `MixinIntermediaryDevRemapper` only in development, so there is nothing to match. |
| — | A method reference H6 sends through the boundary (`b::parallelStream`) gets a forwarder whose captured parameters are the call site's captured types. LambdaMetafactory requires them exactly, and the handle's owner may be a supertype (`Collection`), with or without a mixin (`method_references_to_a_mixin_added_default_count`, `bound_method_reference_to_an_inherited_method_links`). |
| — | H6's hierarchy reads (`ClassInputs.bytes`) answer a woven class's woven bytes from the moment it is woven, before its own rewrite, and `Rewrite` forgets what it resolved through the raw class. Code a mixin merges into `this` is classified with the interfaces the mixin adds (`h6_sees_the_woven_hierarchy`: a `parallelStream()` on a mixin-added `Collection` is modelled and counted like the same call in a plain `Collection`). A class rewritten *before* its mixin target is woven fails closed: a non-static call (virtual, interface or `invokespecial`) that the hierarchy it read does not declare, through a mixin target, becomes a boundary site with plan COUNT. At run time the site selects on the woven classes: a virtual site on each receiver class, an `invokespecial` or a final receiver type once at link time. A JDK method there (the mixin-added `Collection`'s `parallelStream`, or `super.parallelStream()` in a subclass) is counted; a mod method runs directly (`reader_rewritten_before_its_mixin_target_fails_closed`, `invokespecial_to_a_mixin_added_default_counts`). |
| — | Woven classes are rewoven on every launch. Only H6's rewrite of the woven bytes is cached. |

When sponge-mixin is absent, nothing changes: the H5a lists (`weave_refused`, `weave_counted`) and the
plugin-state list (`plugin_counted`) apply as before. The first two are the own-jar targets the interpreter weaves.
When Mixin runs, `FabricClassLoader` ignores them, because the JVM itself now gives the exact answer.

**Plugin state** (adversarial round; `plugin_state_counts_while_a_mixin_is_left_to_h5a`). `plugin_counted` holds the
classes whose static state only an interpreted config plugin set. The JVM reruns the plugins, but Mixin offers a
plugin only the mixins Decaf kept. A mixin left to H5a never reaches its plugin's `shouldApplyMixin`, and every
plugin's `acceptTargets` sees fewer targets. Collective's plugin calls `FabricBundleConfigCheck.isModEnabled` from
`shouldApplyMixin`, which reads its config and initializes `DuskConfigMigration`, `DuskConfigMod` and
`DuskConfigModToggles` during selection on Fabric. Every Collective mixin targets the game, so on HotSpot nothing
asks the plugin, and those classes first initialize from the entrypoint instead.

So a plugin-state load is uncounted only while `Weaving.pluginExact(name)` holds for the loaded class
(adversarial round 2; `plugin_state_is_exact_per_plugin`). Plugin state is attributed by jar, because a plugin
sets state in its own mod. A config's plugin got exactly Fabric's calls when:
- none of that config's own applying mixins was left to H5a, or (M1) Mixin asked the plugin about the left-out
  ones too, so `shouldApplyMixin` saw them all; and
- no config anywhere left a mixin out (`left_to_h5a` is 0), or the plugin's `acceptTargets` body is a bare
  `return`, so the targets it missed changed nothing. The body read is the one the JVM would select
  (`PluginMethods`): packetfixer's `CommonMixinPlugin` declares none and inherits `IMixinConfigPlugin`'s empty
  default.

A plugin jar is exact when every config whose plugin it holds is. A class in a jar with no plugin is exact only
when every plugin jar is, since another mod's plugin may have set it. A class with no static field and no static
initializer is always exact: no plugin call could have set anything in it (architectury's own
`ArchitecturyMixinPlugin`, in a jar that leaves mixins to H5a). Otherwise the load counts, with or without Mixin. The first rule, global, counted every plugin-state load in a mod set with any left-out mixin (nearly every
one), which turned architectury's MATCH into UNVERIFIED and CustomPlayerModels' clean run hollow.

A plugin-state class the JVM loads during selection counts too. Like any counted load there, it also counts the
kept targets (`a_counted_load_during_selection_counts_the_targets`): a plugin whose state is uncertain makes
uncertain choices.

H5a's mixin-package model is also left to Mixin when Mixin runs. As on Knot, Mixin lets through the loads it makes
while selecting, such as Collective's plugin, which lives inside its own mixin package. It refuses a later direct
load in its own transformation (`IllegalClassLoadError`), which is refused and counted as above.

H5a's other refusals and counts still apply in both cases:
- failed required targets and their descendants;
- bootstrap static state shared with the interpreter.

### Plugin decisions (M1)

Before M1, Decaf assumed every mixin a config lists applies. A plugin's `shouldApplyMixin` (lithium's option
file, modernfix's, c2me's module switches, puzzleslib's mod checks) was asked only about the mixins Decaf weaves;
a mixin with a game target never reached it, so every game target it names stayed "selected": in
`GameMixins.targeted`/`syncedData` (P4's models), in the missing-interface rows, in the audit rows and in the
game-file hooks (F1's ClinitHooks proofs). On the 198 that is 105 listed mixins real Fabric's Mixin never
applies (`hj-scratch/m1-mixin-plugins/ref`, an in-pack preLaunch dump of Mixin's own prepared configs).

**Asking, the way Fabric does.** `Decisions` defines two edited classes of sponge-mixin 0.17.5 before Mixin loads
them (pinned by sha256, as `MixinNodes` defines its own; on any other build nothing is edited and Decaf keeps
serving only what it weaves):
- `MixinInfo.parseTargets` hands the declared targets, the ones the plugin kept in `readDeclaredTargets`, to
  `Decisions.declared` before resolving them. For a mixin Decaf leaves out of the weave it answers an empty list:
  Mixin resolves none of its targets and never applies it, exactly as when it was not served.
- `PluginHandle`'s constructor makes the plugin instance through `Decisions.construct`, so its constructor runs
  inside the plugin's window (below).
- `PluginHandle.shouldApplyMixin` asks the plugin through `Decisions.ask`. For a mixin served only to ask, a Decaf
  refusal while the plugin answers (thrown out of it, or caught by the plugin) makes that answer unknown instead
  of failing the selection, as it does for a mixin Decaf weaves: before M1 the plugin was never asked about it.
  The mixin keeps every listed target, the plugin's verdict is unknown, the selection ignores exactly those
  refusals (each still counts in the verdict) and counts (`selectionCounted`), and Mixin is told "apply", which
  for an ask-only mixin resolves nothing (`refused_ask_about_a_left_out_mixin_keeps_every_target`).

With the edits in place, `Configs` serves every listed mixin of a plugin's config on this side; the left-out ones
only so that Mixin asks (`Decisions.askOnly`). Everything else about them is unchanged: they stay left to H5a
(`left_to_h5a`), and until Mixin has asked, every listed target is assumed, as before.

**Trusting the answer.** A plugin decides from its code and its inputs, and every host answer Decaf gives is exact
under the declared launch or counted. So a decision is known exactly when no count fed it. `PluginCalls` brackets
every plugin callback and plugin class load (`ModThreads.pushPluginOrigin`/`loadPluginClass`, and the
constructor above); while `start()` selects, `Decisions.Window` attributes each count to the window it falls in.
A plugin's decisions are unknown when:
- the edits are not installed;
- any count fell outside every plugin window during selection (all plugins unknown);
- its own window counted;
- Decaf refused something while it answered about a mixin served only to ask (above);
- it shares a jar with a plugin whose window counted or was refused. A plugin's jars are its class's jar, its superclasses'
  (a library base plugin's statics are shared by every subclass: c2me's modules) and the jars of the mod classes
  its windows loaded first.

One count is not an input: `Properties.store` into a model file (`PluginCalls.effectOnly`). It answers nothing, and
what it leaves unknown is one file's date line, which nothing can observe without a read that counts in its own
window. packetfixer's and vmp's plugins save their configs this way. The launch still counts the store; the
plugin's decisions and the selection do not depend on it (`a_store_no_plugin_reads_back_taints_nothing`).

modernfix's plugin stays unknown on the 198, from one call: `Files.exists` of
`<user.home>/.minecraft/global/modernfix-global-mixins.properties`, whose entries would override its options. The
file is outside the game directory, in the launching user's home, and the declared launch records nothing about
that directory's contents, so either answer would be a guess. A launch input that declares the file (or its
absence) would settle it; the island class it blocks is `ExtraCodecs$TagOrElementLocation`.

The residual is a plugin that reads a static of a class an untainted window loaded earlier, which a counted window
of a plugin from an unrelated jar then wrote; it is the same shape as the plugin-state residual above.

**Settling.** After selection, `Configs.settle` gives every listed mixin of a plugin whose decisions are known the
targets Mixin declared, and rebuilds what the left-out mixins fed: `unwoven`, `unwovenRequired`, `unwovenParents`,
`filteredGame`, `missing` (then `GameMixins.install`), the audit rows (a mixin with no target left leaves them)
and `GameMixins.settle`, which drops the targets only a declined mixin named. That is the one time those sets
shrink; an answer read before it was the conservative one. A settled mixin's game-file hooks use Mixin's own
declared targets, already remapped, instead of the refmap remap of its string targets. A mixin whose plugin is
unknown keeps every listed target. Woven mixins were always Mixin's own selection (`readSelection`); a count during
selection makes uncertain the candidates of the plugins it is attributed to ("Counts during selection, per plugin").

**Counts during selection, per plugin.** Before M1 any count while Mixin selected made every class any kept mixin
may target uncertain (`selection_counted`), and the I1/I2 island closed on it in every real launch. The windows
above attribute each count, so a count makes uncertain only the targets of mixins a tainted plugin controls
(`MixinWeaver.selectionTaint`): its configs' listed mixins (their mod targets before it answered) and every mixin
Mixin selected in those configs, its `getMixins` companions included. A plugin is tainted when its own window
counted, Decaf refused while it answered an ask-only question, or it shares a jar with one of those
(`Decisions.tainted`, the same jars as above). Every candidate is still uncertain, as before, when the count
cannot be attributed (`selection_global` in the report says why):
- a count outside every plugin window (Mixin's own code, a load no plugin made);
- a counted call of a Mixin or MixinExtras member (`Boundary.count` reports every count to `PluginCalls`):
  it acts on the one Mixin every config shares, an option write for example;
- a config Mixin did not hold when selection started, one a mod added with `Mixins.addConfiguration` during
  selection: whose code added it is not known. A served config's `"parent"` is not one of these: Mixin registers
  it together with the config, from its JSON (every c2me config names `c2me.mixins.json`).
- a tainted plugin whose `getMixins` is not constantly null (its own body or the inherited default): on Fabric it
  might name companions this run never saw, whose targets nothing here knows. Every tainted plugin on the 198
  answers a constant null.

**Asking about one class.** `Weaving.selectionUncertain(name)` is the supported question for anything that has to
trust the selection on one class, as the I2 island does for each island class. False means the set of mixins
selected for that class is exactly real Fabric's; it does not say that Decaf applies them exactly. The class may
be a mod's, a game's or a library's, woven or not: for game and library classes the answer covers every target
the tainted plugins' mixins name, which `selection_tainted.targets` (woven candidates only) does not. It is true
for every class before `start()` returned, after a failure, under a global taint, and once a config was selected
after `start()`. A caller that asks per class needs no `selection_counted` check. The report's
`selection_tainted.uncertain` lists the classes it is true for, and `untargeted` is its answer for a class no
known mixin targets (`selection_uncertain_answers_per_class_for_game_targets_too`).

**Asking which mixins a class has.** `HostContext::mixin_selection(class)` (`horizon-native-java`,
`hotspot_api`; from a native, `s.backend.model_context().mixin_selection(..)`) is the host's list of the Mixins
real Mixin selected for one class: each name with `certain`, false when the plugin that controls the mixin has an
unknown decision, so real Fabric may apply it or leave it out. It is `None`, not an empty list, while the launch
has installed no decisions. It is computed from the jars' own annotations and configs, with only the plugin
answers taken from the JVM, so a caller can check the weaver's applied set against it, as the I2 island does. It
covers the mixins a plugin's `getMixins` named in this run, and a mixin Decaf leaves out of the weave as well as one
it weaves: Mixin asks the plugin about both during selection (`Decisions.askOnly`), once per target and in the
configs' order, as on Fabric. So nothing is asked again at query time, a plugin whose answer depends on its own
state is still exact, and the rows (sorted by name) do not depend on what the launch weaves or on a warm cache. An
input that changes a plugin's decision changes them (`the_hosts_selection_is_the_same_cold_and_warm`). `run
--mixin-selection CLASS,...` reports them under `mixin.host_index.selection`. It says nothing about mixins this run never saw, so a
caller that needs the exact set asks both: every mixin `certain`, and `Weaving.selectionUncertain(class)` false.

It is the one selection every host proof about a game class reads. The captured-value gates
(`game_mixin_gate.rs`, installed by `decaf-hotspot`'s `mixin/game.rs` once `Entrypoints.open` returned) hold a
summary of each Mixin it lists, and the block rules (`hotspot_api/blocks/selected.rs`) ask it per class: the state
graph, a declared property source, and `getBlock`/`isAir`/`defaultBlockState` on a block known by its id. Until it is
handed over they count. A mixin that is not `certain` is judged as if it applied: the rules only ask whether a mixin
changes vanilla's answer, so an answer kept with it holds without it too. The weaver's `filtered_game_mixins` select
nothing there, but a row the index lacks (a config a plugin added during selection) leaves every such gate counting.

Two answers about a graph class come from outside that reading (`hotspot_api/blocks/equivalent.rs`, backed by
`graph_mixins.rs`): `proven` lets the graph rule, and no other, skip a mixin shown to rebuild the graph as vanilla does,
and `plugin_edits_harmless` counts a class whose mixin brings a config plugin that edits it in `preApply` or `postApply`
("State graph Mixins that change no answer" below).

The Mixin members config plugins call on the real pack answer exactly in the JVM and never count:
`MixinService.getService` and the service's Knot members, `MixinEnvironment` reads such as
`getActiveTransformer`, and `Mixins.registerErrorHandlerClass` (`LibraryPolicy.mixin`;
`mixin_members_plugins_call_answer_exactly_in_the_jvm`). The 198 report's counts of those members come from the
interpreter's own runs of the plugins, not from the JVM's selection. The report's `selection_tainted` lists the
tainted plugins and why, the targets, and the first counted members and loads in each plugin's windows. A count
the host model or the bridge makes has no Java call site; `Counted.changed` names it at the window's edge (`selection_count_taints_only_its_plugins_mixins`, `counted_mixin_member_during_selection_taints_every_target`).
The residual is the decisions' one: a plugin that reads a static of a class loaded earlier which a tainted plugin
from an unrelated jar then wrote.

**The host's index.** `Weaving.pluginDecisions` exports one row per listed mixin of a plugin's config, and per
mixin its `getMixins` named (known or not, and the kept targets). `Entrypoints.open` hands them to the model session
as soon as `Weaving.start` returned (`Counted.decided`, `HostSession::follow_launch_mixin_decisions`,
`StdHost::set_launch_mixin_decisions`), before the deferred handlers, before the island is built and before slot 0,
on every launch kind. (Until M1 round 2 the CLI launcher did it after `plan.open`, too late for the island, which
found 18 applied mixins missing.) The index covers every jar of the launch. The first one is not linked while Decaf
resolves the pack, and until M1 round 2 its mixins were missing from every question below;
`StdHost::link_first_jars_mixins` adds its classes and configs once resolve is done, and platform-package `@Mixin`
classes (`net/fabricmc/fabric/mixin/*`, kept out of the interpreted linked class table so they never shadow platform
models) are recorded onto the selected-only list so `selected_game_mixins` and the static block/shape gates see every
Mixin real Fabric weaves. The runtime Mixin index then answers those mixins from them instead of the interpreter's plugin sessions, which run each plugin on its jar
alone: a known apply or decline answers exactly; an unknown one never removes what the sessions keep and puts what
they leave out on the selected-only list, so `selected_mixins_targeting` (P3, P9, I1, I2's proofs) never misses a
mixin real Mixin may weave. The index caches key on the decisions' generation, and the session drops the index it
built before. The game-hook tier's own model (`active_host_mixin_targets`) still reads the sessions.

The launch summary's `mixin.plugin_decisions` holds whether the edits are installed, each plugin's verdict
(`null` when trusted, else why not), the counts per window and outside them, and the listed mixins a known
decision removed or narrowed (`plugin_declined_game_mixin_leaves_the_selected_set`,
`plugin_decision_after_a_counted_call_keeps_every_target`, `m1_launch_decisions_answer_the_plugin_gate`).

### The sandbox around Mixin (adversarial round)

An adversarial pass over H7 found three silent holes. Each is closed and tested.

**Mixin never touches host files** (`mixin_never_touches_host_files`). Mixin's `ExtensionClassExporter` deleted
`.mixin.out/class` under the JVM's working directory in its constructor, which every transformer runs. It also
wrote woven classes there for a mixin marked `@Debug(export = true)`, or for every class once a mod set the
`DEBUG_EXPORT` option. Both happened with no count. `ExtensionCheckInterfaces` writes an audit report under
`.mixin.out/audit` when `CHECK_IMPLEMENTS` is on. These two extensions are Mixin's only file writers at run time;
the decompiler is reached only through the exporter, and `Bytecode.dumpClass` prints to stderr.

`MixinFiles` redefines both classes in Mixin's own package and loader before `MixinBootstrap.init`. It defines them
through a private lookup on `ExtensionLVTCleaner`, so they keep Mixin's protection domain. The redefined classes:
- delete nothing in the constructor and start no decompiler;
- make `dumpClass` (the one method that writes a class, also used by Mixin's failure path) count under its own key
  and answer `null`;
- make each report writer count the same way.

Every decision Mixin makes is unchanged. A forced export counts
`ExtensionClassExporter#dumpClass(Ljava/lang/String;Lorg/objectweb/asm/tree/ClassNode;)Ljava/io/File;` and writes
nothing. If the exporter was already loaded unpatched, the launch fails rather than running Mixin.

**Copies edited by an extension** (`mixin_extension_publishes_its_own_copy_during_preapply`).
In sponge-mixin 0.17.5, `IMixinInfo.getClassNode(0)` creates a fresh `MixinClassNode` using
`State.createClassNode` and ASM's visitor. MixinSquared's annotation adjuster publishes that
copy even when it did not change a method. A later extension can observe its identity. A
second target of the same mixin can observe both the publication and any subsequent edits.

`MixinNodes` keeps the last published node per real State for the lifetime of the one
transformer. The raw field stays private, final and read-only. At boot, using the same
class-definition mechanism as `MixinFiles`, it checks the SHA-256 of the three pinned
classes and defines them in their original packages and protection domains.
`TargetClassContext.preApply` supplies the real selection before any extension runs.
`State.createClassNode` records which State produced each copy. Both reads in State and
MixinExtras 0.5.5's separate reflective reader in `MixinInternals.getClassNode` use the
published object after the original field read. A different class digest leaves the model
disabled. An early definition that prevents installing the hooks fails boot.

The [reflection guard](sandbox.md#reflection-and-module-reads) only models a publication for
the exact State and its own unconsumed copy during that call to `preApply`. Nested weaves
have their own scopes. The scope closes in a `finally` block. As with other extension effects,
a later failure leaves an earlier publication visible. A counted or failed transformation
marks the nodes it used uncertain. Extensions can also retain an original or published tree
and change it during another callback without reading that State again. When extensions ran,
this rule conservatively covers all trees already exposed to mods, including unrelated ones.
Plain loads without extension dispatch do not trigger that broader rule. Later weaves reading
an uncertain tree inherit its uncertainty.
H5a still counts the presence of a non-builtin extension alongside excluded mixins.

**The mod-facing Mixin API** (`mixin_api_for_mods_is_gated`). Mixin, MixinExtras and ASM sit on the parent class
path and are never rewritten, so a mod reached all of them unchecked: one `setOption(DEBUG_EXPORT, true)` turned
exporting on. `LibraryPolicy` (H6's `Policy` consults it) passes what the 60-jar corpus uses:
- the injector callbacks (`CallbackInfo`, `CallbackInfoReturnable`, `Args` and its generated `synthetic.args`
  classes);
- MixinExtras' `injector`, `sugar` and `expression` packages (`Operation`, the `Local*Ref`s), and
  `MixinExtrasBootstrap.init`, which is idempotent once Decaf's boot has run it;
- the `injection`, `extensibility` and annotation packages, and `Mixins` (H7 reads late configs);
- `ITargetClassContext.getClassNode()` and its implementation on `TargetClassContext`.
  This is the live target tree already shared with config plugins. Extensions can read its
  source map in `postApply`. Woven bytes still pass through the normal sandbox checks.
  The private `classNode` field and `getClassInfo()` stay gated;
- `MixinEnvironment`'s `get*`/`is*` reads, `org.spongepowered.asm.util.Annotations` and `Bytecode` (not its
  `dump*`/`print*` methods);
- in-memory ASM;
- registering a transformer extension (realpack-r4, `a_plugin_registers_a_transformer_extension_as_on_fabric`):
  `getActiveTransformer()`, `IMixinTransformer#getExtensions()` and `Extensions#add(IExtension)`, by exact owner,
  name and descriptor. This is the real pack's one use of the transformer: a config plugin's `onLoad` adds an
  `IExtension` (spark, NotEnoughCrashes, c2me's worldgen-threading fix, Do a Barrel Roll's MixinSquared). Each call
  answers the real object, and the answer is Fabric's: Decaf's transformer is the one sponge-mixin 0.17.5's factory
  builds (the build Fabric Loader 0.20.1 ships), which makes itself the active transformer in its constructor as on
  Knot, and `MixinProcessor.select` runs the plugins' `onLoad` before `Extensions.select`, so the extension is
  active for the weave in both. Reflection into the transformer stays refused (`setAccessible` needs a mod class).
  The interpreter's own copy of the plugin's `onLoad` still counts `getActiveTransformer()` once: it has no
  transformer to answer, and its host calls are seen twice (the "Plugin `onLoad`" row above). So a mod whose plugin
  does this boots, and its verdict is not clean.
  A warm launch's cached classes are not woven again, so an extension's `preApply`/`postApply` do not run for them,
  as for a plugin's own.

The one service use in the corpus is conditional-mixin's plugin (bundled in moreculling), which calls
`MixinService.getService().getBytecodeProvider().getClassNode(name)`. That chain passes and reads through Decaf's
service, which refuses Decaf's names (below).

Realpack-r18: MixinSquared (bundled in Do a Barrel Roll) takes `MixinService.getService().getLogger("mixinsquared")`
in its registrars' static initialisers. Decaf's service answers its own console log (`decaf.rt.mixin.impl.Log`). That
log writes warnings and errors to the host console sink and keeps the last few for the report; it opens no file and
starts no thread. So `IMixinService#getLogger` passes, and so does every `ILogger` member and `Level`. Counted, the
call set the file epoch, and the mod's own config read in selection was then counted and refused.

Review r19 B2: what a mod can read of that logger and of the service now matches Fabric Loader 0.20.1's
`MixinLogger` and `MixinServiceKnot`, member by member from their bytecode (`Log`'s and `Service`'s comments list
each one):
- `getType` is "Fabric Mixin Logger"; it was "Decaf console";
- the service's `getName` is "Knot/Fabric"; it was "Decaf/HotSpot";
- Fabric's logger inherits `Object.toString`. Decaf's `Log` overrides it to print the same `MixinLogger` name and
  hexadecimal identity hash. The model for `Objects.toIdentityString` returns this same text for that final logger
  class and calls the JDK for other values. Both services inherit `Object.toString`.
- a message is formatted only at a level Fabric logs: INFO and above, under the dedicated server's root-INFO
  `log4j2.xml`. Formatting uses `MixinLogger`'s own loop, so a DEBUG argument's `toString` never runs, and an INFO
  one's does;
- `catching` and `throwing` call the throwable's `toString` as Fabric does, and `throwing` logs at ERROR.

These are counted:
- `getClass` on the logger. `FileStreams.jdkClass` counts it on the `decaf.rt.mixin.impl` classes only. Other
  `decaf.` classes a mod can reach (the bridge's `decaf.impl.carrier.*`, the JUL handler) are other lanes'
  documented residuals. The service is now Fabric's own class ("The service's class" below), and its `getClass`
  passes. That holds through any Mixin type (Ksyxis calls it on `IClassBytecodeProvider`): `getClass` on a
  `org.spongepowered.asm` owner is a pass site, so `jdkClass` decides. Reflective `Object.getClass` on the logger
  counts `Method.invoke` because that path bypasses `jdkClass`.
- a logged exception unless every throwable in its cause and suppressed graph is trusted (review r19 B2').
  Trusted means every class in its chain is one of two kinds. It is Mixin's own `org.spongepowered.asm` class (by
  package and defining loader), or a `java.base` class that holds nothing a mod could supply. Re-review 2 B1: being
  boot-loaded is not enough. `java.management`'s `BadBinaryOpValueExpException` keeps a mod's `ValueExp` and
  renders it on every `toString`. The rule is structural (`Log.renderOnly`): every instance field is a primitive, a
  `String`, a primitive array or a `Class`. The exceptions are `InvocationTargetException#target` and
  `WriteAbortedException#detail`, which `getCause` returns, so the graph walk reaches them. Five public `java.base`
  throwables fail the rule: `UnsupportedCallbackException`, `AccessControlException`, `CertPathValidatorException`,
  `CertificateRevokedException` and `AnnotationTypeMismatchException`. 249 pass. A field check, unlike a list of
  names, stops trusting a class that a JDK update gives an object field. The constructors of refused packages
  (`javax.management`, `javax.naming`, ...) are refused before Policy's JDK-throwable shortcut can pass them. Fabric's Log4j renders a logged exception once per appender, three times under
  Mojang's `log4j2.xml`, and its `AppenderControl` swallows what a callback throws. So a game library's exception
  that renders a mod's callback is not written and is counted: Brigadier's `CommandSyntaxException` (a mod
  `Message`), Commons Lang's `ContextedRuntimeException` (a mod context value). r19's first fix trusted everything
  the parent loader defined;
- a null throwable passed to `catching` or `throwing`.

A null message at a logged level (INFO and above, or a null level) throws what Fabric's `Log.log` throws for its
`msg.trim()`: `NullPointerException("Cannot invoke "String.trim()" because "msg" is null")`, the JVM's helpful text
(review r19 B1'). Loader is compiled with its local names, and neither launch turns
`-XX:ShowCodeDetailsInExceptionMessages` off. Below INFO nothing runs, so nothing is thrown. The exception's stack
frames are Decaf's, as for any exception thrown from Decaf's runtime.

Everything else counts:
- `setOption` and every other `MixinEnvironment` write;
- every other member of the transformer and of its extension registry, `add(IClassGenerator)` among them;
- the rest of `IMixinService` (resources, `offer`, the re-entrance lock, the primary container, the advice
  provider; realpack-r20 lets the members whose answers are Knot's through, below);
- the `transformer` package (transformer, extensions, exporter, `ClassInfo`) and `launch` (bootstrap);
- `util.Files`, shaded Guava and the annotation processor;
- every ASM `main`.

A counted call can return a placeholder. Using it is refused, so an unused `getResourceAsStream` result can
leave the caller running with a count. When the result type cannot hold a placeholder (for example `Class`),
the refusal happens at return.

### The service's class

Realpack-r20. Two settled-pack plugins look at the service itself, and both took a wrong branch silently before r19
counted it:
- Ksyxis' `KPlugin` compares `getService().getBytecodeProvider().getClass().getName()` with three NeoForge and
  ModLauncher class names. On Fabric it is `MixinServiceKnot`, which matches none.
- Controlify's `CompatMixinPlugin` switches on `getName()`. On "Knot/Fabric" it loads its Fabric platform class with
  `getClassProvider().findClass(name)`, then `asSubclass`, `getConstructor` and `newInstance`.

So Decaf's service is `net.fabricmc.loader.impl.launch.knot.MixinServiceKnot` (source:
`java/decaf/rt/mixin/impl/MixinServiceKnot.java`, kept beside the rest of the service so compiles without Mixin leave
it out). Mixin loads it by name from the parent class path, so Decaf's runtime must come before every shim jar: the
parity shim release has a stub of the same name whose members are counted. Every harness puts the runtime first.
`MixinWeaver` checks that the name resolves to the runtime's own class and fails the weave by name if it does not
(`mixin_service_shadowed_on_the_class_path_fails_by_name`). The pinned-shim tests (`fabric_runes`, `fabric_modmeta`,
`fabric_roots` and `fabric_api_audit`) swap the release jar into the build shim jar's place instead of prepending it.
It has the shape of Fabric Loader 0.20.1's class, checked with `javap -p -v`:
- `public` and not final (`ACC_PUBLIC | ACC_SUPER`), extending `Object`;
- the interfaces in Knot's order: `IClassBytecodeProvider`, `IClassProvider`, `IClassTracker`, `IMixinService`,
  `ITransformerProvider`;
- the fields `static IMixinTransformer transformer` and `private final ReEntranceLock lock`;
- the public no-argument constructor, the same 39 public methods and the package-private `static getTransformer()`;
- no class or method annotations, no lambda, no inner class.

Decaf's work is done by `decaf.rt.mixin.impl.Service`'s static helpers, so the class declares nothing else. It
overrides none of `Object`'s members, as Knot's does not, so `toString` is `MixinServiceKnot@…`.

What a mod reaches, member by member:
- **Exact, and passed.**
  - `getClassProvider`, `getBytecodeProvider`, `getClassTracker` and `getTransformerProvider` return the service
    itself, as Knot's `return this`.
  - The constants: `getName` "Knot/Fabric", `isValid` true, `getSideName`, `getInitialPhase` PREINIT, the
    compatibility levels `JAVA_8`…`JAVA_25`, `getAuditTrail` null, `getFeatureValidator` `ALLOW_ALL`.
  - The collections of Knot's own classes: `getPlatformAgents` (`Collections.singletonList`), `getMixinContainers`,
    `getTransformers` and `getDelegatedTransformers` (`Collections.emptyList()`).
  - The no-ops `prepare`, `init`, `beginPhase`, `checkEnv`, `registerInvalidClass` and `addTransformerExclusion`;
    `getClassRestrictions` "".
- **Modelled.** `IClassProvider#findClass` is Knot's `getTargetClassLoader().loadClass(name)`, and with a flag
  `Class.forName(name, initialize, targetLoader)`. Knot's target loader is Decaf's mod class loader, so the boundary
  answers over the caller's loader (`Models.mixinFindClass`; it initializes as a mod's own `Class.forName` does here).
  The class is only handed to the mod. What the mod then does with it (a constructor, a method) is its own call, gated
  as any other. Mixin's own calls still go through `Service.findClass`, which loads only the mods' and the weaver's
  classes (H7 above). A Decaf name is refused either way. Both provider overloads refuse the Fabric
  `MixinLogger` name, including arrays. A caught lookup failure or a shim would give the wrong answer for
  `isInstance(service.getLogger(name))`. The same restriction applies to direct `Class.forName`, loader and
  `Lookup.findClass` lookups and to resolution of class and method descriptors. Any other provider receiver is
  counted.
- **Bytecode.** All three `getClassNode` overloads read mod classes through `Service.classBytes`. That common
  path refuses the service and logger by resource path, including dotted and internal names. The service's
  `getLogger` bytecode calls Decaf's `Service.logger` where Knot calls `MixinLogger.get`.
- **Counted.**
  - `findAgentClass`: Knot loads from its own app class path, which Decaf does not have. `getClassPath` too.
  - `isClassLoaded`: Knot asks its class loader; Decaf's owners only approximate it.
  - `offer` (it replaces Mixin's transformer), the re-entrance lock (a mod could hold Mixin's own), the primary
    container (Knot's is the loader jar's URI, Decaf's virtual), the advice provider and resources.
  - Knot's own `getClassBytes`, called on the class directly: Knot's are its transformed bytes.
  - `new MixinServiceKnot()` and `getTransformer()` are refused.

A call that names `MixinServiceKnot` as its owner (a mod that casts) gets the policy of the interface member it
implements (`Policy.mixinService`). The class counts as Decaf's runtime (`Policy.internal`): reflection on its members
is refused, its fields are denied, and a call that selects one of its methods gets the policy of the interface method
it implements (`Boundary.published`).

`getClass()` on the service passes: it answers the real class's name. What reflection sees of that `Class` beyond its
name and shape is Decaf's: declared members and their order, the loader, the protection domain, the package, the
module, the nest and resources. So every `java/lang/Class` member outside `Policy.serviceClassExact` (name, modifiers,
supertypes, kind predicates, `isInstance`/`cast`/`asSubclass`, annotations, `toString`) is a GUARD site. It runs as
written on other classes through a constant `guardWithTest` on the receiver, and counts on the service's.
`Method.invoke` checks the represented class on every invocation of these guarded instance methods, even when
the same reflected method was just called on a mod class. `Class.newInstance` keeps its separate constructor rule.
`getResource` and `getResourceAsStream` on the service class are counted in their model.

Re-review 2 B2/B3: every identity check reads the element class, because an array of a class shares its loader,
module and resources:
- `Boundary.isMixinServiceClass`, `runtimeDeclared` and `requireLocal`, and the Mixin-lookup owner checks, read
  `DecafNames.element(Class)`. So `arrayType()`, `MixinServiceKnot[].class` and `Array.newInstance(...).getClass()`
  are the service's class: their loader and resources count. A real-Mixin lookup target is never an array.
- `DecafNames.isDecafName` reads `element(String)`, so `[Ldecaf.rt.Bridge;` and `[[Ldecaf/rt/Bridge;` are Decaf
  names.

Decaf's runtime is parent-first in every loader a mod reaches. So each route that resolves a name refuses a Decaf
name, arrays included:
- the class provider;
- `Class.forName`;
- `ClassLoader#loadClass` and the protected `findSystemClass`, `findLoadedClass` and `findClass` (GUARDs on every
  JDK loader class, `Policy.classLoaderLookup`), on the mod's loader, a subclass of its own, or the parent's;
- `Lookup#findClass`;
- `MethodType.fromMethodDescriptorString` and `ClassDesc`/`MethodTypeDesc#resolveConstantDesc`, which resolve every
  class a descriptor names;
- the mod's own bytecode. A class entry (`ldc`, cast, `instanceof`, `new`, an array of any dimension, a catch type, a
  supertype, an owner), a method type constant or a member descriptor naming a Decaf class causes refusal at
  definition. `DecafNames.runtimeReference` reads the woven bytes, including field and method declarations whose
  descriptors can exist only as UTF-8 entries. A descriptor-shaped string literal alone is harmless. Only a class
  whose bytes contain `decaf/` is parsed. None of the settled pack's 88,005 classes do, nested jars included.

`ModClassLoader.isShim` is deliberately not canonicalised. An array of a shim class has only the JVM's own members
(`clone`, `length`), never host answers, so treating it as a shim would refuse `Item[]::clone`
(`class_identity_checks_read_the_element_class`).

One residual: a parent library's own
reflection runs unrewritten (`LibraryGen` treats these GUARDs as passing, as they did before). So a mod that hands the
service's class to, say, Guava's `TypeToken` or `Enums` sees what that library reads of it uncounted.

The logger stays Decaf's `decaf.rt.mixin.impl.Log`, Fabric's `MixinLogger` in behaviour (review r19 B2 above), with
`getClass` counted.

`new ClassReader(String)` reads the system class path and is refused. The boundary treats these owners like the
JDK's (`Policy.trusted`): a virtual site never runs a library method directly, and the link-time selection for
woven classes (`woven()`) never bypasses a counted library call. `MixinEnvironment` is final, so before this round a
`setOption` site would have taken that bypass.

**Narrowed from the brief, deliberately.** The brief asked to count `MixinService.getService` outright. Its answer is
an object, so the call would be refused (#705), and conditional-mixin's plugin, and with it moreculling's selection,
would stop. Counting what lies behind the service closes the same
surface. ASM `ClassWriter.getCommonSuperClass` and `CheckClassAdapter`'s verifier still load classes, without
initializing them, through the app loader, exactly as on Fabric.

**The parent class path** (`mixin_api_for_mods_is_gated`, `config_plugin_outside_the_mods_is_refused`). Decaf's
runtime shares the parent class path with Mixin. Before this round `getResourceAsStream("decaf/rt/Bridge.class")`
returned the bytes and `findAgentClass("decaf.rt.sandbox.Boundary", true)` initialized the class. Decaf's `Service`
now:
- refuses `decaf/` names in `getResourceAsStream`, in class-byte reads (`getClassNode`) and in `findAgentClass`.
  It normalizes the name first (dots and backslashes to `/`, `.` and empty segments dropped, `..` popped), so
  `java/../decaf/…`, `/decaf/…` and `decaf\rt\…` are refused too (`mixin_service_refuses_decaf_under_any_spelling`);
- answers a non-class resource from a config document, else from the mods' own jars (a refmap), else from Decaf's
  host (`Boundary.hostResource`). That is exactly what a mod's own `getResourceAsStream` gets from H6's model, so
  game assets and data match. It never answers from the parent class path. Class files are read as `classBytes`
  reads them, the bytes the JVM would load.
- loads in `findClass` only a class the mod loader defines itself, or one of the weaver's own (`org.spongepowered.`,
  `com.llamalad7.mixinextras.`; Fabric's builtin MixinExtras config names its plugin there). Every name Mixin loads there comes from a mod:
  a config's plugin, injection points and dynamic selectors, an `@At` class name, an error handler or a token
  provider. Mixin's trusted code then constructs the class, so on Knot a config naming
  `java.util.logging.FileHandler` as its plugin opens a log file in the host's home directory. Any other name is
  refused. A plugin failure is swallowed by Mixin but still stops selection, as above.

**Dispatch through a mod interface** (H6; `duck_interface_*`). `Rewrite` treated a call as PASS whenever its mod
owner declared the method, even an abstract one. With `class W extends Thread implements Startable`,
`((Startable) w).start()` selects `Thread.start` and ran it for real, Mixin or not. The same held for `File.exists`
and `createNewFile` on the host's file system, and for a ForkJoin `parallelStream`, through method references too.

Now a virtual or interface call (or method reference) whose resolved declaration is a mod's abstract method or
interface default, or a JDK interface's abstract method reached through a mod owner, links as a SELECT site, if
`GatedMembers` holds its name and descriptor. A private or static interface method runs as resolved and never
selects.

Per receiver class, the boundary finds the method Java selects (`Boundary.selected`):
- if the JDK declares it, the call gets that member's own action (`Thread.start` counts, `File.exists` is
  modelled), through the same site machinery as a direct call;
- a mod method, a PASS JDK method or a proxy's handler runs directly.

Up to four receiver classes get exact-class guards. Past them, one shared, inlinable direct target covers every
receiver class that runs the call directly.

**JVM selection** (adversarial round 2; `selection_follows_the_jvm_past_an_abstract_redeclaration`).
`Boundary.selected` follows JVMS 5.4.6: the superclass chain wins; otherwise the call selects the one
non-abstract method among the maximally specific superinterface methods. The first version took the first interface declaration it met, abstract or not. With
`class OrderBag implements PS, Collection<String>`, where the mod's unrelated `interface PS` declares an abstract
`Stream parallelStream()` (compiled after `OrderBag`), it found `PS`'s declaration, a mod method, and ran the call
directly. The JVM selects `Collection.parallelStream`'s default, so a real ForkJoin ran on the common pool with no
count. Now abstract candidates are skipped, and one shadowed by a subinterface's declaration is not maximally
specific. When the selected method is Decaf's own (the Mixin service a mod reaches through
`MixinService.getService()`), the call gets the policy of the library or JDK method it implements, the one the call
names, since a `decaf/rt` owner always refuses. If the JVM would see several (an
`IncompatibleClassChangeError`), a gated one among them gets its action.

**Calls owned by a JDK interface** (adversarial round 2; `jdk_interface_calls_get_the_selected_class_policy`).
`Future f = new RecursiveTask<>() {…}; f.get(300, MILLISECONDS)` names `Future#get`, which the policy passes, and
ran `ForkJoinTask.get` on the common pool. A JDK owner never selected, because the site is direct at a JDK member.
`GatedGen` now also emits the pairs where a JDK interface member passes but a constructible, extendable JDK class
implementing it selects a gated declaration (`INTERFACES`). Only those call sites become SELECT
(`GatedMembers.interfaceSelects`), in calls and method references; every other JDK-interface call stays direct.
On JDK 25 that is 12 pairs: eight on `Future` (via `ForkJoinTask`), `Closeable#close` (via `Socket`),
`AutoCloseable#close` (via `ThreadPoolExecutor`'s guarded `ExecutorService.close`), `Comparable#compareTo` (via
`Date`) and `Iterable#iterator` (via `SQLException`). A class counts only when a mod can build it or a subclass
(a constructor that passes), as in the library rule below. An object a mod never builds but gets from a PASS
factory, typed as a JDK interface, still runs the interface call directly.

`GatedMembers` is generated by `fixtures/GatedGen.java` on JDK 25. It walks every class in `jrt:/` without loading
any and covers each JDK type a mod can extend or implement: a public interface, or a public non-final, non-sealed
class with a public or protected constructor, in a package exported to everyone. From each such type and all its
supertypes it takes the concrete, non-private instance methods whose declaring class `Policy.direct` does not PASS.
With `--lib <jar>` (adversarial round 2) it covers the parent's game libraries too (sandbox.md, "Game libraries"),
including Mixin, MixinExtras and ASM, but only a library class a mod can build: one with a public or protected
constructor that passes. `Rewrite` refuses every other constructor call, so a mod subclass of netty's or Mixin's
internals never exists, and their members would only add SELECT sites (about 1,600 more pairs).

The set is stored as a sorted table of name/descriptor hashes packed into string constants (57 KB of class file;
a string switch over the pairs compiled to 867 KB). A collision only makes an ordinary call a SELECT site that
runs directly. `gated_members_cover_the_running_jdk` fails when a policy change gates a pair the set lacks;
`GatedGen --list` prints the pairs and `--why <name+desc>` the classes behind one.

Cost, from the h7b corpus harness (40 Fabric jars, H6 sites with kept targets): gated sites go from 5,321 to 6,935
on the client and from 5,350 to 6,997 on the server. Most of the new sites are erased generic `get(Object)`,
`getWidth()`/`getHeight()`, `getCount()`, `put(String, Object)` and `toString()` calls through mod interfaces.
Their names are gated because AWT/Swing, `javax.script`, JMX, attach and `RenderingHints` classes are extendable and
counted by default.

Dispatch, on agentbox (JDK 25.0.5, best of 5 rounds of 20M calls, 4 runs each), through a mod interface `get()`
that is gated against `grab()` that is not, on the same receivers:

| Site | Before | After |
|---|---|---|
| monomorphic `grab()` (ungated) | 0.93–0.98 ns | 0.90–1.06 ns |
| monomorphic `get()` (SELECT) | 0.93–1.01 ns | 0.86–1.01 ns |
| 8 receiver classes, `grab()` (ungated) | 16.1–16.5 ns | 15.8–16.4 ns |
| 8 receiver classes, `get()` (SELECT) | 15.9–16.2 ns | 4.6–5.1 ns |

A monomorphic SELECT site costs nothing measurable. A megamorphic one is faster than the plain itable call it
replaced, because the exact-class guards and the shared direct target inline where an itable stub does not.

Not covered: a call whose *owner* is a JDK interface (`Runnable r = w; r.run()`, `Future f = task; f.get()`) still
links as H6 always did, by the JDK interface's own policy. Gating those would make most collection and functional
calls SELECT sites. A mod class extending an extendable library class (`MixinServiceAbstract`) inherits its
concrete methods unchecked when called through a mod interface, because `GatedMembers` covers only the JDK; the
library classes with dangerous members have private constructors.

## Target classes

Corpus census of the 60 corpus jars (40 Fabric and 20 NeoForge, nested jars included). The tool is
`scratch/census/MixinCensus.java`, not committed. 59 jars declare mixins: 127 configs and 2,539 mixin classes. A
class with targets in several categories counts once per category. The census classifies in the same order as
`Configs.java` (below); the review round aligned the two, which moved one class out of "absent" into "game
library".

| Target | Mixin classes | Phase 1 |
|---|---|---|
| Own jar (root or nested) | 9 | **woven** |
| Another mod (cross-mod, #714) | 50 | **woven** |
| A mod not in the set (optional integration) | 42 | Mixin skips the target with a warning, as on Fabric |
| A game library the parent supplies (FancyMenu's `MixinSDLMouse` on LWJGL) | 1 | left out, target counted (phase 2b) |
| Fabric/NeoForge loader or API implementation, present or not (architectury, modernregsyncfix, moreculling, swinginglanterns, Bookshelf, Jade, lithostitched) | 10 | left to H5a |
| Game, common/server (`net.minecraft.*`, `com.mojang.*`) | 1,262 | left to H5a + hook tier |
| Game, client other than GUI | 836 | left to H5a + hook tier |
| Game, client GUI (`net.minecraft.client.gui.*`) | 318 | left to H5a + hook tier |
| Game, menus (`net.minecraft.world.inventory.*`, `*Menu`) | 12 | left to H5a + hook tier |

**Classification order** (`Configs.java`), per target of a mixin class:
1. **Ownership first.** A class a mod jar supplies is a mod class, even in a `net.minecraft` package.
2. **Game and loader names** (`net.minecraft.`, `com.mojang.`, `net.fabricmc.`) are the host's. A Fabric API class
   the shims lack is not an absent optional mod: the mixin stays with H5a.
3. **Parent classes** (shims, game libraries) are left to H5a. For a game library Knot would weave (everything but the
   JDK and log4j), the target counts: phase 2b.
4. **Absent** names are skipped by Mixin with a warning, as on Fabric for an optional integration.

**Client accessor proxies.** On the pinned Fabric 26.3 client surface, two static getters need Mixin's
accessor coprocessor even though their game targets remain in the parent loader. CreativeCore 2.14.25 lists
`ArgumentTypeInfosAccessor` in `creativecore.fabric.mixins.json`. Sodium 0.9.4 lists
`DebugScreenEntriesAccessor` in `sodium-common.mixins.json`. Filtering them out makes their own mixin packages
reject direct loads. `ClientMapAccessor` pins the two original interface digests. The loader checks the provider,
config and class ownership before passing each interface through normal Mixin selection, including plugin vetoes.

Mixin generates a static proxy calling a synthetic method that a parent shim cannot acquire. In those proxies
the loader routes that call to a counted read of `ArgumentTypeInfos.BY_CLASS` or `DebugScreenEntries.ENTRIES_BY_ID`.
The real fields are private static final maps with vanilla registrations. No populated map is available.
The first map operation refuses. Changed accessor bytes retain the ordinary filter.
`fabric_api_audit::client_accessor_proxies_count_the_actual_maps` takes the two original interfaces from
the 198 pack directory in `DECAF_CLIENT_MODS` and tests both original and changed targets.

**The same CreativeCore accessor on a dedicated server (P8, w1220).** `creativecore.fabric.mixins.json` lists the
accessor under `mixins`, so a 26.3 server selects it too, with the same pin. There the counted read of
`BY_CLASS` is wrapped in `decaf.rt.placeholder.ByClassWrites`, a placeholder that answers one operation. The facts, from
javap of the 26.3 server: `ArgumentTypeInfos.<clinit>` stores `Maps.newHashMap()` in the field, and vanilla
only `put`s into it and reads it. `HashMap.put` with a `Class` key decides by identity (`Class` overrides neither
`hashCode` nor `equals` and is not `Comparable`). It never throws and never reads the value. So the caller
always continues. The previous mapping depends on the host's map, so it is a counted placeholder
(`ArgumentTypeInfos#BY_CLASS.put`). That count also stands for the skipped write: no host model of `BY_CLASS`
exists, and Sunrise's command sync would need it live. Every other operation refuses, as does a use of the
previous mapping or a key that is not a `Class` (its `hashCode` and `equals` could run against unknown keys).
CreativeCore's `onInitialize` discards the previous mapping. The client keeps the plain counted read, because no
26.3 client jar was checked for the same initializer. The answer rests on vanilla's initializer, so it is given
only while no selected Mixin that may change `ArgumentTypeInfos` names it (`GameMixins.targeted`, which leaves
accessor-only Mixins such as CreativeCore's and Fabric API's out). With one, HotSpot can't know what map the
field holds (a redirected `Maps.newHashMap` could leave a `ConcurrentHashMap`, whose `put` of a null value
throws), so the plain counted read is handed back and every use refuses (P8 review P2-1). In the 198 pack only
those two accessors target the class. Tested by
`fabric_api_audit::server_accessor_proxy_counts_class_keyed_writes`, including the client run, changed bytes
and another Mixin on the class.

Phase 1 weaves 101 mixin classes, 4% of the corpus, in 25 jars. Before the review round the code also handed Mixin the
mixins that name a Fabric API class the shims lack (7 corpus mixins, by the review's count), taking those names for
absent optional mods; they are left to H5a now. That small share is expected: the corpus is mostly
game mixins. Phase 1's value is that mod targets are now **exact** instead of refused or counted, and that #714
becomes a correct answer. Grade movement on H8 is limited for the same reason (see
[Corpus parity](#corpus-parity)).

### Observing an omitted interface on HotSpot

The CLI reports `mixin.filtered_game_mixins`, keyed by mod ID and then mixin class, with a list of
binary target names. The embedded launcher carries the same map on `FabricStart` and writes it once
on the primary pack row as `filtered_game_mixins`. It includes nested providers. This records the
selected side's filtering decisions before plugin vetoes, plus game targets discovered in plugin
selection. A row does not prove a callback ran.

A parent shim lacks interfaces that Fabric would add before class definition. A JVM cast could
therefore throw a catchable `ClassCastException`, or a type test return false and silently select a
fallback. `GameMixins` indexes the declared interfaces, their parents, soft interfaces and interface
mixins by name before plugin execution. The index remains installed for live listeners. An observation
of a missing relationship raises a counted `Refused` naming the provider, mixin and target. The usual
stage guard also sees a swallowed refusal. Tests against a subclass see its base's missing interface,
while `getInterfaces` observes only the direct declarations on the class queried. Null operands,
unrelated types and existing assignability keep their ordinary behaviour.

The CLI and embedded fixture `filtered_game_interfaces_refuse_observations` covers an enum,
a server subclass and a level carrier. It exercises bytecode casts, tests, pattern switches, Class
queries, method references, reflection, handle conversions and typed array stores. The interpreter's
model of a game interface does not establish JVM interface identity on a parent shim.

### Game target categories

Game classes are never woven in phase 1, because a game class's body is a native into Decaf's host. The game itself
runs in Rust, so weaving the shim would change nothing the game executes. Each game-target mixin falls into one of
three classes:

### 1. Hook-routable

These are the plans the interpreter already answers exactly:
- `@Inject` (and `@ModifyReturnValue` at override sites) whose target and contract match a row of
  `GAME_HOOK_SITES` or `JAVA_TIER_SITES` (32 owner/method pairs);
- interface injection, `@Accessor` and `@Invoker` over host-modelled objects (`interface_mixins.rs`).

In the corpus:
- 96 of the 4,118 game-target injector members name a hook-site method (92 `@Inject`);
- 485 `@Accessor` and 84 `@Invoker` members target game classes.

**Phase 2 on HotSpot.** The handler has to run on HotSpot, but its mixin class can never be loaded directly. Let
Mixin do the merge against a **hook carrier**: a generated class with the target's method signatures (from the
shim facts). The mod's game-target mixins are applied to it, and the hook tier calls the carrier's woven method from
the host's firing point. Accessors and invokers on game classes can map onto the shim routes H3 already has
(the generated field accessors and method routes) once the shim instance implements the accessor interface. Until then,
these plans stay with the interpreter's routing, as today.

### 2. Component swap

For self-contained game components that a mod's mixin rewrites and that Sunrise drives through a narrow interface.
In practice these are mostly container menus (`AbstractContainerMenu` subclasses: `quickMoveStack`, `clicked`,
`stillValid`, slot layout) and their screens.

The swap works per component, only where a selected mod's mixin targets it:
1. read that class from the **player's own game jar** at runtime (never shipped, never uploaded; the rewrite cache
   stays on the player's machine);
2. define it in the mod loader in place of its shim, so its references to every other game class still resolve to
   shims;
3. apply the mods' mixins with the same Mixin instance;
4. route Sunrise's calls for that component to the Java instance, through H10's thin layer in `mod/`.

This duplicates game logic for each swapped class, so it scales badly if used widely. It is the java-mods design,
kept per component. Corpus pressure is 12 menu-targeting and 318 GUI-targeting mixin classes. The GUI targets are
client-side and wait on Decaf's client path.

### 2b. Game libraries (phase 2b)

Knot hands every class it loads to Mixin except the JDK's and log4j's, so on Fabric a mixin into Gson, Guava,
fastutil, netty, JOML or LWJGL weaves. FancyMenu's `MixinSDLMouse` (LWJGL) is a corpus example. Decaf's parent
loader defines those classes, so phase 1 leaves the mixin out and counts the target (`unwoven_library_targets`):
once at selection, and on every load through the mod loader.

Phase 2b weaves them: define the game libraries a selected mixin targets in a child loader that runs the weave,
the way the mod loader does, and keep the rest parent-first. The cost is a second copy of each woven library's
classes, and a library type identity split between the host's copy and the woven one wherever both are reachable,
so the woven copy must be the only one the mod set and the shims see.

### 3. Count or refuse

Everything else: world, entity, rendering and networking internals that Rust runs. That is most of the 1,262
common and 836 client classes, including 201 `@Overwrite` and 201 `@Redirect` members on common game classes.
- These stay with H5a's decisions.
- A mod class whose weave left such a mixin out counts on every load.
- A required config whose game target fails refuses, as the interpreter does.
- Nothing is approximated.

### State graph Mixins that change no answer

A selected Mixin on the classes a block's state graph is built from (`StateDefinition`,
`StateHolder`, `BlockState`, the `Property` classes) normally makes every graph answer count. Four
are recognised instead, because running them on the real game changed no answer Decaf gives:

| Mixin | Recognised when |
|---|---|
| ferritecore 9.0.0 `fastmap.FastMapStateHolderMixin` and `fastmap.StateDefinitionMixin` | both are applied for sure, with ferritecore's `StateHolderAccess` |
| ferritecore 9.0.0 `blockstatecache.BlockStateBaseMixin` | selected (`initCache` collision/face-sturdy deduplication; never mutates graph fields) |
| modernfix 5.27.21 `state_definition_construct.StateDefinitionMixin` | selected, with or without ferritecore |

Recognition is by content. The Mixin and every class its code runs must be the exact files that were
tested, no other class in the launch may name their private types, and any other Mixin on the same
class is still judged on its own. `crates/horizon-native-java/src/graph_mixins.rs` lists every
condition. The hashes are in `graph_mixins_26_3.tsv` beside it.

One answer does differ under ferritecore: `getValue` and its relatives allocate a fresh `Integer`
above 127 where vanilla reuses one instance. State-graph calls do not answer `getValue` (leaving it
counted), and captured `BlockStateProperties` integers all stay inside `Integer`'s `-128..=127`
cache (`captured_integers_stay_inside_the_integer_cache`).

Kiwi's `StateDefinitionBuilderMixin` is **not** recognised: when it applies, blocks with Kiwi
settings get extra properties. It applies only if a mod opts in to Kiwi's customization or the game
folder has a `kiwipacks` entry.

**A config plugin can also edit a graph class**, in `preApply` or `postApply`, with no Mixin showing
it. Every selected Mixin on a graph class therefore needs a plugin that provably edits nothing: none
at all, one whose two methods are empty, or modernfix's, which is pinned by hash. Anything else
counts.

To support a new version of one of these mods:

1. Run the comparison on real Fabric again with the new jar: every block's whole graph, with and
   without the Mixins, under every config value they read.
2. Update `GROUPS` in `tools/graph_mixin_pins.py` and run it with `--jars DIR`. It checks that every
   class the Mixins use is pinned, then writes the table.
3. Run it with `--check --pack` and the pack's jars, to find other classes that name their types.

## Parity per kind of mixin (for H8)

"Interpreter" means Decaf's interpreter as `hotspot-gamemodels-r20` left it (the production path: `prepare_jar` /
`run_prepared`, and `horizon-native-java --parity-facts` for the board's interpreter side). "HotSpot before" is
`origin/hotspot` with H5a. "HotSpot H7" is this branch.

**The interpreter applies no mixin injector to a mod class.** Until r20 this column said the bounded weaver wove own-jar
`@Inject`s. It does not on the production path: `plan_load_time_weave` / `with_woven_classes` /
`with_mixin_bridge_instances` and `execute_discovered_mixins` have no production caller, so a mod class ran its own
bytecode and nothing was counted (review19 item 6). Since r20 the first initialization of a mod class that a
selected mixin with an injector member targets anywhere in the pack is counted once per launch (`demo/T#<mixin za.mixins.json>()V`,
naming every config that targets it), or refused when one of those configs is `required`
(`Runtime::count_unapplied_mixins`, `class_init.rs`). Selection is `plan_load_time_weave`'s: the config's side,
and a config plugin's `shouldApplyMixin` (a rejected mixin is not counted; one the plugin accepts, or that the
interpreter cannot decide exactly, is). Every injector family counts, own-jar and cross-jar
(`pack_mixin_targets`, handed to each jar by `start_pack_interpreted`), including targets named by string and
nested or private classes. An injector member is any annotation in Mixin's `injection` package, `@Overwrite`,
or a MixinExtras injector. A mixin with none (accessors, invokers, `@Shadow`/`@Unique` members, added methods
and interfaces) is not counted: the interpreter merges those members into the target at run time
(`interface_mixins.rs`, `invoke_mixin_accessor`). Game targets stay on the hook tier.
**This is the end state.** The interpreter is frozen (HotSpot is the main line), so exact interpreter weaving
of mod-class targets will not be built; the count or refusal is the interpreter's answer.
`horizon-native-java/src/mixin_unapplied_tests.rs` pins it (own jar, string target, accessor-only, cross jar,
`required`, plugin veto).

| Kind (mod-class target) | Interpreter | HotSpot before | HotSpot H7 | Grade H8 should give |
|---|---|---|---|---|
| `@Inject` `HEAD`/`RETURN`/`TAIL`, non-cancellable | not applied: target counted at first initialization, refused if `required` (r20; before r20 nothing was counted) | load refused (own-jar weave target) | woven by Mixin | **HotSpot more correct** |
| Cancellable `@Inject` `HEAD` on a value-returning method | not applied: counted, or refused if `required` | load counted, original class runs | woven | **HotSpot more correct** |
| `@Redirect`, `@ModifyArg(s)`, `@ModifyVariable`, `@ModifyConstant`, `@Overwrite`, `INVOKE` anchors, slices | not applied: counted, or refused if `required` | counted | woven | **HotSpot more correct** |
| MixinExtras on mod classes (`@WrapOperation`, `@ModifyExpressionValue`, `@WrapMethod`…) | not applied: counted, or refused if `required` | counted | woven (host MixinExtras 0.5.5) | **HotSpot more correct** |
| `@Accessor`/`@Invoker` on mod classes | the interpreter runs the generated contract itself (`invoke_mixin_accessor`); a mixin with no injector member is not counted | refused (accessor owner) | woven | MATCH |
| Config plugin (`onLoad`, `shouldApplyMixin`) | runs on the interpreter heap; a mixin it rejects is not counted, one it accepts or cannot decide exactly is counted (or refused if `required`) | second Java initialization counted (`Main#<load>()V`) | runs once in the JVM, veto honoured; its interpreted state still counts while any mixin is left to H5a | **HotSpot more correct** |
| Cross-mod target (#714) | not applied: counted at the target's first initialization, refused if `required` (r20; before r20 silently wrong) | load counted | woven | **HotSpot more correct** |
| Weave Mixin rejects (`require` unmet, invalid mixin in a required config) | `RequiredMixinFailed`: first use counted or refused | counted or refused | refused + counted (`Mixin transformation of X failed`) | MATCH in kind (both refuse); HotSpot's reason is Mixin's own |
| Mixin with game and mod targets | game part via hooks, mod part as above | counted | mod target counted on every load | MATCH (both count) |
| Game targets | hook tier / interface mixins / counted | H5a | H5a (unchanged) | unchanged |

`tests/mixin.rs` pins each HotSpot H7 cell on generated jars compiled against the real sponge-mixin jar:
- `own_jar_injectors_weave_on_hotspot`: `@Inject` HEAD/RETURN, cancellable `@Inject`, `@Redirect`, `@ModifyArg`,
  `@Overwrite`, `@Accessor` get/set, `@Invoker`;
- `cross_mod_target_weaves_on_hotspot`: sibling root and nested jar;
- `config_plugin_runs_once_in_the_jvm`;
- `rejected_weave_refuses_and_counts_the_load`;
- `plugin_inside_its_mixin_package_loads`;
- `failing_config_plugin_stops_the_launch` and
  `refusal_mixin_swallows_while_loading_a_plugin_stops_the_launch`;
- `mixin_with_a_game_target_is_left_to_h5a_and_counted`;
- `rewrite_cache_key_includes_the_weave`.

The review rounds added one test per finding: early loads (`early_load_of_a_left_out_target_refuses_when_required`,
`early_load_of_a_woven_target_follows_mixin`), `library_target_is_counted`, `mod_class_in_a_game_package_weaves`,
`missing_fabric_api_target_is_left_to_h5a`, MixinExtras (`bundled_newer_mixinextras_refuses`,
`mixinextras_config_takes_its_mod_id_place`, `mixinextras_breaks_range_refuses`),
`plugin_decision_from_a_counted_call_counts_the_targets`, `a_counted_load_during_selection_counts_the_targets`,
`plugin_get_mixins_targets_are_kept`, `late_config_from_a_plugin_onload_is_part_of_the_selection`,
`late_config_from_an_entrypoint_is_read_before_the_next_rewrite`, `cross_mod_injection_order_ignores_jar_order`,
`broken_shadow_follows_required`, `injected_body_is_sandboxed_like_mod_code`, and the cache and hierarchy set
(`rewrite_cache_follows_the_mixin_jar`, `rewrite_cache_never_serves_another_weave`,
`rewrite_cache_follows_a_plugin_that_changes_its_answer`, `warm_launches_hit_for_a_jar_whose_rewrites_read_a_weave`,
`h6_sees_the_woven_hierarchy`, `reader_rewritten_before_its_mixin_target_fails_closed`,
`invokespecial_to_a_mixin_added_default_counts`, `method_references_to_a_mixin_added_default_count`,
`bound_method_reference_to_an_inherited_method_links`).

`tests/fabric_entrypoints.rs` still pins the H5a answers without Mixin, including #714's interpreter answer.

## Memory and startup at 200 mods

`scripts/mixin_scale.py` generates 200 synthetic Fabric mods and launches all of them in one `decaf-hotspot run`, in
two variants:
- **plain:** each mod has a target class, ten filler classes and an entrypoint that calls them. There are no
  mixin configs, so Mixin never boots.
- **woven:** the same mods, each with one config holding three injectors on its own target (cancellable `@Inject`,
  `@ModifyArg`, `@Redirect`) and an `@Accessor`. Every fourth mod also injects into the previous mod's target.
  That gives 449 mixins in 201 configs (the host's MixinExtras config included), and 200 woven classes.

These numbers are from phase 1 at f92b86905. The review round adds two native counter reads per woven class and a
set lookup per `loadClass`; it was not re-measured.

Setup:
- agentbox standard-4 (4 vCPU), release build;
- `-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m`;
- H6's rewrite cache off, so both variants pay the full rewrite;
- median of 3 runs, variants alternated.

| Variant | Decaf seed | Load + entrypoints | Total | RSS after entrypoints |
|---|---|---|---|---|
| plain | 110 ms | 1,418 ms | 1,625 ms | 145.8 MiB |
| woven | 221 ms | 4,200 ms | 4,519 ms | 190.2 MiB |
| **cost of weaving** | +111 ms | **+2.78 s** | **+2.89 s** | **+44.4 MiB** |

The probe ran on this branch before the final failure-model fixes. Those add two reads of H6's refusal counter per
woven class, and nothing on the success path besides. All six runs were `ran-clean`, with no counted calls. Every woven run reported 200 woven classes and no failed
transformations. Reproduce in agentbox after `. crates/decaf-hotspot/scripts/build.sh`:

```sh
python3 crates/decaf-hotspot/scripts/mixin_scale.py "$BIN" "$CP_FABRIC" "$SPIKE/facts/fabric.txt" \
    scratch/mixin-scale --mods 200 --runs 3
```

How to read the numbers:
- **Startup.** About 2.8 s, or roughly 6 ms per mixin, or 14 ms per woven class. This is not split further. It
  covers:
  - Mixin's boot;
  - preparing every config, which reads and parses each mixin class with ASM;
  - the 200 transformations;
  - running Mixin's own code cold.

  The 111 ms in the seed column is the interpreter-side planning that H5a already did. It does not come from the JVM.
- **Memory.** About 44 MiB RSS. This is Mixin's and ASM's classes, plus Mixin's `ClassInfo` cache and the prepared
  mixin trees, which stay alive while the JVM runs.
- **Real packs.** The corpus has about 1.7 phase-1 mixin classes per jar that declares mixins. This probe has
  2.2 per mod, so phase 1 at 200 real mods should cost about the same.
  - Game-target mixins are filtered out before Mixin sees them. They cost one `java.lang.classfile` parse each in
    `Configs`, and nothing in Mixin.
  - Phase 2 hook carriers and phase 3 component swaps will add their own transforms on top.
- **Not measured.**
  - The split between Mixin's boot and the per-class cost.
  - Caching woven bytes across launches. Today only H6's rewrite of them is cached. A woven-bytes cache keyed by
    (class bytes, every config, every mixin class and the Mixin build) is the obvious next cut, and belongs to H9.
- **Size.** The Mixin runtime adds 2.53 MiB of jars to the parent class path.

## Corpus parity

H8's full board: 70 jars (40 Fabric, 20 NeoForge, 10 NeoForge oracle), 3 runs each, `tools/hotspot_parity.py
--agentbox` in a private sandbox. The baseline is the branch's base, `origin/hotspot` 4dc8aef40 (H6's startup work
and H3's static-field guard), run the same way the same day.

| Grade | `origin/hotspot` 4dc8aef40 | this branch |
|---|---|---|
| MATCH | 23 | 22 |
| HOTSPOT_BETTER | 0 | 0 |
| HOTSPOT_UNVERIFIED | 9 | 9 |
| HOTSPOT_WORSE | 9 | 10 |
| NOT_REACHED | 2 | 2 |
| DIVERGENT | 26 | 26 |
| INTERPRETER_CENSUS_BUG | 1 | 1 |

All movement is in the Fabric half; no NeoForge or oracle jar changed (Mixin does not run there yet). One grade
moved, and two other HotSpot answers changed without a grade change:

- **CrashAssistant: MATCH → HOTSPOT_WORSE.** Its config plugin's `onLoad` now runs in the JVM, as on Fabric, and
  reads `FabricLoader.getLaunchArguments`. That is a counted `String[]`, which H2's placeholder decision refuses at
  return, so config selection fails and the launch is refused with that reason. Before, only the interpreter ran
  the plugin, counted the call and continued.
  - The HotSpot answer is honest: Decaf has no array to give.
  - The grade returns when H2 answers or models `getLaunchArguments`.
  - The interpreter still runs the plugin as well, so its `System#setProperty` is counted twice (open item).
- **entityculling (HOTSPOT_WORSE).** Its `DebugScreenEntriesAccessor` targets a game GUI class, so Mixin is not
  given it.
  - Before, the direct load was allowed and the unwoven invoker body threw `AssertionError`.
  - Now Mixin refuses the load as a mixin-package class (`IllegalClassLoadError`), and the load is counted.
  - Both answers are wrong for Fabric, and the new one says so. Phase 2's shim accessors are the fix.
- **sodium (DIVERGENT).** Its plugin's `onLoad` reads its config file. H6 refuses `FileInputStream` for mod code, so
  selection fails there instead of at the later Fabric API entrypoint. H6 has no answer yet for config-file reads
  from plugins; the interpreter models them.

The review round's fixes (early-load refusal, library targets, `net.fabricmc` classification, counted-call deltas,
MixinExtras resolution, woven hierarchy for H6) moved no corpus answer: each corpus jar they touch stops earlier for
another reason. Lithium (`depends mixinextras >=0.5.5`) would now be refused for its MixinExtras range, but Decaf's
resolver already refuses it first; FancyMenu's `MixinSDLMouse` (LWJGL) is the corpus's one library target, and
FancyMenu stops before its entrypoint. Collective, which moved on the earlier 3abc65f73 board, now stops at H3's
counted static field read on both sides.

No jar moved to HOTSPOT_BETTER. As the census predicts, the corpus's mod-class mixins sit in jars whose launches stop
for other reasons first: game-target counts, shim gaps and H2 refusals. The parity cells above stay pinned by
`tests/mixin.rs` until those clear.

## Skipping the bootstrap: tried and rejected (`hotspot-floor`)

The idea (optimisation-plan item #8): leave `MixinBootstrap.init()` unrun when no config can make Mixin do anything
(`woven == 0`, no plugin), and boot it lazily the moment a mod could tell. It saves about 120 ms and 3 MiB of metaspace
at ten mods, 4-6 MiB RSS and 85-210 ms total on a pack with no plugin. **It was built, reviewed twice, and removed:
Mixin boots exactly as before.** Skipping is only honest if a skipped bootstrap answers every call as an eager one
would, and the surface through which a mod can reach a booted-or-not Mixin is not enumerable cheaply. Each review round
found more routes; each is a divergence the eager and lazy launches disagreed on:

- **Round 1.** Parent-loader handles that bypass `FabricClassLoader.lookUp`: `Class.getClassLoader()` of a parent class
  then `loadClass("org.spongepowered...")`, the same through `Module`, `ProtectionDomain`, the thread's context loader
  and `MethodHandles.Lookup.in`; a `ClassLoader` subclass with no parent (its parent is the application loader);
  loading an unpatched `ExtensionClassExporter` first, which made a later boot fail with a duplicate class definition.
  Config keys that run mod code during selection (`plugin`, `injectors.injectionPoints`, `dynamicSelectors`,
  `refmapWrapper`), malformed fields Mixin's Gson refuses, a trailing dot in `package`, a failed late boot that stopped
  refusing.
- **Round 2.** The loader-handle hooks were mod-site rewrites (`Policy.handleHook`), so reflection
  (`Class.class.getMethod("getClassLoader").invoke(...)`), `MethodHandles` `findVirtual`/`unreflect` and inherited or
  SELECT dispatch bypassed them; parent-library members that return a loader (log4j `StackLocatorUtil`, `ProviderUtil`,
  reached by reflection); `MethodType.fromMethodDescriptorString(desc, null).returnType()`, which loads a Mixin class
  from the application loader with no handle at all; a `ClassLoader` subclass with `super(null)` and
  `findSystemClass(name)`; ASM's `ClassWriter` (`COMPUTE_FRAMES`), `SimpleVerifier.merge` and
  `CheckClassAdapter.verify`, which load the unpatched `ExtensionClassExporter` into the application loader so that the
  later boot refuses where an eager one succeeds; a `minVersion` part of 32768..99999 that the allow-list passed and
  `VersionNumber.parse` rejects; a `refmap` naming a `decaf/` path, which eager refuses via `Reads.refuseDecaf`.
- **Gating `Class.getClassLoader` in `Policy.direct`** (to close the first set) counted 293 more parent-library members
  (every library member that reaches one) and moved the parity board by 36 jars.

**Conclusion.** The application loader can reach Mixin by name from the JDK (`MethodType`, `ClassLoader.findSystemClass`,
ASM), from the parent libraries and from reflection over any of them, none of which passes through the mod loader. A
complete set of boot triggers is not a bounded list, and a default that is silently wrong on a path nobody listed is
worse than the 120 ms. Config-key semantics are a second, equally open surface (Mixin's selection reads keys the
allow-list must track version by version). Do not retry this without a way to make Mixin's classes unreachable from the
application loader until booted (a separate loader for the Mixin jars), which would also remove the need to enumerate
routes. Mixin is booted in `MixinWeaver.open` as before.

## NeoForge

`loader/neoforge.rs` has no mixin handling yet. Its loads go through the same `ModClassLoader.findClass` hook.
Phase 2 for NeoForge:
- open `Weaving` from `NeoForgeClassLoader` with the `[[mixins]] config=` entries of each `neoforge.mods.toml`;
- set compatibility from FML's rules instead of `fabric-compat`.

GlitchCore and Biomes O' Plenty need this: their mixins target their own classes.

## Open items

- **Phase 2.** Hook carriers for hook-routable game mixins, and accessor/invoker mixins on shim instances.
- **Phase 3.** Component swap for menus, behind H10.
- **NeoForge weaving** (above).
- **Phase 2b.** Weave mixins into parent-loaded game libraries (Gson, LWJGL…), above.
- **Newer MixinExtras.** A mod set that resolves a newer MixinExtras is refused today. Running it needs the
  selected copy on the parent class path, chosen before the JVM starts, which the shared-JVM embedded launch rules
  out for now.
- **H6 hierarchy, early readers.** A class rewritten before a mixin target it calls is woven counts a call that the
  woven class would answer from a JDK default method, where the same reader rewritten later models it. Both are
  honest; making the early one exact needs the weave's effect on the hierarchy before the target loads (Mixin's
  `ClassInfo` of the kept mixins' interfaces, or weaving targets eagerly). The cache may serve either rewrite to a
  launch with the same weave context.
- **Interpreted plugins.** Stop running config plugins on the interpreter once HotSpot owns them. Today their host
  calls are seen twice.
- **Config-file reads in plugins.** Plugins that read their config file in `onLoad` (sodium) need H6 to answer
  config-file reads the way the interpreter models them.
- **Arrays from counted calls.** H2's array placeholders (CrashAssistant's `getLaunchArguments`).
- **Lithium.** The real loader answers Lithium's `mixinextras` dependency with its own 0.5.5; Lithium reaches its
  Mixin config plugin on HotSpot ([fabric.md](fabric.md)).
- **Non-builtin Mixin extensions vs H5a (B1 follow-up).** MixinSquared (`ExtensionCancelApplication`,
  `ExtensionAnnotationAdjust`) and mixinconstraints (`ConstraintsMixinExtension`) mutate
  `TargetClassContext.mixins` and `MixinInfo$State.classNode` inside real Mixin's `preApply`. Because game-target
  mixins are routed to H5a (`configs.excluded` / `left_to_h5a > 0`) rather than real Mixin, H5a never observes those
  cancellations or annotation/member edits (e.g. DABR's `DABRMixinCanceller` cancelling Equipment Compare's
  `KeyMappingMixin`). Today `MixinWeaver` counts once per launch
  (`org/spongepowered/asm/mixin/transformer/ext/Extensions#preApply(Mixin extension may cancel or adjust mixins H5a applies)V`)
  whenever any non-builtin `IExtension` is present in `Extensions` and `left_to_h5a > 0`, so such a launch never
  reports `ran-clean`. The exact follow-up fix is for H5a to take its game-target mixin set from real Mixin after
  extensions have run (not built yet).
