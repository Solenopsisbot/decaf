# NeoForge on HotSpot

Nature's Compass returns `ran-hollow` on both runtimes with the same seven counted calls and the same three game listeners. Across 20 routing-corpus jars and 10 oracle jars, all 30 ordered registration lists match, 23 verdicts match, and 12 jars match on registrations, verdict and counted calls together. Two of those 12 have no dedicated-server entrypoint. Twenty-nine of the 30 registration matches compare two empty lists; Curios accounts for the only nonempty one. Measured on `hotspot` with H6, H4 and H5a merged (`355bf8aa3`).

## What runs

`decaf-hotspot run --kind neoforge` uses Decaf's metadata reader, physical-side filter, JarJar resolver and constructor selection. It stages the selected nested archives on the mod class path. A repeatable `--link` puts a sibling's bytecode on the JVM class path and gives the host models only its metadata, service providers and resource-pack layers. The models' linked class table stays empty: no linked class is ever interpreted for a HotSpot run, so a host model that reaches one counts the call instead of running it. The root jar supplies the entrypoints for each invocation, as in the interpreter probe. Everything specific to NeoForge lives in `src/loader/neoforge.rs`; `main.rs` only dispatches to it. H5a's `loader/run.rs` still carries the spike's construct-only NeoForge branch, with `neoforge_args` in `main.rs` and `Driver.neoforge`. It is unreachable from the command line now, and those three pieces can be deleted together.

1. Construct each selected `@Mod` class on HotSpot with its own `ModContainer`, its container's `IEventBus`, and the current `Dist` when requested. A primitive or any other unsupported parameter refuses the constructor: the loader has no value the real FML would pass. For a jar with several entry classes, a failure is recorded and the remaining constructors run.
2. Initialize the matching `@EventBusSubscriber` classes for each successfully constructed container. The interpreter model validates each `@SubscribeEvent` method and chooses the game or mod bus. Explicit registrations and listener removal use the same validator and the jar's actual metadata.
3. Post `FMLConstructModEvent`, then execute the deferred work in enqueue order. The game embedding's attachment `RegisterEvent` evaluates each bus-registered supplier on its owning VM and binds its holder after validating the result. A supplier failure leaves its holder unbound and produces a diagnostic. This attachment step lives in the interpreter's game embedding; the standalone interpreter probe omits it, so it is a HotSpot-only step and not parity. Every call into mod bytecode (constructor, listener, deferred task and attachment supplier) runs inside H6's `Boundary.stageGuard`. A sandbox refusal therefore fails its stage even when the mod catches the exception, and the refusal stays counted.
4. Bind holders, post `FMLCommonSetupEvent`, then post the side-specific setup event. Run the deferred queue after each stage. General registry, config-loading and other registration-event subscriptions stay counted by event class, following Decaf's lifecycle model. Calls on a `ModConfigSpec.Builder` and `ModContainer.registerConfig` use the host's config model. The loader does not manufacture a `ModConfigEvent.Loading`.
5. Post IMC enqueue and process, load complete, and finally `RegisterPayloadHandlersEvent`. The final event goes to each container one priority at a time. Lifecycle callbacks and deferred work run with their container active. IMC uses the host's queue and loaded-mod check. Message filtering calls the actual Java predicate and returns a JDK stream of host-backed message records.

