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

The runtime is the exact set Fabric Loader 0.19.3 ships:

| Library | Version | Licence |
|---|---|---|
| `net.fabricmc:sponge-mixin` | 0.17.3+mixin.0.8.7 | MIT |
| ASM (`asm`, `-analysis`, `-commons`, `-tree`, `-util`) | 9.10.1 | BSD-3-Clause |
| `io.github.llamalad7:mixinextras-fabric` | 0.5.4 | MIT |

For MixinExtras, the jar Fabric Loader nests at `META-INF/jars/` has the same SHA-256.

- **Size and source.** The seven jars total 2.53 MiB. None of it is Mojang code.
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

1. **Service.** `mixin.service` and `mixin.bootstrapService` name `decaf.rt.mixin.impl.Service`. It is modelled on
   Knot's `MixinServiceKnot`:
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

   The host's MixinExtras config, `mixinextras.init.mixins.json`, is added last. On Fabric, MixinExtras is a builtin
   mod. Its plugin calls `MixinExtrasBootstrap.init()`.
4. **Decoration.** Each config gets `fabric-modId` and `fabric-compat`, as Fabric's decorator sets them.
   `src/mixin/compat.rs` computes `fabric-compat` with Fabric Loader 0.19.3's `FabricMixinVersions` table and its
   version-interval algebra:

   | Minimum `fabricloader` | `fabric-compat` |
   |---|---|
   | ≥ 0.19.0 | 17001 |
   | ≥ 0.18.4 | 17000 |
   | ≥ 0.17.3 | 16005 |
   | ≥ 0.16.0 | 14000 |
   | ≥ 0.12.0-, or no dependency | 10000 |
   | older | 9002 |

   The minimum is taken from the `depends` interval AND NOT the `breaks` interval.
   - **Unknown level.** If Decaf cannot compute the level, the config weaves nothing. All its mixins are left to
     H5a, because the compatibility level changes how injectors apply.
   - **Duplicate paths.** Two mods naming the same config path stop the launch with Fabric's message.
5. **Phases.** `gotoPhase(INIT)`, then `gotoPhase(DEFAULT)`. The transformer is taken from
   `offer(IMixinTransformerFactory)`.
6. **Selection.** `Entrypoints.open` calls `start()` once the loader exists. `start()` transforms a probe class no
   config names. Mixin then selects and prepares every config, so plugin `onLoad` runs before the first mod class
   loads, as on Fabric.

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
- **Rewrite cache key.** The key of a woven class is `RewriteCache.key(url) + "\nmixin " + sha256(woven bytes)`.
  - The jar fingerprint covers the jar alone.
  - The woven-bytes digest also covers every config and mixin, each plugin's answers and the Mixin build.
  - A cached rewrite of a woven class is therefore never served for unwoven bytes, and the reverse.
  - `tests/mixin.rs` `rewrite_cache_key_includes_the_weave` pins this. It runs the same jar and cache directory with
    Mixin, without Mixin, and with Mixin again.
- **Mixin's own classes.** The parent loader supplies `org.spongepowered.` and `com.llamalad7.mixinextras.`. The
  prefixes are parent-first, so a mod's bundled copy never shadows the running weaver.

### Failure model

A transformation that throws mirrors Knot's `"Mixin transformation of <class> failed"`. Examples: an injector with
`require` that finds no target, an invalid mixin in a required config, or `IllegalClassLoadError` for a direct load
of a mixin class.
- The class is counted: `Owner#<load>()V`, read once by `src/mixin/mod.rs`.
- The load is refused with `Refused("Mixin transformation of X failed: <cause chain>")`.

Real Fabric crashes at that point. Decaf refuses and counts instead, and never defines the unwoven class.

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

### Fabric fidelity

| Matches Fabric Loader 0.19.3 | Differs, and how it is handled |
|---|---|
| Mixin, ASM and MixinExtras versions and bytes | Only mixins whose targets are all mod (or absent) classes reach Mixin. Each config is served with its `mixins`/`client`/`server` lists filtered (`Configs.java`). Everything else in the config is unchanged: package, plugin, refmap, priority, `required`, injector defaults. **Consequence:** a plugin's `acceptTargets` sees the reduced target set. |
| Config order, `fabric-modId`, `fabric-compat` | A mixin that targets a mod class *and* a game class is left to H5a. Every load of its mod target counts (`unwoven_targets`). |
| Side selection of configs and of `client`/`server` lists | A plugin's `getMixins()` extras bypass the filter. A game target there is inert: no game class is ever defined by the mod loader. |
| Builtin MixinExtras 0.5.4 config, compat 10000 | A mod that bundles a newer MixinExtras gets the host's 0.5.4. This is not detected yet: open item. |
| Plugin `onLoad` before the first mod class | Plugins run in the JVM. The interpreter still runs them too, for its own checks. Any host calls they make are seen twice. |
| No refmap remapper | Fabric installs `MixinIntermediaryDevRemapper` only in development, so there is nothing to match. |
| — | H6's stack-map hierarchy is read from raw class resources. An interface or superclass a mixin adds is invisible to it. A frame that depends on one would fail verification (a refusal, not a guess). |
| — | Woven classes are rewoven on every launch. Only H6's rewrite of the woven bytes is cached. |

