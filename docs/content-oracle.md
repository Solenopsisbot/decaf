# Decaf CONTENT differential oracle

The oracle runs NeoForge 26.3.0.101 with the Decaf-owned exporter and compares its schema-3 facts with the native probe's typed declarations. An omitted declaration field is evaluated as the selected template value. Any difference is a silent wrong answer candidate.

Run it with `python3 tools/neoforge_facts_oracle.py run --jars ~/horizon-corpus/neoforge --limit 5 --report docs/content-oracle.md`.

The measured run used ten lock-selected jars in `/home/solenopsisbot/coding/hj-scratch/neoforge-facts-oracle/selected/`, including their required NeoForge dependencies. The exporter wrote 1,811 blocks and 546 items. Decaf produced usable `ok` reports for Nature's Compass, Curios, and Shogi. Other selected jars refused before registration construction, and those refusal statuses and first errors are recorded below.

| mod | probe status | ids registered | ids matching fully | mismatches by field |
|---|---|---:|---:|---|
| `BiomesOPlenty-neoforge-26.3-26.3.0.0.7` | error | 989 | 0 | missing_decaf: 989 |
| `GlitchCore-neoforge-26.3-26.3.0.0.5` | error | 0 | 0 | none |
| `NaturesCompass-26.3-3.3.1-neoforge` | ok | 1 | 0 | missing_decaf: 1 |
| `TerraBlender-neoforge-26.3-26.3.0.0.9` | error | 0 | 0 | none |
| `balm-neoforge-26.3-26.3.0.3` | error | 0 | 0 | none |
| `curios-neoforge-17.0.0+26.3` | ok | 0 | 0 | none |
| `puzzleslib-v26.3.17-mc26.3.x+neoforge` | error | 0 | 0 | none |
| `shogi-neoforge-26.3-26.3.0.3` | ok | 0 | 0 | none |
| `visualworkbench-v26.3.0-mc26.3.x+neoforge` | error | 2 | 0 | missing_decaf: 2 |
| `waystones-neoforge-26.3-26.3.0.2` | error | 79 | 0 | missing_decaf: 79 |

## Top mismatch causes

- `missing_decaf`: 1071 declaration(s) differ

Concrete fixes to carry into Decaf are in `crates/horizon-native-java/src/lib.rs` around `inferred_declaration` (approximately lines 7843-7906) and `block_declaration_properties` (approximately lines 18312-18346). Capture sound, light emission, map colour, state shapes, and item durability or count the declaration when those values cannot be represented exactly.

## Probe refusals

- `BiomesOPlenty-neoforge-26.3-26.3.0.0.7` stopped before registration comparison: neoforge biomesoplenty.neoforge.core.BiomesOPlentyNeoForge: uncaught exception java/lang/ExceptionInInitializerError (at glitchcore/util/Environment#getConfigPath +7)
- `GlitchCore-neoforge-26.3-26.3.0.0.5` stopped before registration comparison: neoforge glitchcore.neoforge.GlitchCoreNeoForge: uncaught exception java/lang/UnsupportedOperationException (at glitchcore/network/PacketHandler#register +7)
- `TerraBlender-neoforge-26.3-26.3.0.0.9` stopped before registration comparison: neoforge terrablender.core.TerraBlenderNeoForge: uncaught exception java/lang/ExceptionInInitializerError (at terrablender/config/Config#parse +4; caused by java.lang.NullPointerException: Cannot invoke "com.electronwill.nightconfig.toml.TomlFormat.createParser()")
- `balm-neoforge-26.3-26.3.0.3` stopped before registration comparison: Metadata("Metadata(\"linked jar scratch/oracle-mods/balm-neoforge-26.3-26.3.0.3.jar!META-INF/jarjar/kuma-api-neoforge-26.3.0.1.jar is already registered; register each jar once\")")
- `puzzleslib-v26.3.17-mc26.3.x+neoforge` stopped before registration comparison: neoforge fuzs.puzzleslib.neoforge.impl.PuzzlesLibNeoForge: uncaught exception java/lang/NullPointerException (at fuzs/puzzleslib/common/impl/core/context/ModConstructorImpl#construct +31)
- `visualworkbench-v26.3.0-mc26.3.x+neoforge` stopped before registration comparison: neoforge fuzs.visualworkbench.neoforge.VisualWorkbenchNeoForge: uncaught exception java/lang/ExceptionInInitializerError (at fuzs/puzzleslib/common/api/config/v3/ConfigHolder#builder +4; caused by java.lang.NullPointerException: Cannot invoke "fuzs.puzzleslib.common.impl.core.ModContext.getConfigHolder()")
- `waystones-neoforge-26.3-26.3.0.2` stopped before registration comparison: neoforge net.blay09.mods.waystones.neoforge.NeoForgeWaystones: uncaught exception java/lang/NullPointerException: Cannot invoke "com.google.common.collect.Table.put(Object, Object, Object)" (at net/blay09/mods/balm/platform/config/schema/internal/ConfigSchemaImpl#addAndReturn +17)
