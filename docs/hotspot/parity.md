# Interpreter and HotSpot parity

## Scoreboard for 3 December 2026

Integration base `0f8e33584`. All 70 jars ran on agentbox standard-4 (4 vCPU, 12 GiB), Temurin 25.0.5+8 with Serial GC, compact object headers and a 640 MiB maximum Java heap.

| Grade | Fabric | NeoForge | NeoForge oracle | Total |
|---|---|---|---|---|
| MATCH | 13 | 6 | 1 | 20 |
| HOTSPOT_BETTER | 0 | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 5 | 4 | 0 | 9 |
| HOTSPOT_WORSE | 8 | 2 | 1 | 11 |
| DIVERGENT | 13 | 8 | 8 | 29 |
| INTERPRETER_CENSUS_BUG | 1 | 0 | 0 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 | 0 |
| **Total** | 40 | 20 | 10 | 70 |

Among the 29 divergent jars, 16 first differ in subscriptions, 1 in ordered registrations and 12 in explicit stops. ImmediatelyFast on NeoForge records a missing subscriber phase. Collective on Fabric records an interpreter census bug. CrashAssistant and Konkrete remain unverified.

For comparison, replaying the original spike shims with the revised grader produced 8 MATCH, 0 BETTER, 2 UNVERIFIED, 21 WORSE, 38 DIVERGENT and 1 interpreter census bug. The table above uses the integration branch’s full H3 artifacts.

### DIVERGENT jars and first differing facts