Before the loader opens, slf4j is bound to the game's Log4j with FML's own server configuration (root ALL, FML's marker filters, `FORGEMOD` a child of `LOADING`), so a mod's logger answers as on the real NeoForge server ([sandbox.md](sandbox.md), "Game logging").

The embedding borrows bridge state only while consulting the model. It releases the borrow before calling a mod's constructor, listener, supplier, IMC predicate or deferred task. This permits callbacks to register more listeners or work. Game listeners are retained for the embedding and reported by event name. Game ticks and a full multi-root pack boot are outside this probe. [Loading stages](../../crates/horizon-native-java/src/neoforge_lifecycle.rs) · [Subscriber injection](../../crates/horizon-native-java/src/neoforge_inject.rs) · [Game registration pass](../../mod/src/content.rs)

## Library mod results

| Root and class path | Interpreter stop | HotSpot stop | Next owner |
| --- | --- | --- | --- |
| Balm | `DeferredRegisters.get` calls `Registry.key()` on null. 8 counted. | Same dereference at `DeferredRegisters.java:17`. Reading `NeoForgeRegistries.CONDITION_SERIALIZERS` is counted and returns null. 3 counted. | H4, registry model |
| Waystones alone | Reaches the end with 2 counted Balm calls. | Class linking fails on missing `BalmModule`. 1 counted class lookup. | Supply Balm with `--link` |
| Waystones with Balm | `ConfigSchemaImpl.addAndReturn` calls `Table.put` after a counted `Tables.newCustomTable`. 16 counted. | Real Guava gets past schema construction. Balm reaches `NeoForgeBalmConfig.registerConfig:290`. The bridge refuses the host's nonempty `Optional<ModContainer>` returned by `ModList.getModContainerById`. 44 host unknowns and 1 bridge refusal. | H2, materialize the JDK Optional with the same container |
| Puzzles Lib | `ModConstructorImpl.construct` throws a null-pointer exception. 2 counted. | `ProxyImpl.lambda$static$0` is counted through the host callback path and produces null. `ModConstructor.construct:37` reaches `Objects.requireNonNull`. 1 counted. | H2/H4, execute `Util.make`'s supplier on its owning VM |
| Visual Workbench alone | Reaches an unlinked Puzzles Lib data-provider call and throws. 2 counted. | Class linking fails on missing Puzzles Lib `ModConstructor`. 1 counted class lookup. | Supply Puzzles Lib with `--link` |
| Visual Workbench with Puzzles Lib | `ConfigHolder.builder` attempts `ModContext.getConfigHolder()` on null. 2 counted. | The host counts `ProxyImpl.lambda$static$0` once. Its null result reaches `Objects.requireNonNull` at `ModConstructor.construct:37`. The linked proxy bytecode stays on HotSpot. Zero bridge refusals. | H2/H4, JVM callback and object identity |
| GlitchCore | The jar's `PacketHandler.register` throws `UnsupportedOperationException`. 0 counted. | Same exception in the jar at `PacketHandler.java:24`. 0 counted. | H7, apply the jar's declared `impl.MixinPacketHandler` |
| Biomes O' Plenty with GlitchCore and TerraBlender | GlitchCore's `Environment.getConfigPath` throws during initialization. 2 counted. | Same GlitchCore method throws `UnsupportedOperationException` at line 18. 1 counted, for the `FLUID_TYPES` registry key. | H7 for the jar's declared `impl.MixinEnvironment`, H4 for the registry key |

Both GlitchCore method bodies directly throw at bytecode offset 7. The jar lists both platform mixins in `glitchcore.neoforge.mixins.json`. Running the real JDK leaves those placeholder bodies intact until the mixins are applied.

Curios registers `slot_type`, `curios_container`, `equip_curio`, `inventory`, and `attribute_modifiers` in the same order and with the same registry and declaration fields on both VMs. Its constructor stops on HotSpot when `ModConfigSpec.Builder.configure` returns a host-allocated Commons Lang `ImmutablePair`. H2/H4 own this callback and object crossing. Bookshelf has the same Optional boundary as linked Waystones. Jade exposes an H3 method-shape mismatch for `LogUtils.getLogger()`. With H6 on the branch, the JDK calls behind six earlier refusals are now counted or refused at the call site. No Chat Reports is hollow with one count (`Charset.displayName`), e4mc and Sound Physics count `Files.newOutputStream`, and both Xaero jars are refused for `FileOutputStream.<init>`, which writes a file. HotSpot refuses these jars where the interpreter runs them to a hollow or clean verdict: the interpreter answers these JDK calls without the side effect, and a real loader would perform it. Lithostitched and TerraBlender stop with `ExceptionInInitializerError`.

Inventory Profiles Next catches and prints a JVM linkage failure for its missing external `LogBase` class, so its constructor returns. Both runtimes report hollow with one count: HotSpot records `LogBase#<load>()V` and the interpreter records `LogBase#info`. The `<load>` row is H5a's: `ModClassLoader` records every lookup it fails, whether or not mod code catches the resulting error, and the launcher counts one `<load>()V` per record. The NeoForge run calls the same `record_missing_loads`. Collective 8.82 has several entry classes. Its legacy Forge entry fails to link `net.minecraftforge.fml.ModLoadingContext`, which is counted as one `<load>()V`, and its other entry gives it a partial verdict. Lithium's one shared count is the listener for `DataMapsUpdatedEvent`. Its five interpreter-only calls are two fastutil iterators, `Mth.<clinit>` and two `LoadingModList.getMods` calls. Shogi matches on nine codec calls and one listener for `AddServerReloadListenersEvent`.

## Nature's Compass

The spike stopped on a null `ModConfigSpec.Builder.comment` result. The bridge now recognizes a host-modeled shim builder and uses the resident model for subsequent calls. A host-backed `Codec` also forwards its interface default methods to the host. Its counted placeholder therefore preserves the interpreter's diagnostics.

| Counted once on each runtime | Receiver, field or event |
| --- | --- |
| `BlockPos.CODEC` | codec field |
| `Codec.listOf` | host-backed codec |
| `Codec.xmap` | host-backed codec |
| `PermissionTypes.BOOLEAN` | permission type field |
| `IEventBus.addListener` | `BuildCreativeModeTabContentsEvent` |
| `IEventBus.register` | `PermissionGatherEvent.Nodes` |
| `AutomaticEventSubscriber.inject` | `RegisterEvent` |

Each runtime also records one `server_tick_start`, one `server_tick_end`, and one `server_stopping` listener. Both have zero content registrations. HotSpot reports zero bridge refusals.

## Per-jar parity

Dedicated-server role, one root jar per process, three fresh processes per runtime on agentbox standard-4 with JDK 25. Counts are medians. The ordered registrations (registry, ID, declaration type and typed flag), normalized verdicts and counted-call multisets were stable across the three repetitions. “I / H” means interpreter / HotSpot. A counted call includes a host unknown or an explicit bridge refusal. “Unmatched” is the multiset difference in each direction, including multiplicity and the exact call or refusal text. A missing class increments its `#<load>()V` row even when mod code catches the exception. An explicit exception thrown by the mod can still refuse an entrypoint with zero counted calls. “No entrypoint” is a discovery result. An interpreter `execute` error maps to `refused` when all entrypoints failed.

| Fixture observation | Interpreter probe | HotSpot probe |
| --- | --- | --- |
| Six shared registrations | Constructor, attachment declaration, setup, subscriber, deferred work, IMC | Same six records in order |
| Injected `Dist` identity | Neutral interpreter marker | **HotSpot-only** identity with `Dist.DEDICATED_SERVER`, observed via one extra registration |
| Attachment registry pass | Declaration recorded, supplier uncalled | **HotSpot-only** supplier execution and holder binding, observed via one extra registration |

### Routing corpus

| Jar | Interpreter | HotSpot | Registrations I / H | Counted I / H | Unmatched I / H |
| --- | --- | --- | ---: | ---: | ---: |
| `BadOptimizations-2.4.1-26.3-forge.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `BetterF3-20.0.0-NeoForge-26.3.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | partial | refused | 0 / 0 | 104 / 1 | 104 / 1 |
| `ImmediatelyFast-NeoForge-1.17.1+26.3.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `InventoryProfilesNext-neoforge-26.3-2.3.8.jar` | hollow | hollow | 0 / 0 | 1 / 1 | 1 / 1 |
| `Jade-mc26.3-NeoForge-26.3.5.jar` | partial | partial | 0 / 0 | 19 / 7 | 12 / 0 |
| `NoChatReports-NEOFORGE-26.3-v2.21.0.jar` | hollow | hollow | 0 / 0 | 1 / 1 | 1 / 1 |
| `chat_heads-1.3.2-neoforge-26.3.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `collective-26.3.0-8.82.jar` | partial | partial | 0 / 0 | 15 / 12 | 4 / 1 |
| `e4mc-neoforge-6.2.3.jar` | hollow | refused | 0 / 0 | 13 / 1 | 13 / 1 |
| `entity_model_features-3.3.12-26.3-neoforge.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `fancymenu_neoforge_3.9.14_MC_26.3.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `lithium-neoforge-0.26.3+mc26.3.jar` | hollow | hollow | 0 / 0 | 6 / 1 | 5 / 0 |
| `lithostitched-2.0.6-neoforge-26.3.jar` | refused | refused | 0 / 0 | 6 / 11 | 6 / 11 |
| `moreculling-neoforge-26.3-1.9.1.jar` | no entrypoint | no entrypoint | 0 / 0 | 0 / 0 | 0 / 0 |
| `skinlayers3d-neoforge-1.11.4-mc26.3.jar` | clean | clean | 0 / 0 | 0 / 0 | 0 / 0 |
| `sodium-extra-neoforge-0.9.5+mc26.3.jar` | no entrypoint | no entrypoint | 0 / 0 | 0 / 0 | 0 / 0 |
| `sound-physics-remastered-neoforge-1.5.2+26.3.jar` | clean | hollow | 0 / 0 | 0 / 1 | 0 / 1 |
| `xaerominimap-neoforge-26.3-26.6.2.jar` | hollow | refused | 0 / 0 | 502 / 2 | 502 / 2 |
| `xaeroworldmap-neoforge-26.3-1.47.2.jar` | hollow | refused | 0 / 0 | 434 / 1 | 434 / 1 |

### Oracle mods

| Jar | Interpreter | HotSpot | Registrations I / H | Counted I / H | Unmatched I / H |
| --- | --- | --- | ---: | ---: | ---: |
| `BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | refused | refused | 0 / 0 | 3 / 2 | 2 / 1 |
| `GlitchCore-neoforge-26.3-26.3.0.0.5.jar` | refused | refused | 0 / 0 | 0 / 0 | 0 / 0 |
| `NaturesCompass-26.3-3.3.1-neoforge.jar` | hollow | hollow | 0 / 0 | 7 / 7 | 0 / 0 |
| `TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | refused | refused | 0 / 0 | 1 / 0 | 1 / 0 |
| `balm-neoforge-26.3-26.3.0.3.jar` | refused | refused | 0 / 0 | 8 / 3 | 5 / 0 |
| `curios-neoforge-17.0.0+26.3.jar` | hollow | refused | 5 / 5 | 35 / 4 | 32 / 1 |
| `puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | refused | refused | 0 / 0 | 2 / 1 | 2 / 1 |
| `shogi-neoforge-26.3-26.3.0.3.jar` | hollow | hollow | 0 / 0 | 10 / 10 | 0 / 0 |
| `visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | refused | refused | 0 / 0 | 2 / 1 | 2 / 1 |
| `waystones-neoforge-26.3-26.3.0.2.jar` | hollow | refused | 0 / 0 | 2 / 1 | 2 / 1 |

On the client role, Sodium Extra is hollow on both runtimes with 2 / 1 counted. More Culling is partial / refused with 25 / 1 counted. HotSpot needs the external AutoConfig `ConfigSerializer` class at constructor linkage. Both client comparisons have zero registrations. Linked runs and these client runs are additional to the 30-row totals.

## Known gaps

- **Thread names.** Real FML runs construction and the parallel lifecycle events on `modloading-worker-<index>` ForkJoin workers (or `modloading-sync-worker`), and which worker a listener sees depends on timing. Decaf runs them all on its dispatch thread, so a mod's `Thread#getName()` on that thread is counted on every NeoForge kind (`Bridge.dispatchNameCounted`, fail-closed: only a Fabric server launch marks the name exact). No NeoForge row reaches mod code today, since the shims are pinned stale, so this is latent until they are regenerated.

## Reproduction

Use the debug binaries from the root and standalone workspaces. Generate facts against the 26.3 server jar, NeoForge 26.3.0.101 universal, FML loader 12.0.12, bus 8.0.5 and mergetool 2.0.7 API. The census for this measurement included the table's jars, nested JarJar libraries, and the spike reference/input jars (Collective 8.88, Runes, Carry On, and the two Veinminer jars). It produced 3,620 shim types and 4,274 generated classes. The facts file has SHA-256 `e585e4fc026bf827d7854d32bcffe96f3df1d4dec426b64b07ca67560d50b32f`. The ten oracle versions were available in the shared NeoForge facts oracle cache after the original scratch worktree disappeared. The library class path came from the spike's `libs.tgz`. JarJar dependencies inside the modpack must be included in the census even when they live below `META-INF/jarjar/`.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
export LD_LIBRARY_PATH=/opt/jdk25/lib/server
s=crates/decaf-hotspot
env -u RUST_MIN_STACK cargo build --locked -p horizon-native-java --bin horizon-native-java
env -u RUST_MIN_STACK cargo build --locked --manifest-path "$s/Cargo.toml"
python3 "$s/tools/shimgen/api_census.py" "$census" "${input_jars[@]}" "${nested_jars[@]}"
python3 "$s/tools/shimgen/api_facts.py" "$facts" --census "$census" --api "${api_jars[@]}" --libs "${library_jars[@]}"
find "$s/java" -name '*.java' -print0 | xargs -0 javac --release 25 -d "$classes" "$s"/tools/shimgen/*.java
java -cp "$classes:$libraries" decaf.rt.ShimGen "$facts" "$shims"
for run in 1 2 3; do
    unshare -rn target/debug/horizon-native-java --json "$jar" neoforge >"interpreter.$run.json"
    unshare -rn "$s/target/debug/decaf-hotspot" run --facts "$facts" \
        --cp "$classes:$shims:$libraries" --kind neoforge "$jar" >"hotspot.$run.json"
done
```

Use `--link path/to/sibling.jar` before the root jar on both commands for the linked comparisons. The client switches are `--client-role` for the interpreter and `--kind neoforge-client` for HotSpot. Some mods print to stdout. The probe's JSON is the final line. The timed cost of loading was not measured.

The integration test builds the fixture once and runs the same jar on both normal CLIs. It compares the six shared registration records directly and asserts the two HotSpot-only steps separately, labelled HotSpot-only: the `Dist` branch and the attachment supplier. HotSpot's output for those two steps is never used as the interpreter's expectation. Further cases cover a primitive constructor parameter, a caught class-linkage failure, `--link` (the sibling's metadata, resources and service providers reach the host models while its class table stays empty), and a caught H6 refusal. For the refusal, the fixture calls `new URL(String)`, which H6 refuses, inside `try`/`catch (Throwable)` in the constructor, a static subscriber, a lambda listener, deferred work and an attachment supplier; each must fail its stage. A `System.gc()` runs before every lifecycle stage, so callbacks retained for the model are proven to survive a collection. A Fabric run of the same shim object checks that the routing change stays NeoForge-only. Set `DECAF_INTERPRETER` to use an existing native probe, or let the test build it from this checkout. [Integration test](../../crates/decaf-hotspot/tests/neoforge.rs)

## Shared integration points

| Files | Change |
| --- | --- |
| HotSpot `src/main.rs` | Six lines: the `--link` argument, and dispatch of `run --kind neoforge…` to `loader::neoforge::run` before H5a's `loader::run`. `--link` is refused for the other kinds. |
| HotSpot `src/loader/mod.rs`, `src/loader/neoforge.rs` | New. The whole NeoForge run: VM startup, lifecycle, missing-class counts and the report. |
| HotSpot `src/bridge.rs` | NeoForge context and three marked hooks: `retain_for_model(value)` after a call whose callback the host model keeps (for H2's handle table), listener registration through the jar's validator, shim-class objects routed to the model runtime (NeoForge only), and an IMC read that releases the bridge borrow before running a Java predicate. |
| HotSpot `tools/shimgen/SpikeShimGen.java`, `java/decaf/rt/neoforge/Lifecycle.java` | Dispatch host-backed interface defaults to the model. `Lifecycle.java` is new: it runs the mod's constructors, listeners, deferred work and attachment suppliers inside H6's `Boundary.stageGuard`. |
| Interpreter `src/lib.rs`, `src/main.rs`, `src/nested_jars.rs` | Metadata-only linking; the interpreter calls `neoforge_constructor` instead of its inline copy; H8's `registration_facts` in the error report; and `selected_nested_archives`, a 20-line wrapper over H5a's `discover` and `select_candidates`. |
| Interpreter `src/neoforge_attachments.rs`, `neoforge_bus.rs`, `neoforge_imc.rs`, `neoforge_inject.rs`, `neoforge_lifecycle.rs`, `neoforge_loader.rs` | Share the interpreter's registry, queue, listener validation, stage ordering and constructor selection with the JVM driver. |
| Game embedding `mod/src/runtime/` | Vendored copies of the nine interpreter library files above. The copy of `lib.rs` is named `mod.rs`. |

## Verification

| Check | Result |
| --- | --- |
| `cargo fmt --check` at the root and with `--manifest-path crates/decaf-hotspot/Cargo.toml`, plus top-level mod source rustfmt | Passed |
| `python3 tools/vendor.py` followed by `python3 tools/vendor.py --check` | 343 files match |
| `cargo clippy --locked --all-targets -- -D warnings` in both workspaces | Zero Clippy diagnostics. Cargo reports the existing unused manifest field `workspace.package.rust-version` at the root. |
| `cargo test --locked --manifest-path crates/decaf-hotspot/Cargo.toml` | 16 passed, 1 ignored, including the two-probe lifecycle test |
| `cargo clippy --locked -p horizon-native-java --all-targets -- -D warnings` | Zero Clippy diagnostics |
| `cargo test --locked -p horizon-native-java --lib` | 768 passed, 6 ignored |
| `cargo test --locked -p horizon-native-java --tests --no-fail-fast` | 425 integration test binaries plus the lib and bin unit tests: 2,186 passed, 0 failed, 18 ignored |
| `fixture_callbacks_review`, `fixture_deep_recursion`, `fixture_callbacks_rc261c` with debug info and the default stack size | 8 passed |
| `cargo build --locked --profile fast -p horizon-native-java -p horizon-jvm` | Both probes built |
| `python3 -m unittest tests.test_real_mod_corpus tests.test_real_mod_fixtures` | 27 run, 0 failures, one skip for the absent full server install |
| `python3 -m unittest discover -s tests` | 357 run, 0 failures, 4 skipped |
