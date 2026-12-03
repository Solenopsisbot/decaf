# Fabric on HotSpot

Runes 1.3.2 registers all 17 interpreter rows in order on HotSpot, including both BundleAPI components and the three typed rune pouches. Across the 40 Fabric corpus jars, 39 ordered registration sequences, 20 verdicts and 14 counted-call histograms agree. Fourteen jars agree on all three. Architectury accounts for the missing registration with the spike shims. A second 40-jar run with H3’s full API shims matches every ordered registration sequence.

## Loader contract

The launcher reads each root with Decaf's `NativeJar` and uses its checked, side-aware JiJ resolver to choose the original nested archives. Only declared candidates contribute Fabric mods. A nested candidate brings its own metadata, resources, service files and entrypoints. Archive indices distinguish unrelated jars with the same filename. Identical nested archives shared by roots are installed once. Different selected providers with an occupied id or alias produce the resolver's collision error.

The loader passes the Fabric identity, version, `provides` and required ids of each selected mod to Decaf's dependency planner. It seeds one host with the primary root and links the remaining roots. Metadata queries, registered content, callbacks and bootstrap share that host. A missing required provider refuses the launch during resolution. A jar containing both loader documents supplies its Fabric identity once.

All selected mod URLs share one Java context class loader so a nested entrypoint and its parent see the same class identity, static state and resources. The parent defines the JDK, Decaf runtime and shared game and loader API types. Selected mod implementations and their class resources take precedence over copies in the parent. This matters for Fabric API implementation classes bundled inside Sodium. The launcher runs dependencies first, uses mod id to break ties and preserves declaration order within each provider and stage. It invokes a fresh receiver for each instance declaration and resolves inherited initializers. Static method references run directly.

| Requested kind | Stages on the selected side |
|---|---|
| `fabric` (default) | `main`, then `server` |
| `fabric-client` | `main`, then `client` |
| `main`, `server`, `client` | Only that kind |
| `main-client` | Only `main`, with a client host |
| A comma-separated list | Each named kind in the supplied order. Including `client` selects the client host |
| A custom key | Decaf's explicit zero-argument, void `Class::method` contract |

Fabric declarations may be strings or objects with a `value` and adapter. Decaf resolves the default and Kotlin adapter markers. Other adapters record a failed entry. A class-only custom declaration has no startup invocation contract and records a failure. Mod-driven typed entrypoint queries depend on the host and bridge representations of the requested objects.

Before Java invocation, Decaf runs its bootstrap injectors once over the selected roots and nested jars. A throwing bootstrap prevents every entrypoint from running. For each declaration, Decaf evaluates config plugins and its entry-load decision. An uncertain entry load counts as `<load>`. The Java loader also counts attempts to load classes Decaf identifies as illegal, and refuses to execute original mod classes when Decaf's side-specific plan requires transformed bytecode. The JSON `mixin_configs` gives H7 each provider, config path and classpath index. H7 owns run-time weaving, transformations of shim targets and game-hook delivery after startup. H7 can resolve each path against the named classpath entry while the plan is alive. Decaf applies side and plugin selection when deciding their effects.

## Per-jar comparison

Each cell compares three fresh launches on agentbox standard-4 with Temurin 25.0.5. S means `main,server` and C means `main,client`. The client run was selected for a client-only root or one with a client declaration and no main declaration. Each root was tested alone with its declared nested jars. All three repetitions agreed on every reported verdict, registration and call multiplicity.

Registration equality requires the complete ordered sequence of `(registry, id, typed)`. The one unequal row marks the one-based index of the first difference. Counts include host unknowns and individual bridge refusals. The last numeric column compares the full histogram of call names, descriptors and refusal reasons. An equals sign means every multiplicity agrees. A pair counts distinct sites where each runtime has more calls than the other. Verdicts use Decaf's own classifier. A discovery or execution error with no verdict is a refusal. A refusal before discovery has zero registrations. For the six interpreter execute errors the stock probe omits registrations, so a reporting-only probe also emitted `host.registrations()` on that error path. All other error fields agreed with the stock probe in every repeat.

