# Interpreter and HotSpot parity

## Scoreboard

Integration base `59adfeb24`, 3 December 2026. The suite ran 70 jars three times per runtime on agentbox standard-4 (4 vCPU, 12 GiB), Temurin 25.0.5+8, Serial GC, compact object headers and a 640 MiB maximum Java heap.

| Grade | Fabric | NeoForge | NeoForge oracle | Total |
|---|---|---|---|---|
| MATCH | 14 | 6 | 2 | 22 |
| HOTSPOT_BETTER | 0 | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 5 | 4 | 0 | 9 |
| HOTSPOT_WORSE | 8 | 1 | 1 | 10 |
| NOT_REACHED | 5 | 6 | 3 | 14 |
| DIVERGENT | 7 | 2 | 4 | 13 |
| INTERPRETER_CENSUS_BUG | 1 | 1 | 0 | 2 |
| PROCESS_FAILURE | 0 | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 | 0 |
| **Total** | 40 | 20 | 10 | 70 |

All 14 NOT_REACHED outcomes are on HotSpot. It stopped earlier on 13 jars and omitted subscriber injection on ImmediatelyFast for NeoForge. The 13 divergences first differ on two subscriptions, one registration sequence and ten normalized stops. Swinging Lanterns and Balm each match the interpreter at the same refusal. CrashAssistant and Konkrete remain unverified.

## Top five observed root causes

The ranking counts distinct jars per explicit bridge conversion failure, event-dispatch diagnostic, missing binary name, linkage or null failure site, omitted phase, or confirmed census issue. One jar can exhibit several causes. Counts cover observed diagnostics through the stopping point. Owner identifies the workstream responsible for triage. Ties sort by diagnostic text. The JSON includes the full ranked list and evidence jar names.

| Cause | Jars | Owner | Example artifacts |
|---|---|---|---|
| `java/nio/file/Path#getFileSystem()Ljava/nio/file/FileSystem; — no shim class` | 11 | H2 | `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar`, `fabric/PatPat-1.3.2+26.3+fabric.jar` |
| `Unavailable class xaero/lib/common/config/channel/register/handler/IConfigChannelCommonRegistryHandler` | 2 | H5b | `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar`, `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` |
| `net/fabricmc/loader/api/FabricLoader#getModContainer(Ljava/lang/String;)Ljava/util/Optional; — no shim class` | 2 | H2 | `fabric/lithium-fabric-0.26.4+mc26.3.jar`, `fabric/sodium-fabric-0.9.3+mc26.3.jar` |
| `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/BuildCreativeModeTabContentsEvent)` | 2 | H5b | `neoforge/collective-26.3.0-8.82.jar`, `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` |
| `net/neoforged/bus/api/IEventBus#register(Ljava/lang/Object;)V (target is not a jar class or object)` | 2 | H5b | `neoforge/collective-26.3.0-8.82.jar`, `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` |

### DIVERGENT jars and first differing facts

