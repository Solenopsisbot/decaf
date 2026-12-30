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
| Mixin, ASM and MixinExtras versions and bytes | Mixin receives mixins whose targets are all mod (or absent) classes, plus the two [client accessor proxies](#target-classes), and under M1 every other listed mixin on this side for ask-only selection. Everything else in the config is unchanged: package, plugin, refmap, priority, `required`, injector defaults. **Consequence:** a plugin's `acceptTargets` sees the reduced target set; while any mixin is excluded (`configs.excluded > 0`), any plugin whose `acceptTargets` is not provably empty (`[RETURN]`) is marked uncertain and `IMixinConfig.getTargets()` counts. |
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

**Asking, the way Fabric does.** `Decisions` defines three edited classes of sponge-mixin 0.17.5 before Mixin loads
them (pinned by sha256, as `MixinNodes` defines its own; on any other build nothing is edited and Decaf keeps
serving only what it weaves):
- `MixinInfo.parseTargets` hands the declared targets, the ones the plugin kept in `readDeclaredTargets`, to
  `Decisions.declared` before resolving them. For a mixin Decaf leaves out of the weave it answers an empty list:
  Mixin resolves none of its targets and never applies it, exactly as when it was not served.
- `PluginHandle`'s constructor makes the plugin instance through `Decisions.construct`, so its constructor runs
  inside the plugin's window (below), and wraps `onLoad`, `getRefMapperConfig`, `getMixins`, and `shouldApplyMixin`
  so `Decisions.failedCallbacks` records the plugin even if Mixin catches the exception.
  Mixin iterates the result of `getMixins` while preparing companions. Each list or iterator
  operation runs in the returning plugin's window. Delegating to the original iterator preserves
  the order of lazy reads, null entries, exceptions and Mixin's work between reads.
- `MixinProcessor.prepareConfigs` records normal completion of `MixinConfig.prepare` and `MixinConfig.postInitialise`
  for each config instance. Mixin sets `prepared` before it processes the mixins. A config must finish
  both phases before Decaf can trust its plugin.
- `PluginHandle.shouldApplyMixin` asks the plugin through `Decisions.ask`. For a mixin served only to ask, a Decaf
  refusal while the plugin answers (thrown out of it, or caught by the plugin) makes that answer unknown instead
  of failing the selection, as it does for a mixin Decaf weaves: before M1 the plugin was never asked about it.
  The mixin keeps every listed target, the plugin's verdict is unknown, the selection ignores exactly those
  refusals (each still counts in the verdict) and counts (`selectionCounted`), and Mixin is told "apply", which
  for an ask-only mixin resolves nothing (`refused_ask_about_a_left_out_mixin_keeps_every_target`).

With the edits in place, `Configs` serves every listed mixin on this side, including pluginless
configs. Initial ownership comes from the annotation. Before Mixin resolves targets, `Configs.route`
checks the actual remapped names for an unambiguous listing with supported compatibility. A soft
game name mapped to a mod class can therefore weave. A parent library or game target still goes
through the filtered path. An unsupported or mixed listing stays guarded on its effective targets.

**Trusting the answer.** A plugin decides from its code and its inputs, and every host answer Decaf gives is exact
under the declared launch or counted. So a decision is known exactly when no count or shrunk input fed it. `PluginCalls` brackets
every plugin callback and plugin class load (`ModThreads.pushPluginOrigin`/`loadPluginClass`, and the
constructor above); while `start()` selects, `Decisions.Window` attributes each count to the window it falls in.
Decaf resolves parent config paths from the mod jars after stripping leading slashes. Mods that
share a parent chain contribute to the attribution of each ancestor's plugin. Even without a known
mod ID, a plugin's static initializer runs inside its window.

A plugin's decisions are unknown when:
- the edits are not installed;
- any count fell outside every plugin window during selection (all plugins unknown);
- its own window counted (including a request for shim/missing game-class or absent Fabric Loader
  internal class bytes via `getClassNode` or `Class`/`ClassLoader` resource lookups, a lookup via
  `Class.forName`/`findClass`/`loadClass`/`Lookup.findClass`, direct bytecode resolution failing
  in `ModClassLoader.loadClass`, descriptor resolution via `MethodType.fromMethodDescriptorString`
  or `ClassDesc`/`MethodTypeDesc`/`EnumDesc.resolveConstantDesc`, reflective shape/loader
  inspection on shimmed game class literals through direct calls or method handles, or library
  reflection helpers reading shimmed game classes. Decaf checks class names before single and
  bulk library lookups, so a thrown exception or null result still counts. These checks leave
  file state intact and attribute the count to the calling plugin);
- `PluginHandle.<init>` caught an initialization failure and dropped the declared plugin to `null`,
  or Mixin caught and swallowed an exception from `onLoad`, `getRefMapperConfig`, `getMixins`,
  `shouldApplyMixin`, `prepare`, or `postInitialise`;
- Decaf refused something while it answered about a mixin served only to ask (above);
- Decaf left mixins out (`configs.excluded > 0`) and the plugin's `acceptTargets` is not provably
  empty (`[RETURN]`), because `myTargets`/`otherTargets` omit left-out mixins' targets
  (`IMixinConfig.getTargets()` also counts in the same case; when `configs.excluded == 0`, targets
  removed from `myTargets` by `acceptTargets` are subtracted from the handed-over selection via
  `MixinConfig.mixinMapping`);
- it shares a jar with a plugin whose window counted, failed to initialize, was refused, or saw
  shrunk `acceptTargets`.
  A plugin's jars are its class's jar, its superclasses' (a library base plugin's statics are
  shared by every subclass: c2me's modules) and the jars of the mod classes its windows loaded first.

One count is not an input: `Properties.store` into a model file (`PluginCalls.effectOnly`). It answers nothing, and
what it leaves unknown is one file's date line, which nothing can observe without a read that counts in its own
window. packetfixer's and vmp's plugins save their configs this way. The launch still counts the store; the
plugin's decisions and the selection do not depend on it (`a_store_no_plugin_reads_back_taints_nothing`).

**IMBlocker's exact initializer.** IMBlocker 7.3.4's plugin fills its companion list from JNA's platform checks,
the client's protocol version and the mod ids. With the pinned JNA and `--fabric-client-version-jar`, its windows
count five calls: two platform checks, the `version.json` lookup, the parse and the integer read. Each alone makes
the selection global. `Decisions.settleExact` leaves them out of the plugin's decisions, all or none, when:

- the windows counted exactly the calls that reported Fabric's answer (`PluginCalls.exact`), including one whole read
  of the pinned client's own `version.json`;
- Mixin consumed the companion list as the initializer left it;
- no Mixin of the launch may target `DetectedVersion` or `GsonHelper`. Fabric loads those two game classes during
  that read, before any config is prepared, and Mixin rejects a target that is already loaded. An unreadable
  Mixin counts as one.

The launch still counts and reports the five calls, and `plugin_decisions.exact` names the plugin. A `version.json`
from a mod, a failed parse, any other count or a failed initializer leaves the selection global.

**Lattice's version read.** Lattice 2.2.0's plugin reads `world_version` from `/version.json` on its first
`shouldApplyMixin`. Decaf folds that read and counts it as `<versionResourceEffects>`. The count leaves the files
known only in the plugin's own selection window, when `--fabric-client-version-jar` and an install view show that
the file is the pinned client's and the parent serves the pinned Gson 2.14.0 unshadowed. Decaf takes the client jar
only beside IMBlocker 7.3.4, so Lattice without it keeps the ordinary mark. The count stays an input of the
plugin's decisions either way (`lattice_reading_the_client_version_keeps_the_files_known`).

modernfix's plugin stays unknown on the 198, from one call: `Files.exists` of
`<user.home>/.minecraft/global/modernfix-global-mixins.properties`, whose entries would override its options. The
file is outside the game directory, in the launching user's home, and the declared launch records nothing about
that directory's contents, so either answer would be a guess. A launch input that declares the file (or its
absence) would settle it; the island class it blocks is `ExtraCodecs$TagOrElementLocation`.
Ksyxis' `KPlugin` also stays unknown because its `shouldApplyMixin` reads game-class bytecode via
`IClassBytecodeProvider.getClassNode(target, ...)`, which Decaf can only answer from a shim or miss.

The residual is a plugin that reads a static of a class an untainted window loaded earlier, which a counted window
of a plugin from an unrelated jar then wrote; it is the same shape as the plugin-state residual above.

**Settling.** Decaf records normal return from `parseTargets` for each `MixinInfo`.
An optional config can swallow a target type error before Mixin publishes any resolved names.
This leaves the entire declaration uncertain, including any targets it visited before the error.
A successful parse can resolve no classes after a veto, an intentional `askOnly` filter or an
absent optional target. Those cases need no validation membership.

For every mixin that resolved classes, including companions, Decaf checks the identity of its
`MixinInfo` against the final members of configs that finished both phases. A missing member
leaves the decision uncertain even if `postInitialise` returned normally. For validated members,
Decaf checks for early mod class loads only on mappings that survived `acceptTargets`.
A surviving target loaded too early cannot receive its weave. Loading a removed target
preserves the trusted removal and any remaining mappings.

`Configs.settle` gives each known listing, including pluginless ones, the targets Mixin declared
and rebuilds what the left-out mixins fed: `unwoven`, `unwovenRequired`, `unwovenParents`,
`filteredGame`, `missing` (then `GameMixins.install`), the audit rows (a mixin with no target left leaves them)
and `GameMixins.settle`, which drops the targets only a declined mixin named. That is the one time those sets
shrink; an answer read before it was the conservative one. A settled mixin's game-file hooks use Mixin's own
declared targets, already remapped, instead of the refmap remap of its string targets. A mixin whose plugin is
unknown keeps every listed target. Woven mixins were always Mixin's own selection (`readSelection`); a count during
selection makes uncertain the candidates of the plugins it is attributed to ("Counts during selection, per plugin").

