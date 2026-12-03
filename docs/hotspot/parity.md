# Interpreter and HotSpot parity

## Scoreboard for 3 December 2026

Integration base `c1d08402a`. All 70 jars ran on agentbox standard-4 (4 vCPU, 12 GiB), Temurin 25.0.5+8 with Serial GC, compact object headers and a 640 MiB maximum Java heap.

| Grade | Fabric | NeoForge | NeoForge oracle | Total |
|---|---|---|---|---|
| MATCH | 7 | 0 | 1 | 8 |
| HOTSPOT_BETTER | 0 | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 2 | 0 | 0 | 2 |
| HOTSPOT_WORSE | 9 | 11 | 1 | 21 |
| DIVERGENT | 21 | 9 | 8 | 38 |
| INTERPRETER_CENSUS_BUG | 1 | 0 | 0 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 | 0 |
| **Total** | 40 | 20 | 10 | 70 |

Among the 38 divergent jars, 24 first differ in subscriptions, 3 in ordered registrations and 11 in explicit stops. ImmediatelyFast on NeoForge records a missing subscriber phase. Collective on Fabric records an interpreter census bug. CrashAssistant and Konkrete remain unverified.

### DIVERGENT jars and first differing facts

| Jar | Fact | Interpreter | HotSpot |
|---|---|---|---|
| `fabric/BedrockSkins-26.3-2.2.0.jar` | `events.events.player_join` | 1 | 0 |
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | `events.events.player_respawn` | 1 | 0 |
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at org.anti_ad.mc.ipnext.InventoryProfilesKt.<clinit> | java.lang.NoClassDefFoundError at org.anti_ad.mc.ipnext.InventoryProfilesKt.<clinit> |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | `events.events.register_commands` | 1 | 0 |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | `events.events.server_stopping` | 1 | 0 |
| `fabric/appleskin-fabric-mc26.3-3.0.10.jar` | `events.events.level_tick_end` | 1 | 0 |
| `fabric/architectury-fabric-22.1.7.jar` | `registrations[0]` | fabric:attachment_type / architectury:item_entity_lifespan / custom:attachment | absent |
| `fabric/baguettelib-26.3-Fabric-2.0.8.jar` | `events.events.player_join` | 1 | 0 |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | `events.events.register_commands` | 1 | 0 |
| `fabric/entityculling-fabric-1.12.2-mc26.3.jar` | `events.events.client_level_tick_start` | 1 | 0 |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | `events.events.player_join` | 1 | 0 |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | `stops[0]` | java.lang.IllegalArgumentException at net.mezzdev.config.value.ConfigValue.validateSerializerRoundTrip | decaf.rt.Refused at decaf.rt.Bridge.callNamed |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | `stops[0]` | java.lang.NullPointerException at net.caffeinemc.mods.lithium.fabric.LithiumFabricMod.onInitialize | decaf.rt.Refused at decaf.rt.Bridge.call |
| `fabric/mcwifipnp-2.1.4-26.3-fabric.jar` | `events.events.server_starting` | 1 | 0 |
| `fabric/naturally_trimmed-3.6.1+26.3-fabric.jar` | `events.unsupported.net/fabricmc/fabric/api/loot/v3/LootTableEvents.MODIFY` | 1 | 0 |
| `fabric/runes-fabric-1.3.2+26.3.jar` | `registrations[0]` | minecraft:data_component_type / bundleapi:custom_bundle_contents / custom:data_component | minecraft:sound_event / runes:crafting / opaque |
| `fabric/servux-fabric-26.3-0.12.3.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at fi.dy.masa.servux.util.StringUtils.getModVersionString | decaf.rt.Refused at decaf.rt.Bridge.callNamed |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | `events.events.living_after_death` | 1 | 0 |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | `stops[0]` | java.lang.NullPointerException at net.caffeinemc.mods.sodium.fabric.SodiumFabricMod.onInitializeClient | decaf.rt.Refused at decaf.rt.Bridge.call |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | `stops[0]` | java.lang.NullPointerException at dev.rilith.swinginglanterns.registry.SwingingLanternBlockEntityTypes.lanternBlocks | java.lang.NoSuchMethodError at dev.rilith.swinginglanterns.registry.SwingingLanternBlockEntityTypes.lanternBlocks |
| `fabric/takeitout-1.2.1-26.3.jar` | `events.events.player_join` | 1 | 0 |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | `events.events.register_commands` | 1 | 0 |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | `events.events.register_commands` | 1 | 0 |
| `neoforge/collective-26.3.0-8.82.jar` | `events.events.block_break_before` | 2 | 0 |
| `neoforge/e4mc-neoforge-6.2.3.jar` | `events.events.register_commands` | 1 | 0 |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | `events.events.player_join` | 1 | 0 |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | `stops[0]` | java.lang.RuntimeException at dev.worldgen.apollib.config.ApollibConfigHolder.save | java.lang.NoClassDefFoundError at dev.worldgen.lithostitched.impl.platform.neoforge.LithostitchedNeoforge.<init> |
| `neoforge/moreculling-neoforge-26.3-1.9.1.jar` | `events.events.client_reload_listeners` | 1 | 0 |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | `events.events.player_copy` | 1 | 0 |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | `events.events.player_copy` | 1 | 0 |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at biomesoplenty.config.GenerationConfig.<init> | java.lang.NoClassDefFoundError at biomesoplenty.neoforge.core.BiomesOPlentyNeoForge.<clinit> |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | `events.events.server_stopping` | 1 | 0 |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | `stops[0]` | java.lang.ExceptionInInitializerError at terrablender.config.Config.parse | java.lang.NoClassDefFoundError at terrablender.core.TerraBlenderNeoForge.<clinit> |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | `events.events.register_commands` | 1 | 0 |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | `registrations[0]` | deferred-register/registry/minecraft:command_argument_type/curios / slot_type / opaque | absent |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | `stops[0]` | java.lang.NullPointerException at fuzs.puzzleslib.common.impl.core.context.ModConstructorImpl.construct | java.lang.NoSuchMethodError at fuzs.puzzleslib.common.impl.core.proxy.ProxyImpl.<clinit> |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | `events.events.living_allow_death` | 1 | 0 |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | `stops[0]` | java.lang.NullPointerException at fuzs.visualworkbench.neoforge.VisualWorkbenchNeoForge.<init> | java.lang.NoClassDefFoundError at java.lang.ClassLoader.defineClass1 |

A different explicit stop can identify a linkage or loader gap. An observed registration or subscription difference can survive an unrelated refusal. The JSON preserves the complete records for triage.

### Cold and marginal measurements

Each cold figure includes process startup through exit, including the census phases that the runtime implements. Each warm worker preconditions one jar per loader family, then makes three passes in the same process. Every load parses the archive, discovers entrypoints, seeds fresh mod state and resolves selected entrypoint classes without initialization. HotSpot uses a fresh shim parent and mod class loader per sample. The interpreter resolves entries in the parsed class table. Warm figures cover loading through resolution and exclude mod constructors and lifecycle handlers.

The warm baseline is the process RSS before loading. Incremental RSS is measured just after resolution. Retained RSS is sampled with this jar and host still live after the interpreter heap collector and, on HotSpot, a serial full-GC checkpoint. State and class loaders are then released. These signed RSS differences include allocator reuse and page reclamation. Each table value is the median across the 70 per-jar medians of three.

| Metric | Interpreter | HotSpot |
|---|---|---|
| Cold wall, ms | 36.19 | 172.78 |
| Cold peak RSS, MiB | 24.68 | 76.11 |
| Warm load through resolution, ms | 12.70 | 19.76 |
| Warm baseline RSS, MiB | 138.75 | 221.60 |
| Warm incremental RSS, KiB | 0.00 | 4.00 |
| Warm retained RSS after GC, KiB | 0.00 | 4.00 |

Entrypoint resolution reported errors for 0 interpreter and 2 HotSpot jars. These attempts contribute to the measurements. Per-jar samples include the resolution errors.

<details>
<summary>Verdict and timings for each jar</summary>

| Jar | Grade | Verdict, interpreter / HotSpot | Cold wall, ms | Warm load, ms |
|---|---|---|---|---|
| `fabric/AdvancementScreenshot+26.2-1.2.0.jar` | MATCH | ran-clean / ran-clean | 8.0 / 150.8 | 0.3 / 6.0 |
| `fabric/BedrockSkins-26.3-2.2.0.jar` | DIVERGENT | hollow / refused | 80.0 / 228.2 | 43.5 / 63.7 |
| `fabric/CrashAssistant-fabric-26.2-26.3-1.11.14.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean | 70.6 / 233.1 | 39.1 / 50.1 |
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | DIVERGENT | hollow / refused | 109.5 / 373.3 | 57.7 / 73.3 |
| `fabric/ImmediatelyFast-Fabric-1.17.1+26.3.jar` | MATCH | refused / refused | 7.9 / 76.2 | 2.2 / 4.7 |
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | DIVERGENT | refused / refused | 68.5 / 185.3 | 32.8 / 42.4 |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | DIVERGENT | hollow / refused | 47.5 / 180.3 | 23.9 / 38.5 |
| `fabric/NoChatRestrictions-Fabric-MC26.3-v1.4.0.jar` | MATCH | ran-clean / ran-clean | 6.8 / 186.0 | 0.5 / 4.6 |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | DIVERGENT | refused / refused | 37.4 / 172.4 | 13.4 / 21.7 |
| `fabric/StringDupersReturn-1.0.0-Fabric-26.3.jar` | MATCH | ran-clean / ran-clean | 7.1 / 108.5 | 0.6 / 4.0 |
| `fabric/appleskin-fabric-mc26.3-3.0.10.jar` | DIVERGENT | ran-clean / refused | 17.4 / 171.8 | 4.6 / 8.8 |
| `fabric/architectury-fabric-22.1.7.jar` | DIVERGENT | ran-clean / refused | 35.1 / 132.5 | 13.8 / 21.6 |
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | HOTSPOT_WORSE | hollow / refused | 12.3 / 113.2 | 1.3 / 4.8 |
| `fabric/baguettelib-26.3-Fabric-2.0.8.jar` | DIVERGENT | hollow / refused | 13.1 / 134.3 | 2.4 / 6.1 |
| `fabric/bannerpoint-fabric-1.2.0+26.3.jar` | HOTSPOT_WORSE | hollow / refused | 11.8 / 134.7 | 1.9 / 5.5 |
| `fabric/clientsort-fabric-3.104.1+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 27.0 / 166.1 | 8.1 / 14.3 |
| `fabric/cloth-config-fabric-26.3.161.jar` | MATCH | ran-clean / ran-clean | 51.3 / 320.8 | 27.5 / 38.1 |
| `fabric/collective-26.3.0-8.88.jar` | INTERPRETER_CENSUS_BUG | hollow / hollow | 160.0 / 457.7 | 37.2 / 50.6 |
| `fabric/combat-hitbox-1.0.11.jar` | HOTSPOT_WORSE | hollow / refused | 7.5 / 113.6 | 0.6 / 4.1 |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | DIVERGENT | hollow / refused | 166.5 / 308.8 | 21.7 / 36.6 |
| `fabric/entity_model_features-3.3.15-26.3-fabric.jar` | HOTSPOT_WORSE | hollow / refused | 36.4 / 150.5 | 14.7 / 21.4 |
| `fabric/entityculling-fabric-1.12.2-mc26.3.jar` | DIVERGENT | hollow / refused | 200.3 / 266.4 | 73.9 / 101.7 |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | DIVERGENT | hollow / refused | 487.3 / 626.8 | 247.7 / 274.3 |
| `fabric/iris-fabric-1.11.7+mc26.3.jar` | MATCH | refused / refused | 72.9 / 237.6 | 95.7 / 118.3 |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | DIVERGENT | refused / refused | 137.2 / 375.3 | 65.9 / 87.7 |
| `fabric/konkrete_fabric_1.11.1_MC_26.3.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean | 144.5 / 286.9 | 47.6 / 60.8 |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | DIVERGENT | refused / refused | 139.5 / 164.9 | 23.6 / 31.7 |
| `fabric/locator-heads-2.5.0.jar` | HOTSPOT_WORSE | ran-clean / refused | 8.9 / 156.4 | 1.1 / 4.1 |
| `fabric/mcwifipnp-2.1.4-26.3-fabric.jar` | DIVERGENT | ran-clean / refused | 9.1 / 125.4 | 2.4 / 7.3 |
| `fabric/midnightlib-fabric-1.10.0+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 11.5 / 134.1 | 1.6 / 6.6 |
| `fabric/modernregsyncfix-2.0.0.jar` | MATCH | ran-clean / ran-clean | 7.7 / 127.4 | 0.4 / 4.1 |
| `fabric/moreculling-fabric-26.3-1.9.2.jar` | HOTSPOT_WORSE | hollow / refused | 26.5 / 146.4 | 7.5 / 13.3 |
| `fabric/naturally_trimmed-3.6.1+26.3-fabric.jar` | DIVERGENT | hollow / refused | 23.3 / 188.4 | 3.4 / 6.8 |
| `fabric/runes-fabric-1.3.2+26.3.jar` | DIVERGENT | ran-clean / partial | 26.9 / 297.9 | 5.3 / 11.6 |
| `fabric/servux-fabric-26.3-0.12.3.jar` | DIVERGENT | refused / refused | 60.9 / 233.0 | 28.3 / 40.4 |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | DIVERGENT | hollow / refused | 39.2 / 200.0 | 12.0 / 18.9 |
| `fabric/sodium-extra-fabric-0.9.6+mc26.3.jar` | HOTSPOT_WORSE | hollow / refused | 32.1 / 139.1 | 8.6 / 13.4 |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | DIVERGENT | refused / refused | 173.8 / 227.4 | 62.4 / 79.6 |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | DIVERGENT | refused / refused | 54.1 / 196.8 | 26.8 / 36.2 |
| `fabric/takeitout-1.2.1-26.3.jar` | DIVERGENT | ran-clean / refused | 19.5 / 221.0 | 4.6 / 13.2 |
| `neoforge/BadOptimizations-2.4.1-26.3-forge.jar` | HOTSPOT_WORSE | ran-clean / refused | 9.1 / 126.2 | 1.6 / 4.3 |
| `neoforge/BetterF3-20.0.0-NeoForge-26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 18.2 / 171.3 | 7.2 / 12.1 |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | DIVERGENT | partial / refused | 30.7 / 208.8 | 7.2 / 14.3 |
| `neoforge/ImmediatelyFast-NeoForge-1.17.1+26.3.jar` | HOTSPOT_WORSE | ran-clean / ran-clean | 14.6 / 108.2 | 2.4 / 6.8 |
| `neoforge/InventoryProfilesNext-neoforge-26.3-2.3.8.jar` | HOTSPOT_WORSE | hollow / refused | 60.6 / 166.5 | 33.8 / 46.6 |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | DIVERGENT | partial / refused | 55.4 / 182.0 | 25.1 / 38.5 |
| `neoforge/NoChatReports-NEOFORGE-26.3-v2.21.0.jar` | HOTSPOT_WORSE | hollow / refused | 16.7 / 217.9 | 5.3 / 9.4 |
| `neoforge/chat_heads-1.3.2-neoforge-26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 13.2 / 115.8 | 3.0 / 5.6 |
| `neoforge/collective-26.3.0-8.82.jar` | DIVERGENT | partial / refused | 159.5 / 245.2 | 39.4 / 46.7 |
| `neoforge/e4mc-neoforge-6.2.3.jar` | DIVERGENT | hollow / refused | 149.4 / 193.8 | 22.5 / 30.6 |
| `neoforge/entity_model_features-3.3.12-26.3-neoforge.jar` | HOTSPOT_WORSE | ran-clean / refused | 29.0 / 148.8 | 16.5 / 20.6 |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | DIVERGENT | ran-clean / refused | 307.2 / 499.0 | 172.1 / 187.1 |
| `neoforge/lithium-neoforge-0.26.3+mc26.3.jar` | HOTSPOT_WORSE | hollow / refused | 122.4 / 160.9 | 21.1 / 31.0 |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | DIVERGENT | refused / refused | 52.7 / 173.2 | 25.7 / 33.5 |
| `neoforge/moreculling-neoforge-26.3-1.9.1.jar` | DIVERGENT | partial / refused | 26.6 / 144.1 | 7.2 / 12.8 |
| `neoforge/skinlayers3d-neoforge-1.11.4-mc26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 155.8 / 216.8 | 62.4 / 65.0 |
| `neoforge/sodium-extra-neoforge-0.9.5+mc26.3.jar` | HOTSPOT_WORSE | hollow / refused | 30.2 / 146.3 | 8.4 / 13.0 |
| `neoforge/sound-physics-remastered-neoforge-1.5.2+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused | 82.4 / 156.7 | 4.4 / 10.0 |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | DIVERGENT | hollow / refused | 349.2 / 217.5 | 58.6 / 75.3 |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | DIVERGENT | hollow / refused | 196.0 / 200.1 | 41.5 / 60.9 |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | DIVERGENT | refused / refused | 190.6 / 336.2 | 126.7 / 162.3 |
| `oracle/GlitchCore-neoforge-26.3-26.3.0.0.5.jar` | MATCH | refused / refused | 13.0 / 175.4 | 3.0 / 7.0 |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | DIVERGENT | hollow / refused | 14.7 / 238.9 | 3.5 / 8.2 |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | DIVERGENT | refused / refused | 13.9 / 139.1 | 3.5 / 7.6 |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | DIVERGENT | refused / refused | 61.9 / 162.2 | 30.5 / 43.2 |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | DIVERGENT | hollow / refused | 34.1 / 152.5 | 11.2 / 17.5 |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused | 54.3 / 197.7 | 28.1 / 37.6 |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | DIVERGENT | hollow / refused | 36.0 / 155.3 | 10.7 / 16.4 |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused | 8.8 / 125.6 | 1.4 / 5.1 |
| `oracle/waystones-neoforge-26.3-26.3.0.2.jar` | HOTSPOT_WORSE | hollow / refused | 45.7 / 147.3 | 27.5 / 36.1 |

</details>

## Reproducing the scoreboard

From the checkout root, run one command.

```sh
python3 tools/hotspot_parity.py --agentbox
```

The harness builds the interpreter with the spike baseline’s `fast` release profile and builds the HotSpot driver and both shim sets. Agentbox downloads the three read-only `pack-memory/{fabric,neoforge,oracle}.tar` archives into sandbox storage. The output, `scratch/results/parity.json`, includes each jar’s relative path and SHA-256, both normalized records, the first difference, and the warm samples. Each cold run has a private working directory, a network namespace and a 90-second deadline. When finished with the sandbox, run `agentbox destroy decaf-hs-parity`.

Both runners receive the same jar, entrypoint kind and physical side. Fabric tries main, server, then client. Client-only metadata selects client-role main, then client. NeoForge tries dedicated server, then client. Only “no entrypoint” advances discovery. Corpus mods run individually with the spike’s libraries and shims.

## Output contract and grading

```sh
decaf-hotspot run --facts-json --facts "$facts" --cp "$classpath" --kind "$kind" "$jar"
horizon-native-java --parity-facts "$jar" "$kind"
python3 tools/hotspot_parity.py --self-test
```

The HotSpot driver's last stdout line is a JSON object. Contract version 2 supplies the verdict and reason, ordered registration rows (`registry`, `id`, declaration `type`), full host count histogram, raw bridge diagnostics, event histograms (`events` and `unsupported`), phase checkpoints, missing phases and process metrics. The interpreter adapter uses the opt-in census. Across 85 selected runs and discovery probes on the 70 jars, ordinary `--json` produced byte-identical stdout and stderr and the same exit status as the pre-parity CLI source.

The normalized JSON records each failure in order, with stage, site, exception class and original detail. Java frames retain the original line or bytecode offset in the detail. For comparisons the adapter uses the common owner and method, entrypoint, exception, message and causes. Opaque errors retain their diagnostic text. A discovery refusal, a process crash and a deadline have distinct stop records. A warm worker identifies the active jar before loading it. After a fatal warm sample the harness records the error and starts a preconditioned worker for the remaining jars. An interrupted cold process has unknown output fields (`null`). Across repetitions the grader compares the full non-metric records, retaining every variant in an unstable row.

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

The interpreter takes snapshots after mixin bootstrap, entrypoint execution, FML subscriber injection and each NeoForge lifecycle stage with its deferred work. The HotSpot spike covers entrypoints and lists the omitted phases. To attribute a subscriber difference the grader requires identical registrations and events through the entrypoints, successful execution, an explicit missing phase, and a post-injection snapshot equal to the final census.

### Fabric Collective reproduction

The Fabric descriptor names `com.natamus.collective.CollectiveFabric` for main. The same jar contains `RegisterCollectiveNeoForgeEvents.onBlockBreak(BreakBlockEvent)` under `com.natamus.collective.neoforge.events`, decorated for FML. Fabric Loader 0.19.3 builds the entrypoint list from loader metadata and dispatches the main and server keys on a dedicated server. The FML annotation supplies no Fabric entrypoint. [Fabric metadata registration](https://github.com/FabricMC/fabric-loader/blob/0.19.3/src/main/java/net/fabricmc/loader/impl/FabricLoaderImpl.java#L467-L482) · [Fabric server startup](https://github.com/FabricMC/fabric-loader/blob/0.19.3/minecraft/src/main/java/net/fabricmc/loader/impl/game/minecraft/Hooks.java#L51-L60)

```sh
target/fast/horizon-native-java --parity-facts "$corpus/fabric/collective-26.3.0-8.88.jar" main |
  jq -c '.phases[] | select(.stage=="entrypoints" or .stage=="inject_event_subscribers") |
         [.stage,(.events.events.block_break_before // 0)]'
```

The observed pairs are `["entrypoints",0]` and `["inject_event_subscribers",1]`. Every concrete output agrees with HotSpot before injection. The interpreter’s final Fabric census includes the NeoForge subscription. For NeoForge ImmediatelyFast the equivalent phase is legitimate FML work, so its missing client reload subscription records a HotSpot lifecycle gap.