| Jar | First fact | Interpreter | HotSpot |
|---|---|---|---|
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | `stops[0]` | `java.lang.ExceptionInInitializerError at org.anti_ad.mc.ipnext.InventoryProfilesKt.<clinit>` | `java.lang.NoClassDefFoundError at org.anti_ad.mc.ipnext.InventoryProfilesKt.<clinit> · kotlin/jvm/internal/Intrinsics` |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | `events.events.server_stopping` | `1` | `0` |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | `stops[0]` | `java.lang.IllegalArgumentException at net.mezzdev.config.value.ConfigValue.validateSerializerRoundTrip · Serializer for config value 'enableCheatModeForOp' cannot round-trip a valid value: Config serializer failed to serialize a value: Cannot invoke "java.nio.charset.CharsetEncoder.canEncode(java.lang.CharSequence)"` | `decaf.rt.Refused at decaf.rt.Bridge.callNamed · java/nio/file/Path#getFileSystem()Ljava/nio/file/FileSystem;: Ref(Some("file-system/default")) declared java/nio/file/FileSystem: no shim class` |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | `stops[0]` | `java.lang.NullPointerException at net.caffeinemc.mods.lithium.fabric.LithiumFabricMod.onInitialize · Cannot invoke "net.fabricmc.loader.api.Version.getFriendlyString()"` | `decaf.rt.Refused at decaf.rt.Bridge.call · net/fabricmc/loader/api/FabricLoader#getModContainer(Ljava/lang/String;)Ljava/util/Optional;: Host(HostRef { kind: Optional, key: "hfmc:rlithium\\,r0.26.4+mc26.3" }) declared java/util/Optional: no shim class` |
| `fabric/runes-fabric-1.3.2+26.3.jar` | `registrations[0]` | `minecraft:data_component_type / bundleapi:custom_bundle_contents / custom:data_component` | `minecraft:sound_event / runes:crafting / opaque` |
| `fabric/servux-fabric-26.3-0.12.3.jar` | `stops[0]` | `java.lang.ExceptionInInitializerError at fi.dy.masa.servux.util.StringUtils.getModVersionString` | `decaf.rt.Refused at decaf.rt.Bridge.callNamed · java/util/Iterator#next()Ljava/lang/Object;: Host(HostRef { kind: FabricModContainer, key: "rfabric-api,r0.165.0+26.3" }) declared java/lang/Object: no shim class` |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | `stops[0]` | `java.lang.NullPointerException at net.caffeinemc.mods.sodium.fabric.SodiumFabricMod.onInitializeClient · Cannot invoke "net.fabricmc.loader.api.Version.getFriendlyString()"` | `decaf.rt.Refused at decaf.rt.Bridge.call · net/fabricmc/loader/api/FabricLoader#getModContainer(Ljava/lang/String;)Ljava/util/Optional;: Host(HostRef { kind: Optional, key: "hfmc:rsodium\\,r0.9.3+mc26.3" }) declared java/util/Optional: no shim class` |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | `events.events.player_join` | `1` | `0` |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | `stops[0]` | `java.lang.RuntimeException at dev.worldgen.apollib.config.ApollibConfigHolder.save · java.lang.NullPointerException: Cannot invoke "com.mojang.serialization.DataResult.result()"` | `java.lang.NoClassDefFoundError at dev.worldgen.lithostitched.impl.platform.neoforge.LithostitchedNeoforge.<init> · dev/worldgen/apollib/config/ApollibCopyable` |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | `stops[0]` | `java.lang.ExceptionInInitializerError at biomesoplenty.config.GenerationConfig.<init>` | `java.lang.NoClassDefFoundError at decaf.rt.ModClassLoader.findClass · glitchcore/config/Config` |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | `stops[0]` | `java.lang.ExceptionInInitializerError at terrablender.config.Config.parse` | `decaf.rt.Refused at decaf.rt.Bridge.callNamed · java/nio/file/Path#getFileSystem()Ljava/nio/file/FileSystem;: Ref(Some("file-system/default")) declared java/nio/file/FileSystem: no shim class` |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | `stops[0]` | `java.lang.NullPointerException at fuzs.puzzleslib.common.impl.core.context.ModConstructorImpl.construct` | `java.lang.NullPointerException at fuzs.puzzleslib.common.api.core.v1.ModConstructor.construct` |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | `stops[0]` | `java.lang.NullPointerException at fuzs.visualworkbench.neoforge.VisualWorkbenchNeoForge.<init> · Cannot invoke "fuzs.puzzleslib.neoforge.api.data.v3.core.DataProviderBuilder.addProvider(fuzs.puzzleslib.common.api.data.v3.core.DataProviderContext$Factory)"` | `java.lang.NoClassDefFoundError at decaf.rt.ModClassLoader.findClass · fuzs/puzzleslib/common/api/core/v1/ModConstructor` |

### Collective census bugs

The examples below use `$corpus` for the directory containing the extracted `fabric/` and `neoforge/` corpus trees.