| Jar | Fact | Interpreter | HotSpot |
|---|---|---|---|
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | `events.events.player_respawn` | 1 | 0 |
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at org.anti_ad.mc.ipnext.InventoryProfilesKt.<clinit> | java.lang.NoClassDefFoundError at org.anti_ad.mc.ipnext.InventoryProfilesKt.<clinit> |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | `events.events.server_stopping` | 1 | 0 |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | `events.events.register_commands` | 1 | 0 |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | `events.events.player_join` | 1 | 0 |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | `stops[0]` | java.lang.IllegalArgumentException at net.mezzdev.config.value.ConfigValue.validateSerializerRoundTrip | decaf.rt.Refused at decaf.rt.Bridge.callNamed |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | `stops[0]` | java.lang.NullPointerException at net.caffeinemc.mods.lithium.fabric.LithiumFabricMod.onInitialize | decaf.rt.Refused at decaf.rt.Bridge.call |
| `fabric/naturally_trimmed-3.6.1+26.3-fabric.jar` | `events.unsupported.net/fabricmc/fabric/api/loot/v3/LootTableEvents.MODIFY` | 1 | 0 |
| `fabric/runes-fabric-1.3.2+26.3.jar` | `registrations[0]` | minecraft:data_component_type / bundleapi:custom_bundle_contents / custom:data_component | minecraft:sound_event / runes:crafting / opaque |
| `fabric/servux-fabric-26.3-0.12.3.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at fi.dy.masa.servux.util.StringUtils.getModVersionString | decaf.rt.Refused at decaf.rt.Bridge.callNamed |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | `stops[0]` | java.lang.NullPointerException at net.caffeinemc.mods.sodium.fabric.SodiumFabricMod.onInitializeClient | decaf.rt.Refused at decaf.rt.Bridge.call |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | `stops[0]` | java.lang.NullPointerException at dev.rilith.swinginglanterns.registry.SwingingLanternBlockEntityTypes.lanternBlocks · message Cannot invoke "net.minecraft.world.level.block.WeatheringCopperCollection.forEach(java.util.function.Consumer)" | java.lang.NullPointerException at dev.rilith.swinginglanterns.registry.SwingingLanternBlockEntityTypes.lanternBlocks · message Cannot invoke "net.minecraft.world.level.block.WeatheringCopperCollection.forEach(java.util.function.Consumer)" because the return value of "net.minecraft.world.level.block.Blocks.$decaf$get$COPPER_LANTERN()" is null |
| `fabric/takeitout-1.2.1-26.3.jar` | `events.events.player_join` | 1 | 0 |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | `events.events.register_commands` | 1 | 0 |
| `neoforge/collective-26.3.0-8.82.jar` | `events.events.block_break_before` | 2 | 0 |
| `neoforge/e4mc-neoforge-6.2.3.jar` | `events.events.register_commands` | 1 | 0 |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | `events.events.player_join` | 1 | 0 |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | `stops[0]` | java.lang.RuntimeException at dev.worldgen.apollib.config.ApollibConfigHolder.save | java.lang.NoClassDefFoundError at dev.worldgen.lithostitched.impl.platform.neoforge.LithostitchedNeoforge.<init> |
| `neoforge/moreculling-neoforge-26.3-1.9.1.jar` | `events.events.client_reload_listeners` | 1 | 0 |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | `events.events.player_copy` | 1 | 0 |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | `events.events.player_copy` | 1 | 0 |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at biomesoplenty.config.GenerationConfig.<init> | java.lang.NoClassDefFoundError at java.lang.ClassLoader.defineClass1 |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | `events.events.server_stopping` | 1 | 0 |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at terrablender.config.Config.parse | decaf.rt.Refused at decaf.rt.Bridge.callNamed |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | `stops[0]` | java.lang.NullPointerException at net.blay09.mods.balm.neoforge.core.internal.DeferredRegisters.get · message Cannot invoke "net.minecraft.core.Registry.key()" | java.lang.NullPointerException at net.blay09.mods.balm.neoforge.core.internal.DeferredRegisters.get · message Cannot invoke "net.minecraft.core.Registry.key()" because "registry" is null |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | `events.events.entity_load` | 1 | 0 |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | `stops[0]` | java.lang.NullPointerException at fuzs.puzzleslib.common.impl.core.context.ModConstructorImpl.construct | java.lang.NullPointerException at java.util.Objects.requireNonNull |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | `events.events.living_allow_death` | 1 | 0 |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | `stops[0]` | java.lang.NullPointerException at fuzs.visualworkbench.neoforge.VisualWorkbenchNeoForge.<init> | java.lang.NoClassDefFoundError at java.lang.ClassLoader.defineClass1 |

A different explicit stop can identify a linkage or loader gap. An observed registration or subscription difference can survive an unrelated refusal. The JSON preserves the complete records for triage.

### Cold and marginal measurements

Each cold figure includes process startup through exit, the census phases that the runtime implements and H1’s bounded JVM shutdown. Each warm worker preconditions one jar per loader family, then makes three passes in the same process. Every load parses the archive, discovers entrypoints, seeds fresh mod state and resolves selected entrypoint classes without initialization. HotSpot uses a fresh shim parent and mod class loader per sample. The interpreter resolves entries in the parsed class table. Warm figures cover loading through resolution and exclude mod constructors and lifecycle handlers.

The warm baseline is the process RSS before loading. Incremental RSS is measured just after resolution. Retained RSS is sampled with this jar and host still live after the interpreter heap collector and, on HotSpot, a serial full-GC checkpoint. State and class loaders are then released. These signed RSS differences include allocator reuse and page reclamation. Each table value is the median across the 70 per-jar medians of three.

| Metric | Interpreter | HotSpot |
|---|---|---|
| Cold wall, ms | 37.22 | 368.59 |
| Cold peak RSS, MiB | 24.62 | 128.87 |
| Warm load through resolution, ms | 13.88 | 27.58 |
| Warm baseline RSS, MiB | 138.74 | 230.65 |
| Warm incremental RSS, KiB | 0.00 | 8.00 |
| Warm retained RSS after GC, KiB | 0.00 | 8.00 |

Entrypoint resolution reported errors for 0 interpreter and 0 HotSpot jars. These attempts contribute to the measurements. Per-jar samples include the resolution errors.

<details>
<summary>Verdict and timings for each jar</summary>

| Jar | Grade | Verdict, interpreter / HotSpot | Cold wall, ms | Warm load, ms |
|---|---|---|---|---|
| `fabric/AdvancementScreenshot+26.2-1.2.0.jar` | MATCH | ran-clean / ran-clean | 8.2 / 310.6 | 0.3 / 11.9 |
| `fabric/BedrockSkins-26.3-2.2.0.jar` | HOTSPOT_UNVERIFIED | hollow / hollow | 80.7 / 525.7 | 47.7 / 81.8 |
| `fabric/CrashAssistant-fabric-26.2-26.3-1.11.14.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean | 73.2 / 403.9 | 44.0 / 58.8 |
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | DIVERGENT | hollow / refused | 111.1 / 528.5 | 65.5 / 93.1 |
| `fabric/ImmediatelyFast-Fabric-1.17.1+26.3.jar` | MATCH | refused / refused | 7.5 / 225.0 | 2.5 / 10.9 |
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | DIVERGENT | refused / refused | 61.1 / 340.6 | 39.0 / 51.7 |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | HOTSPOT_WORSE | hollow / refused | 46.9 / 575.0 | 27.2 / 48.5 |
| `fabric/NoChatRestrictions-Fabric-MC26.3-v1.4.0.jar` | MATCH | ran-clean / ran-clean | 7.3 / 342.3 | 0.6 / 9.6 |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | DIVERGENT | refused / refused | 38.3 / 361.0 | 15.7 / 28.2 |
| `fabric/StringDupersReturn-1.0.0-Fabric-26.3.jar` | MATCH | ran-clean / ran-clean | 8.6 / 260.9 | 0.6 / 10.3 |
| `fabric/appleskin-fabric-mc26.3-3.0.10.jar` | MATCH | ran-clean / ran-clean | 14.6 / 325.5 | 5.4 / 15.0 |
| `fabric/architectury-fabric-22.1.7.jar` | MATCH | ran-clean / ran-clean | 35.9 / 468.7 | 16.5 / 28.8 |
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | HOTSPOT_UNVERIFIED | hollow / hollow | 13.0 / 368.6 | 1.3 / 10.8 |
| `fabric/baguettelib-26.3-Fabric-2.0.8.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean | 13.8 / 330.7 | 2.9 / 11.1 |
| `fabric/bannerpoint-fabric-1.2.0+26.3.jar` | HOTSPOT_WORSE | hollow / refused | 12.9 / 315.4 | 2.2 / 11.0 |
| `fabric/clientsort-fabric-3.104.1+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 27.4 / 553.8 | 8.7 / 23.0 |
| `fabric/cloth-config-fabric-26.3.161.jar` | MATCH | ran-clean / ran-clean | 50.2 / 457.0 | 31.0 / 47.7 |
| `fabric/collective-26.3.0-8.88.jar` | INTERPRETER_CENSUS_BUG | hollow / hollow | 153.1 / 681.4 | 41.7 / 70.2 |
| `fabric/combat-hitbox-1.0.11.jar` | MATCH | hollow / hollow | 7.1 / 282.1 | 0.8 / 9.9 |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | DIVERGENT | hollow / refused | 158.3 / 498.3 | 27.4 / 40.6 |
| `fabric/entity_model_features-3.3.15-26.3-fabric.jar` | HOTSPOT_WORSE | hollow / refused | 37.5 / 335.4 | 15.1 / 30.2 |
| `fabric/entityculling-fabric-1.12.2-mc26.3.jar` | HOTSPOT_WORSE | hollow / refused | 198.3 / 678.6 | 85.9 / 120.7 |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | DIVERGENT | hollow / refused | 475.6 / 786.7 | 292.4 / 293.8 |
| `fabric/iris-fabric-1.11.7+mc26.3.jar` | MATCH | refused / refused | 69.9 / 383.6 | 105.1 / 130.5 |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | DIVERGENT | refused / refused | 125.6 / 552.5 | 71.2 / 94.3 |
| `fabric/konkrete_fabric_1.11.1_MC_26.3.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean | 143.1 / 459.0 | 50.5 / 72.1 |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | DIVERGENT | refused / refused | 127.5 / 314.4 | 23.5 / 41.8 |
| `fabric/locator-heads-2.5.0.jar` | HOTSPOT_WORSE | ran-clean / refused | 9.9 / 335.8 | 1.4 / 8.9 |
| `fabric/mcwifipnp-2.1.4-26.3-fabric.jar` | MATCH | ran-clean / ran-clean | 10.9 / 322.7 | 2.6 / 12.6 |
| `fabric/midnightlib-fabric-1.10.0+26.3.jar` | MATCH | ran-clean / ran-clean | 13.7 / 378.2 | 1.8 / 13.1 |
| `fabric/modernregsyncfix-2.0.0.jar` | MATCH | ran-clean / ran-clean | 7.6 / 275.7 | 0.5 / 9.0 |
| `fabric/moreculling-fabric-26.3-1.9.2.jar` | HOTSPOT_WORSE | hollow / refused | 25.3 / 310.0 | 8.1 / 19.3 |
| `fabric/naturally_trimmed-3.6.1+26.3-fabric.jar` | DIVERGENT | hollow / refused | 22.6 / 345.6 | 3.2 / 13.1 |
| `fabric/runes-fabric-1.3.2+26.3.jar` | DIVERGENT | ran-clean / hollow | 26.8 / 525.5 | 5.7 / 17.8 |
| `fabric/servux-fabric-26.3-0.12.3.jar` | DIVERGENT | refused / refused | 65.7 / 399.2 | 31.4 / 52.3 |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | MATCH | hollow / hollow | 37.0 / 523.7 | 12.3 / 30.4 |
| `fabric/sodium-extra-fabric-0.9.6+mc26.3.jar` | HOTSPOT_WORSE | hollow / refused | 34.9 / 343.9 | 8.4 / 21.3 |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | DIVERGENT | refused / refused | 184.3 / 380.8 | 67.9 / 93.6 |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | DIVERGENT | refused / refused | 54.5 / 375.4 | 29.7 / 46.0 |
| `fabric/takeitout-1.2.1-26.3.jar` | DIVERGENT | ran-clean / refused | 18.7 / 412.1 | 5.0 / 24.7 |
| `neoforge/BadOptimizations-2.4.1-26.3-forge.jar` | MATCH | ran-clean / ran-clean | 8.9 / 289.9 | 1.5 / 9.4 |
| `neoforge/BetterF3-20.0.0-NeoForge-26.3.jar` | MATCH | ran-clean / ran-clean | 18.4 / 368.7 | 7.1 / 16.9 |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | DIVERGENT | partial / refused | 32.5 / 430.1 | 8.3 / 20.5 |
| `neoforge/ImmediatelyFast-NeoForge-1.17.1+26.3.jar` | HOTSPOT_WORSE | ran-clean / ran-clean | 13.4 / 310.1 | 2.5 / 12.0 |
| `neoforge/InventoryProfilesNext-neoforge-26.3-2.3.8.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean | 67.3 / 356.9 | 37.8 / 53.0 |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | HOTSPOT_UNVERIFIED | partial / hollow | 52.1 / 421.1 | 28.3 / 52.4 |
| `neoforge/NoChatReports-NEOFORGE-26.3-v2.21.0.jar` | HOTSPOT_WORSE | hollow / refused | 19.2 / 408.6 | 4.9 / 15.8 |
| `neoforge/chat_heads-1.3.2-neoforge-26.3.jar` | MATCH | ran-clean / ran-clean | 11.9 / 277.9 | 2.7 / 10.9 |
| `neoforge/collective-26.3.0-8.82.jar` | DIVERGENT | partial / partial | 150.8 / 624.2 | 39.3 / 60.7 |
| `neoforge/e4mc-neoforge-6.2.3.jar` | DIVERGENT | hollow / refused | 143.0 / 454.6 | 20.7 / 38.8 |
| `neoforge/entity_model_features-3.3.12-26.3-neoforge.jar` | MATCH | ran-clean / ran-clean | 30.4 / 288.0 | 14.9 / 27.0 |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | DIVERGENT | ran-clean / hollow | 278.5 / 702.3 | 190.2 / 212.9 |
| `neoforge/lithium-neoforge-0.26.3+mc26.3.jar` | HOTSPOT_UNVERIFIED | hollow / hollow | 122.1 / 339.1 | 24.5 / 40.4 |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | DIVERGENT | refused / refused | 54.7 / 347.2 | 25.9 / 40.6 |
| `neoforge/moreculling-neoforge-26.3-1.9.1.jar` | DIVERGENT | partial / refused | 28.2 / 308.7 | 7.3 / 23.2 |
| `neoforge/skinlayers3d-neoforge-1.11.4-mc26.3.jar` | MATCH | ran-clean / ran-clean | 134.0 / 368.6 | 62.3 / 78.6 |
| `neoforge/sodium-extra-neoforge-0.9.5+mc26.3.jar` | HOTSPOT_UNVERIFIED | hollow / hollow | 33.5 / 333.0 | 8.5 / 19.4 |
| `neoforge/sound-physics-remastered-neoforge-1.5.2+26.3.jar` | MATCH | ran-clean / ran-clean | 79.0 / 324.2 | 4.4 / 16.4 |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | DIVERGENT | hollow / refused | 348.6 / 408.0 | 64.7 / 85.5 |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | DIVERGENT | hollow / refused | 199.8 / 378.5 | 44.6 / 71.0 |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | DIVERGENT | refused / refused | 180.6 / 593.7 | 142.5 / 176.3 |
| `oracle/GlitchCore-neoforge-26.3-26.3.0.0.5.jar` | MATCH | refused / refused | 14.4 / 362.6 | 3.4 / 11.6 |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | DIVERGENT | hollow / refused | 15.8 / 447.5 | 3.7 / 15.4 |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | DIVERGENT | refused / refused | 14.8 / 321.9 | 3.7 / 14.5 |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | DIVERGENT | refused / refused | 68.5 / 637.2 | 34.4 / 51.7 |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | DIVERGENT | hollow / refused | 33.7 / 404.6 | 12.1 / 25.9 |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused | 55.8 / 367.1 | 34.2 / 42.0 |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | DIVERGENT | hollow / refused | 37.6 / 356.4 | 12.9 / 23.5 |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused | 8.6 / 312.6 | 1.7 / 11.1 |
| `oracle/waystones-neoforge-26.3-26.3.0.2.jar` | HOTSPOT_WORSE | hollow / refused | 46.1 / 312.6 | 31.2 / 45.7 |