| Jar (without the .jar suffix) | Side | Interpreter | HotSpot | Registrations I/H | Counted calls I/H | Excess sites I/H | First difference or refusal |
|---|:---:|---|---|---:|---:|---:|---|
| `AdvancementScreenshot+26.2-1.2.0` | C | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `BedrockSkins-26.3-2.2.0` | S | ran-hollow | ran-hollow | 0/0 | 5/4 | 1/0 | JDK answers HexFormat.of |
| `CrashAssistant-fabric-26.2-26.3-1.11.14` | S | ran-hollow | ran-hollow | 0/0 | 4/4 | = | — |
| `CustomPlayerModels-Fabric-26.3-0.6.27f` | S | ran-hollow | refused | 0/0 | 4/1 | 3/1 | H2 FileSystem result |
| `ImmediatelyFast-Fabric-1.17.1+26.3` | C | refused | refused | 0/0 | 0/0 | = | No selected entrypoint |
| `InventoryProfilesNext-fabric-26.3-2.3.8` | C | refused | refused | 0/0 | 1/0 | 1/0 | Requires fabric-language-kotlin and libipn |
| `Jade-mc26.3-Fabric-26.3.5` | S | ran-hollow | refused | 0/0 | 8/6 | 2/0 | H3 static LogUtils.getLogger |
| `NoChatRestrictions-Fabric-MC26.3-v1.4.0` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `PatPat-1.3.2+26.3+fabric` | S | ran-partial | ran-partial | 0/0 | 12/2 | 10/2 | H2 FileSystem and Optional results |
| `StringDupersReturn-1.0.0-Fabric-26.3` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `appleskin-fabric-mc26.3-3.0.10` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `architectury-fabric-22.1.7` | S | ran-hollow | refused | 1/0 (#1) | 1/0 | 1/0 | H3 IntegratedServer hierarchy and static LogUtils.getLogger |
| `armor-stand-poses-fabric-26.3-1.4.0` | S | ran-hollow | ran-hollow | 0/0 | 6/1 | 5/0 | Codec builder calls differ (H3 / H4) |
| `baguettelib-26.3-Fabric-2.0.8` | S | ran-hollow | ran-hollow | 0/0 | 2/2 | = | — |
| `bannerpoint-fabric-1.2.0+26.3` | S | ran-hollow | refused | 0/0 | 1/0 | 1/0 | Requires fzzy_config |
| `clientsort-fabric-3.104.1+26.3` | S | ran-clean | refused | 0/0 | 0/1 | 0/1 | H2 FileSystem result |
| `cloth-config-fabric-26.3.161` | C | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `collective-26.3.0-8.88` | S | ran-hollow | ran-hollow | 0/0 | 6/3 | 3/0 | H6 URL.openConnection and H8 universal-jar probe |
| `combat-hitbox-1.0.11` | S | ran-hollow | refused | 0/0 | 1/0 | 1/0 | Requires cloth-config |
| `e4mc-fabric-6.2.3-modern` | S | ran-hollow | refused | 0/0 | 13/1 | 2/1 | H2 FileSystem result |
| `entity_model_features-3.3.15-26.3-fabric` | C | ran-hollow | refused | 0/0 | 27/0 | 18/0 | Requires entity_texture_features |
| `entityculling-fabric-1.12.2-mc26.3` | C | ran-hollow | ran-partial | 0/0 | 5/0 | 2/0 | H3 DebugScreenEntry interface and H4 WorldVersion |
| `fancymenu_fabric_3.11.0_MC_26.3` | S | ran-hollow | refused | 0/0 | 6/0 | 5/0 | Requires konkrete and melody |
| `iris-fabric-1.11.7+mc26.3` | C | refused | refused | 0/0 | 0/0 | = | Requires sodium. Interpreter found no entrypoint |
| `jei-26.3-fabric-31.14.0.72` | S | refused | ran-partial | 0/0 | 1/1 | 1/1 | Nested ConfigFabric completes. H2 FileSystem result |
| `konkrete_fabric_1.11.1_MC_26.3` | S | ran-hollow | ran-clean | 0/0 | 1/0 | 1/0 | JDK answers String.toUpperCase |
| `lithium-fabric-0.26.4+mc26.3` | S | refused | refused | 0/0 | 4/0 | 3/0 | Resolver requires mixinextras |
| `locator-heads-2.5.0` | S | ran-clean | refused | 0/0 | 0/1 | 0/1 | H2 FileSystem result |
| `mcwifipnp-2.1.4-26.3-fabric` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `midnightlib-fabric-1.10.0+26.3` | C | ran-hollow | refused | 0/0 | 4/0 | 4/0 | Requires fabric-resource-loader-v0 |
| `modernregsyncfix-2.0.0` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — |
| `moreculling-fabric-26.3-1.9.2` | C | ran-hollow | refused | 0/0 | 2/0 | 2/0 | Requires cloth-config |
| `naturally_trimmed-3.6.1+26.3-fabric` | S | ran-hollow | refused | 0/0 | 5/1 | 4/1 | H2 FileSystem result |
| `runes-fabric-1.3.2+26.3` | S | ran-clean | ran-hollow | 17/17 | 0/12 | 0/7 | H2 / H3 / H4. See Runes below |
| `servux-fabric-26.3-0.12.3` | S | refused | refused | 0/0 | 1/1 | = | Same bootstrap failure in Servux version lookup |
| `shogi-fabric-26.3-26.3.0.3` | S | ran-hollow | ran-hollow | 0/0 | 9/9 | = | — |
| `sodium-extra-fabric-0.9.6+mc26.3` | C | ran-hollow | refused | 0/0 | 5/0 | 3/0 | Requires sodium |
| `sodium-fabric-0.9.3+mc26.3` | C | refused | ran-partial | 0/0 | 77/77 | 1/1 | Nested entrypoints. H2 Optional and H3 DebugScreenEntry |
| `swinginglanterns-fabric-26.3-2.1.1` | S | refused | refused | 0/0 | 1/1 | = | Both reach Blocks.COPPER_LANTERN |
| `takeitout-1.2.1-26.3` | S | ran-clean | refused | 0/0 | 0/1 | 0/1 | H2 FileSystem result |

### Runes

Runes' two BundleAPI registrations occur while Decaf runs BundleAPI's mixin bootstrap callbacks on the shared host. The first is a typed data component, the second a data-component predicate. BundleAPI's own `main` entrypoint then runs before the two Runes declarations. HotSpot registers the sound, recipe type, serializer, menu, altar block and item, six stones and three pouches in interpreter order. The pouches exercise the 26.3 `SimpleMutableContainer(List)` and `GrowableContainerContents(List)` constructor chain and its inherited `items` field. The separate spike shim change retains the supplied Java list.

With the shared corpus facts, HotSpot records 12 unknowns across seven sites. The interpreter records zero. The focused spike facts produce the same registrations and nine unknowns. Both HotSpot runs complete every entrypoint. The corpus-shim release command below took a median 476 ms through startup and entrypoint execution over three fresh Runes processes on standard-4. Throughput and interpreter wall-clock time were not measured.

| HotSpot counted member | Corpus occurrences | Follow-up |
|---|---:|---|
| `RecipeSynchronization.synchronizeRecipeSerializer` | 1 | H4 Fabric API model and host argument |
| `DataComponentType.Builder.persistent` | 1 | H4 codec/builder state |
| `Item.hashCode` | 3 | H2/H3 receiver identity and dispatch, corpus shim only |
| `ItemLore.CODEC` | 3 | H3/H4 static codec field |
| `RecipeSerializer.streamCodec` | 1 | H4 serializer state |
| `ContainerComponentManipulators.ALL_MANIPULATORS` | 2 | BundleAPI's nested initializer runs on HotSpot. The single-root interpreter probe invokes only the root's declarations |
| `Shapes.or` | 1 | H2 array marshalling into H4's shape model |

### Reading the remaining differences

- Ten single-root HotSpot launches refuse a missing dependency during resolution. The standalone interpreter probe can enter those jars without folder-level dependency planning. Lithium illustrates a difference within Decaf itself. Its metadata model advertises MixinExtras, while the dependency planner omits the id from its list of host-provided requirements. H5a follows that planner.
- H2 cannot marshal the modelled `FileSystem` returned by `Path.getFileSystem` into a JDK object. Several entrypoints stop there. It also refuses a modelled `Optional` at `FabricLoader.getModContainer`. H3 owns JVM linkage errors such as the missing `IntegratedServer extends MinecraftServer` edge, the instance/static mismatch on `LogUtils.getLogger` and the class/interface mismatch on `DebugScreenEntry`. In Architectury, the missing first row is the typed `fabric:attachment_type` registration `architectury:item_entity_lifespan`.
- The JDK executes methods such as `HexFormat.of` and `String.toUpperCase` directly. H6 owns side-effect accounting where a difference involves files, threads or networking. H4 owns host-state-dependent answers reached after successful marshalling. H8 should retain the stage and failure reason even when verdicts match. For example, Iris reaches dependency resolution on HotSpot and entrypoint discovery in the interpreter. The standalone interpreter also runs NeoForge subscriber injection for some universal archives after Fabric entry. Collective's two subscriber-injection counts come from that probe behavior.
- A matched histogram can describe a shared failure. Servux reaches the same throwing bootstrap callback on both runtimes. Swinging Lanterns reaches the same counted copper-lantern field before a null receiver stops initialization.

### Cross-check with H3 full API shims

With H3’s `57c40b4f3` Fabric surface, **40/40 ordered registration sequences match**. Architectury contributes one typed attachment, Runes contributes 17 registrations and the other 38 sequences are empty on both runtimes. Verdicts match on 20/40, counted-call histograms on 14/40, and all three measures on 14/40. Every measure was stable in three fresh launches. Three rows change compared with the spike-shim table.

| Jar | H3 verdict | Registrations | Counted calls | Excess sites I/H3 |
|---|---|---:|---:|---:|
| Jade 26.3.5 | refused | 0 | 7 | 1/0 |
| Architectury 22.1.7 | ran-clean | 1 | 0 | 1/0 |
| Runes 1.3.2 | ran-hollow | 17 | 9 | 0/6 |

This run paired the unmodified H3 `facts.txt` and `shims.jar` from `decaf-hotspot-shims/57c40b4f3/fabric.tgz` with H3's facts reader, bridge adapter selection and field resolver in a scratch build of this loader. The library class path included 26.3's `com.mojang:logging:1.7.12`. The same release commands, jar hashes, stages and JVM flags apply. H3's class hierarchy and the real logging library let Architectury complete both entrypoints. In Sodium all four bundled Fabric lifecycle/renderer entrypoints run, and the root's remaining failure is the H2 `Optional` conversion.

Jade reaches `GameRules.registerInteger`. Its `jade.classtweaker` makes that exact private method accessible. The shared H3 artifact reflects vanilla access flags. H3 accepts repeatable `--fabric-rules MOD.jar` at surface generation time. A separate Jade run used its declared rule via `--fabric-rules Jade-mc26.3-Fabric-26.3.5.jar` and the resulting `decaf-hotspot-shims/977250daa-compatibility/jade-fabric.tgz`. All three launches matched the interpreter’s `ran-hollow` verdict, zero registrations and eight unknown calls with identical names, descriptors and multiplicities. Every entrypoint completed. Pack integration needs to pass each selected mod’s rule declarations to H3 when building the surface.

## Reproduction

The batch used the read-only `mixin-routing-corpus/fabric/` jars. All 40 filenames and SHA-256 digests matched the copies in the agentbox storage archive `decaf-hotspot-spike/corpus.tgz`. The archive also contains `corpus/corpus-fabric.txt`. The real library class path came from `decaf-hotspot-spike/libs.tgz`. Build both runtimes in the standard-4 `decaf-dev` snapshot with JDK 25 on the path. Run game-side Java under `unshare -rn`.

```bash
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
export LD_LIBRARY_PATH=/opt/jdk25/lib/server
spike=crates/decaf-hotspot
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java
env -u RUST_MIN_STACK cargo build --locked --release --manifest-path "$spike/Cargo.toml"

# Extract corpus.tgz and libs.tgz into scratch/ before this step.
out="$PWD/scratch/fabric-repro"
mkdir -p "$out/classes"
find "$spike/java" -name '*.java' -print0 | xargs -0 javac --release 25 -d "$out/classes"
libs=$(ls "$PWD"/scratch/libs/*.jar | tr '\n' ':')
facts="$PWD/scratch/corpus/corpus-fabric.txt"
java -cp "$out/classes:$libs" decaf.rt.ShimGen "$facts" "$out/shims"
jar cf "$out/shims.jar" -C "$out/shims" .
export DECAF_FABRIC_CP="$out/classes:$out/shims.jar:$libs"
export DECAF_JVM_OPTS='-XX:+UseSerialGC -Xmx640m'
export DECAF_FABRIC_FACTS="$facts"
export RUNES_JAR="$PWD/scratch/corpus/runes-fabric-1.3.2+26.3.jar"

# Substitute the jar and side from the table. Run three times per runtime.
target/fast/horizon-native-java --json "$RUNES_JAR" main,server
unshare -rn "$spike/target/release/decaf-hotspot" run --kind main,server \
  --facts "$facts" --cp "$DECAF_FABRIC_CP" "$RUNES_JAR"

env -u RUST_MIN_STACK cargo test --locked --manifest-path "$spike/Cargo.toml" --no-run
unshare -rn env -u RUST_MIN_STACK -u RUSTC_WRAPPER cargo test --locked --offline \
  --manifest-path "$spike/Cargo.toml" --test fabric_runes -- --nocapture
```

The Runes integration test checks all 17 triples and the three entrypoints. Its real fixture is opt-in via the variables above. The generated JiJ integration fixture runs in the normal HotSpot test suite and exercises shared state, instance construction, explicit methods, lifecycle order and a counted mixin load.

### Runes native stack check

Runes 1.3.2+26.3 passed at both requested stack sizes in the optimized release build. Each cell covers three fresh processes on x86-64 agentbox standard-4 with Temurin 25.0.5+8. A pass requires exit status zero, all three entrypoints completing, and all 17 interpreter registrations matching in order, id, registry and type.

| Release JVM options | Focused shims | Corpus shims | Effective launcher-thread stack |
|---|---:|---:|---:|
| `-Xss1m -XX:+UseSerialGC -Xmx640m` | 3/3 passed | 3/3 passed | 1,024 KiB |
| `-Xss512k -XX:+UseSerialGC -Xmx640m` | 3/3 passed | 3/3 passed | 512 KiB |
| H1's complete lowmem flag set at `97d14f8fa`, including `-Xss512k` | 3/3 passed | 3/3 passed | 512 KiB |

The commands used the release binary and Runes invocation above with `--kind fabric`, `RUST_MIN_STACK` unset and the JVM options supplied through `DECAF_JVM_OPTS`. The lowmem row used H1’s flags with the H5a launcher. Diagnostic repeats with `-Xlog:os+thread=debug` confirmed the stack HotSpot assigned to the initial attached thread at both sizes. Every launch reported `ran-hollow`, nine counted calls with focused shims or 12 with corpus shims, and zero bridge refusals.

The previously observed 1 MiB segfault occurred in a debug build. The debug-only 4 MiB default remains in place, and an explicit JVM stack option takes precedence.

## Integration files

- Under `crates/decaf-hotspot`, `src/main.rs` dispatches Fabric requests, `src/loader/mod.rs` declares the loader module and `java/decaf/rt/Driver.java` shares the active class loader and failure formatter with NeoForge. `java/decaf/rt/ModClassLoader.java` supplies the common transformer base.
- The separate spike-shim commit touches `java/decaf/rt/ShimGen.java`, `java/decaf/rt/ModClassLoader.java` and `java/decaf/rt/MutableContainerShim.java`. H3’s full generator has its own constructor and field projections. `scripts/build.sh` compiles the Java subpackages and `scripts/fetch_inputs.sh` reads the library bundle at its current storage key.
- `crates/horizon-native-java/src/dependencies.rs` exposes Fabric-only dependency nodes, `nested_jars.rs` returns the selected archives with their bytes, and `mixin_class_loading.rs` exposes preflight load decisions. The generated copies are `mod/src/runtime/dependencies.rs`, `mod/src/runtime/nested_jars.rs` and `mod/src/runtime/mixin_class_loading.rs`. Vendoring also brings `mod/src/runtime/mod.rs` up to date with the base branch's existing static-site invocation hook.

## Validation

All five HotSpot tests passed in agentbox with the real Runes fixture enabled, using both the focused and corpus facts. The interpreter library passed 764 tests with six ignored. Its CLI passed 11 tests. All 424 integration binaries completed under `--no-fail-fast` with 1,400 passed, zero failed and 12 ignored. Existing interpreter test expectations were unchanged.

Workspace and HotSpot formatting, mod formatting, vendor regeneration and consistency, workspace Clippy and the fast native/JVM build passed. The real-mod Python checks ran 27 tests with one skipped because the optional NeoForge server was absent. HotSpot Clippy reported three inherited diagnostics in `src/bridge.rs`, two receiver naming warnings and one collapsible conditional. The files changed by H5a had zero diagnostics.