On Fabric, `CollectiveFabric` produces the same entrypoint subscriptions on both sides. The interpreter then scans FML subscribers and adds `block_break_before` through `RegisterCollectiveNeoForgeEvents.onBlockBreak`. Fabric registers metadata-declared entrypoints and invokes the main and side-specific keys. [Fabric metadata registration](https://github.com/FabricMC/fabric-loader/blob/0.19.3/src/main/java/net/fabricmc/loader/impl/FabricLoaderImpl.java#L467-L482) · [Server startup](https://github.com/FabricMC/fabric-loader/blob/0.19.3/minecraft/src/main/java/net/fabricmc/loader/impl/game/minecraft/Hooks.java#L51-L60)

On NeoForge, both runners attempted `com.natamus.collective.CollectiveForge`. Its class annotation is `net.minecraftforge.fml.common.Mod`. The shared interpreter scanner’s `is_mod_annotation` accepts this older Forge descriptor alongside NeoForge’s descriptor. In FML 12.0.12, `FMLJavaModLanguageProvider` imports `net.neoforged.fml.common.Mod` and calls `getAnnotatedBy(Mod.class, ElementType.TYPE)`. This grade requires the audited jar digest and the wrong entrypoint in both traces. [NeoForge FML 12.0.12 source archive](https://maven.neoforged.net/releases/net/neoforged/fancymodloader/loader/12.0.12/loader-12.0.12-sources.jar)

```sh
target/fast/horizon-native-java --parity-facts "$corpus/fabric/collective-26.3.0-8.88.jar" main |
  jq -c '.phases[] | select(.stage=="entrypoints" or .stage=="inject_event_subscribers") |
         [.stage,(.events.events.block_break_before // 0)]'
target/fast/horizon-native-java --parity-facts "$corpus/neoforge/collective-26.3.0-8.82.jar" neoforge |
  jq -r '.phases[] | select(.stage=="entrypoints") | .failures[]'
javap -v -classpath "$corpus/neoforge/collective-26.3.0-8.82.jar" com.natamus.collective.CollectiveForge |
  grep -A4 '^RuntimeVisibleAnnotations:'
```

Paired counts show the excess on each side after subtracting common occurrences. Each runtime’s descriptorless and decorated diagnostics appear in full.

| Collective run | Side | Histogram | Key | Count |
|---|---|---|---|---|
| fabric | decaf | counted_calls | `java/net/URL#openConnection()Ljava/net/URLConnection;` | 1 |
| fabric | decaf | unpaired_counts | `net/minecraft/locale/Language#loadDefault` | 1 |
| fabric | decaf | unpaired_counts | `net/minecraft/world/level/material/MapColor#ICELnet/minecraft/world/level/material/MapColor;` | 1 |
| fabric | decaf | unpaired_counts | `net/minecraft/world/level/material/MapColor#WATERLnet/minecraft/world/level/material/MapColor;` | 1 |
| fabric | decaf | unpaired_counts | `net/neoforged/fml/javafmlmod/AutomaticEventSubscriber#inject(Lnet/neoforged/fml/ModContainer;Lnet/neoforged/neoforgespi/language/ModFileScanData;Ljava/lang/Module;)V (no game event fires net/neoforged/neoforge/event/entity/living/FinalizeSpawnEvent)` | 1 |
| fabric | decaf | unpaired_counts | `net/neoforged/fml/javafmlmod/AutomaticEventSubscriber#inject(Lnet/neoforged/fml/ModContainer;Lnet/neoforged/neoforgespi/language/ModFileScanData;Ljava/lang/Module;)V (no game event fires net/neoforged/neoforge/event/entity/living/MobSpawnEvent$PositionCheck)` | 1 |
| fabric | hotspot | unpaired_counts | `net/minecraft/world/level/material/MapColor#ICELnet/minecraft/world/level/material/MapColor;` | 1 |
| fabric | hotspot | unpaired_counts | `net/minecraft/world/level/material/MapColor#WATERLnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | decaf | counted_calls | `java/net/URL#openConnection()Ljava/net/URLConnection;` | 1 |
| neoforge | decaf | counted_calls | `net/minecraftforge/common/ToolAction#get(Ljava/lang/String;)Lnet/minecraftforge/common/ToolAction;` | 1 |
| neoforge | decaf | counted_calls | `net/neoforged/api/distmarker/Dist#equals(Ljava/lang/Object;)Z` | 1 |
| neoforge | decaf | unpaired_counts | `net/minecraft/locale/Language#loadDefault` | 1 |
| neoforge | decaf | unpaired_counts | `net/minecraft/world/level/material/MapColor#ICELnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | decaf | unpaired_counts | `net/minecraft/world/level/material/MapColor#WATERLnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | decaf | unpaired_counts | `net/minecraftforge/fml/loading/FMLPaths#GAMEDIRLnet/minecraftforge/fml/loading/FMLPaths;` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/AddPackFindersEvent)` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/BuildCreativeModeTabContentsEvent)` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/entity/player/PlayerEvent$StartTracking)` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/bus/api/IEventBus#register(Ljava/lang/Object;)V (no game event fires net/neoforged/neoforge/event/entity/living/FinalizeSpawnEvent)` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/bus/api/IEventBus#register(Ljava/lang/Object;)V (no game event fires net/neoforged/neoforge/event/entity/living/MobSpawnEvent$PositionCheck)` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/fml/javafmlmod/AutomaticEventSubscriber#inject(Lnet/neoforged/fml/ModContainer;Lnet/neoforged/neoforgespi/language/ModFileScanData;Ljava/lang/Module;)V (no game event fires net/neoforged/neoforge/event/entity/living/FinalizeSpawnEvent)` | 1 |
| neoforge | decaf | unpaired_counts | `net/neoforged/fml/javafmlmod/AutomaticEventSubscriber#inject(Lnet/neoforged/fml/ModContainer;Lnet/neoforged/neoforgespi/language/ModFileScanData;Ljava/lang/Module;)V (no game event fires net/neoforged/neoforge/event/entity/living/MobSpawnEvent$PositionCheck)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/minecraft/world/level/material/MapColor#ICELnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | hotspot | unpaired_counts | `net/minecraft/world/level/material/MapColor#WATERLnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/AddPackFindersEvent)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/BuildCreativeModeTabContentsEvent)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/entity/player/PlayerEvent$StartTracking)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#register(Ljava/lang/Object;)V (target is not a jar class or object)` | 1 |

## Timing and allocation

Cold wall time runs from launch through exit and includes H1 shutdown. Each warm worker preconditions each selected shim family and makes three corpus passes with fresh mod state. The interpreter measures native archive parse, discovery, host seed and class-table lookup. HotSpot measures marginal load including those native steps, nested-jar extraction, a fresh mod class loader and real entrypoint class resolution. Each HotSpot shim parent and its index stay live after preconditioning. Both timers stop before mod initialization. Each value is the median of the 70 per-jar medians of three.

| Measurement | Median |
|---|---|
| Cold wall, interpreter | 35.20 ms |
| Cold wall, HotSpot | 399.68 ms |
| Interpreter warm parse and seed | 12.76 ms |
| HotSpot warm marginal load | 19.88 ms |
| Interpreter native allocated delta | 5,651,048 bytes |
| HotSpot Java heap delta after GC | 17,736 bytes |
| HotSpot used metaspace delta | 3,940 bytes |

Memory deltas subtract the pre-load baseline with the new jar, host and Java loader still live at the second checkpoint. Both Java heap readings follow `System.gc()`. Of the 210 HotSpot samples, 79 had a negative heap delta. Collection can reclaim other process allocations between checkpoints, so the signed value measures the net heap change with the mod live. Metaspace readings use the Metaspace pool’s used bytes. The interpreter reads glibc’s in-use arena and mmap bytes before parsing and after its host GC. This is a signed process allocator delta, available where glibc provides `mallinfo2`. [glibc allocation statistics](https://sourceware.org/glibc/manual/latest/html_node/Statistics-of-Malloc.html)

<details>
<summary>All 70 grades and stop evidence</summary>

| Jar | Grade | Verdict, interpreter / HotSpot | Coverage evidence |
|---|---|---|---|
| `fabric/AdvancementScreenshot+26.2-1.2.0.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/BedrockSkins-26.3-2.2.0.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |    |
| `fabric/CrashAssistant-fabric-26.2-26.3-1.11.14.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean |    |
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `fabric/ImmediatelyFast-Fabric-1.17.1+26.3.jar` | MATCH | refused / refused |    |
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | DIVERGENT | refused / refused |    |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `fabric/NoChatRestrictions-Fabric-MC26.3-v1.4.0.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | DIVERGENT | refused / refused |    |
| `fabric/StringDupersReturn-1.0.0-Fabric-26.3.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/appleskin-fabric-mc26.3-3.0.10.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/architectury-fabric-22.1.7.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |    |
| `fabric/baguettelib-26.3-Fabric-2.0.8.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean |    |
| `fabric/bannerpoint-fabric-1.2.0+26.3.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `fabric/clientsort-fabric-3.104.1+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused |    |
| `fabric/cloth-config-fabric-26.3.161.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/collective-26.3.0-8.88.jar` | INTERPRETER_CENSUS_BUG [evidence](#collective-census-bugs) | hollow / hollow |  inject_event_subscribers  |
| `fabric/combat-hitbox-1.0.11.jar` | MATCH | hollow / hollow |    |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `fabric/entity_model_features-3.3.15-26.3-fabric.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `fabric/entityculling-fabric-1.12.2-mc26.3.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `fabric/iris-fabric-1.11.7+mc26.3.jar` | MATCH | refused / refused |    |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | DIVERGENT | refused / refused |    |
| `fabric/konkrete_fabric_1.11.1_MC_26.3.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean |    |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | DIVERGENT | refused / refused |    |
| `fabric/locator-heads-2.5.0.jar` | HOTSPOT_WORSE | ran-clean / refused |    |
| `fabric/mcwifipnp-2.1.4-26.3-fabric.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/midnightlib-fabric-1.10.0+26.3.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/modernregsyncfix-2.0.0.jar` | MATCH | ran-clean / ran-clean |    |
| `fabric/moreculling-fabric-26.3-1.9.2.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `fabric/naturally_trimmed-3.6.1+26.3-fabric.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `fabric/runes-fabric-1.3.2+26.3.jar` | DIVERGENT | ran-clean / hollow |    |
| `fabric/servux-fabric-26.3-0.12.3.jar` | DIVERGENT | refused / refused |    |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | MATCH | hollow / hollow |    |
| `fabric/sodium-extra-fabric-0.9.6+mc26.3.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | DIVERGENT | refused / refused |    |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | MATCH | refused / refused |    |
| `fabric/takeitout-1.2.1-26.3.jar` | NOT_REACHED | ran-clean / refused | hotspot entrypoints earlier stop |
| `neoforge/BadOptimizations-2.4.1-26.3-forge.jar` | MATCH | ran-clean / ran-clean |    |
| `neoforge/BetterF3-20.0.0-NeoForge-26.3.jar` | MATCH | ran-clean / ran-clean |    |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | NOT_REACHED | partial / refused | hotspot entrypoints earlier stop |
| `neoforge/ImmediatelyFast-NeoForge-1.17.1+26.3.jar` | NOT_REACHED | ran-clean / ran-clean | hotspot inject_event_subscribers missing phase |
| `neoforge/InventoryProfilesNext-neoforge-26.3-2.3.8.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean |    |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | HOTSPOT_UNVERIFIED | partial / hollow |    |
| `neoforge/NoChatReports-NEOFORGE-26.3-v2.21.0.jar` | HOTSPOT_WORSE | hollow / refused |    |
| `neoforge/chat_heads-1.3.2-neoforge-26.3.jar` | MATCH | ran-clean / ran-clean |    |
| `neoforge/collective-26.3.0-8.82.jar` | INTERPRETER_CENSUS_BUG [evidence](#collective-census-bugs) | partial / partial |    |
| `neoforge/e4mc-neoforge-6.2.3.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `neoforge/entity_model_features-3.3.12-26.3-neoforge.jar` | MATCH | ran-clean / ran-clean |    |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | DIVERGENT | ran-clean / hollow |    |
| `neoforge/lithium-neoforge-0.26.3+mc26.3.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |    |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | DIVERGENT | refused / refused |    |
| `neoforge/moreculling-neoforge-26.3-1.9.1.jar` | NOT_REACHED | partial / refused | hotspot entrypoints earlier stop |
| `neoforge/skinlayers3d-neoforge-1.11.4-mc26.3.jar` | MATCH | ran-clean / ran-clean |    |
| `neoforge/sodium-extra-neoforge-0.9.5+mc26.3.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |    |
| `neoforge/sound-physics-remastered-neoforge-1.5.2+26.3.jar` | MATCH | ran-clean / ran-clean |    |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | DIVERGENT | refused / refused |    |
| `oracle/GlitchCore-neoforge-26.3-26.3.0.0.5.jar` | MATCH | refused / refused |    |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | DIVERGENT | refused / refused |    |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | MATCH | refused / refused |    |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused |    |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | NOT_REACHED | hollow / refused | hotspot entrypoints earlier stop |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused |    |
| `oracle/waystones-neoforge-26.3-26.3.0.2.jar` | HOTSPOT_WORSE | hollow / refused |    |

</details>

## Reproducing and interpreting a run

```sh
python3 tools/hotspot_parity.py --agentbox
```

The command builds the fast-profile interpreter and release driver, downloads and verifies H3’s pinned `70d9b323f/{fabric,neoforge,servux}.tgz` archives, and reads the 40 Fabric, 20 NeoForge and 10 oracle jars from agentbox storage. The pack-selected networking modules apply to the audited Servux digest only. The pulled `scratch/results/parity.json` records jar and shim hashes, both normalized runs, residual count differences, per-jar outcomes and warm samples. Release the sandbox afterward with `agentbox destroy decaf-hs-parity`. [H3 artifact verification](shims.md#follow-up-verification-on-h1)

Fabric tries main, server, then client. Client-only metadata selects client-role main, then client. NeoForge tries dedicated server then client. Only an absent entrypoint advances discovery. Cold samples use separate working directories, isolated networking and per-process deadlines.

Cold samples and warm workers run with `LANG=C.UTF-8` and `TZ=UTC`. For HotSpot, the harness appends `-Duser.language=en -Duser.country=US -Duser.timezone=UTC` to `DECAF_JVM_OPTS` so host defaults cannot change the result. H6 will pass the player’s locale and timezone in production. The scoreboard above predates the explicit JVM and timezone pins.

```sh
decaf-hotspot run --facts-json --report-file facts.json --facts "$facts" --cp "$classpath" --kind "$kind" "$jar"
horizon-native-java --parity-facts "$jar" "$kind"
python3 tools/hotspot_parity.py --self-test
```

The v2 facts contract carries verdict and reason, ordered registration triples, supported and unsupported subscription multiplicities, counts, phase checkpoints and stops. The interpreter adapter marks every absent lifecycle checkpoint in `missing_phases`. H3 constructor refusals enter the paired `owner#<init>(args)V` histogram. The separate H3 Java/JNI fixture reported `Surface$ExternalThread#<init>()V` once through `--facts-json`. The 70 corpus jars produced zero constructor-refusal keys. Descriptorless and decorated keys and generic bridge refusals stay in `unpaired_counts`. The opt-in census preserves the legacy interpreter `--json` output.

A registration prefix and event sub-multiset with a concrete output difference grades NOT_REACHED if the shorter side stopped earlier, failed in a phase the other passed, or explicitly omitted the first phase producing excess output. This works in either direction. A subset alone gives DIVERGENT. Conflicting rows at the same index, incompatible event multiplicities and equally progressed different normalized stops also give DIVERGENT. The first differing fact remains in the record.

MATCH requires equal concrete outputs. Two refused runs match on their full normalized stop sequence, with count discrepancies explicitly retained. Completed matches require equal verdicts and paired counts. Stops retain raw detail, but compare the first frame outside `java.base` and omit the JDK helpful-NPE “because” suffix. For an inherited null-receiver call routed through H3, the site is the caller above the transparent `SymbolicCall` adapter. A zero-argument method-handle failure retains the invoked owner and method. An earlier HotSpot refusal with equal concrete outputs grades WORSE when the interpreter progresses further. An increase in paired HotSpot counts with equal outputs and stops also grades WORSE. A count reduction, unpairable diagnostics or increased progress without a checked answer and side-effect oracle grades UNVERIFIED. BETTER is reserved for that oracle.

PROCESS_FAILURE records a crash or deadline, including shutdown failures after H1 publishes facts. UNSTABLE preserves differing non-metric samples across repetitions. Timings and allocation deltas do not affect grades.