</details>

## Reproducing the scoreboard

From the checkout root, run one command.

```sh
python3 tools/hotspot_parity.py --agentbox
```

The harness builds the interpreter with the spike baseline’s `fast` release profile and builds the HotSpot driver. It downloads H3’s full 26.3 Fabric and NeoForge shim/facts pairs, selects the artifact matching the compiled Java bridge ABI and verifies both archive checksums. The JSON records the exact shim and facts SHA-256 for each loader. [Published shim artifacts](shims.md#build-artifacts-and-integration) Agentbox downloads the three read-only `pack-memory/{fabric,neoforge,oracle}.tar` archives into sandbox storage. The output, `scratch/results/parity.json`, includes each jar’s relative path and SHA-256, both normalized records, the first difference, and the warm samples. Each cold run has a private working directory, a network namespace and a 90-second deadline. When finished with the sandbox, run `agentbox destroy decaf-hs-parity`.

Both runners receive the same jar, entrypoint kind and physical side. Fabric tries main, server, then client. Client-only metadata selects client-role main, then client. NeoForge tries dedicated server, then client. Only “no entrypoint” advances discovery. Corpus mods run individually with the spike’s libraries and shims.

## Output contract and grading

```sh
decaf-hotspot run --facts-json --report-file facts.json --facts "$facts" --cp "$classpath" --kind "$kind" "$jar"
horizon-native-java --parity-facts "$jar" "$kind"
python3 tools/hotspot_parity.py --self-test
```

The HotSpot driver writes one JSON object to the report file before bounded JVM shutdown. Omitting the file sends that object to stdout, where guest code can also log. Contract version 2 supplies the verdict and reason, ordered registration rows (`registry`, `id`, declaration `type`), full host count histogram, raw bridge diagnostics, event histograms (`events` and `unsupported`), phase checkpoints, missing phases and process metrics. The interpreter adapter uses the opt-in census. Across 85 selected runs and discovery probes on the 70 jars, ordinary `--json` produced byte-identical stdout and stderr and the same exit status as the pre-parity CLI source.

The normalized JSON records each failure in order, with stage, site, exception class and original detail. Java frames retain the original line or bytecode offset in the detail. For comparisons the adapter uses the common owner and method, entrypoint, exception, message and causes. Opaque errors retain their diagnostic text. A discovery refusal, a process crash and a deadline have distinct stop records. A warm worker identifies the active jar before loading it. After a fatal warm sample the harness records the error and starts a preconditioned worker for the remaining jars. An interruption before publication leaves unknown output fields (`null`). A shutdown failure after publication preserves the observed output, the prior verdict and a structured shutdown stop. Across repetitions the grader compares the full non-metric records, retaining every variant in an unstable row.

| Grade | Evidence |
|---|---|
| MATCH | Equal observed registrations, event multiplicities, pairable counts, verdicts and comparable stops. A matching refusal has a different meaning from two clean runs. |
| HOTSPOT_BETTER | Reserved for a matched call-site oracle that verifies the answer and its effects as well as the matching concrete outputs. The harness currently supplies no such oracle. |
| HOTSPOT_UNVERIFIED | Fewer unknowns or more progress without that oracle, or diagnostics that cannot be paired. CrashAssistant includes `System#setProperty`, and Konkrete includes `String#toUpperCase`. |
| HOTSPOT_WORSE | Equal observed outputs but an earlier HotSpot refusal or additional counted calls, or a subscription that phase checkpoints attribute entirely to a missing NeoForge subscriber stage. |
| DIVERGENT | First conflicting registration, event multiplicity or equally progressed but different stop. Registration tails and event differences take priority over counts. |
| INTERPRETER_CENSUS_BUG | A Fabric run agrees through its entrypoint, then the interpreter’s FML subscriber stage produces the entire difference. |
| PROCESS_FAILURE / UNSTABLE | A process timed out or crashed, or repetitions produced different non-metric facts. The remaining jars still run. |

Only unambiguous `owner#name(args)return` JVM method descriptors enter the paired histogram. Unqualified legacy keys such as `Language#loadDefault`, decorated subscriber messages, field diagnostics and generic `Bridge#refuse` observations stay in `unpaired_counts`. A disappearing count has no bearing on a concrete output difference.

The interpreter takes snapshots after mixin bootstrap, entrypoint execution, FML subscriber injection and each NeoForge lifecycle stage with its deferred work. The HotSpot spike takes its fact snapshot at the end of entrypoint execution and lists the omitted phases. H1’s out-of-context bridge refusals up to that snapshot contribute a non-pairing count. To attribute a subscriber difference the grader requires identical registrations and events through the entrypoints, successful execution, an explicit missing phase, and a post-injection snapshot equal to the final census.

### Fabric Collective reproduction

The Fabric descriptor names `com.natamus.collective.CollectiveFabric` for main. The same jar contains `RegisterCollectiveNeoForgeEvents.onBlockBreak(BreakBlockEvent)` under `com.natamus.collective.neoforge.events`, decorated for FML. Fabric Loader 0.19.3 builds the entrypoint list from loader metadata and dispatches the main and server keys on a dedicated server. The FML annotation supplies no Fabric entrypoint. [Fabric metadata registration](https://github.com/FabricMC/fabric-loader/blob/0.19.3/src/main/java/net/fabricmc/loader/impl/FabricLoaderImpl.java#L467-L482) · [Fabric server startup](https://github.com/FabricMC/fabric-loader/blob/0.19.3/minecraft/src/main/java/net/fabricmc/loader/impl/game/minecraft/Hooks.java#L51-L60)

```sh
target/fast/horizon-native-java --parity-facts "$corpus/fabric/collective-26.3.0-8.88.jar" main |
  jq -c '.phases[] | select(.stage=="entrypoints" or .stage=="inject_event_subscribers") |
         [.stage,(.events.events.block_break_before // 0)]'
```

The observed pairs are `["entrypoints",0]` and `["inject_event_subscribers",1]`. Every concrete output agrees with HotSpot before injection. The interpreter’s final Fabric census includes the NeoForge subscription. For NeoForge ImmediatelyFast the equivalent phase is legitimate FML work, so its missing client reload subscription records a HotSpot lifecycle gap.