**Counts during selection, per plugin.** Before M1 any count while Mixin selected made every class any kept mixin
may target uncertain (`selection_counted`), and the I1/I2 island closed on it in every real launch. The windows
above attribute each count, so taint makes uncertain only the targets of mixins a tainted plugin controls
(`MixinWeaver.selectionTaint`): its configs' listed mixins (their mod targets before it answered) and every mixin
Mixin selected in those configs, its `getMixins` companions included. A plugin is tainted when its own window
counted, failed to initialize (`getPlugin() == null`), Decaf refused while it answered an ask-only
question, its `acceptTargets` is non-empty while `configs.excluded > 0`, or it shares a jar with
one of those (`Decisions.tainted`, the same jars as above). Every class is still uncertain, as before, when taint
cannot be attributed (`selection_global` in the report says why):
- a count outside every plugin window (Mixin's own code, a load no plugin made);
- a counted call of a Mixin or MixinExtras state-mutating member (`Boundary.count` reports every count to `PluginCalls`):
  it acts on the one Mixin every config shares, an option write for example (pure read-only Mixin queries
  such as `IMixinConfig#getTargets`, `IClassBytecodeProvider#getClassNode`, and `IClassProvider#findClass`
  attribute only to the calling plugin's window);
- a config Mixin did not hold when selection started, one a mod added with `Mixins.addConfiguration` during
  selection or afterwards (from `preLaunch` or any entrypoint, whether or not anything was counted and
  whether or not a later class load triggers `reselect()`). A served config's `"parent"` is not one of these:
  Mixin registers it together with the config, from its JSON (every c2me config names `c2me.mixins.json`).
- a tainted plugin whose `getMixins` is not constantly null (its own body or the inherited default),
  or whose `getRefMapperConfig` is not provably constant (constantly null, or a pure constant string
  literal when the plugin completed `onSelect` cleanly) while it owns any `@Mixin(targets = "...")`
  soft-target mixin: on Fabric it might name companions or remap soft targets to classes this run
  never saw. Every tainted plugin on the 198 server and early launches answers a constant null
  `getMixins` and a constant `getRefMapperConfig` (`ModernFixMixinPlugin` returns the constant
  literal `"modernfix.refmap.json"` after a clean `onSelect`); on the 198 client launch,
  `IMBlockerMixinPlugin` fails `<clinit>` (`getPlugin() == null`) and has a dynamic `getMixins()`,
  so client fails closed globally.

Even a complete inventory of a failed plugin's mixin package would bound only its direct
companions. In `failed_companion_changes_another_plugins_selection`, the package contains
one mixin targeting `demo.Target`. Removing an initialization dependency leaves both plugin
jars unchanged. A second plugin tries to construct the first class during `shouldApplyMixin`,
catches `NoClassDefFoundError` and declines a mixin targeting `other.Target`. The JVM remembers
the earlier failure. The second window can observe it without a first load or a counted call.
The global guard keeps that decline uncertain even on a warm launch.

`imblocker_failed_initialization_is_visible_to_another_plugin` adds the same observer to a
reduced production client with IMBlocker 7.3.4 and Fabric API. Set `DECAF_IMBLOCKER_JAR`,
`DECAF_FABRIC_API_JAR` and `DECAF_GRAPH_SHIMS` (with adjacent `facts.txt`) to run it.
The observer is a fixture. Narrowing coverage for a pack also needs evidence about which
selection participants can observe the changed initialization and their possible effects.

That failure is the first of two. The plugin needs JNA for its platform checks, then the
client's protocol version for its companion list. `imblocker_platform_checks_run_and_stay_uncertain`
adds JNA 5.17.0 (`DECAF_JNA_JAR`) to the parent class path. The plugin then finishes, but the
checks count, so the selection stays globally uncertain (sandbox.md, "JNA's platform checks").
With `DECAF_FABRIC_CLIENT_JAR` as well it supplies the client's version, and the plugin's decisions
become known ("IMBlocker's exact initializer" above).
`imblocker_client_config_asks_the_platform` adds Cloth Config 26.3.161 (`DECAF_CLOTH_CONFIG_JAR`) and
runs IMBlocker's client initializer after that selection. It needs all the inputs above.

Before enabling load fast paths, Decaf builds the host rows and installs the corresponding
load guards. An unreadable declaration, including an optional missing class or companion,
makes the selection global and revokes earlier known rows in that same handover. Late
configuration invalidates the initial snapshot. Downstream selection caches must invalidate
older evidence and preserve config order, loader ownership, effective remaps, plugin health,
consumed companions, final validated membership and target removals. A successful phase
return alone cannot establish membership.

Under global uncertainty or after a late selection, every mod class load and every load of a
parent library class that Knot would transform counts. No package qualifies as untouched while
selection is uncertain globally or configs remain unvisited. An unreadable remap makes selection
globally uncertain, but Decaf still collects the remaining targets. A declined, remapped parent
library target that Knot would transform counts at selection even if no mod loads it directly.

**Asking about one class or the whole launch.** `HostContext::mixin_selection(class)` and
`HostContext::launch_mixin_selection()` (`horizon-native-java`, `hotspot_api`; from a native,
`s.backend.model_context().mixin_selection(..)` / `launch_mixin_selection()`) answer alone without
asking the JVM (`Weaving.selectionUncertain`):
- `mixin_selection(class) -> Option<ClassMixinSelection>` returns `None` only before a launch installs
  its selection (or after `clear_launch_mixin_decisions`). A launch with zero Mixin configs installs an
  empty certain selection (`mixins: []`, `certain: true`, `complete: true`), not `None`.
- `ClassMixinSelection { mixins: Vec<SelectedMixin>, certain: bool, complete: bool }`: `complete` is
  `false` when `all_uncertain` is set or `class` is in `uncertain_targets` (even with zero mixin rows);
  `certain` is `complete && mixins.iter().all(|m| m.certain)`.
- `launch_mixin_selection() -> Option<MixinSelection>` carries `by_target`, `all_uncertain`, and
  `uncertain_targets` (plus `for_class`, `is_certain`, `is_complete`, `uncertain_targets_without_rows`,
  `by_mixin`), serving whole-launch consumers (P1b/P3 `mixin::game::install`) and per-class callers
  (I2, P3 `blocks/selected.rs`) from one unified type.

It covers every mixin Mixin selected: plugin configs, plugin-less configs, `getMixins` companions,
late-added configs (marked uncertain on `reselect()` and immediately upon `Mixins.addConfiguration`),
and left-out game mixins as well as woven mod mixins. Nothing is asked again at query time, rows
(sorted by internal name) do not depend on what the launch weaves or on a warm cache, and an input
that changes a plugin's decision changes them (`the_hosts_selection_is_the_same_cold_and_warm`).
`run --mixin-selection CLASS,...` (or `--mixin-selection "*"` for every target in `by_target`)
reports them under `mixin.host_index.selection` (or `mixin_host_index` for 0-config launches).

It is the one selection every host proof about a game class reads. The captured-value gates
(`game_mixin_gate.rs`, installed by `decaf-hotspot`'s `mixin/game.rs` once `Entrypoints.open` returned) hold a
summary of each Mixin it lists, and the block rules (`hotspot_api/blocks/selected.rs`) ask it per class: the state
graph, a declared property source, and `getBlock`/`isAir`/`defaultBlockState` on a block known by its id. Until it is
handed over they count. A mixin that is not `certain` is judged as if it applied: the rules only ask whether a mixin
changes vanilla's answer, so an answer kept with it holds without it too. The weaver's `filtered_game_mixins` select
nothing there, but a row the index lacks (a config a plugin added during selection) leaves every such gate counting.

Two answers about a graph class come from outside that reading (`hotspot_api/blocks/equivalent.rs`, backed by
`graph_mixins.rs`): `proven` lets the graph rule, and the `getBlock` rule for a state known by its block id, skip a
mixin shown to rebuild the graph as vanilla does (`isAir` and `defaultBlockState` still read it),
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

**The host's index.** `Weaving.pluginDecisions` exports:
- `*\tglobal` whenever the selection is globally uncertain;
- one row per selected mixin (`<mixin>\t<1|0>\t<targets>`), covering plugin configs, plugin-less
  configs, `getMixins` companions, and late-added configs. When a trusted mapping missed
  its weave, the row is `<mixin>\tearly\t<targets>\t<loaded>`. The final field is a nonempty
  subset of the effective targets. Only those pairs are uncertain. Removed targets remain
  declined, and other surviving targets remain certain.
- `?\t<target>` for any uncertain target not already covered by an uncertain mixin row (including
  targets with no mixin rows at all).

`Entrypoints.open` hands them to the model session as soon as `Weaving.start` returns (and hands over
an empty array `new String[0]` when a launch has zero Mixin configs; `MixinWeaver.reselect()` and
`MixinWeaver.noteLateConfig()` re-publish immediately on late `Mixins.addConfiguration`), via
`Counted.decided` (`HostSession::follow_launch_mixin_decisions`, `StdHost::set_launch_mixin_decisions`),
before the deferred handlers, before the island is built and before slot 0, on every launch kind.
The index covers every jar of the launch. `StdHost::relink_fabric_model` rebuilds the bridge's class and config index in URL order after
the interpreter checks. The first provider owns the class body even when a different jar lists
the Mixin. The first applicable config owns the declaration. Platform-package Mixins stay out of interpreter dispatch and participate in proofs.
The per-class and whole-launch queries include effective targets supplied only by the launch.
The runtime Mixin index
then answers those mixins from the handover instead of the interpreter's plugin sessions: a known apply
or decline answers exactly; an unknown one never removes what the sessions keep and puts what they
leave out on the selected-only list, so `selected_mixins_targeting` never misses a mixin real Mixin
may weave. The index caches key on the decisions' generation, and the session drops the index it built
before. The game-hook tier's own model (`active_host_mixin_targets`) still reads the sessions.

**Woven interfaces (M1 and P1b).** A held class can acquire a superinterface through a Mixin on
the class, a superclass or one of its interfaces. The type proof follows the current M1 decisions on
each edge. An uncertain path counts unless a certain path already proves the type. A cycle, a missing
definition or the 32-interface limit also leaves a negative answer unproved. Each question has its
own walk. The interpreter's dispatch caches stay independent of this proof.

The proof includes interfaces named by Mixin's class-retained `@Implements` annotation.
Type checks also follow their parents. Reflection reports only direct interfaces.
Sponge collects each Mixin's interfaces in a hash set and applies Mixins in a
separate order. When two or more distinct interfaces would be appended, Decaf
counts the reflection call because it cannot prove their order. Existing and repeated
interfaces keep their positions. Type checks are independent of this order.
The general method check still counts a Mixin with `@Implements`. Knowing its
interfaces does not establish which prefixed methods the weaver will rename.

For linked Fabric API classes under `net/fabricmc/fabric/`, the first definition supplies parent names
and whether a concrete instance method and a static initializer coexist. These facts survive dormancy
and rehoming without adding an interpreter class. A P1b cache that persists linked inputs must preserve
the winning facts or rebuild them before use. A cached graph verdict also depends on the launch selection
and the definitions of the interfaces it resolves.

The selection cache separates launches by the effective Java archive version and whether
the JVM enables or forces multi-release JARs. Identical archives can expose different
Mixin classes under those settings. Decaf reads the settings frozen when `JarFile`
initialized. If the JVM does not expose them, Decaf builds the selection afresh.

Before accepting a block graph proof, including a pinned Mixin, Decaf checks the interfaces the Mixin
adds and their ancestors. Java 25 initializes an ancestor declaring a default method even through an
interface declaring none. Decaf counts when that could run a static initializer, when another Mixin
could change the interface, or when the walk lacks evidence. A static initializer alone on an interface
with no concrete instance methods does not trigger this rule.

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
  path refuses the service and logger by resource path, including dotted and internal names. When called from
  inside a config plugin window for a game class that Decaf answers from a shim or cannot find, `getClassNode`
  (and `getResourceAsStream("*.class")`) counts file-inertly so the plugin's decisions are marked uncertain rather
  than trusting an answer based on shim bytes; plugin-window lookups of shim/missing game classes via
  `Class.forName`, `IClassProvider#findClass`, `ClassLoader.loadClass`, and `Lookup.findClass` count the same way.
  The service's `getLogger` bytecode calls Decaf's `Service.logger` where Knot calls `MixinLogger.get`.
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
Only the two counted writes below can return normally. Changed accessor bytes
retain the ordinary filter.
`fabric_api_audit::client_accessor_proxies_count_the_actual_maps` takes the two original interfaces from
the 198 pack directory in `DECAF_CLIENT_MODS` and tests both original and changed targets.

**Static invoker proxies.** An interface mixin that holds only public static `@Invoker` methods goes to Mixin even
though its game target stays in the parent. Without it, the first call failed on `IllegalClassLoadError` for the
interface, which Fabric loads (Balm's `PoiTypesAccessor` under Waystones). `StaticInvoker` accepts the interface by
shape, not by digest, when all of these hold:
- it names one target, and that target is a parent shim;
- the shim declares every invoked method, static and with the invoker's exact descriptor. The name is the
  `@Invoker` value, or Mixin's own inflection of `callFoo` or `invokeFoo`;
- it has no field, superinterface or other Mixin, MixinExtras or Fabric annotation;
- its config has no `plugin`, `parent` or `refmap`, and no `mixin.refmap.json` is on the path, since a refmap can
  rename the invoked method.

Mixin still selects it and generates the proxy. The proxy's call to the synthetic target method becomes a count of
the real game method followed by `Refused`. The host never ran that method, so a `void` invoker doesn't return
either. `PoiTypes.registerBlockStates` is the one exception: with verified states its writes are kept and it returns
([bridge.md](bridge.md)). Selection still records the target's missing interface, so a cast or type test against it refuses as before.
Constructor invokers, instance invokers and every other shape stay filtered. Tested by
`fabric_api_audit::static_invoker_proxies_refuse_at_the_call` and `balm_poi_invoker_refuses_at_the_call`.

**Friends & Foes' beacon accessors.** `BeaconBlockEntityAccessor` in `friendsandfoes-common.mixins.json` has two
static setters and a static getter of `BeaconBlockEntity`'s effect tables. `BeaconAccessor` accepts it by digest, on
both sides, and only from that mod and config. Mixin selects it, plugin included, and generates the proxies. Each
proxy's call to the synthetic target method becomes a call of `Bridge.putBeaconEffects` or `validBeaconEffects`
([bridge.md](bridge.md)). Changed bytes keep the ordinary filter, and then neither table is answered.
Tested by `fabric_api_audit::the_beacon_effect_tables_are_read_copied_and_stored_as_the_same_objects`.

**Friends & Foes' gift accessors.** `GiveGiftToHeroAccessor` in the same config has a static getter and a static
setter of `GiveGiftToHero.GIFTS`. `GiftAccessor` accepts and routes it in the same way, to `Bridge.villagerGifts` and
`putVillagerGifts`. Tested by `fabric_api_audit::the_villager_gifts_are_read_copied_and_stored_as_the_same_objects`.

**Sodium debug entries.** On 26.3, Sodium attempts four writes and ignores their previous values.
The game stores these entries in a `HashMap`. An `Identifier` hashes, compares and tests equality through its strings.
Decaf counts each undelivered write under `DebugScreenEntries#ENTRIES_BY_ID.put`. A read, an observation of
the previous mapping, a null key or an unproven key still refuses. The map contains no usable host data.

`DebugEntryMixins` checks the pinned JourneyMap, ModernFix and C2ME changes to the map and the key type,
including the helper classes they call. Other Mixins, changed bytes, incomplete selection or a mutable field
leave the read counted with no supported operations. The focused test is
`fabric_api_audit::client_debug_entries_count_identifier_writes`.

**Writes through the CreativeCore accessor (P8, w1220).** `creativecore.fabric.mixins.json` lists the
accessor under `mixins`, so a 26.3 server selects it too, with the same pin. On both sides the counted read of
`BY_CLASS` is wrapped in `decaf.rt.placeholder.ByClassWrites`, a placeholder that answers one operation. The facts, from
javap of the 26.3 server and of the 26.3 client jar (sha256 `4508d006…c9a2d`), which agree:
`ArgumentTypeInfos.<clinit>` stores `Maps.newHashMap()` in the field, and vanilla
only `put`s into it and reads it. `HashMap.put` with a `Class` key decides by identity (`Class` overrides neither
`hashCode` nor `equals` and is not `Comparable`). It never throws and never reads the value. So the caller
always continues. The previous mapping depends on the host's map, so it is a counted placeholder
(`ArgumentTypeInfos#BY_CLASS.put`). That count also stands for the skipped write: no host model of `BY_CLASS`
exists, and Sunrise's command sync would need it live. Every other operation refuses, as does a use of the
previous mapping or a key that is not a `Class` (its `hashCode` and `equals` could run against unknown keys).
CreativeCore's `onInitialize` discards the previous mapping. The answer rests on vanilla's initializer, so it is given
only while no selected Mixin that may change `ArgumentTypeInfos` names it (`GameMixins.targeted`, which leaves
accessor-only Mixins such as CreativeCore's and Fabric API's out). With one, HotSpot can't know what map the
field holds (a redirected `Maps.newHashMap` could leave a `ConcurrentHashMap`, whose `put` of a null value
throws), so the plain counted read is handed back and every use refuses (P8 review P2-1). In the 198 pack only
those two accessors target the class. Tested by
`fabric_api_audit::common_accessor_proxy_counts_class_keyed_writes` on a server and a client, including changed
bytes and another Mixin on the class.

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

One interface is answered in place of that refusal: WorldWeaver's `PoiTypeExtension` on a mod's own
`PoiType` or a vanilla one, for a type test, a cast and `wover_setTag` only ([bridge.md](bridge.md)).

The CLI and embedded fixture `filtered_game_interfaces_refuse_observations` covers an enum,
a server subclass and a level carrier. It exercises bytecode casts, tests, pattern switches, Class
queries, method references, reflection, handle conversions and typed array stores. The interpreter's
model of a game interface does not establish JVM interface identity on a parent shim.

**Lambdas.** A `Consumer<Added>` lambda casts its argument in the JDK's hidden proxy, which no rewrite
sees, so a lambda whose types name an added interface used to refuse when it was created. Creating it
observes nothing. IMBlocker 7.3.4 makes six in `EnglishStateImpl`'s static initializer, which its
client initializer reaches with Cloth Config installed, and calls none of them there. When the body is
a static method of the class that creates the lambda, `Rewrite.deferredCasts` links the proxy to a
forwarder in that class. The proxy then casts nothing, and the forwarder makes the same casts in the
same order, each through `Carriers.checkCast` as a written cast is. An unwoven game object still
refuses, naming the mixin, before the body runs. `null`, a real implementation and an unrelated object
get Java's own answer. The interface as a captured value, result, array, bridge, the lambda's own
type or the owner of a method reference still refuses at creation, and so does a site that also
converts a primitive (`game_interface_lambdas`).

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

### The launch class's main

Fabric's order is: Mixin selection, every `preLaunch` entrypoint, the launch class's
`main(String[])` (`net.minecraft.server.Main` or `net.minecraft.client.main.Main`), the game's
bootstrap, then `main` and the side's entrypoints. Decaf never runs that `main`, so a Mixin into it
does nothing. Some mods depend on one: Not Enough Crashes publishes its platform object from a
`HEAD` hook, and its `main` entrypoint reads it (`NecPlatform.instance() is null` without it).

A `decaf-hotspot run` launch counts such a hook and does not run it ("Mods' code inside the game's
bootstrap" below), so that entrypoint fails there. The rest of this section is about an embedded
start and `ticks`, which run a hook when it needs nothing of `main`. `LaunchMain` decides by the handler's shape,
never by mod. The handler must be a plain static `@Inject(method = "main", at = @At("HEAD"))` whose
whole body is `Y.f = new X();`, any number of times, with `X` and `Y` classes the mod loader defines.
The code that runs is the handler's own, copied unchanged into a class beside the launch class. The
mod loader rewrites, defines and attributes that class as it does any mod class, so the constructor's
host calls count or refuse as usual. It runs once, after the last `preLaunch` entrypoint and before
the first other one (`fabric::LaunchMain`).

Order and certainty come from the launch's real selection:

- Only the side's own launch class is read.
- Hooks run in Mixin's apply order (`MixinInfo.compareTo`), then in the class's. A hook Decaf cannot
  run, or whose Mixin may not apply, stops every later one. Earlier ones still run.
- All hooks are left when the selection is not certain, a live Mixin extension is not one the block
  entity audit pins, a plugin's `preApply` or `postApply` is not empty, or a Mixin wraps, replaces or
  re-orders `main` or runs code in the launch class's static initializer.
- An exception or refusal leaves `main`, so the launch fails there (`launch main <mixin>#<handler>`)
  and no later hook or entrypoint runs.

Class transformers other than Mixin (libjf's `libjf:asm`) are not read.

### Mods' code that runs as Mixins are applied

Mixin runs code of mods while it applies Mixins to a class: `preApply` and `postApply` of config
plugins, extensions, error handlers, and injectors, injection points and dynamic selectors that are
not Mixin's own. For a class Decaf weaves it runs here too, in the sandbox, so what it writes and
registers is seen. Decaf has no real game class, so for a game target it does not run:

- `ApplicationCode.java` lists it when selection ends (`fabric_bootstrap_hold.application_code`). A
  plugin's hook that always returns at once is left out. What the others do is not read.
- Each is counted once when a selected Mixin targets a game class. An extension has the count it
  always had (`Extensions#preApply`).
- It may change any file, so from the first load of a game class on the root is unknown
  (`bridge/bootstrap_hold.rs`). `RealLoads.java` notes the load. JVMTI cannot tell it, since the
  shim may have been loaded before by Decaf itself.

Knot hands every class it defines to its transformer, and a mod can replace that one: it reads
Knot's loader by reflection. Decaf's loader has other members, so `Class.getDeclaredField` and its
kind are counted on it, and end the wait like a use of the game. So does a lookup of a class that
the server's own libraries have and Decaf's class path lacks: the mod goes on another way there.

### The end of the game's bootstrap

After `main` starts, Fabric's game runs `Bootstrap.bootStrap()`, then reaches the first `main`
entrypoint. Decaf never runs that method. A `run` launch counts every hook in it ("Mods' code inside
the game's bootstrap" below) and runs none. This section is about an embedded start and `ticks`.
There the interpreter's pass (`bootstrap_mixins.rs`) runs the callbacks it can order. It does not
model the order of two mods' Mixins into one class: with a second mod in `Bootstrap` it counts them
all. Cristel Lib builds its config map from such a callback (`@At("TAIL")`,
`CristelLib.preInit()`), and its `main` entrypoint throws `Tried to access Registry before
initialized` without it. Configurable, ModernFix and Fabric API share the class.

`BootstrapTail` runs a counted callback in the JVM when it needs nothing of `Bootstrap`: a plain
static `@Inject(method = "bootStrap", at = @At("TAIL"))` whose whole body is one call `X.m()` of a
static `()V` method of a class the mod loader defines. It decides by shape, never by mod. As for
`main`, the handler's own code runs unchanged from a class beside `Bootstrap`. It runs once, after
the launch class's hooks and before the first entrypoint that is not `preLaunch`.

- **Nothing is taken back.** Every callback into `Bootstrap` that the pass counted stays counted, the
  one that runs here included, and the file epoch the pass set stays. A hook therefore finds files as
  unknown as an entrypoint does: its reads count or refuse. Callbacks at earlier points of the method
  (Configurable's at `Instant.now()`) still do not run, and are still counted.
- **Never twice.** Only a callback the pass counted at this point may run
  (`StdHost::bootstrap_callbacks_left`, matched by target class, method, `TAIL` and handler). One it
  ran stays the interpreter's, even when the same handler was counted for another target of its Mixin.
- **Order.** Hooks at the end run in Mixin's apply order, then the class's. One Decaf cannot run, or
  that may not apply, stops every later one. So does one the interpreter ran: its statics are not the
  JVM's, so the later hooks stay counted and do not run. `RETURN` shares the point, so it is one of
  them.
- **Reaching the end.** All hooks are left when a Mixin into `Bootstrap`, certain or not, may cancel,
  wrap, replace or re-order `bootStrap`, uses an injector Decaf does not know or runs code in the
  static initializer; and when the selection, a config or a live extension is not certain. A plugin's
  `preApply` and `postApply` must be empty, or be ModernFix 5.27.21's, recognised by the digests of
  the classes that decide what it edits.
- **Failure.** Any exception or refusal is reported (`bootstrap <mixin>#<handler>`) and later hooks are
  left. The entrypoints still run, as they did when the callback was only counted, and every count
  stays. This holds even if nothing was refused or counted while the hook ran. A hook runs only on a
  launch the pass already counted, so its failure may come from what Decaf did not do before it: an
  earlier callback it skipped, a failed `preLaunch` entrypoint, a class the shims lack. But if the
  failure is the game's own, no later entrypoint runs there. A failed `main` hook (above) still stops
  the launch.

### Mods' code inside the game's bootstrap

Mixins and class tweakers put code of mods into classes that the game uses between the last
`preLaunch` entrypoint and the first `main` entrypoint: the launch class, `Bootstrap`, the
registries, blocks and items, data components, data fixers. Real Fabric runs it there. Decaf has
none of those classes' code, so a `decaf-hotspot run` launch (`FabricConfig::count_bootstrap`,
including `run --facts-json`) **counts all of it and runs none**.

Running a part of it was tried and removed. A callback run alone, outside the method it belongs to,
finds statics, registries and files as the game never has them, and what it does then is not what the
real launch does. No check of the callback's own code shows that. An embedded start and `ticks` still
run the two kinds of hook above.

**What is counted.** Everything a selected Mixin or class tweaker merges into such a class
(`MergedMembers.java`, `FabricClassLoader.mergedMembers`), by Mixin's own selection and with its
refmaps:

- a handler of any injector: Mixin's, MixinExtras's, or one Decaf does not know, into a static
  method, an instance method, a constructor or a static initializer
- an `@Overwrite`, a method without an annotation, a lambda, an `@Accessor`, an `@Invoker`
- the Mixin's static and instance initializers, if they have code, and a field with a constant
- an interface of a mod that the Mixin adds, since the class then has its default methods
- Mixin application code (`applicationCode`: a config plugin's `preApply`/`postApply`, a Mixin
  extension, an error handler, or custom injector/selector code) whenever a selected Mixin with no
  merged members of its own targets a non-mod class (`kind: "application code"`)
- a class tweaker's `inject-interface` (for any non-JDK, non-Minecraft interface) or `extend-enum`
  on a non-mod class, even when the launch has no Mixin configs (`kind: "inject-interface"` /
  `"extend-enum"`)

A `@Shadow`, an abstract method and an empty initializer add nothing when no Mixin application code
exists. The Mixin's class is read from
the mod's jar, not from a shim that replaces it. What the merged code calls in turn is not listed: the
count of the member stands for it.

**Which classes.** `bootstrap_window` (`bootstrap_mixins.rs`) has the answer from two lists made from
the game, not from any pack. `fabric_server_bootstrap_classes_26_3.txt` has the classes a Fabric
server without mods loads before the first `main` entrypoint (`tools/trace_fabric_bootstrap_classes.py`),
and `bootstrap_clinit_order_26_3*.txt` the order in which each side's bootstrap initializes classes
(`tools/trace_bootstrap_clinit_order.py`). Each file names its game jar by SHA-256.

- A class in a list counts.
- A class of the server game jar that is in neither does not, in a server launch whose own game jar
  has that digest. The report has the number (`outside_the_window`).
- Any other class counts, because its place is not known: every class not listed for a client or for
  another jar, a library's class, a class no jar has.

The lists say that a class is loaded or initialized there, not which of its methods run. So more is
counted than the real launch runs. A list of the methods that run in the window would make it exact.

**What is dropped.** The interpreter lists the callbacks it can read from the annotations before the
JVM starts (`plan_selected_bootstrap_injectors`). One is dropped only when Mixin considered this Mixin
for this target, by the name the refmap gives it, and does not apply it: the game has no such callback
(`not_applied_callbacks`). A target Mixin never considered says that the annotations were misread, and
the callback is counted. A config that cannot be listed because it was added after the selection
counts once. A listed Mixin that no jar has is none: Mixin goes on without it. The selection is read
again when `preLaunch` is over, and what is new is counted then.

**What a count means for the rest.** The code may have written any file, registered anything and
thrown. So:

- The game folder is unknown from there on, at the latest from the end of `preLaunch`
  (`bridge/bootstrap_hold.rs`).
- No read of what a registry contains is exact any more, the mods' own registries included
  (`StdHost::lose_registry_order`): not a walk, a size, a raw id, a tag or a random entry, and not
  that an entry is absent. Each is counted. An entry that was seen is still found. A registry that a
  mod makes after the bootstrap is the exception, since nothing of it can have been added there.
  `registration_order_unknown_from` has the number of rows before that point and the member.
- No later entrypoint's result is exact. `exact_returns` and `after_counted_bootstrap` say so
  ([fabric.md](fabric.md)).

Five fail-closed rules determine when `exact_returns` ends (with no dependence on Mixin state):

1. **Inverted class classification with live code-source verification (`game_init_trace::classify_class`,
   `RealLoads.java`):** by default any class loaded, initialized, or resolved by mod code during the
   launch (observed via JVMTI `ClassLoad` events, `GetLoadedClasses` / `GetClassLoader` /
   `GetClassStatus`, and `FabricClassLoader.lookUp` / guarded reflective lookups, failing closed on
   any JVMTI error) ends `exact_returns` unless it is positively classified as:
   - **JDK** (bootstrap or platform class loader);
   - **A mod's own class** (`Driver.loader`, excluding classes shadowing a missing declared 26.3
     server jar, and with `Object.finalize()` overrides marking at instantiation);
   - **Verified JDK dynamic proxy** (live named dynamic module `jdk.proxy*` + `Proxy.isProxyClass` +
     null `CodeSource`, or named dynamic module `jdk.MHProxy*` + `Class.isHidden` — never matched
     by name on `--cp`);
   - **Verified proven-inert** (parent loader, on the short list, AND verified by `CodeSource` /
     pinned jar SHA-256 / registered shim source + strict marker/enum shape): `decaf/rt/*` and
     `MixinServiceKnot`, pinned ASM 9.10.1 (`org/objectweb/asm/*`), pinned Sponge Mixin
     (`org/spongepowered/*`), pinned MixinExtras (`com/llamalad7/mixinextras/*`), the three
     `javap`-audited Log4j API types (`Level`, `spi/StandardLevel`, `util/Strings` from pinned
     `log4j-api-2.26.0.jar`), and Fabric Loader public API markers or modelled `net/fabricmc/api/*`
     / `net/fabricmc/loader/api/*` shims in `facts.txt` (excluding `net/fabricmc/loader/impl/*`,
     verified from pinned `fabric-loader-0.20.1.jar`, Decaf's registered shim source, or
     `RUNTIME_LOCATION`, plus strict single-method interface / final two-constant enum shape).
   Anything else — including game shims, Fabric API, `org/apache/logging/log4j/core/*` and other
   property-reading Log4j types (whose static field reads also count), real parent libraries, and
   classes from unknown jars on `--cp` — ends `exact_returns`, even with zero Mixin configs.
   Internal parent loads by logging setup and Sponge Mixin during `open` (`is_open_internal_parent`,
   excluding `com/google/common/io/` and `com/google/common/util/concurrent/`) are permitted strictly
   while `PLUGIN_WINDOW_DEPTH == 0`, verified against pinned jar digests and allowed package
   prefixes, snapshotted for initialization at `finish_open_watch` (so post-`open` `<clinit>` marks
   the run), and blocked on any mod or plugin access via `FabricClassLoader.lookUp`,
   `RealLoads.checkParentResult` at `Boundary.Site.publicCallSite()`, `Rewrite`'s post-call
   `RealLoads.checkParentWatched` / `checkParentUnwatched` hooks on every `Action.PASS` call whose
   declared return descriptor is not leaf-inert (`RealLoads.canCarryClassReturnDescriptor` — the
   single rule shared with `Boundary.Site`, giving every watched owner including polymorphic
   `MethodHandle#invoke`/`invokeExact` the full check), and `FileStreams.jdkClass` for
   `Object#getClass()` / `Object::getClass`. `RealLoads` inspection is strictly unobservable,
   non-throwing, and identity-preserving: no `Stream.peek` or iteration of single-use objects;
   methods are invoked only on exact allowlisted boot/platform JDK classes (reading allowlisted JDK
   lists by index, checking proxy interfaces via `Class#getInterfaces()`, checking
   `MethodHandles.Lookup` lookup classes, skipping lazy `TypeVariable`/`WildcardType` bounds);
   `VarHandle$VarHandleDesc` is refused in `Policy`; `VarHandle`/`MethodHandle` declaring classes
   are verified via `describeConstable()`; and any unrecognised boot/platform class, non-`Collection`
   `Iterable`, or uninspectable watched value fails closed unconditionally. A
   process-wide taint latch prevents a later run in the same JVM from starting clean after an
   `Outside` class loaded.
2. **Parent library targets and absent server classpath lookups:** when a selected Mixin (or a class
   tweaker's `inject-interface` / `extend-enum`) targets any parent-loaded non-shim library class
   that Knot transforms (decided by `PlatformClassLoader.getResource`, not `jdk.`/`javax.`/`sun.`
   prefixes), or any absent target provided by the declared 26.3 server classpath
   (`data/server-26.3-classpath.txt`, generated and verified by
   `tools/generate_server_classpath.py --check` from the 48 declared jars and SHA-256 digests in
   `data/fabric-api-preinit-26.3.txt`), `exact_returns` ends at entrypoint 0 (`Sign::Library`). Any
   caught or uncaught `ClassNotFoundException` for a class provided by a declared 26.3 server jar
   absent from `--cp` likewise counts and ends `exact_returns`.
3. **Late Mixin configs and application code:** calling `Mixins.addConfiguration` /
   `addConfigurations` after selection fires `Sign::LateConfig` immediately (before `reselect()`,
   whether `weaving` is null or non-null, in `preLaunch` or `main`), ending `exact_returns` at
   that entrypoint and re-running `select_again`. When Mixin application code exists (or is
   registered late, including `lateWithoutWeaver`), a shim load also fires `Sign::Load` /
   `Sign::LateLoad`.
4. **Injected interfaces and enum extensions:** both class tweakers (`inject-interface`,
   `extend-enum`, including default-package mod targets) and Mixin `implements` / `@Implements`
   count every non-JDK (`Weaving.knotTransforms`) interface — including `net.minecraft.*`
   interfaces, which may carry Mixins or default methods or alter bootstrap dispatch.
5. **Conservative thread-origin roll-back and post-`finish_window` polling:** JVMTI `ClassLoad`
   events on the dispatch thread use `CURRENT_ENTRYPOINT`; events on supervised mod threads
   (`Thread`, `Timer`, `Executor` pools, `CompletableFuture`/common pool) roll back to the
   entrypoint in which that thread (or its earliest mod-started ancestor) was started; events on
   unsupervised/unknown threads roll back to entrypoint 0. The driver polls `game_ran()` after every
   entrypoint in every stage and once more after `bridge::finish_window(env)`, pulling `used_from`
   monotonically earlier whenever an off-dispatch event attributes to an earlier entrypoint. If
   `finish_window` cannot prove all mod threads and pools quiet, the report sets
   `mod_threads_quiet: false` (with `mod_threads_unquiet`), counts any remaining outside-window
   members, and caps `exact_returns` at `first_unquiet_ep.unwrap_or(0)`.

So with one window or unknown-place member counted, only `preLaunch` entrypoints can be exact, never
one of `main` (and none of `preLaunch` either if a parent library is targeted, a shim or other
unclassified class loads during `open`, a late config is added, or an unquiet mod thread starts).

The report's `bootstrap_callbacks.callbacks` has a row for each member, in the order the launch gets
to the classes: `mod`, `target`, `mixin`, `handler` (the member), `kind`, `turn` and why it is
`counted`. `ran` is always false.

### State graph Mixins that change no answer

A selected Mixin on the classes a block's state graph is built from (`StateDefinition`,
`StateHolder`, `BlockState`, the `Property` classes) normally makes every graph answer count. Five
are recognised instead, because running them on the real game changed no answer Decaf gives:

| Mixin | Recognised when |
|---|---|
| ferritecore 9.0.0 `fastmap.FastMapStateHolderMixin` and `fastmap.StateDefinitionMixin` | both are applied for sure, with ferritecore's `StateHolderAccess` |
| ferritecore 9.0.0 `blockstatecache.BlockStateBaseMixin` | the cache Mixin and all six shape accessors used by `initCache` are known to apply |
| modernfix 5.27.21 `state_definition_construct.StateDefinitionMixin` | selected, with or without ferritecore |
| modernfix 5.27.21 `model_optimizations.PropertyMixin` (client only) | selected, with or without the others |

Recognition is by content. The Mixin and every class its code runs must be the exact files that were
tested, no other class in the launch may name their private types, and any other Mixin on the same
class is still judged on its own. `crates/horizon-native-java/src/graph_mixins.rs` lists every
condition. The hashes are in `graph_mixins_26_3.tsv` beside it. The same plugin and refmap checks
cover the required companion Mixins and any Mixin on a helper such as `Mth` whose methods or fields
the proof relies on.

FerriteCore's fast map dereferences the options that `FerriteConfig$ConfigBuilder` creates.
The proof requires that builder and its platform hooks to match the tested classes. Testing
both values of a boolean option cannot establish that the builder returned an option at all.

FerriteCore's fast map reads a lookup table in `Mth`. A handler that can receive or write an array
during class initialization makes this proof fail. Lithium 0.26.5 builds a separate sine table, so
its writes are safe when both its `MthMixin` and `CompactSineLUT` match the audited bytes and no
other Mixin targets either class. Regenerating the pins needs the Lithium jar alongside FerriteCore
and ModernFix. A launch without Lithium still qualifies.

Lithium's block shape cache also initializes `Mth` when it rounds the cache size up to a power of
two. This works without FerriteCore. If `Mth` has a Mixin, the block check requires the audited
sine Mixin to be the only one and the launch to confirm it. A changed helper, a missing class scan,
or an uncertain selection makes the graph count. The two real-jar tests exercise this combination
and the separate Lithium and C2ME cache initializers. With JDK 25 on the path, run them with

```sh
DECAF_BLOCK_CACHE_JARS=/path/to/pack/jars cargo test --locked -p horizon-native-java --lib -- \
    --ignored real_block_cache_initializers real_lithium_block_cache_with_sine_initializer
```

One answer does differ under ferritecore: `getValue` and its relatives allocate a fresh `Integer`
above 127 where vanilla reuses one instance. State-graph calls answer `getValue` only inside
`Integer`'s `-128..=127` cache. Captured `BlockStateProperties` integers all stay in it
(`captured_integers_stay_inside_the_integer_cache`), and an admitted created one ends at 25.

ModernFix interns names in the only `Property` constructor. Its equality check compares the
interned name and the value class by identity. Those comparisons give the same result as vanilla
for the supported properties. The subclasses retain their own value comparisons and hash codes.
`StateHolder.valueIndex` already looks up properties by identity.

An isolated test used sponge-mixin 0.17.5 to weave the 26.3 `Property` class alone and with
ModernFix's `StateDefinitionMixin`. All 102,400 comparisons on 320 properties and 640 synthetic
definitions agreed with vanilla. A control using identity without interning changed 621 rows.
The test skipped full bootstrap. It does not establish equivalence for null names, caller string
identity or arbitrary subclasses. ModernFix throws earlier for a null name and `getName()` can
return a different string object. A subclass could also override the methods that ModernFix calls
on the other property. Decaf restricts this graph model to the three final vanilla property classes
and rejects null names.

Kiwi can add properties through `StateDefinitionBuilderMixin`. The graph stays unknown unless
the plugin definitely declines the edit. The pinned pack has no active Kiwi customization.

#### Client handlers on BlockStateBase

[The additional checks](../../crates/horizon-native-java/src/hotspot_api/blocks/client_graph.rs)
apply to the exact Fabric classes used for block declarations. Each Mixin still goes through
the plugin, interface, selector, constructor and field checks. An unknown version gets the
ordinary checks. The checks do not authorize rendering, effects or gameplay calls.

* The ModernFix model setter writes its own `SoftReference`. Neither vanilla class in the hierarchy
  declares that field. MoreCulling reads three shape arrays and the direction constants, all
  distinct from the property and neighbour arrays. The checks include the owner, name and type.
* Axiom passes three null references to a superclass constructor. The constructor check permits
  such a literal only in the argument list of a matching superclass call. A separate Axiom
  handler reaches a no-argument compression-level read through its client initializer.
* Subtle Effects wraps `useWithoutItem`. The handler reads properties and passes the original
  arguments to the game. It hands no block or state to its effect helpers. The reflection comes
  from initializing configuration, which the mod also initializes at client setup. The pinned
  Fzzy Config code reads registry builders, inspects field metadata and requests access. Kotlin
  checks for `ClassValue` and looks up `serializer` on config objects and companions.

For the two reflective handlers a separate walk records each caller and its operations. It
keeps the full method budget and rejects a cut, an unreviewed site, a changed helper or a
helper targeted by a Mixin. This is a statement about the additional access these handlers
give to the block graph. It cannot establish arbitrary serializer or native code behaviour.
The ordinary walk keeps its earlier cutoff. Both walks preserve the reflection flags, so
default-state writes, other gameplay reads and file effects keep their independent checks.

#### Conditional block defaults

Snow Real Magic registers a default only for states carrying its `layers` property.
For an owner without that property the check can preserve the mod's own explicit
default writes across four reviewed reflective handlers. Two are the Axiom and
Subtle Effects handlers described above. Puzzles Lib makes a method type and
listener proxies for experience events. Open Parties and Claims looks up
`Entity.portalProcess` when its resource-drop helper initializes. The new checks
pin the handlers, the event and server classes, and the reflection helpers.
A changed helper, unexpected operation, additional writer or incomplete walk of
a chain that can call the setter later still prevents that conclusion. The check
does not exempt vanilla constructor counts or answer vanilla default reads.

#### The version Mixin that changes no answer

Decaf folds two adjacent reads on 26.3: `DetectedVersion.BUILT_IN.name()` and, on the seeded current
version, `SharedConstants.getCurrentVersion().dataVersion().version()`. Both sides get them: the
26.3 client and server jars hold the same version classes and `version.json`. The second is not answered
during `preLaunch`, where the game has not detected its version yet. Any Mixin on
`SharedConstants` that runs code Decaf cannot bound turns both back into counted calls, because its
`<clinit>` could call `setVersion`.

Distant Horizons 3.4.0's `MixinSharedConstants` is recognised for these two answers and for the
value of `CHECK_DATA_FIXER_SCHEMA` (below). Every other question about `SharedConstants` still
counts under it, a direct `getProtocolVersion()` too.
Its code was read to the end:

- its static initializer builds a `DhLogger`, which makes log4j loggers, adds itself to a list and
  starts one daemon thread that resets log counters every second;
- its handler at the end of `<clinit>` asks the mod's class loader for `IrisApi` and
  `WilderWild`, stores `IS_RUNNING_IN_IDE` and logs one line. The two answers do not read that
  flag;
- nothing it runs names a version class or a version member of `SharedConstants`.

Real sponge-mixin 0.17.5 wove the Mixin into the real 26.3 `SharedConstants` with the mod's own
config, plugin and refmap. Both reads gave vanilla's `Development Version` and 5023, whichever ran
first. A control Mixin of the same shape that also calls `setVersion` changed the second one.

`StdHost::schema_flag_kept` rests on the same proof. Vanilla's `<clinit>` sets
`CHECK_DATA_FIXER_SCHEMA` before the handler at its end runs, and of the pinned classes only the
Mixin names `SharedConstants`, for `IS_RUNNING_IN_IDE`. This was read from the bytecode; the woven
run above did not print the flag. The Mixin's summary is checked again at launch: a store of the
flag, an accessor, or an injector that may leave `<clinit>` early refuses. Friends & Foes 5.0.6
needs this to register its entity types beside Distant Horizons (bridge.md).

The proof needs the eight classes that ran to be the exact files, no Mixin on any of them, neither
`IrisApi` nor `WilderWild` in the launch, and no unread Mixin that names one of the eight. The mod's
config names a refmap, so its text is pinned as well: it has no entry for this Mixin, and Mixin then
uses `<clinit>` as written. With the pack's jar, run

```sh
DECAF_BLOCK_CACHE_JARS=/path/to/pack/jars cargo test --locked -p horizon-native-java --lib -- \
    --ignored the_real_version_mixin_opens_the_two_answers
```

**Config plugins** can edit a graph class in `preApply` or `postApply`. Decaf checks for an
absent plugin, empty methods or an approved version with all of its dependencies verified.
The MoreCulling 1.9.2 plugin uses conditional-mixin 0.6.3 to restore the original
`@Restriction` annotation after weaving. The check includes the plugin and the 17 library
classes it uses. The existing ModernFix plugin check still requires its optional cache edit to
be absent.

**Which config governs a Mixin** is read from real Mixin once it has selected, not from the config
files. `MixinWeaver.governance` (the summary's `mixin.governance`) has one row per config Mixin
holds: the ones the mods list, their `parent` configs, and any a mod added itself. A row gives the
package, the declared plugin class, and the refmap Mixin settled on, or null when it maps nothing.
`refmap_sha256` is there only when Mixin's own mapper read that refmap from the mods' jars and
nothing wraps it. It is part of the selection cache key.

- Mixin gives a class to the first config that names it and drops it from later ones, so every
  config whose package holds a Mixin governs it, listed or not. One editing plugin or one refmap
  among them is enough to count, unless that refmap's own text is pinned (only for the version
  Mixin below).
- A config without a package has no Mixins, so it never governs one. If it names a plugin that may
  edit, everything still counts.
- Without a `refmap`, Mixin asks the plugin (`getRefMapperConfig`), then tries `mixin.refmap.json`.
  It uses the same empty mapper for a refmap that is missing and one it failed to read, so only a
  refmap that is nowhere on the class path is null.
- Decaf serves a config from the jar that declares it, but Knot takes the first file of that name.
  When an earlier jar has a different one, the config is `unknown` and every graph answer counts.
- A changed or cleared handover after installation revokes the game proofs immediately
  and counts `<late selection>` once. M1 marks a late config globally uncertain even if
  the package differs. The report also checks for changed game rows and config ownership.

The game gates require a handover from the launch. Missing and globally uncertain evidence
leave them pending and bypass the selection cache. A known empty handover can pass.
The cache key includes effective pairs, their certainty and the set of incomplete targets.
The payload preserves incomplete targets even when they have no pairs, so those classes
cannot pass a proof on a warm launch. A known rejection removes the pair. An early load
keeps only the affected surviving pair uncertain.

**Which class file is meant** comes from `Service.supplied`: the copy that both Knot and Decaf's
loader take. It tells a class that is nowhere from one that cannot be read, and only the first is
`absent`. Knot looks in the mods before the game's libraries, and Decaf takes library packages from
the parent, so a class both supply with different bytes is not known. The logging libraries are the
exception, since Knot puts them first. The same question is asked about every class the pinned files
refer to, and about every class of the main libraries (fastutil, Guava, ASM, ...) a mod's jar holds.

The block rules also check each selected Mixin, including uncertain ones, against the loader's
answer before accepting a graph proof. The loader walk starts at the selected Mixins
and their targets, including targets with incomplete selection. A target can itself
be an interface that no Mixin contributes. The walk follows the superclass chain and
the parents of declared and soft interfaces. Held-object type checks and reflection
use these definitions, including the class kind and direct superclass. This also
applies to a cast of a mod-defined exception to a JDK class. The interpreter still
uses its linked definitions for method dispatch and exception handlers.

The native jar reader remembers the names of possible versioned replacements in both
the primary jar and its dependencies. The JVM can force multi-release lookup, so
the manifest alone cannot establish that the base entry won. After selection, the
loader also walks versioned class names independently of the selected Mixins.
For example, a mod can call `Child.class.getInterfaces()` even after the selected
Mixin drops its reference to `Child`. This extra walk preserves any unresolved
answers from the first walk. A type check that needs a missing or ambiguous
declaration counts as unknown, including while selection is pending.
An interpreter run without a launch selection keeps its ordinary base definitions.

Only Sponge's accessor subtype contributes the Mixin itself. An interface qualifies when
every declared method outside initializers is synthetic or carries a runtime-visible
`@Accessor` or `@Invoker`. This includes an empty interface. An ordinary default method
disqualifies it. For `Class.getInterfaces`, an optional contribution already declared on
the target or guaranteed by another Mixin cannot change the result. Two distinct new
interfaces still count because their order is unknown.

The v17 selection records whether a pack class names both `Bootstrap` and `bootStrap`
(`PackScan::bootstrap_once`). It stores the Mixin's interface flag separately from its
accessor status, alongside type declarations, Mixin digests, initialization facts, unresolved lookups
and targets with incomplete selection. The cache key includes the sorted versioned
class names. On every cache hit the loader rechecks resource sources and digests,
including negative answers. The cache key, envelope (`DCGC0016`)
and payload (`DCGM0022`) exclude v21, the two v20 trials, v19, v16, v15, v14, both v13 layouts and earlier entries.
The payload records, for each member a MixinExtras definition names, whether every
expression of its handler needs it (`game_block_properties_exact`).

For Fabric API 0.168.0+26.3, the parent can supply a generated block shim while Fabric would
weave the original. `Service.blockShim` checks the SHA-256 of both class files against the
corresponding entries in the 26.3 Fabric shims and API module jars. Only that exact pair
allows the block model to inspect the original. This has a separate cache tag and gives
no other proof permission to treat the two definitions as identical.

**Every jar is scanned.** A manifest's `Class-Path` can add a jar to the loader that no list of the
launch's jars has. The scan requires a plain relative entry and an unambiguous base path.
If a dependency exists, the scan must include the path the JDK uses. Two symlinks to the
same file can resolve that file's own dependencies in different directories.

WorldEdit 7.4.6 names six optional files in the parent directory. Only the exact pinned jar
qualifies for an exception, and only when the launch path is absolute and canonical and
all six files are absent. Any other unresolved case leaves the graph answers counted.

`the_real_graph_mixins_are_proven_until_another_jar_interferes` runs all of this on the real jars
(`DECAF_GRAPH_JARS`, `DECAF_GRAPH_SHIMS`; it skips without them).

To support a new version of one of these mods:

1. Run the comparison on real Fabric again with the new jar: every block's whole graph, with and
   without the Mixins, under every config value they read.
2. Update `GROUPS` in `tools/graph_mixin_pins.py` and run it with `--jars DIR`. It checks that every
   class the Mixins use is pinned, then writes the table.
3. Run it with `--check --pack` and the pack's jars, to find other classes that name their types.

### Shape Mixins that change no answered call

A selected Mixin on `Shapes`, `VoxelShape` or another geometry class normally makes every shape
answer count, because lithium and others rewrite them. These are recognised instead, through the
same table, by content and under the conditions above:

| Mod | Mixins |
|---|---|
| lithium 0.26.5 | its eight on `Shapes`, `VoxelShape`, `CubePointRange`, `CubeVoxelShape` and `AABB` |
| CreativeCore 2.14.25 | `ShapesMixin` and `VoxelShapeAccessor` |
| FerriteCore 9.0.0 | its six shape accessors, two of which have setters |

The gate is `crates/horizon-native-java/src/voxel_shape_gate.rs`. An accessor Mixin with only getters
and no superinterface needs no pin.

**What was compared.** `ShapeMixinMatrix.java` (in `tests/fixtures/voxel_shapes/` of that crate)
weaves all 512 subsets of lithium's eight Mixins and CreativeCore's `ShapesMixin` into the real 26.3
classes with real Mixin, and runs `ShapeMixinOracle.java` on each. Each subset runs twice: alone, and
with the accessors of FerriteCore and CreativeCore woven in and FerriteCore's own deduplication run
on the shapes. Every run printed what vanilla prints. So the Mixins do not depend on one another, and
one whose plugin's vote is not known does no harm.

**What stays counted under them**, because the real answers do differ or were not compared:

| Call | Why |
|---|---|
| `VoxelShape.move`, `Shapes.INFINITY`, any shape call not in `proven_call` | lithium adds the offsets of a moved shape in another order, so a coordinate can differ in its last bit |
| A shape with an infinite side | lithium calls it empty |
| A box a little wider than `1.0e-7` between two grid points | vanilla has no box there, lithium has one |
| A shape with a side at `-0.0` | FerriteCore may give it the coordinates of an equal shape at `0.0` |
| `getShape` and any other producer of a shape | not compared |
| Any shape call of bytecode Decaf runs itself, outside the JVM | the two checks above look at shapes on their way into the JVM |
| `instanceof` or a cast to a class such as `ArrayVoxelShape` | lithium's shapes have classes of their own; only `VoxelShape` itself is certain |

One more Mixin on a geometry class, on `Direction$Axis`, or on the two `Util` methods they call
closes the gate again, unless it only adds accessors. So does an incomplete selection for one of
those classes, or a config plugin that may edit one.

One gap is left. FerriteCore could give a mod's shape at `0.0` the coordinates of an equal one at
`-0.0`, if the pack holds one. No block of vanilla has such a shape, and Decaf counts the call when a
mod makes one, but not the other shape's later answers.

To support a new version of one of these mods, run the matrix again with the new jar, then update
`GROUPS` as above. Regenerating the pins needs the CreativeCore jar as well. A new shape call needs a
line in the oracle before it goes in `proven_call`. The gate on the real Mixin files, with JDK 25 on
the path:

```sh
DECAF_BLOCK_CACHE_JARS=/path/to/pack/jars cargo test --locked -p horizon-native-java --lib -- \
    --ignored real_shape_mixins_open_the_compared_calls
```

### Item constructors

The host answers `new Item(properties)`, `new BlockItem(block, properties)` and the constructors of
`SpawnEggItem`, `ArrowItem` and `FoodOnAStickItem` by keeping the builder's record for the new item, which its
registration then declares. All five end in `Item.<init>`. `item_constructors.rs` lists every game class whose code
or statics that constructor uses (`ITEMS`, `ROWS`). Each selected Mixin on one of them is taken to reach the
constructor, which is then counted with nothing recorded, unless each part of the Mixin is shown not to:

- no injector, overwrite or merged method selects one of the listed methods, nor has an accessor or invoker the name
  and descriptor of one, since Mixin merges those like methods. The list has `Item.<init>`, the subclass's own
  constructor, `hashCode`, and all they call: the builder's, the registry's, `Holder.Reference`'s, `Component`'s and
  `DataComponentInitializers`';
- no injector is in the `<clinit>` of the item's own class. In another class's, it is a plain `@Inject` or replaces a
  call that makes none of the statics the constructor reads, and nothing opens or sets those statics;
- the Mixin's field initializers, where the constructor makes the class, and its static ones do nothing the game could
  see (`inert_initializers.rs`). Mixin copies both into the target, calls included. Each instruction on each path must
  be known: constants, fresh JDK collections, boxes, clocks, loggers, and stores in fields the Mixin itself adds. Any
  other call counts the constructor, and so does any call given `this`. An interface the Mixin adds may have no
  `<clinit>`.

Code a mod runs elsewhere is outside the rule, whichever class it is in: it is no part of the constructor.

Five Mixins on `Item` do run in the constructor and were read (`PINS`). Each is known by the SHA-256 of its own file
and of every mod class its code there calls, in the mods' own jars. Fabric's item API and Architectury note settings
of their own. Fabric's transfer API makes the item's blank variant, which calls the item's `hashCode`, so an item class
with its own is counted. AdventureZ asks Loader whether another mod is present. Core Lib drops the component
initializer of its own `BaseItem` and `BaseBlockItem`. For Core Lib's and the transfer API's the bridge tells the host the
classes of a mod's own item, and whether it has its own `hashCode`, before the constructor.

When a Mixin names one of the three subclasses, its constructor also stays counted unless no Mixin gives the class a
method the item would otherwise inherit, since the host answers `asItem`, `isEnabled`, `toString` and others as
`Item`'s. A merged method, an overwrite or an accessor whose name has no `$` counts, and so do an added interface and
a name that a Mixin on `Item` also adds. No inherited vanilla or Fabric API method has a `$` in its name.

A method whose annotation is neither one of Mixin's or MixinExtras' nor known to be plain (`@Deprecated`,
`@Nullable`, `@Environment`) may be an injector a mod registered itself (`InjectionInfo.register`). It keeps its own
role for every gate, a setter or an overwrite for one, and has beside it a second summary: an injector that may go
into any method and whose code was not read (`mixin_handlers.rs`, `custom_injector`).

### `Vec3` coordinates

`new Vec3(x, y, z)` keeps its three numbers and a read of `x`, `y` or `z` gives them back
(`crates/decaf-hotspot/src/bridge/vec3_values.rs`). A `Vec3` made any other way still counts and
refuses the read. So does one whose numbers may have changed since: after any counted call, refusal
or attempted write, everything known is dropped.

Once any counted call has answered a number, no later `new Vec3(x, y, z)` is kept, because nothing
marks what a mod computes from that number. Counts made while Mixin selects are included: on an
undeclared client C2ME's plugins count `Runtime.maxMemory()`. The one exception is CobbleFurnies
1.2.1, whose blocks turn their shapes in `<clinit>` through `ShapeUtil.rotateShape`. A corner is
kept there when all of this holds (`decaf.rt.ShapeTurns`):

- the shape is made of constant `Block.box` calls and `Shapes.or`, the direction is a constant, and
  the initializer has no jump up to that `rotateShape` call, in the bytes given to `defineClass`;
- `ShapeUtil` and its switch table class have the reviewed SHA-256 and no Mixin changed them;
- the stack from the `Vec3` constructor to that very call holds the expected frames only.

A shape from a parameter, another mod's copy of `ShapeUtil` or a call through a method reference
still refuses. So does `ConnectedCounterShapes`, which turns a shape it is given.

The gate is `crates/horizon-native-java/src/hotspot_api/vec3.rs`. It stays open under getter-only
accessor Mixins and under Cicada 0.15.3's `Vec3dMixin`, which is matched by the SHA-256 of its class
file. That Mixin adds `fromVector3d`, which overwrites the fields. Decaf does not run it, and every
way of calling it drops the numbers. Any other Mixin on `Vec3`, another Cicada build, or a selection
that grows late closes the gate.

### `StructurePlaceSettings` setters that return the settings

In 26.3 `setMirror`, `addProcessor` and `setIgnoreEntities` each store or append and return `this`.
Decaf still counts all three, and the constructor: nothing keeps the mirror, the processors or the
flag. For settings a mod made with `new`, it does return the settings themselves
(`crates/decaf-hotspot/src/bridge/place_settings.rs`), so a chain of the three goes on. Every read
of the settings, `getProcessors` and the `boolean` getters included, counts and refuses.

The gate is `crates/horizon-native-java/src/hotspot_api/place_settings.rs`. It is open without a
Mixin on the class and under C2ME 0.4.2-alpha.0.126's `MixinStructurePlacementData`, which wraps the
new list in `Collections.synchronizedList`. That Mixin, its config plugin and the plugin's two
helpers are matched by SHA-256 (`plugin_edits.rs`). It stays opaque for every other rule.

### `int`s in a mod's own `CompoundTag`

`putInt` on a tag the mod built, and `CustomData.of` of a tag with nothing else in it, are answered
(`crates/decaf-hotspot/src/bridge/own_tag_ints.rs`). The gate is
`crates/horizon-native-java/src/hotspot_api/own_tag_ints.rs`. It stays open only while `CustomData`,
`IntTag` and `IntTag$Cache` have no Mixin, and each one on `CompoundTag` is a file from this list:

| Mixin | SHA-256 |
|---|---|
| `com/ishland/c2me/base/mixin/access/INbtCompound` | `f5417fc43e6cf63ab912edc39406eb1e7df4eeaf01d29c715047384ce55ffc5a` |
| `com/ishland/c2me/opts/allocs/mixin/MixinNbtCompound` | `4b1dcdca9c67820c318ab295cde6a78dfcee2d7a7c1bec8a60324588da38aaa0` |
| `net/caffeinemc/mods/lithium/mixin/alloc/nbt/CompoundTagMixin` | `8387f146d1315266fe8fcbf7acc32eba4aa96daa6a4a4ceeda8f022788ae8743` |

A `DyeColor` constant's `getId()` is answered (`bridge/block_enums.rs`), and taken as a proven number
here, only while no selected Mixin may change `DyeColor` (`StdHost::game_class_exact`).

The first is an empty interface. The other two replace the tag's `HashMap` with an empty fastutil map
and copy into a new one. They do not touch `putInt`, and a copy holds the same entries. To accept a
new build, read its Mixin again, then change the digest here and in `PINS`. The check on the real
files:

```sh
DECAF_OWN_TAG_INTS_JARS=/path/to/pack/mods cargo test --locked -p horizon-native-java --lib -- \
    --ignored own_tag_ints::tests::the_packs_files_are_the_listed_ones
```

### `PackType.getDirectory`

`CLIENT_RESOURCES` answers `assets` and `SERVER_DATA` answers `data` (`bridge/block_enums.rs`), the interned
literals 26.3's initializer passes. The receiver must be the live constant itself. A selected Mixin that may
change `PackType`, an unknown or pending selection, and a constant a Mixin added all leave the call counted.

### `GameType.getId`

`SURVIVAL`, `CREATIVE`, `ADVENTURE` and `SPECTATOR` answer 0, 1, 2 and 3 (`bridge/block_enums.rs`), the numbers
26.3's initializer passes. The receiver must be the live constant itself. A selected Mixin that may change
`GameType`, an unknown or pending selection, and a constant a Mixin added all leave the call counted. Every other
member of a constant still counts. CreativeCore calls this on `CREATIVE` when it saves its default config. It then
calls `putString` and `toString` on the same tag, and nothing answers those.

### `MobCategory` Mixins that leave the entity builder alone

`EntityType$Builder.of` and `createNothing` store the category and compare it with `CREATURE` and
`MISC`. They call nothing on it. Both factories stay answered while every selected Mixin on the enum
has one of these shapes (`category_mixins.rs`):

| Mixin | Recognised when |
|---|---|
| Carpet's `MobCategory_spawnMixin` | a `HEAD` hook on `getMaxInstancesPerChunk`, and public methods with new names |
| ServerCore's `MobCategoryMixin` | the same, with a hook at the constructor's `RETURN` that only copies arguments and constants into `int` fields it adds |
| Friends & Foes' `AddCustomSpawnGroupMixin` | an enum Mixin of up to 8 constants whose arguments are all literals |

The shape is checked on the Mixin's bytecode, so another mod's Mixin of the same shape qualifies. No
two may add the same name, and only one may be an enum Mixin. With more than 16 constants
`StringRepresentable.fromEnum` would ask each one for its name in the initializer. The bridge also
checks the live configs: the only plugin accepted is ServerCore's, by its hash, and Mixin applies an
enum Mixin only at `fabric-compat` 17001 or above.

The same proof gives the enum its added constants. Once Mixin has selected, and before any
entrypoint, `mixin::game::extend_categories` asks for it, and `LaunchAccess.extendEnum` defines the
shim from the launch's private directory with the constants after `MISC`, as Mixin's enum applicator
numbers them. `values()`, `valueOf` and `getEnumConstants` are then plain Java. The host models each
constant's names, abbreviation, two flags and fixed 32 from the Mixin's literals. Its capacity and
despawn distance stay counted, since the accepted Mixins hook the one and may write the other.

This answers nothing else about the enum. The added interfaces still refuse
([above](#observing-an-omitted-interface-on-hotspot)), except ServerCore's (next section). Without the proof, in a VM without a private
directory (`DECAF_ARCHIVE_MODE`, a reusable VM), or when a config plugin already loaded the enum, it keeps the eight
vanilla constants, still without a count ([open items](#open-items)).

Stderr has one line about it when a Mixin is on the enum: `MobCategory has added constants: <names>`,
`keeps its own constants: <reason>` with the first check that failed, or `added constants are not
modelled: <reason>`. No line means that no Mixin is on the enum or that the proven ones add no constant.
A launch with an enum Mixin there and no line ran a build without this step.

### ServerCore's interface on `MobCategory`

ServerCore reads its config by casting each constant to the `IMobCategory` its Mixin adds. A mod's
`instanceof` and cast of a constant to it succeed, and three of its methods are answered
(`hotspot_api/category_extension.rs`, `GameMixins.categoryExtended`).
- The launch must surely apply the `MobCategoryMixin` of ServerCore 1.5.21. The only others allowed on
  the enum are those of Carpet 26.3+v260915 and Friends & Foes 5.0.6. All three, and the interface, are
  matched by SHA-256. Any other Mixin on the enum or the interface, one that may not apply, or a late
  selection keeps every refusal. The shapes in the section above are not enough here.
- `servercore$getOriginalCapacity` returns the capacity the constructor got. No listed Mixin changes it.
- `servercore$modifySpawningConfig(entry)` calls the entry's three getters in the Mixin's order.
  `servercore$modifyCapacity(factor)` calls nothing. The live world gets no store, so each one counts:
  `decaf/MobCategory#<capacity not delivered>()V`, `<despawn distance not delivered>`,
  `<spawn interval not delivered>` and `<capacity factor not delivered>`.
- `getMaxInstancesPerChunk` and `getDespawnDistance` of a constant are counted from the first store that
  may change them. Stores of the value 26.3 has, as ServerCore's default config makes, leave them.
- Where Friends & Foes' Mixin applies but the enum lacks its constants, the mod's walk of `values()` is
  too short. That counts `decaf/MobCategory#<added constants missing>()V` once.
- The object stays the shim without the interface, as for WorldWeaver's on `PoiType`
  ([bridge.md](bridge.md)). `servercore$getSpawnInterval`, reflection, `Class` queries, lambdas and
  arrays of the interface keep the refusal they had.

### `Vec3`, `Util` and `UUIDUtil` Mixins that leave the entity builder alone

The same two factories build a default `EntityDimensions` with all its attachment points. That runs the
initializers of `Vec3` and `Util`, `Util.makeEnumMap` and `new Vec3(DDD)`. The Mixins the Fabric 198 pack has
there change none of it, and `helper_mixins.rs` lists them by SHA-256:

| Class | Mixin | Effect |
|---|---|---|
| `Vec3` | Cicada `Vec3dMixin` | mutable coordinates, two new methods |
| `Util` | C2ME `MixinUtil` | replaces the three `sequence` methods |
| `Util` | Distant Horizons `MixinUtilBackgroundThread` | none, it is empty |
| `Util` | ModernFix `thread_priorities.UtilMixin` | wraps the pool's thread factory |
| `Util` | ModernFix `cause_lag_by_disabling_threads.UtilMixin` (off by default) | another background executor |
| `TracingExecutor` | Distant Horizons `MixinTracingExecutor`, C2ME `INameableExecutor` | a hook on `forName`, an invoker |
| `Mth` | Lithium `MthMixin` | `sin`, `cos` and their table |
| `UUIDUtil` | mcwifipnp `MixinUUIDUtil` | a hook on `createOfflinePlayerUUID` |

`Util.<clinit>` runs `TracingExecutor` and `Mth`, so clearing `Util` means knowing their Mixins too.

`UUIDUtil` is no companion of the factories. `MobCategory.<clinit>` runs it through `ExtraCodecs`, so the
[proof for `MobCategory`](#mobcategory-mixins-that-leave-the-entity-builder-alone) lists it as a class no Mixin may
reach. mcwifipnp has one there, and with only the proofs for `MobCategory`, `Vec3` and `Util` both factories would still
refuse. Its hook is on a method the initializer does not call. The class is only asked about when `MobCategory` itself has
a Mixin.

**An uncertain vote is accepted here.** ModernFix's plugin makes a counted call, so the launch cannot say which of its
two Mixins apply ([Plugin decisions](#plugin-decisions-m1)). It does know every Mixin that may. Each set of the listed
Mixins leaves both factories as they are, so the vote changes nothing. A class still refuses when any other Mixin may be
on it, or when the launch cannot name all of them (`selection_global`, a `?` row, a late config).

The bridge checks the live launch as well (`verified_helper_edit`): the plugins by hash, Distant Horizons' refmap by hash,
the mod classes the initializers run, and the access widener that opens `Mth.SIN`. Without that widener
`Mth.<clinit>` throws, and `Util.<clinit>` with it.

The calls that make dimensions or a point from floats use the two classes in the same way, so the proofs for `Vec3` and
`Util` hold for them as well: `sized`, `ridingOffset`, `nameTagOffset`, `passengerAttachments(float...)`,
`attach(EntityAttachment, float, float, float)`, `EntityDimensions.scalable` and `fixed`.

Everything else still refuses. Cicada's `fromVector3d` writes the coordinates of the vector it is called on, `Vec3.ZERO`
included, so a call that takes a `Vec3` or scales one needs another proof. A mod update changes a hash, and the class
refuses until its file is read again.

The same checks on `Vec3` and `Util` apply to `build(ResourceKey)` when the selected Fabric wrapper skips
`Util.fetchChoiceType` for a non-Minecraft namespace and no attachment point may be an unseen null. A refused setter
could have supplied a null that would make `build` throw, and the report names that `points_unknown`. A point made from
floats is never null. After a counted number its coordinates are unknown, and stay so on the product, but `build`
returns the product as the game does. These checks cover neither the other classes used
by the constructor nor later reads from the built type.

### `ResourceKey`, `Identifier`, `Registries` and `BuiltInRegistries` Mixins that leave `build` alone

`EntityType$Builder.build(ResourceKey)` has its own list in `helper_mixins.rs` (`BUILD_PINS`), used by no other call. It
uses bytecode checks and comparisons with woven classes on JDK 25.

| Class | What `build` does with it | The pack's Mixins |
|---|---|---|
| `ResourceKey` | reads `identifier`, makes the loot table's key | ModernFix: a table that keeps every key, and its `@Invoker`. MRU: an added getter |
| `Identifier` | reads both strings, joins them, `withPrefix` | C2ME: cached `toString`, an added method. ModernFix: equal strings from a pool |
| `Registries` | reads `LOOT_TABLE` | WorldWeaver, Fabric: only `elementsDirPath` and `tagsDirPath` |
| `BuiltInRegistries` | reads `ENTITY_TYPE` | Repurposed Structures: end of the initializer. TerraBlender: `registerSimple` for one other registry. WorldWeaver, Fabric x3: `freeze`. Fabric x2: `createContents`, an accessor |

`Registries.elementsDirPath` and `tagsDirPath` have a list of their own (`registry_paths.rs`). It answers a `minecraft`
registry that `Registries` declares, and only when no Mixin but the two in the table may have code in those methods,
`registryDirPath`, `ResourceKey.identifier` or `Identifier.getPath`. Any other key counts.

`Util.makeDescriptionId` (`description_id.rs`) is answered for a string or null prefix and an identifier the host holds
or null. No Mixin may have code in it. With an identifier, no Mixin but the three on `Identifier` in the table may have
code in `getNamespace`, `getPath` or the constructor, or store either string. A counted argument still counts, and so
does the call on NeoForge.

`TagKey.streamCodec` (`tag_key_stream_factory_exact`) reads `Identifier.STREAM_CODEC`. The initializer stores it as
`STRING_UTF8.map(parse, toString)`, which runs neither function. None of the three on `Identifier` in the table has code
in the initializer or can store the field, so their pinned files leave the codec's construction alone whether or not a
plugin lets them apply. Any other Mixin on `Identifier` goes by the class-level rule. Encoding and decoding still count.

The entity build path requires registry sync to delay the freeze through the current
main, client or server entrypoint (`State::entity_types_open`). Other phases count as
`registry_phase`. This does not change any other registry's window.

#### `MappedRegistry`, `Holder$Reference` and `Registry` during construction

`EntityType.<init>` asks `ENTITY_TYPE` for an intrusive holder: `MappedRegistry.createIntrusiveHolder`, then
`Holder$Reference.createIntrusive`. `BUILD_PINS` also lists the pack's 15 Mixins on those two classes and on `Registry`, the
interface that declares the call. None changes those bodies, or writes `frozen` or `unregisteredIntrusiveHolders`.

The pinned 26.3 comparison exercised 22 scenarios, including a frozen registry, null keys and changes to the selected
Mixins. All 15 holder and registry Mixin hashes match that comparison. The harness set the bootstrap flag, and did not
evaluate plugins or weave every indirectly loaded class. The live gate checks the selected files and requires the phase
before freeze. An unknown or unreviewed Mixin on any companion still prevents the answer.

- MRU's class tweak adds `Identifiable` to `Holder$Reference`, and Fabric's adds `FabricRegistry` to `Registry`. The live
  check accepts exactly that interface, by hash, for these two proofs (`entityOwnerInjected`). `entityOwnerBounded` is unchanged.
- Fabric and Lithium declare `WritableRegistry` again on `MappedRegistry`, which has it already.
- The holder is no part of the answer. `EntityType.builtInRegistryHolder()` still counts, before and after registration.
- The proof covers no `register`, `freeze` or lookup. Several of these Mixins change those.

Fabric’s product Mixin must be certain when the builder needs its interfaces. The ModernFix constructor invoker and its caller must both be certain, both be absent, or share one vote.

`ResourceKeyMixin` fails without `ResourceKeyInvoker`, so a proof that allows for either vote is not enough. The plugin cannot
split them: it decides by an option of their package, and refuses single classes only by annotations that neither has. When the
launch could not decide either one, `verified_shared_vote` checks this on the live launch, and refuses with
`helper_votes_unproven` otherwise:

- The plugin, the seven classes that decide with it, and `modernfix-common.mixins.json` are the files that were read. Nothing
  edits the classes.
- No jar has a `package-info` in their three packages.
- Mixin took both from that config alone, and it is `required` (`-Dmixin.ignoreRequired=true` makes it optional). The plugin's
  list of refused classes has neither, and its answers here were the same for both.
- Each registered Mixin error handler is audited. A handler can let one Mixin fail and keep the other. Debugify's only does that
  for its own.
- The Mixin extensions and MixinSquared cancellers are the audited ones, as for every proof here.

One row missing, known for one of the two only, or naming another target refuses before that.

#### `ResourceKey`: cleared for one call at a time

ModernFix's `mojang_registry_size.ResourceKeyMixin` keeps every key for good. Vanilla and the bridge hold keys weakly, and
the launch cannot say whether the Mixin applies. So the host records each `entities/` loot table key by name. It keeps no key
alive and changes no lookup.

| The product's loot table key | `build` |
|---|---|
| none (`noLootTable()`) | answers |
| never made | answers: both tables make a new one |
| made once, its object still live | answers: both tables find it. The bridge holds it until the product does |
| collected, made again after that, made in a refused call, or answered without an object for Java | refuses, `loot_key_history` |

A refused call is a `build`, or a `ResourceKey.create` that was counted or refused. The game made its key all the same. When the
host cannot tell which key that was, every later `build` that makes a loot table key refuses:

- Any counted `ResourceKey.create`, on any path, except one of a known entity type key.
- A refused one with an operand the host cannot name, unless the other operand rules out an `entities/` loot table.
- A refused `build` with an unknown key.
- Either call from a worker, or inside another bridge call, where the host never sees it.

A key made inside some other counted game call is not in the record. The proof needs the phase `BuiltInRegistries` needs: later
the game makes such keys from data packs, which the bridge does not see. MRU's class tweak adds `Identifiable` to the class. The
live check accepts exactly that, by hash, as it does for `Holder$Reference`.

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
- **Constants a Mixin adds to a game enum.** Only `MobCategory` has them, and only with
  [its proof](#mobcategory-mixins-that-leave-the-entity-builder-alone). `TweakSites` guards
  enumerations for a class tweaker's `extend-enum` rows only, so any other extended enum still answers
  its vanilla constants without a count.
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