When sponge-mixin is absent, nothing changes: the H5a lists (`weave_refused`, `weave_counted`) apply as before.
These are the own-jar targets the interpreter weaves, plus plugin-only interpreted state. When Mixin runs,
`FabricClassLoader` ignores them, because the JVM itself now gives the exact answer.

H5a's mixin-package model is also left to Mixin when Mixin runs. As on Knot, Mixin lets through the loads it makes
while selecting, such as Collective's plugin, which lives inside its own mixin package. It refuses a later direct
load in its own transformation (`IllegalClassLoadError`), which is refused and counted as above.

H5a's other refusals and counts still apply in both cases:
- failed required targets and their descendants;
- bootstrap static state shared with the interpreter.

## Target classes

Corpus census of the 60 corpus jars (40 Fabric and 20 NeoForge, nested jars included). The tool is
`scratch/census/MixinCensus.java`, not committed. 59 jars declare mixins: 127 configs and 2,539 mixin classes. A
class with targets in several categories counts once per category.

| Target | Mixin classes | Phase 1 |
|---|---|---|
| Own jar (root or nested) | 9 | **woven** |
| Another mod (cross-mod, #714) | 50 | **woven** |
| A mod not in the set (optional integration) | 43 | Mixin skips the target with a warning, as on Fabric |
| Fabric/NeoForge loader or API implementation (host-modelled, parent) | 10 | left to H5a |
| Game, common/server (`net.minecraft.*`, `com.mojang.*`) | 1,262 | left to H5a + hook tier |
| Game, client other than GUI | 836 | left to H5a + hook tier |
| Game, client GUI (`net.minecraft.client.gui.*`) | 318 | left to H5a + hook tier |
| Game, menus (`net.minecraft.world.inventory.*`, `*Menu`) | 12 | left to H5a + hook tier |

Phase 1 weaves 102 mixin classes, 4% of the corpus, in 26 jars. That small share is expected: the corpus is mostly
game mixins. Phase 1's value is that mod targets are now **exact** instead of refused or counted, and that #714
becomes a correct answer. Grade movement on H8 is limited for the same reason (see
[Corpus parity](#corpus-parity)).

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

### 3. Count or refuse

Everything else: world, entity, rendering and networking internals that Rust runs. That is most of the 1,262
common and 836 client classes, including 201 `@Overwrite` and 201 `@Redirect` members on common game classes.
- These stay with H5a's decisions.
- A mod class whose weave left such a mixin out counts on every load.
- A required config whose game target fails refuses, as the interpreter does.
- Nothing is approximated.

## Parity per kind of mixin (for H8)

"Interpreter" means Decaf's interpreter on `main`. "HotSpot before" is `origin/hotspot` with H5a. "HotSpot H7" is
this branch.

| Kind (mod-class target) | Interpreter | HotSpot before | HotSpot H7 | Grade H8 should give |
|---|---|---|---|---|
| `@Inject` `HEAD`/`RETURN`/`TAIL`, non-cancellable | woven by the bounded weaver | load refused (own-jar weave target) | woven by Mixin | MATCH if the interpreter's weave is exact |
| Cancellable `@Inject` `HEAD` on a value-returning method | skipped (`Cancellable`), load counted | load counted, original class runs | woven | **HotSpot more correct** |
| `@Redirect`, `@ModifyArg(s)`, `@ModifyVariable`, `@ModifyConstant`, `@Overwrite`, `INVOKE` anchors, slices | skipped (`UnsupportedFamily`/`NonHeadAnchor`/`SelectorModifier`), counted | counted | woven | **HotSpot more correct** |
| MixinExtras on mod classes (`@WrapOperation`, `@ModifyExpressionValue`, `@WrapMethod`…) | discovered, not applied | counted | woven (host MixinExtras 0.5.4) | **HotSpot more correct** |
| `@Accessor`/`@Invoker` on mod classes | woven | refused (accessor owner) | woven | MATCH |
| Config plugin (`onLoad`, `shouldApplyMixin`) | runs on the interpreter heap; plugin-gated plans skipped (`ConfigPlugin`) | second Java initialization counted (`Main#<load>()V`) | runs once in the JVM, veto honoured | **HotSpot more correct** |
| Cross-mod target (#714) | **wrong**: weaves nothing and counts nothing | load counted | woven | **HotSpot more correct**: the interpreter's answer is silently wrong |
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

`tests/fabric_entrypoints.rs` still pins the H5a answers without Mixin, including #714's interpreter answer.

## Memory and startup at 200 mods

`scripts/mixin_scale.py` generates 200 synthetic Fabric mods and launches all of them in one `decaf-hotspot run`, in
two variants:
- **plain:** each mod has a target class, ten filler classes and an entrypoint that calls them. There are no
  mixin configs, so Mixin never boots.
- **woven:** the same mods, each with one config holding three injectors on its own target (cancellable `@Inject`,
  `@ModifyArg`, `@Redirect`) and an `@Accessor`. Every fourth mod also injects into the previous mod's target.
  That gives 449 mixins in 201 configs (the host's MixinExtras config included), and 200 woven classes.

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

H8's board covers the 40 Fabric corpus jars, 3 runs each, with `tools/hotspot_parity.py --agentbox` in a private
sandbox. The NeoForge half was left out: on `origin/hotspot` its HotSpot reports lack `schema_version` and stop the
tool. That is pre-existing, and H8's to fix.

| Grade | `origin/hotspot` 3abc65f73 | this branch |
|---|---|---|
| MATCH | 14 | 13 |
| HOTSPOT_BETTER | 0 | 0 |
| HOTSPOT_UNVERIFIED | 5 | 5 |
| HOTSPOT_WORSE | 6 | 7 |
| NOT_REACHED | 2 | 2 |
| DIVERGENT | 13 | 13 |

One grade moved, and three other HotSpot answers changed without a grade change:

- **CrashAssistant: MATCH → HOTSPOT_WORSE.** Its config plugin's `onLoad` now runs in the JVM, as on Fabric, and
  reads `FabricLoader.getLaunchArguments`. That is a counted `String[]`, which H2's placeholder decision refuses at
  return, so config selection fails and the launch is refused with that reason. Before, only the interpreter ran
  the plugin, counted the call and continued.
  - The HotSpot answer is honest: Decaf has no array to give.
  - The grade returns when H2 answers or models `getLaunchArguments`.
  - The interpreter still runs the plugin as well, so its two host calls are counted twice (open item).
- **Collective (NOT_REACHED).** It now has 4 counted calls instead of 7. Its two plugins initialize `DuskConfig`
  classes once, in the JVM, so H5a's three second-initialization load counts are gone. This is the plugin row of
  the parity table on a real jar. The plugin lives inside its own mixin package, which is how the mixin-package
  rule above was found.
- **entityculling (HOTSPOT_WORSE).** Its `DebugScreenEntriesAccessor` targets a game GUI class, so Mixin is not
  given it.
  - Before, the direct load was allowed and the unwoven invoker body threw `AssertionError`.
  - Now Mixin refuses the load as a mixin-package class (`IllegalClassLoadError`), and the load is counted.
  - Both answers are wrong for Fabric, and the new one says so. Phase 2's shim accessors are the fix.
- **sodium (DIVERGENT).** Its plugin's `onLoad` reads its config file. H6 refuses `FileInputStream` for mod code, so
  selection fails there instead of at the later Fabric API entrypoint. H6 has no answer yet for config-file reads
  from plugins; the interpreter models them.

No jar moved to HOTSPOT_BETTER. As the census predicts, the corpus's mod-class mixins sit in jars whose launches stop
for other reasons first: game-target counts, shim gaps and H2 refusals. The parity cells above stay pinned by
`tests/mixin.rs` until those clear.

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
- **Bundled MixinExtras.** Detect a mod-bundled MixinExtras newer than 0.5.4. It should refuse or count rather than
  run on the older host copy.
- **H6 hierarchy.** H6's hierarchy resolver should see mixin-added supertypes, for example by resolving through the
  loader's woven definitions.
- **Interpreted plugins.** Stop running config plugins on the interpreter once HotSpot owns them. Today their host
  calls are seen twice.
- **Config-file reads in plugins.** Plugins that read their config file in `onLoad` (sodium) need H6 to answer
  config-file reads the way the interpreter models them.
- **Arrays from counted calls.** H2's array placeholders (CrashAssistant's `getLaunchArguments`).
- **Lithium.** Decaf's resolver lacks `mixinextras` in `HOST_PROVIDED_MODS`, so Lithium is refused before H7 can
  run. That is an interpreter-side change.
