# Interpreter and HotSpot parity

## Scoreboard

Integration base `46e2d4e83` (rerun 7 December 2026, after H2b, the sandbox fixes, H1's heap tuning and scale-2; the
previous board was `3abc65f73`), Temurin 25.0.5+8 with Serial GC, compact object
headers and a 640 MiB maximum Java heap. The suite ran 70 jars three times per runtime on agentbox standard-4
(4 vCPU, 12 GiB).

This board is the first that grades NeoForge. `loader::neoforge::run` now answers `--facts-json` in the same v2 census
the Fabric launcher publishes, so all 70 jars grade instead of the harness dying with `KeyError: 'schema_version'` on the
first NeoForge jar. It also compares #705's counted-placeholder refusals by stage, refusal kind and counted member, so a
jar that both runtimes refuse at the same call no longer grades DIVERGENT on the wording alone (see
[refusal identity](#reproducing-and-interpreting-a-run)).

| Grade | Fabric | NeoForge | NeoForge oracle | Total |
|---|---|---|---|---|
| MATCH | 18 | 6 | 3 | 27 |
| HOTSPOT_BETTER | 0 | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 4 | 4 | 1 | 9 |
| HOTSPOT_WORSE | 8 | 2 | 1 | 11 |
| NOT_REACHED | 1 | 2 | 1 | 4 |
| DIVERGENT | 9 | 5 | 4 | 18 |
| INTERPRETER_CENSUS_BUG | 0 | 1 | 0 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 | 0 |
| **Total** | 40 | 20 | 10 | 70 |

Three of the four NOT_REACHED outcomes are the interpreter stopping first: `fabric/collective`, `fabric/naturally_trimmed`
and `oracle/NaturesCompass` refuse a counted placeholder before HotSpot reaches the subscriptions it registers. The
fourth, `neoforge/moreculling` on the client side, is HotSpot stopping first on a class the interpreter has.
None of the four is an omitted phase.

The 24 divergences first differ on 22 stops, one subscription (`fabric/jei`) and one registration sequence
(`oracle/curios`). Twenty-one of the 22 stop divergences have the interpreter refusing a counted placeholder's use (#705)
where HotSpot answers it, hands it out, or refuses somewhere else; the 22nd, `oracle/GlitchCore`, is the same
`UnsupportedOperationException` reached with and without the interpreter's frame. `fabric/shogi` and `oracle/shogi` now
MATCH on both loaders: both sides refuse `ByteBufCodecs#lenientJson(I)Lnet/minecraft/network/codec/StreamCodec;`, the
interpreter bare and the bridge through `StreamCodec#cast()`. `fabric/Jade` matches the same way. `fabric/collective`
lost its census-bug grade for the reason above; the census issue is documented under
[collective census bugs](#collective-census-bugs) and is now masked by that earlier interpreter stop.

Nine HOTSPOT_UNVERIFIED outcomes have no verified answer: `BedrockSkins` and `fancymenu` (NeoForge) have HotSpot counting
fewer calls than the interpreter, `baguettelib`, `runes`, `InventoryProfilesNext` (NeoForge), `lithium` (NeoForge) and
`sodium-extra` (NeoForge) leave unpairable diagnostics, and `armor-stand-poses` and `konkrete` have HotSpot progressing
past an interpreter refusal.

## Real-pack review round 3: the real resolver and the real Fabric API (9 December board)

Base `ee1939a02` against this round, both boards 3 runs per runtime on agentbox standard-4 the same afternoon, same
shims (`70d9b323f`), same corpus. On HotSpot, Fabric Loader 0.20.1 selects every launch and the host no longer stands
in for Fabric API; the board adds the pinned `fabric-api-0.168.0+26.3.jar` (`tools/fabric_api.py`) to the HotSpot side
of every Fabric jar whose jars depend on one of its 47 ids. 28 of the 40 Fabric rows get it (`with_fabric_api`). The
interpreter keeps its stand-in and runs the jar alone.

| Grade | Before | After |
|---|---|---|
| MATCH | 22 | 12 |
| HOTSPOT_UNVERIFIED | 8 | 7 |
| HOTSPOT_WORSE | 12 | 6 |
| NOT_REACHED | 5 | 4 |
| DIVERGENT | 22 | 40 |
| INTERPRETER_CENSUS_BUG | 1 | 1 |

34 Fabric rows changed; no NeoForge or oracle row did. Each is one of these:
- **Fabric API's own entrypoints (23 rows).** With the real jar in the launch, Fabric API's `main` entrypoints run and
  two stop on every launch: `BiomeModifiersImpl` (a counted `Codec#dispatch`) and `ModProtocolInit` (a counted
  `ModContainer#findPath`; before the rebase onto `hotspot-modmeta` it stopped one call later, on the slf4j stopgap,
  and the round-3b board shows that as a reason-only change in those 23 rows). The HotSpot verdict becomes partial and the row DIVERGENT against an interpreter run without Fabric API.
  The mod's own first stop is the one it had before in every one of them (none for AppleSkin, Architectury,
  NoChatRestrictions, StringDupersReturn, mcwifipnp, CustomPlayerModels and Konkrete; the slf4j logger for
  BedrockSkins, baguettelib, clientsort, Collective, LocatorHeads, modernregsyncfix, Naturally Trimmed, Runes,
  PatPat and Take It Out; game members for Jade, Armor Stand Poses, Shogi and Swinging Lanterns; file I/O for e4mc), except JEI, below.
  That is the chimera the stand-in hid (review round 2's ruling): the old rows graded a mod against a Fabric API that
  never ran.
- **Fabric API's client Mixin config (2 rows).** AdvancementScreenshot and EntityCulling run on the client side, where
  Fabric API's `fabric-renderer-indigo` config names `IndigoMixinConfigPlugin`, a `net.fabricmc.fabric` class the
  host serves parent-first; Mixin selection refuses it.
- **Fabric's own refusal (8 rows).** InventoryProfilesNext, combat-hitbox, MoreCulling (`cloth-config`), bannerpoint,
  entity_model_features, FancyMenu, Iris and Sodium Extra are refused at `resolve` for the same missing dependency
  as before, now with Fabric's message.
- **Resolves now.** JEI (Decaf's model said "requires mezz_config"; Fabric selects the copy JEI nests) reaches its own
  entrypoint, which stops on a counted answer (one of the 23 above). MidnightLib (`fabric-resource-loader-v0`, which
  the real Fabric API nests) now runs hollow.

The other 6 Fabric rows (Lithium, Servux, cloth-config, ImmediatelyFast, CrashAssistant, Sodium) keep their grade and
reason.

## hotspot-compat: the 8 December board, before and after

Base `906ac7d9a` (hotspot after the lazyparse merge), against `hotspot-compat`. Both boards were run on 8 December with
the same harness, shims `70d9b323f`, 70 jars, three runs each, on agentbox standard-4. Saved as
`parity-906ac7d9a-2026-12-08.json` and `parity-hotspot-compat-eac3253e4-2026-12-08.json`. The board was run again on
`0e27de971`, after the generated tables were regenerated (`26b9856f3`), and every row, verdict, stop and count was
identical (`parity-hotspot-compat-final-2026-12-08.json`).

| Grade | Before (F / NF / oracle) | After (F / NF / oracle) |
|---|---|---|
| MATCH | 26 (17 / 6 / 3) | 26 (17 / 6 / 3) |
| HOTSPOT_UNVERIFIED | 9 (4 / 4 / 1) | 10 (4 / 5 / 1) |
| HOTSPOT_WORSE | 11 (8 / 2 / 1) | 10 (8 / 1 / 1) |
| NOT_REACHED | 4 | 4 |
| DIVERGENT | 19 (10 / 5 / 4) | 19 (10 / 5 / 4) |
| INTERPRETER_CENSUS_BUG | 1 | 1 |

Three rows changed, and none went backwards:

- **`fabric/lithium`**, DIVERGENT both times. Before, it refused at resolve (`lithium requires mixinextras`). After,
  it resolves and stops on `FileInputStream` in its Mixin config plugin (file I/O, see below).
- **`fabric/jei`**, DIVERGENT both times. Before, it stopped on the counted `Charset#newEncoder`. After, it runs the
  JDK's encoder and stops on `Component#getString`, a #705 game-model gap.
- **`neoforge/NoChatReports`**, HOTSPOT_WORSE → HOTSPOT_UNVERIFIED. Before, it refused at the counted
  `Charset#displayName`. After, it runs clean with nothing counted. The interpreter counts its config write,
  `Gson#toJson(Object, Appendable)`. HotSpot runs Gson, the library, on the modelled config writer, which is file
  I/O's model (owned by `hotspot-fileio`).

**Resolve decisions.** `DECAF_RESOLVE_ONLY=1 DECAF_RESOLVE_DECISIONS=…` was run with the base and the branch
builds, each with its own Mixin pin, on every Fabric corpus jar alone and on two packs. The packs are the 33 jars that
resolve without lithium, and those 33 plus lithium. Timing fields were left out of the comparison. Fix 2 does not touch
resolve. Fix 1 changes it on purpose, and only here:

- **32 single jars:** identical.
- **Six single jars and the 33-jar pack:** identical except the Mixin compat level, 17001 → 17004.
  `architectury`, `armor-stand-poses`, `baguettelib`, `konkrete`, `runes`, `shogi` and `takeitout` declare a
  `fabric-loader` range that 0.20.1's `FabricMixinVersions` maps to `0.19.4` (17004), the level the real loader
  gives them.
- **lithium, alone and in the pack:** it used to refuse at resolve and now resolves.

### Where HotSpot refuses or runs hollow, by cause

The first HotSpot refusal of every non-clean row on the before board, grouped by cause. Two kinds are correct refusals
and left out of the ranking:

- **Missing dependencies (#727):** `InventoryProfilesNext` F, `bannerpoint`, `combat-hitbox`, `entity_model_features`,
  `fancymenu` F, `iris`, `moreculling` F/NF, `sodium-extra` F, `waystones` (BalmModule), `visualworkbench` (puzzleslib).
- **File I/O (owned by `hotspot-fileio`):** `PatPat`, `clientsort`, `e4mc` F/NF, `sodium` (config plugin), `xaerominimap`,
  `xaeroworldmap`, `sound-physics-remastered`.

| # | Cause (first HotSpot refusal) | Jars | Status |
|---|---|---|---|
| 1 | Fabric Loader 0.20.1's Mixin runtime and its builtin `mixinextras`. Decaf ran 0.19.3's sponge-mixin 0.17.3 and MixinExtras 0.5.4. Resolve refused a `mixinextras` dependency that the real loader answers with its nested MixinExtras. | `lithium` F refused at resolve. 12 jars declare a `fabric-loader` range that 0.19.3's compat table mapped low. Lithium is in nearly every pack. | **Fixed** (`fc0dd645d`, `2b3f4a916`). Runtime pinned to 0.20.1's sponge-mixin 0.17.5 and MixinExtras 0.5.5, and the compat table gains `0.20.0`/`0.19.4`. Resolve answers `mixinextras` / `com_github_llamalad7_mixinextras` only when the real loader's `VersionPredicate` admits 0.5.5. 42 predicate rows come from the real `fabric-loader-0.20.1.jar` on JDK 25. Must-refuse tests: an excluded range, a malformed range, other ids, and other missing deps. See [fabric.md](fabric.md) and [mixin.md](mixin.md). |
| 2 | JDK charset transcoding counted. `Policy` counted every `Charset` instance member except `name`/`aliases`/`isRegistered`/`toString`, and all of `CharsetEncoder`/`CharsetDecoder`. | `jei` F (`newEncoder`, then `canEncode`), `NoChatReports` NF (`displayName`). JEI is in nearly every pack. | **Fixed** (`eac3253e4`). See "Charset transcoding" below. |
| 3 | A counted answer with no placeholder, discarded by the mod (`System.setProperty(k, v);` then `pop`) and refused at return. | `CrashAssistant` F (WORSE). | **Skipped: needs `sandbox.rs`.** A prototype links a COUNT site whose reference answer is immediately `pop`ped as `void`. The loader holds the call back one element, and anything but a direct `pop` emits it unchanged, labels included. It passed its own tests: dropped calls count and run on; a stored answer and a `pop` that is also a branch target still refuse. But `sandbox.rs`'s `REFUSED_AT_RETURN` pins today's refusal for three probes (`process`, `define`, `propertySetter`), which would then match the interpreter exactly. That expectation is in a file this branch may not touch. It also unblocks no row alone: CrashAssistant next stops on `FabricLoader#getLaunchArguments`' counted `String[]` in a shim route. Patch: `hj-scratch/hotspot-compat-discarded-answer-2026-12-08.patch`. |
| 4 | `enqueueWork` answers a host `DeferredWork` declared `CompletableFuture`, which has no shim carrier, then a `BootstrapMethodError` in the deferred work. | `Jade` NF. | **Skipped.** Bridge encoding work (a real `CompletableFuture` completed when the work runs), and Jade NF still refuses at `PayloadRegistrar#playToServer` after it. Only one row. |
| 5 | `fabric-resource-loader-v0` not host-provided. | `midnightlib` F. | **Skipped: policy decision.** Whether the host answers Fabric API module ids is a resolver policy, not a fix. |
| 6 | "No game event fires" (hollow): listeners for `BuildCreativeModeTabContentsEvent`, `NewDatapackRegistryEvent` and others. | `lithium` NF, `sodium-extra` NF, `NaturesCompass`, `TerraBlender`, `Jade` NF. | **Skipped:** game-event model work (H5b). |
| 7 | #705 model gaps: a counted game member's answer used. | `balm`, `lithostitched`, `puzzleslib`, `runes`, `armor-stand-poses`, `swinginglanterns`, `shogi` ×2, `curios`, `BiomesOPlenty`, `servux`, `Jade` F, `jei` F (after fix 2). | **Skipped:** game models (H2/H4). |
| 8 | NeoForge platform mixins not applied (method bodies that throw). | `GlitchCore`, `BiomesOPlenty`. | **Skipped:** NeoForge Mixin, out of scope. |
| 9 | Accessor mixin on a game target, then an NPE in `Boundary$Site.runsDirect`. | `entityculling`. | **Skipped:** the NPE is in `Boundary.java` (off-limits). |
| 10 | `CustomPlayerModels` `Type` model. | `CustomPlayerModels`. | **Skipped:** model work. |

### Charset transcoding

`Policy` passes a strict allow-list:

- `Charset`: `displayName` (both), `newEncoder`, `newDecoder`, `canEncode`, `contains`; `forName` (both overloads) is `GUARD`ed on an exact allow-list of the 6 `StandardCharsets` singletons (canonical names and JDK aliases, which no `CharsetProvider` can override in JDK 25), keeping mod-provided `CharsetProvider`s, extended charsets, and unknown names counted.
- `CharsetEncoder`: `canEncode` (both), `isLegalReplacement`, `malformedInputAction`, `unmappableCharacterAction`.
- `CharsetDecoder`: the two actions, `isAutoDetecting`, `isCharsetDetected`, `detectedCharset`.

Every other member of the three classes still goes through `other()` and counts. Some stay counted because they read
the installed providers: `forName`, `isSupported` and `availableCharsets`. The rest (`encode`, `decode`, `compareTo`,
`reset`, `onMalformedInput` and so on) stay counted because no pack row needs them. `defaultCharset` is still modelled.

The receiver is always a real JDK object. A counted call declared to return one of these types refuses at return,
because a type with instance fields and final methods has no placeholder (`Placeholders.overridable`).

`tests/fabric_entrypoints.rs` (`charset_transcoding_answers_the_jdk_and_provider_reads_still_count`) runs the fixture on
plain JDK 25 first, then on HotSpot:

- On plain JDK 25 it checks `displayName() == name()` for every charset in every locale (over 10,000 pairs), so the
  answer does not depend on the host's locale.
- On HotSpot the run is `ran-clean`, nothing is counted, and every answer matches.
- `isSupported`, `availableCharsets`, `compareTo` and `maxBytesPerChar` stay counted.
- `forName` and `CharsetEncoder#reset` refuse at return.

`PolicyProbe` pins the allow-list and the counted members.

Realpack r14 adds one guarded member: `Charset#encode(CharBuffer)`. nightconfig 3.6's
`WriteAsyncFileConfig.save(boolean)` (line 116) encodes the text its `ConfigWriter` wrote with
`charset.encode(CharBuffer.wrap(builder.build()))`. Iceberg ships that library unshaded, and GlitchCore,
BiomesOPlenty, SereneSeasons, TerraBlender (core 3.6.7) and c2me (3.6.5) nest it. In a pack with any of
them it is the copy zconfig's `CommentedFileConfig` gets, so zfastnoise's Mixin plugin reaches the call
while it saves its defaults.

On a JDK charset the call is the JDK's own encoder, which replaces malformed and unmappable input. Its
argument is a `CharBuffer`, which only the JDK can implement because its constructors are package-private.
A wrapped mod `CharSequence` is read through its own `charAt`, which is mod code under the same policy.
The answer is a fresh heap `ByteBuffer`. Nothing reads host state.

`Policy` marks the member GUARD. `Boundary` passes it when the receiver's class is the boot loader's, and
counts it otherwise. That branch is a backstop: a mod `Charset` subclass is already refused at
`Charset#<init>`. The `String` overload and `decode` stay counted.

`tests/fabric_entrypoints.rs` (`charset_encode_of_a_char_buffer_answers_the_jdk_on_jdk_charsets`) checks it
in two steps:
- It runs on plain JDK 25 first, over UTF-8, UTF-16, US-ASCII, ISO-8859-1 and UTF-16LE. The inputs are
  wrapped strings, arrays, a `StringBuilder`, a mod `CharSequence` and a partly consumed buffer, including
  a lone surrogate and characters ASCII cannot map.
- On HotSpot it must give the same bytes, positions and buffer kinds, run clean and count nothing.

`GatedMembers` and `LibraryMembers` are unchanged, because GUARD is not PASS.

zfastnoise's save goes on to `AsynchronousFileChannel#open`, which stays in the `java.nio.channels` gate.
That is its next stop (docs/hotspot/scale.md, "Realpack r14").

The two generated tables follow from that (`26b9856f3`):

- **`GatedMembers`** drops 10 pairs, such as `canEncode` and `displayName(Locale)`, because a mod override of those is no
  longer SELECT-gated. It gains sponge-mixin 0.17.5's `getMixin()`.
- **`LibraryMembers`** passes 17 library members whose only gated reach was charset transcoding: nightconfig's
  `CharsetUnicodeBom` and `ConfigParser#parse`, and netty's `ByteBufUtil#encodeString`/`isText` and
  `Unpooled#copiedBuffer`.

### Review fix round

The Neon review (MERGE-AFTER-FIXES) found `compat::admits` reading shapes Fabric reads differently, and the alias id
and `provides` bypassing the MixinExtras check. Both are now allow-lists ([mixin.md](mixin.md), "Only MixinExtras
0.5.5"): a range outside the checked grammar refuses, and any provider of `mixinextras` or
`com_github_llamalad7_mixinextras` other than the loader's own refuses at resolve. The board was rerun against
`parity-hotspot-compat-final-2026-12-08.json` (`parity-hotspot-compat-review-2026-12-08.json`). One row changed:

| Jar | Before | After | Why |
|---|---|---|---|
| `fabric/konkrete` | HOTSPOT_UNVERIFIED, ran-clean | DIVERGENT, refused at `resolve` | It nests `mixinextras-fabric-0.5.4.jar` (`id` `mixinextras`). Fabric picks between it and the loader's 0.5.5; Decaf runs only 0.5.5 and does not model the pick, so it refuses. `fancymenu`, the only other corpus jar that nests one, still stops earlier on its missing `konkrete`/`melody`. |

Grades: MATCH 26, HOTSPOT_UNVERIFIED 9 (was 10), HOTSPOT_WORSE 10, NOT_REACHED 4, DIVERGENT 20 (was 19),
INTERPRETER_CENSUS_BUG 1.

The review also asked for `LibraryGen` to treat a COUNT-family class the jars hold as a sink, which would send
netty's `ByteBufUtil#encodeString` and `AbstractByteBufAllocator#buffer` back to COUNT. Regenerated, it moves far more
than netty: 1,802 `io/netty/buffer` members PASS → COUNT (111 REFUSE → COUNT, 65 PASS → REFUSE), 13 + 6 in
`io/netty/buffer/search`, and 58 `com/google/common/cache` members (`CacheBuilder#build`, `LocalCache#get`, through
guava's COUNT-family `util/concurrent` `ExecutionError`), plus a `com/google/common/eventbus` initializer. That is
past the scope agreed for this round, so it is not landed; the tables are unchanged and the netty answers above stand
until that call is made.

**Landed in `hotspot-librarygen` (2026-12-08).** The sink rule is in, with `LibraryGen.INERT`, an allow-list of
COUNT-family members read and found inert (sandbox.md, "COUNT families the jars hold"). Guava's table is unchanged,
and 841 `io/netty/buffer[/search]` members move (782 PASS → COUNT, 59 PASS → REFUSE). `encodeString` now counts.
`AbstractByteBufAllocator#buffer`, `Unpooled.buffer` and `ByteBufAllocator.DEFAULT.buffer(16)` still pass: their
effect sits behind abstract dispatch onto a host-built allocator, a gap the sink rule cannot reach (sandbox.md,
"Remaining gaps"). The board was run before and after in one round (`parity-librarygen-{before,after}-2026-12-08.json`).
No row changed: all 70 jars have the same grade, verdict, stops and counted calls, so no corpus jar's run reaches a
member that moved.

### Nested MixinExtras (hotspot-mixinextras-jij)

An older nested `mixinextras` that Fabric Loader 0.20.1 provably drops for its own 0.5.5 is now dropped by Decaf too,
instead of refused ([mixin.md](mixin.md), "Nested older copies"; checked against the real resolver first). Board
rerun against the review board (`parity-hotspot-mixinextras-jij-2026-12-08.json`). One row changed, back to where it
was before the review:

| Jar | Review board | Now |
|---|---|---|
| `fabric/konkrete` | DIVERGENT, refused at `resolve` (nested `mixinextras-fabric-0.5.4`) | HOTSPOT_UNVERIFIED, ran-clean: identical to the `6700aa8c4` row in verdict, stops and counts (timings only differ) |

Grades: MATCH 26, HOTSPOT_UNVERIFIED 10, HOTSPOT_WORSE 10, NOT_REACHED 4, DIVERGENT 19, INTERPRETER_CENSUS_BUG 1.
The new guard in the shared nested selection (an older copy that nests jars of its own refuses) moved no corpus row.

## Game-model cluster triage (hotspot-gamemodels)

Baseline `e61e42e98` (`parity-e61e42e98-base.json`, 70 jars × 3 runs on agentbox `standard-4`, Temurin 25): MATCH 26,
HOTSPOT_UNVERIFIED 10, HOTSPOT_WORSE 10, NOT_REACHED 4, DIVERGENT 19, INTERPRETER_CENSUS_BUG 1.

The 12 jar rows whose first HotSpot stop is a counted game/loader member's placeholder being used (#705):

| Jar | Loader / kind | Baseline (dc / hs) | First HotSpot stopping member (root counted call) | Family | What modelling it exactly takes |
|---|---|---|---|---|---|
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | neoforge | DIVERGENT (`refused` / `refused`) | `NeoForgeRegistries#CONDITION_SERIALIZERS` (`Lnet/minecraft/core/Registry;`) used by `Registry#key()` | 1. NeoForgeRegistries & Keys | Answer all 10 `NeoForgeRegistries` `Registry` fields and all 12 `NeoForgeRegistries$Keys` `ResourceKey` fields from NeoForge 26.3.0.101 (`neoforge-26.3.0.101-universal.jar`). Each registry is `host_registry::registry(id)` (`ClassRule::Unknown`, `Registry` interface closure) and each key is `host_ids::registry_key_of(id)`. Exact ids are non-obvious (`FLUID_TYPES` → `neoforge:fluid_type`, `INGREDIENT_TYPES` → `neoforge:ingredient_serializer`, `CONDITION_SERIALIZERS`/`CONDITION_CODECS` → `neoforge:condition_codecs`, etc.) and must be verified against the NeoForge 26.3.0.101 classes under `unshare -rn`. |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | neoforge | MATCH (`refused` / `refused`) | `DeferredRegister#create(ResourceKey, String)` counted because arg 0 is counted `NeoForgeRegistries$Keys#ATTACHMENT_TYPES` (`Lnet/minecraft/resources/ResourceKey;`) | 1. NeoForgeRegistries & Keys | Same family (`NeoForgeRegistries$Keys#ATTACHMENT_TYPES` → `ResourceKey[minecraft:root / neoforge:attachment_types]`). `DeferredRegister#create` already accepts named `ResourceKey` handles. |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | neoforge | MATCH (`refused` / `refused`) | `DeferredRegister#create(ResourceKey, String)` counted because arg 0 is counted `NeoForgeRegistries$Keys#FLUID_TYPES` (`Lnet/minecraft/resources/ResourceKey;`) | 1. NeoForgeRegistries & Keys | Same family (`NeoForgeRegistries$Keys#FLUID_TYPES` → `ResourceKey[minecraft:root / neoforge:fluid_type]`). |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | fabric / `main` | MATCH (`refused` / `refused`) | `ByteBufCodecs#lenientJson(I)Lnet/minecraft/network/codec/StreamCodec;` used by `StreamCodec#cast()` | 2. ByteBufCodecs factories | Add the pure-allocation `ByteBufCodecs` factories to `stream_codec.rs` (`lenientJson(int)` → `$37`, `registry(ResourceKey)` / `holderRegistry(ResourceKey)` → `$32`, `holder(ResourceKey, StreamCodec)` → `$33`, `holderSet(ResourceKey)` → `$34`, `idMapper(IntFunction, ToIntFunction)` → `$31`, `idMapper(IdMap)` with `Objects.requireNonNull` → `$31`, `either(StreamCodec, StreamCodec)` → `$29`, `byteArray(int)` → `$11`, `fixedBitSet(int)` → `$16`). Each factory only constructs its anonymous `StreamCodec` class (verified against 26.3 under `unshare -rn`); `encode`/`decode` remain counted. |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | neoforge | MATCH (`refused` / `refused`) | `ByteBufCodecs#lenientJson(I)Lnet/minecraft/network/codec/StreamCodec;` used by `StreamCodec#cast()` | 2. ByteBufCodecs factories | Same family (`ByteBufCodecs#lenientJson(I)`). |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | fabric / `main` | MATCH (`refused` / `refused`) | `ByteBufCodecs#registry(Lnet/minecraft/resources/ResourceKey;)Lnet/minecraft/network/codec/StreamCodec;` used by `StreamCodec#apply(CodecOperation)` (also counts `ByteBufCodecs#idMapper(IntFunction, ToIntFunction)`) | 2. ByteBufCodecs factories | Same family (`ByteBufCodecs#registry(ResourceKey)` and `ByteBufCodecs#idMapper(IntFunction, ToIntFunction)`). |
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | fabric / `main` | MATCH (`refused` / `refused`) | `ComponentSerialization#CODEC` (`Lcom/mojang/serialization/Codec;`) used by `Codec#optionalFieldOf(String)` | 3. Vanilla static `Codec` fields | Answer oracle-verified 26.3 `static final Codec` / `MapCodec` fields as canonical `host_codec::static_codec` handles (with `toString`, `hashCode`, `encode`, `decode`, `parse`, `encodeStart` counted, and `equals` counted unless proven identity-only). Verify non-null, interface closure, `equals` behavior, and pairwise `==` non-aliasing against real 26.3 under `unshare -rn`. |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | neoforge | DIVERGENT (`refused` / `refused`) | `BlockState#CODEC` (`Lcom/mojang/serialization/Codec;`) used by `Codec#fieldOf(String)` (also counts `BlockPredicate#CODEC` and `DeferredRegister#makeRegistry`) | 3. Vanilla static `Codec` fields | Same family (`BlockState#CODEC`, `BlockPredicate#CODEC`). |
| `fabric/servux-fabric-26.3-0.12.3.jar` | fabric / `main` (`bootstrap_mixins`) | MATCH (`refused` / `refused`) | `ModMetadata#getVersion()Lnet/fabricmc/loader/api/Version;` (for `"servux"` version `"0.12.3"`, absent from `fabric_version::SEMANTIC`'s 23 hardcoded rows) | 4. Fabric `SemanticVersion` parser | Replace the 23-row lookup table in `fabric_version.rs` with Fabric Loader 0.20.1's exact `SemanticVersionImpl(text, false)` parser, proven against real `fabric-loader-0.20.1.jar` on JDK 25 under `unshare -rn`. Any text `SemanticVersionImpl(text, false)` rejects (which Fabric wraps in `StringVersion`) remains counted. |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | fabric / `main` | MATCH (`refused` / `refused`) | `Blocks#COPPER_LANTERN` (`Lnet/minecraft/world/level/block/WeatheringCopperCollection;`) used by `WeatheringCopperCollection#forEach(Consumer)` | 5. `WeatheringCopperCollection` + callback re-entry | Modelling `Blocks#COPPER_LANTERN` alone is insufficient on HotSpot: `forEach(Consumer)` must execute a mod's Java `Consumer` lambda, which Rust `hotspot_api.rs` cannot run without HotSpot-side callback dispatch (`routes.rs`, off-limits). **Skipped.** |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | neoforge | DIVERGENT (`refused` / `refused`) | `ProxyImpl#lambda$static$0()` called inside `Util#make(Supplier)` | 6. HotSpot callback re-entry (`Util#make`) | `Util#make(Supplier)` crosses the shim bridge into Rust `hotspot_api.rs`, where the interpreter lacks mod bytecode and counts the mod lambda. Fixing requires Java-side dispatch in `routes.rs`/`Models.java` (off-limits) or JNI callback re-entry. **Skipped.** |
| `fabric/runes-fabric-1.3.2+26.3.jar` | fabric / `main` | HOTSPOT_WORSE (`ran-clean` / `partial`) | `ContainerComponentManipulators#ALL_MANIPULATORS` (`Ljava/util/Map;`) used by `monitorenter` (`synchronized (ALL_MANIPULATORS)`) | 7. Mutable game static `Map` (`ALL_MANIPULATORS`) | `ALL_MANIPULATORS` is a mutable `HashMap` of 3 `ContainerComponentManipulator` entries that `runes`/`bundleapi` synchronizes on and mutates; exposing a real mutable host map with monitor semantics across the bridge requires bridge collection carrier work outside pure game-model scope. **Skipped** (its counted `ItemLore#CODEC` reads are addressed by family 3). |

### Family ranking

1. **`NeoForgeRegistries` & `NeoForgeRegistries$Keys`** — **3 rows** (`balm`, `curios`, `BiomesOPlenty`); closed 10 + 12 field surface, 100% exact against `neoforge-26.3.0.101-universal.jar` + 26.3, no off-limits files.
2. **`ByteBufCodecs` pure factories** — **3 rows** (`shogi` F, `shogi` NF, `Jade` F; also drops counted `idMapper` in `Jade` NF); pure anonymous `StreamCodec` allocations (plus `Objects.requireNonNull` on `idMapper(IdMap)`), 100% exact against 26.3, `encode`/`decode` remain counted.
3. **Vanilla static `Codec` fields** — **2 rows** (`armor-stand-poses`, `lithostitched`; also drops counted `ItemLore#CODEC` in `runes` and game codec fields in `Bookshelf`); exact canonical handles verified against 26.3 for non-null, `instanceof`, `equals` safety, and non-aliasing.
4. **Fabric `SemanticVersion` exact parser** — **1 row** (`servux`; also drops `ModMetadata#getVersion()` counts across `CrashAssistant`, `lithium`, `sodium`); exact `SemanticVersionImpl(text, false)` grammar from Fabric Loader 0.20.1, `StringVersion` texts remain counted.
5. **Skipped (off-limits / bridge callback or mutable-map carrier):** `swinginglanterns` (1 row, `WeatheringCopperCollection#forEach`), `puzzleslib` (1 row, `Util#make`), `runes` (1 row, `ALL_MANIPULATORS` `monitorenter`).

### After-change board (`hotspot-gamemodels` vs `e61e42e98`)

All three boards ran on 8 December 2026 with the same harness (`tools/hotspot_parity.py --agentbox`, shims `70d9b323f`,
70 jars × 3 runs, Temurin 25, agentbox `standard-4`): `parity-e61e42e98-base.json` (base `e61e42e98`),
`parity-hotspot-gamemodels-after.json` (`110546b08`, initial four model families), and
`parity-hotspot-gamemodels-fix.json` (`d31d2c168`, after the MERGE-AFTER-FIXES review round routing synthetic carrier
`Object` methods, interface methods, and `instanceof`/`checkcast`/`getClass` through the host model, plus B1/B2/B4 fixes).

| Grade | Before (`e61e42e98`) | Initial (`110546b08`) | After review fixes (`d31d2c168`) |
|---|---|---|---|
| MATCH | 26 | 22 | **25** |
| HOTSPOT_BETTER | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 10 | 11 | **10** |
| HOTSPOT_WORSE | 10 | 12 | 12 |
| NOT_REACHED | 4 | 5 | **4** |
| DIVERGENT | 19 | 19 | **18** |
| INTERPRETER_CENSUS_BUG | 1 | 1 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 |

Fifteen of 70 rows changed between `e61e42e98` and `d31d2c168`. Compared with `110546b08`, the review fix round moved
six rows where a synthetic `HostCarrier` now routes `Object#hashCode` or unmodelled DFU `Codec` `default` methods
(`fieldOf`, `optionalFieldOf`, `xmap`) through the host model instead of inheriting `Object`/DFU bodies on a hollow
carrier; four of those rows gave back unverified HotSpot progress (`armor-stand-poses`, `Bookshelf`, `balm`,
`lithostitched`), turning three of them (`armor-stand-poses`, `Bookshelf`, `balm`) into exact `MATCH`es, and the two
`collective` jars now honestly count two `Object#hashCode()` calls on host carriers:

| Jar | Before (`e61e42e98`) | After (`d31d2c168`) | Why it changed |
|---|---|---|---|
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | MATCH (`refused` / `refused`) | **MATCH** (`refused` / `refused`) | `ComponentSerialization#CODEC` is modelled (family 3), advancing both runtimes to `Codec#optionalFieldOf(String)`. In `110546b08` HotSpot ran DFU's `default` `optionalFieldOf` on the synthetic `Codec$$Impl` (`HOTSPOT_UNVERIFIED` `ran-clean`); `d31d2c168` routes it through the host model so both runtimes count and refuse identically. |
| `fabric/BedrockSkins-26.3-2.2.0.jar` | HOTSPOT_UNVERIFIED (`hollow` / `hollow`, 8 counts) | HOTSPOT_UNVERIFIED (`hollow` / **`ran-clean`**, 0 counts) | `ByteBufCodecs#byteArray(I)` is modelled (family 2), removing all 8 HotSpot counts (`byteArray`, `StreamCodec#composite`, `PayloadTypeRegistry#register`). |
| `fabric/collective-26.3.0-8.88.jar` | MATCH (`refused` / `refused`, 1 HS count) | MATCH (`refused` / `refused`, 3 HS counts) | Same grade, verdict, 8 events, and stop (`URL#openConnection`); HotSpot gains `java/lang/Object#hashCode()I: 2` because two `hashCode()` calls on host carriers inside JDK collections now route through `HostCarrier` and count instead of returning synthetic JVM identity hashes. |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | NOT_REACHED (`refused` / `hollow`, 10 unpaired) | **MATCH** (`refused` / `refused`) | Family 3 clears all 8 counted game `Codec` fields, and `d31d2c168` routes `Codec#xmap` through the host model instead of inheriting DFU's `default` `xmap` on a synthetic carrier — giving back HotSpot's unverified hollow run to match the interpreter's exact `Codec#xmap` stop. |
| `neoforge/collective-26.3.0-8.82.jar` | INTERPRETER_CENSUS_BUG (`refused` / `refused`, 2 HS counts) | INTERPRETER_CENSUS_BUG (`refused` / `refused`, 4 HS counts) | Same as `fabric/collective`: same grade and stops; HotSpot gains `java/lang/Object#hashCode()I: 2` where two carrier `hashCode()` calls now honestly count. |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | DIVERGENT (`partial` / `partial`, 7 counts) | DIVERGENT (`partial` / `partial`, 0 counts) | `ByteBufCodecs#idMapper` is modelled (family 2), removing all 7 HotSpot counted calls (`idMapper`, `composite`, `apply`, `PayloadRegistrar#playToServer`) and the interpreter's `NetworkSetup` stop. |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | MATCH (`refused` / `refused`, 9 counts) | HOTSPOT_WORSE (`hollow` / `refused`, 0 counts) | `ByteBufCodecs#registry` and `idMapper` are modelled (family 2). Both runtimes pass codec setup with 0 counted calls and register `register_commands` and `server_started`; the interpreter completes (`hollow`) while HotSpot reaches a later classloader gap (`ClassNotFoundException: com.mojang.logging.LogUtils` in `Jade.<clinit>`). |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | MATCH (`refused` / `refused`) | MATCH (`refused` / `refused`) | Both runtimes pass `ByteBufCodecs#lenientJson(I)` and `StreamCodec#cast()` (family 2) and now match on the next unmodelled codec combinator, `StreamCodec#dispatch(Function, Function)`. |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | MATCH (`refused` / `refused`) | MATCH (`refused` / `refused`) | Same as `fabric/shogi`: both runtimes pass `ByteBufCodecs#lenientJson(I)` and `StreamCodec#cast()`, now matching at `StreamCodec#dispatch`. |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | DIVERGENT (`refused` / `refused`, 0 regs, 1 event) | **MATCH** (`refused` / `refused`, 0 regs, 1 event) | `NeoForgeRegistries#CONDITION_SERIALIZERS` is modelled (family 1). In `110546b08` HotSpot also inherited DFU's `default` `Codec#fieldOf` on a synthetic carrier to run ahead to 3 regs / 3 events (`DIVERGENT`); `d31d2c168` routes `Codec#fieldOf` through the host model so both runtimes stop identically at `Codec#fieldOf(String)` with 0 regs and 1 event (`register_commands`). |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | MATCH (`refused` / `refused`, 3 regs, 0 events) | NOT_REACHED (`partial` / `refused`, **5 regs, 1+ events**) | `NeoForgeRegistries$Keys#ATTACHMENT_TYPES` is modelled (family 1). Both runtimes pass `DeferredRegister#create` with 0 counted calls, grow registrations 3 → 5, and register events (`register_commands` on HotSpot; 4 events on interpreter); HotSpot stops later at an unshimmed library return type (`ImmutablePair` / `Pair: no shim class`). |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | MATCH (`refused` / `refused`) | DIVERGENT (`refused` / `refused`) | `NeoForgeRegistries$Keys#FLUID_TYPES` is modelled (family 1). Both runtimes pass `DeferredRegister#create` with 0 counted calls and reach the mod's real missing dependency (`NoClassDefFoundError: glitchcore/config/Config` on HotSpot; `glitchcore/util/Environment#getConfigPath` on interpreter). |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | DIVERGENT (`refused` / `refused`, 2 unpaired) | DIVERGENT (`refused` / `refused`, 0 unpaired) | `BlockState#CODEC` and `BlockPredicate#CODEC` are modelled (family 3), clearing both unpaired counts. After `d31d2c168`, `Codec#fieldOf(String)` on the carrier routes through the host model and counts instead of running DFU's `default` `fieldOf` (giving back `110546b08`'s advance to `Registry#byNameCodec`). |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | DIVERGENT (`refused` / `refused`) | HOTSPOT_WORSE (`hollow` / `refused`) | Fabric `SemanticVersion` parser (family 4) answers `ModMetadata#getVersion()` for `0.26.4+mc26.3`, letting the interpreter complete (`hollow`); HotSpot still stops earlier on `FileInputStream` in its Mixin config plugin (file I/O, owned by `hotspot-fileio`). |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | DIVERGENT (`refused` / `refused`) | DIVERGENT (`refused` / `refused`) | Fabric `SemanticVersion` parser (family 4) answers `ModMetadata#getVersion()` for `0.9.3+mc26.3`, advancing the interpreter past `getVersion()` to `DebugScreenEntries#ENTRIES_BY_ID`. |

Note on `fabric/servux-fabric-26.3-0.12.3.jar`: `Reference.<clinit>` now gets `"0.12.3"` for `"servux"` (family 4) and
immediately proceeds to `ModMetadata#getVersion()` for `"minecraft"`, which stays honestly counted because the parity
harness leaves `StdHost::game_version` unseeded (`None`).

### Round 3 exact-class-or-placeholder board (`hotspot-gamemodels-r2` vs `e6e55d26f`)

After rebasing `hotspot-gamemodels` onto `origin/hotspot` (`7fbb6b8ba`) at `e6e55d26f` (`parity-hotspot-gamemodels-r2.json`,
identical to `d31d2c168` across all 70 rows), Round 3 switched the touched game-model families (`OpaqueCodec` + static
codec fields, `StreamCodec`/`ByteBufCodecs`, `Registry` for NeoForge + `BuiltInRegistries`, `FabricVersion`,
`ModelledCodec`, `DfuCodec`, `DfuEither`) to an exact-class-or-placeholder allow-list on HotSpot, gated the
`bridge/mod.rs` null-carrier fallback on `ACC_FINAL`, and fixed carrier F4/F5 (`Carriers.java`). Both boards ran on
agentbox `standard-4` (shims `70d9b323f`, 70 jars × 3 runs, Temurin 25):

| Grade | Rebased R2 (`e6e55d26f`) | Round 3 (`hotspot-gamemodels-r2`) |
|---|---|---|
| MATCH | 25 | **22** |
| HOTSPOT_BETTER | 0 | 0 |
| HOTSPOT_UNVERIFIED | 10 | **9** |
| HOTSPOT_WORSE | 12 | **10** |
| NOT_REACHED | 4 | **7** |
| DIVERGENT | 18 | **21** |
| INTERPRETER_CENSUS_BUG | 1 | 1 |
| PROCESS_FAILURE | 0 | 0 |
| UNSTABLE | 0 | 0 |

Exact-class shims materialized cleanly without carriers (`ResourceKey`, `MappedRegistry`, `DefaultedMappedRegistry`,
`SemanticVersionImpl`, `ByteBufCodecs$*`, `StreamCodec$*`, `ItemStack$1..2`, `UUIDUtil$1`, `BlockPos$1`). Every one
of the 8 rows that changed vs `e6e55d26f` gave back HotSpot progress for one of two honest reasons: (a) a DFU `Codec` /
`MapCodec` / unmapped `StreamCodec` whose exact runtime class is missing from the frozen `70d9b323f` shims now stays a
`#705` counted placeholder on HotSpot instead of materializing a synthetic `UnknownClassCarrier`, or (b) a non-final
shim (`net.minecraft.client.Minecraft`) is refused now that the `bridge/mod.rs` null-carrier fallback requires
`ACC_FINAL`:

| Jar | R2 (`e6e55d26f`) | Round 3 | Why it changed |
|---|---|---|---|
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | MATCH | DIVERGENT | `ExtraCodecs#intRange(II)` (`DfuCodec`, DFU class absent from frozen shims) is now a `#705` placeholder on HotSpot, refusing on `Codec#optionalFieldOf`; the interpreter still answers `intRange` and stops at `optionalFieldOf`. |
| `fabric/entityculling-fabric-1.12.2-mc26.3.jar` | HOTSPOT_WORSE | NOT_REACHED | `GameSingleton("client/minecraft")` declared `net/minecraft/client/Minecraft` (non-final in 26.3) is now refused by the `ACC_FINAL`-gated fallback instead of allocating a bare non-final shim. |
| `fabric/runes-fabric-1.3.2+26.3.jar` | HOTSPOT_WORSE | NOT_REACHED | `ItemStackTemplate#CODEC` and `Recipe$CommonInfo#MAP_CODEC` (DFU codecs absent from frozen shims) now stay `#705` placeholders on HotSpot. |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | MATCH | DIVERGENT | `Identifier#CODEC` (exact class `com/mojang/serialization/Codec$1`, absent from frozen shims) is now a `#705` placeholder on HotSpot, refusing on `Codec#xmap`. |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | DIVERGENT | DIVERGENT | Same two `LoadComplete` stops, plus a `NetworkSetup` stop on `PayloadRegistrar#playToServer` from an unmapped `StreamCodec` placeholder. |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | DIVERGENT | DIVERGENT | `BlockState#CODEC` (exact class `com/mojang/serialization/Codec$2`, absent from frozen shims) is now a `#705` placeholder on HotSpot, refusing earlier on `Codec#fieldOf`. |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | HOTSPOT_UNVERIFIED | NOT_REACHED | `BlockPos#CODEC` (DFU codec absent from frozen shims) is now a `#705` placeholder on HotSpot, refusing on `Codec#listOf()`. |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | MATCH | DIVERGENT | `Identifier#CODEC` (exact class `com/mojang/serialization/Codec$1`, absent from frozen shims) is now a `#705` placeholder on HotSpot, refusing on `Codec#fieldOf`. |

Note also that in Round 3 `fabric/Jade-mc26.3-Fabric-26.3.5.jar` (still `HOTSPOT_WORSE` in R3) went from 0 HotSpot counts
in R2 to 3 counts in R3 because `BlockHitResult#STREAM_CODEC` and its downstream `StreamCodec#composite` /
`PayloadTypeRegistry#register` calls were no longer silently answered with unverified synthetic carriers.

### Round 4 hardening board (`hotspot-gamemodels-r2`, B1–B5 + NB1–NB4)

Round 4 (on the same `7fbb6b8ba` base, shims `70d9b323f`, 70 jars × 3 runs, Temurin 25, saved as
`parity-hotspot-gamemodels-r4.json`) keyed `ByteBufCodecs$N` and `ItemStack$1..2` anonymous class numbers on loader
(Fabric/vanilla 26.3 vs NeoForge 26.3.0.101), added `HostKind::StreamCodecOperation` and `ResourceKey` to
`requires_exact_shim`, replaced `exact_shim_has_unguarded_defaults` with an explicit allow-list
(`is_verified_exact_shim`), added `OPAQUE_CODEC_CLASS_SIDE` and expanded `STREAM_CODEC_CLASS_SIDE` to all static
stream-codec classes, switched `Carriers.java` to query `Facts` (`Carriers.isShimClass`) for every ancestor and
interface (0 leaked defaults and 0 leaked non-shim superclass methods across all 7,333 Fabric and 7,180 NeoForge
carrierable shims in `70d9b323f`), and replaced the bare `ACC_FINAL` fallback with `Carriers.isSafeFinalShim`:

| Grade | Rebased R2 (`e6e55d26f`) | Round 3 (`13b5a12a7`) | Round 4 (`hotspot-gamemodels-r2`) |
|---|---|---|---|
| MATCH | 25 | 22 | **22** |
| HOTSPOT_BETTER | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 10 | 9 | **9** |
| HOTSPOT_WORSE | 12 | 10 | **9** |
| NOT_REACHED | 4 | 7 | **8** |
| DIVERGENT | 18 | 21 | **21** |
| INTERPRETER_CENSUS_BUG | 1 | 1 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 |

Exactly one jar changed grade between Round 3 and Round 4, and three others gained one honest count — all four from
moving `HostKind::StreamCodecOperation` (`ByteBufCodecs.list()`) into `requires_exact_shim` (B2) so HotSpot hands out a
counted `#705` placeholder instead of a synthetic `UnknownClassCarrier`:

- **`fabric/Jade-mc26.3-Fabric-26.3.5.jar`**: `HOTSPOT_WORSE` → **`NOT_REACHED`** (2 HotSpot counts: `ByteBufCodecs#list()`
  and 4-arg `StreamCodec#composite`; stops honestly at `StreamCodec$CodecOperation#apply` on the `#705` placeholder
  rather than continuing to `LogUtils`).
- **`neoforge/Jade-mc26.3-NeoForge-26.3.5.jar`**: `DIVERGENT` → `DIVERGENT` (its `NetworkSetup` stop now refuses the
  `ByteBufCodecs#list()` `#705` placeholder at `StreamCodec$CodecOperation#apply`).
- **`fabric/shogi-fabric-26.3-26.3.0.3.jar`** and **`oracle/shogi-neoforge-26.3-26.3.0.3.jar`**: both stay `MATCH`
  (each adds 1 honest `ByteBufCodecs#list()` count alongside `StreamCodec#dispatch`).

### Round 5 unified allow-list gate board (`hotspot-gamemodels-r2`, rebased onto `d9efe1f1a`)

Round 5 rebased `hotspot-gamemodels-r2` onto `origin/hotspot` (`d9efe1f1a`), derived `neoforge_game_classes` from the
run kind (`main.rs`, `parity.rs`, `mod/src/{lib,client}.rs`, `loader/{fabric,neoforge}.rs`, `NativeJar::execute`),
folded every bare `alloc_object` path (including kinds outside `requires_exact_shim`) into ONE explicit allow-list
(`EXACT_SHIM_OBJECT_OVERRIDDEN` + `EXACT_SHIM_IDENTITY_OBJECT`, exact string literals rejecting `$+1`/`$01`), removed
the runtime `isSafeFinalShim` fallback so `ClassRule::Unknown` kinds never bypass `UnknownClassCarrier`, strengthened
`Carriers.isSafeFinalShim` (audit helper) to require `Facts`-declared `toString`/`equals`/`hashCode` bridge stubs,
removed the `isJdkLibraryAdapter` / `$$Impl` wildcards from `Carriers.java` (materializing `HostKind::DeferredWork` as
a real JDK `new CompletableFuture<>()` completed by `loader::neoforge::run_work`), added a monotonic `FACTS_EPOCH` and
transitive ancestor/interface shim bits to `Carriers.Spec` so `Carriers.CACHE` never goes stale across sessions, and
intercepted `Iterable#spliterator()` on bare shim iterables (`MappedRegistry` / `DefaultedMappedRegistry`) so
`spliterator()` counts directly and returns a `#705` placeholder. Saved as `parity-hotspot-gamemodels-r5.json`:

| Grade | Rebased R2 (`e6e55d26f`) | Round 3 (`13b5a12a7`) | Round 4 (`72c641000`) | Round 5 (`hotspot-gamemodels-r2`) |
|---|---|---|---|---|
| MATCH | 25 | 22 | 22 | **20** |
| HOTSPOT_BETTER | 0 | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 10 | 9 | 9 | **8** |
| HOTSPOT_WORSE | 12 | 10 | 9 | **10** |
| NOT_REACHED | 4 | 7 | 8 | **9** |
| DIVERGENT | 18 | 21 | 21 | **22** |
| INTERPRETER_CENSUS_BUG | 1 | 1 | 1 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 | 0 |

Every one of the 6 rows whose stops or grade changed vs Round 4 is an honest result of the unified allow-list gate or
the real `CompletableFuture` fix:

- **`neoforge/BadOptimizations-2.4.1-26.3-forge.jar`**: `MATCH` → `HOTSPOT_WORSE` — `FMLLoader.getCurrent()`
  (`HostKind::LoaderSingleton`, `ClassRule::Unknown`, `final` class inheriting `Object`'s `toString`/`equals`/`hashCode`)
  now refuses cleanly instead of silently bare-allocating via the removed `isSafeFinalShim` fallback.
- **`neoforge/sound-physics-remastered-neoforge-1.5.2+26.3.jar`**: `HOTSPOT_WORSE` → `HOTSPOT_WORSE` — same honest
  refusal on `FMLLoader.getCurrent()`.
- **`fabric/architectury-fabric-22.1.7.jar`**: `MATCH` → `NOT_REACHED` — `HostKind::FabricStaticIdentifier`
  (`ClassRule::Unknown`, declared `final Identifier`) no longer bypasses `UnknownClassCarrier` via the removed fallback.
- **`fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar`**: `HOTSPOT_UNVERIFIED` → `DIVERGENT` — `HostKind::RegistryHolder`
  (`Holder$Reference`, `E=0 H=0` on Fabric, declared sealed `Holder`) is not on the bare-alloc allow-list and refuses
  cleanly.
- **`fabric/runes-fabric-1.3.2+26.3.jar`**: `NOT_REACHED` → `NOT_REACHED` — `HostKind::GameValue` (`ClassRule::Unknown`,
  declared `final SoundEvent`) no longer bypasses `UnknownClassCarrier` via the removed fallback.
- **`neoforge/Jade-mc26.3-NeoForge-26.3.5.jar`**: `DIVERGENT` → `DIVERGENT` (improved) — the `Complete loading` refusal
  on `DeferredWork declared CompletableFuture: no shim class` is gone now that `DeferredWork` materializes as a real JDK
  `new CompletableFuture<>()`.

### Round 6 session pinning, `DeferredWorkQueue` fidelity, spliterator removal, and `hotspot-modmeta` rebase (`hotspot-gamemodels-r2`)

Round 6 rebased `hotspot-gamemodels-r2` onto `origin/hotspot` (`fca5aff28`, after `hotspot-modmeta` merged), added ONE
general session-pinning mechanism (`State::session_pins` + `PinPolicy` on every `ExactShimEntry`, folding in
`LOADER_EXACT_SHIMS` and replacing `hotspot-modmeta`'s `loader_pins`) so static final singletons (`ByteBufCodecs.*`,
`Registries.*`, `NeoForgeRegistries$Keys.*`), registered `AttachmentType`s, `FMLLoader`, and Fabric Loader singletons
(`ModContainerImpl`, `V1ModMetadata`, `BuiltinMetadataWrapper`, `ModOriginImpl`, `SemanticVersionImpl`) keep exact
identity under allocation pressure and inter-stage GC (while dynamic `ResourceKey.create` stays weak, matching real
`ResourceKey.VALUES`), fixed `DeferredWork` `CompletableFuture` to match NeoForge 26.3.0.101 `DeferredWorkQueue`
(monotonic per-host serials, `State::deferred_pins` until `run_work` without orphaning `Bridge.IDS`, completing
exceptionally without swallowing `decaf.rt.Refused`), deleted the `Rewrite.java` `spliterator()` intercept (restoring
`Policy` enforcement on `DirectoryStream#spliterator()`), removed `MappedRegistry`/`DefaultedMappedRegistry` from the
exact allow-list so all `spliterator`/`forEach` paths refuse cleanly as `#705` placeholders with zero exceptions in
`auditAllowlist`, added a defense-in-depth `is_verified_exact_shim` check before `alloc_object` (which surfaced and
audited the `final record` `CustomPacketPayload$TypeAndCodec`), deleted the dead `$$Impl` branch in `require_carrier`,
made `auditAllowlist` fail hard on load errors, and cleared `Bridge.IDS` on `install` as well as `scope`. Saved as
`parity-hotspot-gamemodels-r6.json`:

| Grade | Rebased R2 (`e6e55d26f`) | R3 (`13b5a12a7`) | R4 (`72c641000`) | R5 (`340832626`) | **R6 (`hotspot-gamemodels-r2`, on `fca5aff28`)** |
|---|---|---|---|---|---|
| MATCH | 25 | 22 | 22 | 20 | **21** |
| HOTSPOT_BETTER | 0 | 0 | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 10 | 9 | 9 | 8 | **8** |
| HOTSPOT_WORSE | 12 | 10 | 9 | 10 | **9** |
| NOT_REACHED | 4 | 7 | 8 | 9 | **9** |
| DIVERGENT | 18 | 21 | 21 | 22 | **22** |
| INTERPRETER_CENSUS_BUG | 1 | 1 | 1 | 1 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 | 0 | 0 |

Four rows changed vs Round 5 (zero regressions from removing `MappedRegistry`/`DefaultedMappedRegistry`, both
`FMLLoader` rows recovered, and `lithium` reflects `hotspot-modmeta` exact-mode counts on non-exact containers):

- **`neoforge/BadOptimizations-2.4.1-26.3-forge.jar`**: `HOTSPOT_WORSE` → **`MATCH`** (`ran-clean`, 0 counts) —
  recovered by adding `FMLLoader` as a pinned exact identity singleton (`FMLLoader.current`).
- **`neoforge/sound-physics-remastered-neoforge-1.5.2+26.3.jar`**: `HOTSPOT_WORSE` → `HOTSPOT_WORSE` (improved) —
  recovered past `FMLLoader.getCurrent()` and now stops on `Files#newOutputStream` (`hotspot-fileio` surface).
- **`fabric/runes-fabric-1.3.2+26.3.jar`**: `NOT_REACHED` → `NOT_REACHED` — identical grade, stops, and registrations;
  adds 1 honest `BuiltInRegistries#SOUND_EVENT` unpaired count now that `MappedRegistry`/`DefaultedMappedRegistry` are
  counted `#705` placeholders on HotSpot.
- **`fabric/lithium-fabric-0.26.4+mc26.3.jar`**: `HOTSPOT_WORSE` → `HOTSPOT_WORSE` — identical grade and stops; adds
  16 `ModMetadata#containsCustomValue(Ljava/lang/String;)Z` counts from rebasing onto `fca5aff28` (`hotspot-modmeta`
  exact mode counting `containsCustomValue` on non-exact/builtin containers during `getAllMods()` traversal).

### Round 7 exact static-field reachability, `PayloadTypeAndCodec`, `DeferredWorkQueue`, and session lifetime (`hotspot-gamemodels-r2`)

Round 7 closed four honesty/lifetime bugs with **0 semantic row diffs** across the 70-jar corpus (saved as
`parity-hotspot-gamemodels-r7.json`: **21 MATCH, 8 UNV, 9 WORSE, 9 NR, 22 DIV, 1 CENSUS, 0 PROCESS_FAILURE, 0 UNSTABLE**):

- **B1**: Replaced heuristic `is_strongly_reachable_handle` with exact loader-scoped static-field tables (all 156
  `Registries.*`, 43 `Enchantments.*`, 14 `CreativeModeTabs.*`, 51 `DamageTypes.*`, 3 `Level.*`, 12
  `NeoForgeRegistries$Keys.*` on NeoForge only, and exact static `OpaqueCodec` fields only — removing `REGISTRY_STATICS`,
  `opaque_codec`, and `particle_unit_codec` over-pins).
- **B2**: Modeled `CustomPacketPayload$TypeAndCodec` as a fresh per-call `HostKind::PayloadTypeAndCodec` (distinct
  serial per `PayloadTypeRegistry.register`) and banned all legacy `Value::Ref` markers from bare `env.alloc_object`
  (0 board cost).
- **B3 & NB2**: Switched `DeferredWork` to create and execute JDK's own `CompletableFuture.runAsync` / `supplyAsync`
  (`Lifecycle.createDeferredWork` / `runWork`), matching NeoForge 26.3.0.101 `DeferredWorkQueue` on early
  `complete`/`obtrudeValue`/`cancel` task skipping, `CompletionException` wrapping in `exceptionally`/`whenComplete`/`handle`,
  Decaf-side `Refused` unwrapping, synchronous `enqueueWork(null)` `NullPointerException`, and re-entrant FIFO draining.
- **B4 & NB1/NB3/NB4**: Kept static `Bridge.REAPER` alive across `Installation::drop` (`if (closed) return; continue;`),
  refused stale cross-session `decaf/impl/carrier/*` and exact-shim objects in `State::mint`, made `bridge::install`
  reset `Bridge.IDS` unconditionally with `BRIDGE_VM` initialized at the start of `register_on`, walked transitive
  non-shim interface defaults for all `EXACT_SHIM_OBJECT_OVERRIDDEN` entries in `auditAllowlist`, and retired handle
  slots at `Integer.MAX_VALUE` so packed handle IDs never go negative.

## Triage of the 7 December board

Change since `3abc65f73`: MATCH 23 → 27, DIVERGENT 24 → 18, HOTSPOT_WORSE 9 → 11. The prose below this section
describes the earlier board. The non-MATCH jars fall into these clusters:

- **HotSpot "discovers no entrypoint" where the interpreter runs one (9 jars): resolved.** The label was the
  harness's: a HotSpot launch refused before any phase has no stops, and `normalize` invented
  `no entrypoint` for it, discarding HotSpot's reason. Every one of the nine (and `iris`) is a Fabric dependency
  refusal, which real Fabric raises before any entrypoint is looked up: `midnightlib` (`fabric-resource-loader-v0`,
  server), `moreculling`, `combat-hitbox` (`cloth-config`), `InventoryProfilesNext` (`fabric-language-kotlin`,
  `libipn`), `sodium-extra` (`sodium`), `bannerpoint` (`fzzy_config`), `entity_model_features`
  (`entity_texture_features`), `fancymenu` (`konkrete`, `melody`), `lithium` (`mixinextras`). HotSpot now reports
  `stage: resolve` and the missing ids, and the harness keeps them as the stop. The interpreter's single-jar probe
  is the side that is wrong: it never reads `depends`. These rows stay DIVERGENT or HOTSPOT_WORSE, and `iris`
  moves from MATCH to DIVERGENT, because the two sides refused for different reasons that the old label hid. See
  [Why a launch refuses](fabric.md#why-a-launch-refuses-and-in-which-stage). Owner: H5a (done); the interpreter
  probe needs an issue on main.
  **Since gamemodels r21 `normalize` fails closed** (review F2). A refused HotSpot run with no stops must name its
  stage and reason, or the harness raises instead of grading it. `stage: discover` (or a refusal with no reason from
  the interpreter, whose single-jar probe has no stage) is still `no entrypoint`; any other stage keeps HotSpot's
  reason as the stop. NeoForge's stale-surface refusal (`stage: shims`) once had no stage and read as `no entrypoint`,
  so 30 jars HotSpot never opened graded against the interpreter's discovery refusals.
- **File I/O (8 jars), fixed on `hotspot-fileio`.** The interpreter answers JDK file I/O through its modelled file
  system. HotSpot used to refuse `FileOutputStream`, `FileInputStream` and `FileWriter` and count
  `Files.newOutputStream`. Those classes and both `Files` stream factories now go to the session's own model
  (`sandbox.md`, "File streams"). A rerun of the 8 jars under `decaf-hs-fileio` (3 runs each, 2026-12-07) has no
  file-stream refusal or count left:
  - `sound-physics-remastered` MATCH (was HOTSPOT_WORSE).
  - `clientsort` HOTSPOT_UNVERIFIED (was HOTSPOT_WORSE): HotSpot runs hollow on a counted `Files.move`.
  - NOT_REACHED, because HotSpot now runs past the interpreter's own earlier refusal (all were DIVERGENT):
    - `PatPat` and `e4mc` on both loaders run clean.
    - `xaerominimap` and `xaeroworldmap` stop in common setup on the missing
      `org/apache/maven/artifact/versioning/ArtifactVersion` (H5b).
  - `sodium` stays DIVERGENT. Its Mixin config plugin now gets past the `FileInputStream`, then stops on a counted
    `ModContainerImpl#getMetadata` (shims, not file I/O).

  Results: `hj-scratch/parity-fileio-8jars-2026-12-07.json`. Owner: H6.
- **HotSpot runs past an interpreter refusal (5 jars):** `CustomPlayerModels`, `konkrete`, `naturally_trimmed`,
  `Bookshelf`, `TerraBlender`. The interpreter refuses a JDK call on a tainted value, such as `Map#keySet`,
  `String#toUpperCase` or `Codec#xmap`. HotSpot runs the real JDK. That is right only if the value came from a
  real answer and not from a model that the interpreter counted. These are the candidates for silent wrong
  answers and need a per-jar check.
- **Both runtimes refuse, at different counted members (#705 coverage):** `balm`, `lithostitched`, `puzzleslib`,
  `visualworkbench`, `Jade` (NeoForge), `jei`, `GlitchCore`. Both answers are honest; the models differ.
- **Smaller items:**
  - `CrashAssistant` (MATCH → WORSE): HotSpot counts `System#setProperty` twice where the interpreter counts it
    once, and refuses its discarded `String` result at the return.
  - `runes` (→ WORSE): HotSpot counts `RecipeSerializer#streamCodec` and refuses `monitorenter` on
    `ContainerComponentManipulators#ALL_MANIPULATORS`. The interpreter runs clean with no counts.
  - `entityculling`/TRansition: a `null` receiver at an H6 SELECT site throws a `NullPointerException` from
    `Boundary$Site.runsDirect`. The JVM's own exception should be thrown at the call.

### Runs past an interpreter refusal: verified

Checked on 7 December against `25f4896fe` with the board's jars (same SHA-256), the board's shim release `70d9b323f`,
and agentbox standard-4. For each jar the interpreter's counted call was traced to its jar frame and its reason, and the
same call was checked on HotSpot. That meant a run of `decaf-hotspot run --facts-json` and, where a value was in
question, a probe mod run on both runtimes and on the real 26.3 game jar under `unshare -rn` as the oracle. The trace
used a temporary `eprintln!` patch, never committed. It logged the jar frame stack at `record_counted_host_call`,
`mark_host_collection_uncertain` and `deliver_throw`.

| Jar | Interpreter's root counted call | HotSpot at that call | Verdict |
|---|---|---|---|
| `fabric/CustomPlayerModels` | `Map#keySet` on `NetHandler.packetS2C`, counted because the order of a `HashMap` keyed by `CustomPacketPayload$Type` is unknown to it (`hash_collections.rs`, `order_unknown`) | Real `HashMap` whose keys hash through the host model's `Type#hashCode`, which answers the wrong value | **HOTSPOT_WRONG** |
| `fabric/konkrete` | `String#toUpperCase()` on `"fabric"` in `Konkrete.init` +42: the default locale could be Turkish (`i` → `İ`) | Real JDK under the JVM's default locale (`Locale` passes, sandbox.md "Locale and timezone") | HOTSPOT_CORRECT |
| `fabric/naturally_trimmed` | `Map#entrySet` on `Config.typeAdapters` (`Config$1`, a `HashMap<Type, Object>` keyed by two `Class` objects) in `ManagedConfig.<init>`: identity-hash order | Real `HashMap` over real `Class` keys | HOTSPOT_CORRECT |
| `neoforge/Bookshelf` | `Codec#xmap` on `Identifier.CODEC` in `LoadConditions.<clinit>`: the DFU model has no `xmap` | DFU's real default `xmap` on the bridge's `Identifier.CODEC` adapter, whose decode is counted | HOTSPOT_CORRECT |
| `oracle/TerraBlender` | `TomlFormat#instance()` in `Config.parse`: night-config has no model | Real night-config (H6 TAINT library, analysed member by member); its file write `ConfigWriter#write` is counted | HOTSPOT_CORRECT |

**CustomPlayerModels: silent wrong answer.** `NetHandler`'s constructor fills `packetS2C` with
`new CustomPacketPayload.Type(Identifier.tryBuild("cpm_net", name))` keys. On 26.3, `Type` is `record Type(Identifier id)`,
so its `hashCode` is `Identifier.hashCode()` (`31 * namespace.hashCode() + path.hashCode()`) and its `toString` is
`Type[id=<id>]` (`javap` on the 26.3 jar; `ObjectMethods`). On HotSpot the shim's `Type#hashCode`/`toString` go to
`StdHost` (ShimGen's record members, `callNamed`). Its `CustomPacketPayload$Type` arm (`lib.rs`, the `hashCode` and
`toString` cases after `"<init>"`) answers `stable_hash(id)`, which is `"ns:path".hashCode()`, and the bare id. Nothing is
counted. The probe, run on the real game jar and on `decaf-hotspot` with the board's shims:

| Probe step | Real 26.3 game | HotSpot |
|---|---|---|
| `new Type(Identifier.tryBuild("cpm_net", "hello")).hashCode()` | `371580436` | `-1183293226` |
| the same `.toString()` | `Type[id=cpm_net:hello]` | `cpm_net:hello` |
| `HashMap` of CPM's eight S2C names, in CPM's insertion order, `values()` | `set_skin,hello,plugin,set_scl,get_skin,rec_sfy,srv_anim,rec_evt` | `set_scl,rec_evt,rec_sfy,set_skin,srv_anim,get_skin,hello,plugin` |

So `registerOut` walks the keys in a different order on HotSpot. CPM's `onInitialize` then registers its clientbound
payloads with `PayloadTypeRegistry.clientboundPlay().register` in that wrong order and fills `clientPackets` in it too,
while the board reports `ran-clean` with no count. The interpreter answers `Type#hashCode` and `toString` from the same
arm, so a mod that calls them directly gets the wrong value there too; only its `HashMap` order is counted. The
`equals` arm also answers `true` for two types whose ids it never recorded (`None == None`), and `id`, `toString` and
`hashCode` fall back to `minecraft:unknown` for them. Both are guesses.

Not fixed on this branch: the arm is `StdHost` in `crates/horizon-native-java`, frozen except for honesty fixes, and it is
outside the bridge, H2b and H6. The fix belongs on `main` as an honesty fix, and no open issue covers it. The proposed
fix: answer `hashCode` with `hash_map_order::identifier_hash(id)`, answer `toString` with `format!("Type[id={id}]")`,
and count every arm whose marker has no recorded id instead of answering `minecraft:unknown`. Regression values from the
oracle: `cpm_net:hello` → `371580436`, `cpm:data` → `6136330`, `cpm:set_skin` → `1418592666`, `minecraft:brand` →
`166430586`. The existing expectation in `standard_host_retains_custom_packet_payload_type_identity` (`toString` →
`"demo:ping"`) pins the wrong text and must change to `Type[id=demo:ping]`, with the per-file review that edits to
expectations need. Until then the jar's HotSpot grade is not evidence of anything.

**konkrete.** `MOD_LOADER` is `"fabric"`, the real `FabricPlatformHelper.getPlatformName()` that `ServiceLoader` found.
`toUpperCase()` uses the default locale. The real game's answer is the player's locale's, and HotSpot's JVM has the
player's locale in production (the harness pins `en-US` on both runtimes only to compare them). The result is only
logged. The interpreter's count is the deliberate, documented difference, not a bug.

**naturally_trimmed.** The keys are the classes `FilterRule` and `DisjointedFilterRule`. `Class.hashCode` is an
identity hash, so the real game's iteration order is itself one of two run-dependent orders, and HotSpot gives one real
JVM's draw. The loop calls `GsonBuilder.registerTypeAdapter` for two distinct final record types, so every adapter Gson
later selects is the same in either order. The interpreter's count (marked `java-random-hash-collection-order`) is its
honest limit. No issue on `main` tracks iteration order over identity-hashed keys.

**Bookshelf.** `Identifier.CODEC` crosses as the bridge's host-backed adapter, which is not counted on read. `xmap` is
DFU's real default method and only wraps the receiver: the probe sees the real `Codec$2`. Any decode or encode through
the chain reaches the adapter, and there `Decoder#decode` is counted and its `DataResult` placeholder refuses at return.
The probe's parse did exactly that, so nothing is answered from a guess. During startup Bookshelf only builds codecs.
Its HotSpot `ran-hollow` comes from the counted game codec fields (`UUIDUtil#CODEC` and seven more) that it stores. One
residual, not reached by Bookshelf: `Identifier.CODEC.getClass().getName()` is `decaf.impl.com.mojang.serialization.Codec$$Impl` on
HotSpot and `com.mojang.serialization.Codec$1` in the game, answered without a count. That gap belongs to every
host-backed adapter of a library interface (H2/H3). The interpreter's `xmap` count is its DFU model's limit; no issue
on `main` tracks it.

**TerraBlender.** `TerraBlenderNeoForge.<clinit>` builds `TerraBlenderConfig`. That reads the TOML through the virtual
filesystem the interpreter shares (`readToml` answers `""` when the read throws), parses it with the real `TomlFormat`,
and writes it back. night-config's parse and format run as the real library; the write reaches the filesystem and is counted
(`ConfigWriter#write`), which is why HotSpot is `ran-hollow`. Missing night-config models are the interpreter's own
limit. No issue on `main` tracks them.

Grades to carry forward: `konkrete` is HOTSPOT_BETTER by policy. `naturally_trimmed`, `Bookshelf` and `TerraBlender`
reach further on HotSpot with exact answers at the interpreter's stop. `CustomPlayerModels` stays unverified until the
`Type` model is fixed.

## Top five observed root causes

Each non-MATCH jar counts once per cause family. The families classify the evidence the run records; the JSON's
`root_causes()` keeps the per-diagnostic ranking alongside it, with every member and every evidence jar. Owner
identifies the workstream responsible for triage. One jar can exhibit several causes.

| Cause | Jars | Owner | Example artifacts |
|---|---|---|---|
| A counted placeholder's value is used (#705): the interpreter refuses it where HotSpot answers it, hands out `null`, refuses another member, or stops later | 26 | H2 | `fabric/jei-26.3-fabric-31.14.0.72.jar`, `fabric/swinginglanterns-fabric-26.3-2.1.1.jar`, `oracle/balm-neoforge-26.3-26.3.0.3.jar`, `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` |
| `IEventBus#addListener`/`#register` subscription for an event no model fires (`no game event fires`) | 7 | H5b | `neoforge/lithium-neoforge-0.26.3+mc26.3.jar`, `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar`, `oracle/curios-neoforge-17.0.0+26.3.jar` |
| Bridge conversion refused: the declared type has no shim class (`no shim class`) | 6 | H2 | `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar`, `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar`, `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` |
| Class absent from the selected mod set (`NoClassDefFoundError`) | 6 | H5b | `neoforge/moreculling-neoforge-26.3-1.9.1.jar`, `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar`, `oracle/waystones-neoforge-26.3-26.3.0.2.jar` |
| Bridge refusal at a member outside #705's rule (`decaf.rt.Refused`) | 4 | H5b | `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar`, `oracle/curios-neoforge-17.0.0+26.3.jar` |

Behind them: five JVM-level host failures (`AssertionError`/`ExceptionInInitializerError`/`UnsupportedOperationException`
thrown where the interpreter models the call, H5a/H5b), three null failure sites (H5a/H5b), two sandbox refusals on
file I/O (`xaerominimap`, `xaeroworldmap`, H6) and the CollectiveForge census issue (Interpreter census).

### DIVERGENT jars and first differing facts

| Jar | First fact | Interpreter | HotSpot |
|---|---|---|---|
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | `stops[0]` | unknown value from counted host call java/util/Map#keySet()Ljava/util/Set; was used | net/minecraft/world/entity/ai/attributes/Attributes#SCALELnet/minecraft/core/Holder;: Host(HostRef{RegistryHolder}) declared net/minecraft/core/Holder: no shim class |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | `stops[0]` | unknown value from counted host call java/util/regex/Pattern#compile(Ljava/lang/String;I)Ljava/util/regex/Pattern; was used | java/io/FileWriter#<init>(Ljava/io/File;Ljava/nio/charset/Charset;)V |
| `fabric/bannerpoint-fabric-1.2.0+26.3.jar` | `stops[0]` | unknown value from counted host call me/fzzyhmstrs/fzzy_config/api/ConfigApiJava#registerAndLoadConfig(Ljava/util/function/Supplier;)Lme/fzzyhmstrs/fzzy_config/config/Config; was used | no entrypoint |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | `stops[0]` | unknown value from counted host call java/lang/reflect/Method#getDeclaringClass()Ljava/lang/Class; was used | java.lang.NullPointerException: null (at folk.sisby.kaleido.lib.nightconfig.core.io.ConfigWriter.write(ConfigWriter.java:46)) |
| `fabric/entity_model_features-3.3.15-26.3-fabric.jar` | `stops[0]` | unknown value from counted host call traben/entity_texture_features/features/property_reading/properties/RandomProperties$RandomPropertyFactory#of(Ljava/lang/String;Ljava/lang/String;Ljava/util/funct… | no entrypoint |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | `stops[0]` | unknown value from counted host call java/lang/String#toUpperCase()Ljava/lang/String; was used | no entrypoint |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | `events.events.player_join` | 0 | 1 |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | `stops[0]` | unknown value from counted host call net/fabricmc/loader/api/metadata/ModMetadata#getVersion()Lnet/fabricmc/loader/api/Version; was used | no entrypoint |
| `fabric/sodium-extra-fabric-0.9.6+mc26.3.jar` | `stops[0]` | unknown value from counted host call java/util/Map#copyOf(Ljava/util/Map;)Ljava/util/Map; was used | no entrypoint |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | `stops[0]` | unknown value from counted host call net/fabricmc/loader/api/metadata/ModMetadata#getVersion()Lnet/fabricmc/loader/api/Version; was used | entrypoint class outside the selected mod set: net.fabricmc.fabric.impl.client.rendering.hud.HudStatusBarHeightRegistryImpl |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | `stops[0]` | unknown value from counted host call net/minecraft/world/level/block/Blocks#COPPER_LANTERNLnet/minecraft/world/level/block/WeatheringCopperCollection; was used | java.lang.NullPointerException: Cannot invoke "net.minecraft.world.level.block.WeatheringCopperCollection.forEach(java.util.function.Consumer)" because the return value of "net.minecraft.world.level.… |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | `stops[0]` | unknown value from counted host call com/mojang/serialization/Codec#xmap(Ljava/util/function/Function;Ljava/util/function/Function;)Lcom/mojang/serialization/Codec; was used | decaf.rt.Refused: net/neoforged/fml/ModList#getModContainerById(Ljava/lang/String;)Ljava/util/Optional;: Host(HostRef{Optional}) declared java/util/Optional: no shim class |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | `stops[0]` | unknown value from counted host call net/neoforged/fml/ModList#getSortedMods()Ljava/util/List; was used | jade: net/neoforged/fml/event/lifecycle/FMLLoadCompleteEvent listener snownee/jade/util/CommonProxy#lambda$new$0: decaf.rt.Refused: net/neoforged/fml/event/lifecycle/FMLLoadCompleteEvent#enqueueWork(… |
| `neoforge/e4mc-neoforge-6.2.3.jar` | `stops[0]` | unknown value from counted host call java/lang/reflect/Method#getDeclaringClass()Ljava/lang/Class; was used | java.lang.ExceptionInInitializerError |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | `stops[0]` | unknown value from counted host call com/mojang/serialization/codecs/RecordCodecBuilder$Instance#group(Lcom/mojang/datafixers/kinds/App;Lcom/mojang/datafixers/kinds/App;Lcom/mojang/datafixers/kinds/A… | decaf.rt.Refused: net/minecraft/core/Registry#byNameCodec()Lcom/mojang/serialization/Codec;: host: unknown value from counted host call net/neoforged/neoforge/registries/DeferredRegister#makeRegistry… |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | `stops[0]` | unknown value from counted host call java/util/stream/Stream#iterator()Ljava/util/Iterator; was used | decaf.rt.Refused: java/io/FileOutputStream#<init>(Ljava/io/File;)V |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | `stops[0]` | unknown value from counted host call java/util/stream/Stream#iterator()Ljava/util/Iterator; was used | decaf.rt.Refused: java/io/FileOutputStream#<init>(Ljava/io/File;)V |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | `stops[0]` | unknown value from counted host call net/neoforged/neoforge/registries/DeferredRegister#create(Lnet/minecraft/resources/ResourceKey;Ljava/lang/String;)Lnet/neoforged/neoforge/registries/DeferredRegis… | java.lang.NoClassDefFoundError: glitchcore/config/Config |
| `oracle/GlitchCore-neoforge-26.3-26.3.0.0.5.jar` | `stops[0]` | uncaught exception java/lang/UnsupportedOperationException (at glitchcore/network/PacketHandler#register +7) | java.lang.UnsupportedOperationException |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | `stops[0]` | unknown value from counted host call com/electronwill/nightconfig/toml/TomlFormat#instance()Lcom/electronwill/nightconfig/toml/TomlFormat; was used | java.lang.ExceptionInInitializerError |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | `stops[0]` | unknown value from counted host call com/mojang/serialization/Codec#fieldOf(Ljava/lang/String;)Lcom/mojang/serialization/MapCodec; was used | java.lang.NullPointerException: Cannot invoke net.minecraft.core.Registry.key()ResourceKey/invokeInterface with null receiver |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | `registrations[3]` | null | {"registry": "deferred-register/registry/curios", "id": "inventory", "type": null, "typed": false} |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | `stops[0]` | unknown value from counted host call java/util/Map#computeIfAbsent(Ljava/lang/Object;Ljava/util/function/Function;)Ljava/lang/Object; was used | decaf.rt.Refused: net/minecraft/util/Util#make(Ljava/util/function/Supplier;)Ljava/lang/Object;: Host(HostRef{UnknownValue}) declared java/lang/Object: no shim class |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | `stops[0]` | unknown value from counted host call fuzs/puzzleslib/neoforge/api/data/v3/core/DataProviderBuilder#of(Ljava/lang/String;)Lfuzs/puzzleslib/neoforge/api/data/v3/core/DataProviderBuilder; was used | java.lang.NoClassDefFoundError: fuzs/puzzleslib/common/api/core/v1/ModConstructor |

### Collective census bugs

The examples below use `$corpus` for the directory containing the extracted `fabric/` and `neoforge/` corpus trees.

On NeoForge, both runners attempted `com.natamus.collective.CollectiveForge`. Its class annotation is
`net.minecraftforge.fml.common.Mod`. The shared interpreter scanner's `is_mod_annotation` accepts this older Forge
descriptor alongside NeoForge's descriptor. In FML 12.0.12, `FMLJavaModLanguageProvider` imports
`net.neoforged.fml.common.Mod` and calls `getAnnotatedBy(Mod.class, ElementType.TYPE)`. This grade requires the audited
jar digest and the wrong entrypoint in both traces. [NeoForge FML 12.0.12 source archive](https://maven.neoforged.net/releases/net/neoforged/fancymodloader/loader/12.0.12/loader-12.0.12-sources.jar)

```sh
target/fast/horizon-native-java --parity-facts "$corpus/neoforge/collective-26.3.0-8.82.jar" neoforge |
  jq -r '.phases[] | select(.stage=="entrypoints") | .failures[]'
javap -v -classpath "$corpus/neoforge/collective-26.3.0-8.82.jar" com.natamus.collective.CollectiveForge |
  grep -A4 '^RuntimeVisibleAnnotations:'
```

The interpreter runs both `CollectiveForge` and `CollectiveNeoForge`, and both refuse: `CollectiveForge` on
`FMLPaths#GAMEDIRLnet/minecraftforge/fml/loading/FMLPaths;`, `CollectiveNeoForge` on `HashMap#getOrDefault`. A
Forge-only `@Mod` class is not a NeoForge entrypoint, so running it at all is the census bug. HotSpot attempts the same
two classes: `CollectiveForge` fails at entry with `NoClassDefFoundError: net/minecraftforge/fml/ModLoadingContext`,
`CollectiveNeoForge` runs, and HotSpot is `partial` while the interpreter is `refused`. The concrete difference is the
subscription set: the interpreter registers none, HotSpot registers two `block_break_before` listeners and two of each
other modelled event. Paired counts show the excess on each side after subtracting common occurrences.

| Collective run | Side | Histogram | Key | Count |
|---|---|---|---|---|
| neoforge | decaf | counted_calls | `java/util/HashMap#getOrDefault(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;` | 1 |
| neoforge | decaf | counted_calls | `net/minecraftforge/common/ToolAction#get(Ljava/lang/String;)Lnet/minecraftforge/common/ToolAction;` | 1 |
| neoforge | decaf | unpaired_counts | `net/minecraft/locale/Language#loadDefault` | 1 |
| neoforge | decaf | unpaired_counts | `net/minecraftforge/fml/loading/FMLPaths#GAMEDIRLnet/minecraftforge/fml/loading/FMLPaths;` | 1 |
| neoforge | hotspot | counted_calls | `java/net/URL#openConnection()Ljava/net/URLConnection;` | 1 |
| neoforge | hotspot | unpaired_counts | `net/minecraft/world/level/material/MapColor#ICELnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | hotspot | unpaired_counts | `net/minecraft/world/level/material/MapColor#WATERLnet/minecraft/world/level/material/MapColor;` | 1 |
| neoforge | hotspot | unpaired_counts | `net/minecraftforge/fml/ModLoadingContext#<load>()V` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/AddPackFindersEvent)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/BuildCreativeModeTabContentsEvent)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#addListener(Ljava/util/function/Consumer;)V (no game event fires net/neoforged/neoforge/event/entity/player/PlayerEvent$StartTracking)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#register(Ljava/lang/Object;)V (no game event fires net/neoforged/neoforge/event/entity/living/FinalizeSpawnEvent)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/bus/api/IEventBus#register(Ljava/lang/Object;)V (no game event fires net/neoforged/neoforge/event/entity/living/MobSpawnEvent$PositionCheck)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/fml/javafmlmod/AutomaticEventSubscriber#inject(Lnet/neoforged/fml/ModContainer;Lnet/neoforged/neoforgespi/language/ModFileScanData;Ljava/lang/Module;)V (no game event fires net/neoforged/neoforge/event/entity/living/FinalizeSpawnEvent)` | 1 |
| neoforge | hotspot | unpaired_counts | `net/neoforged/fml/javafmlmod/AutomaticEventSubscriber#inject(Lnet/neoforged/fml/ModContainer;Lnet/neoforged/neoforgespi/language/ModFileScanData;Ljava/lang/Module;)V (no game event fires net/neoforged/neoforge/event/entity/living/MobSpawnEvent$PositionCheck)` | 1 |

On Fabric, the previous board graded the jar INTERPRETER_CENSUS_BUG: both sides produced the same entrypoint
subscriptions, and the interpreter then scanned FML subscribers and added `block_break_before` through
`RegisterCollectiveNeoForgeEvents.onBlockBreak`. This run's first difference is the same area
(`events.block_break_after`: interpreter 0, HotSpot 1), but the interpreter now refuses `MapColor#WATERL…` inside its
entrypoint before its subscription scan completes, so the jar grades NOT_REACHED [earlier interpreter
stop](#top-five-observed-root-causes) instead. Fixing that refusal exposes the census issue again. [Fabric metadata
registration](https://github.com/FabricMC/fabric-loader/blob/0.19.3/src/main/java/net/fabricmc/loader/impl/FabricLoaderImpl.java#L467-L482) ·
[Server startup](https://github.com/FabricMC/fabric-loader/blob/0.19.3/minecraft/src/main/java/net/fabricmc/loader/impl/game/minecraft/Hooks.java#L51-L60)

## Timing and allocation

Cold wall time runs from launch through exit and includes H1 shutdown. Each warm worker preconditions each selected shim
family and makes three corpus passes with fresh mod state. The interpreter measures native archive parse, discovery,
host seed and class-table lookup. HotSpot measures marginal load including those native steps, nested-jar extraction, a
fresh mod class loader and real entrypoint class resolution. Each HotSpot shim parent and its index stay live after
preconditioning. Both timers stop before mod initialization. Each value is the median of the 70 per-jar medians of three.

| Measurement | Median |
|---|---|
| Cold wall, interpreter | 69.57 ms |
| Cold wall, HotSpot | 1,272.13 ms |
| Interpreter warm parse and seed | 40.76 ms |
| HotSpot warm marginal load | 112.56 ms |
| Interpreter native allocated delta | 1,523,016 bytes |
| HotSpot Java heap delta after GC | 34,364 bytes |
| HotSpot used metaspace delta | 3,584 bytes |

These were taken while the rest of the 2026-12-04 batch was running sandboxes, so treat them as upper bounds and not as a
before/after against the `59adfeb24` numbers: every row is 2–3× that table, including the interpreter's own warm parse.
The NeoForge side additionally resolves real lifecycle classes that the old board never started.

Memory deltas subtract the pre-load baseline with the new jar, host and Java loader still live at the second checkpoint.
Both Java heap readings follow `System.gc()`. Of the 210 HotSpot samples, 85 had a negative heap delta. Collection can
reclaim other process allocations between checkpoints, so the signed value measures the net heap change with the mod
live. Metaspace readings use the Metaspace pool’s used bytes. The interpreter reads glibc’s in-use arena and mmap bytes
before parsing and after its host GC. This is a signed process allocator delta, available where glibc provides
`mallinfo2`. [glibc allocation statistics](https://sourceware.org/glibc/manual/latest/html_node/Statistics-of-Malloc.html)

<details>
<summary>All 70 grades and stop evidence</summary>

| Jar | Grade | Verdict, interpreter / HotSpot | Coverage evidence |
|---|---|---|---|
| `fabric/AdvancementScreenshot+26.2-1.2.0.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/BedrockSkins-26.3-2.2.0.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |  |
| `fabric/CrashAssistant-fabric-26.2-26.3-1.11.14.jar` | HOTSPOT_WORSE | hollow / refused |  |
| `fabric/CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | HOTSPOT_UNVERIFIED | refused / ran-clean |  |
| `fabric/ImmediatelyFast-Fabric-1.17.1+26.3.jar` | MATCH | refused / refused |  |
| `fabric/InventoryProfilesNext-fabric-26.3-2.3.8.jar` | HOTSPOT_WORSE | hollow / refused |  |
| `fabric/Jade-mc26.3-Fabric-26.3.5.jar` | MATCH | refused / refused |  |
| `fabric/NoChatRestrictions-Fabric-MC26.3-v1.4.0.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/PatPat-1.3.2+26.3+fabric.jar` | DIVERGENT | refused / refused |  |
| `fabric/StringDupersReturn-1.0.0-Fabric-26.3.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/appleskin-fabric-mc26.3-3.0.10.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/architectury-fabric-22.1.7.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/armor-stand-poses-fabric-26.3-1.4.0.jar` | MATCH | refused / refused |  |
| `fabric/baguettelib-26.3-Fabric-2.0.8.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |  |
| `fabric/bannerpoint-fabric-1.2.0+26.3.jar` | DIVERGENT | refused / refused |  |
| `fabric/clientsort-fabric-3.104.1+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused |  |
| `fabric/cloth-config-fabric-26.3.161.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/collective-26.3.0-8.88.jar` | MATCH | refused / refused | decaf entrypoints earlier stop |
| `fabric/combat-hitbox-1.0.11.jar` | HOTSPOT_WORSE | hollow / refused |  |
| `fabric/e4mc-fabric-6.2.3-modern.jar` | DIVERGENT | refused / refused |  |
| `fabric/entity_model_features-3.3.15-26.3-fabric.jar` | DIVERGENT | refused / refused |  |
| `fabric/entityculling-fabric-1.12.2-mc26.3.jar` | HOTSPOT_WORSE | hollow / partial |  |
| `fabric/fancymenu_fabric_3.11.0_MC_26.3.jar` | DIVERGENT | refused / refused |  |
| `fabric/iris-fabric-1.11.7+mc26.3.jar` | MATCH | refused / refused |  |
| `fabric/jei-26.3-fabric-31.14.0.72.jar` | DIVERGENT | refused / partial |  |
| `fabric/konkrete_fabric_1.11.1_MC_26.3.jar` | HOTSPOT_UNVERIFIED | refused / ran-clean |  |
| `fabric/lithium-fabric-0.26.4+mc26.3.jar` | DIVERGENT | refused / refused |  |
| `fabric/locator-heads-2.5.0.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/mcwifipnp-2.1.4-26.3-fabric.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/midnightlib-fabric-1.10.0+26.3.jar` | HOTSPOT_WORSE | ran-clean / refused |  |
| `fabric/modernregsyncfix-2.0.0.jar` | MATCH | ran-clean / ran-clean |  |
| `fabric/moreculling-fabric-26.3-1.9.2.jar` | HOTSPOT_WORSE | hollow / refused |  |
| `fabric/naturally_trimmed-3.6.1+26.3-fabric.jar` | NOT_REACHED | refused / ran-clean | decaf entrypoints earlier stop |
| `fabric/runes-fabric-1.3.2+26.3.jar` | HOTSPOT_WORSE | ran-clean / partial |  |
| `fabric/servux-fabric-26.3-0.12.3.jar` | MATCH | refused / refused |  |
| `fabric/shogi-fabric-26.3-26.3.0.3.jar` | MATCH | refused / refused |  |
| `fabric/sodium-extra-fabric-0.9.6+mc26.3.jar` | DIVERGENT | refused / refused |  |
| `fabric/sodium-fabric-0.9.3+mc26.3.jar` | DIVERGENT | refused / refused |  |
| `fabric/swinginglanterns-fabric-26.3-2.1.1.jar` | MATCH | refused / refused |  |
| `fabric/takeitout-1.2.1-26.3.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/BadOptimizations-2.4.1-26.3-forge.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/BetterF3-20.0.0-NeoForge-26.3.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | NOT_REACHED | refused / hollow |  |
| `neoforge/ImmediatelyFast-NeoForge-1.17.1+26.3.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/InventoryProfilesNext-neoforge-26.3-2.3.8.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |  |
| `neoforge/Jade-mc26.3-NeoForge-26.3.5.jar` | DIVERGENT | partial / partial |  |
| `neoforge/NoChatReports-NEOFORGE-26.3-v2.21.0.jar` | HOTSPOT_WORSE | hollow / refused |  |
| `neoforge/chat_heads-1.3.2-neoforge-26.3.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/collective-26.3.0-8.82.jar` | INTERPRETER_CENSUS_BUG | refused / refused | census bug [evidence](#collective-census-bugs) |
| `neoforge/e4mc-neoforge-6.2.3.jar` | DIVERGENT | refused / refused |  |
| `neoforge/entity_model_features-3.3.12-26.3-neoforge.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/fancymenu_neoforge_3.9.14_MC_26.3.jar` | HOTSPOT_UNVERIFIED | hollow / ran-clean |  |
| `neoforge/lithium-neoforge-0.26.3+mc26.3.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |  |
| `neoforge/lithostitched-2.0.6-neoforge-26.3.jar` | DIVERGENT | refused / refused |  |
| `neoforge/moreculling-neoforge-26.3-1.9.1.jar` | NOT_REACHED | partial / refused | hotspot entrypoints earlier stop |
| `neoforge/skinlayers3d-neoforge-1.11.4-mc26.3.jar` | MATCH | ran-clean / ran-clean |  |
| `neoforge/sodium-extra-neoforge-0.9.5+mc26.3.jar` | HOTSPOT_UNVERIFIED | hollow / hollow |  |
| `neoforge/sound-physics-remastered-neoforge-1.5.2+26.3.jar` | HOTSPOT_WORSE | ran-clean / partial |  |
| `neoforge/xaerominimap-neoforge-26.3-26.6.2.jar` | DIVERGENT | refused / refused |  |
| `neoforge/xaeroworldmap-neoforge-26.3-1.47.2.jar` | DIVERGENT | refused / refused |  |
| `oracle/BiomesOPlenty-neoforge-26.3-26.3.0.0.7.jar` | MATCH | refused / refused |  |
| `oracle/GlitchCore-neoforge-26.3-26.3.0.0.5.jar` | DIVERGENT | refused / refused |  |
| `oracle/NaturesCompass-26.3-3.3.1-neoforge.jar` | HOTSPOT_UNVERIFIED | hollow / hollow | decaf entrypoints earlier stop |
| `oracle/TerraBlender-neoforge-26.3-26.3.0.0.9.jar` | NOT_REACHED | refused / hollow |  |
| `oracle/balm-neoforge-26.3-26.3.0.3.jar` | DIVERGENT | refused / refused |  |
| `oracle/curios-neoforge-17.0.0+26.3.jar` | MATCH | refused / refused |  |
| `oracle/puzzleslib-v26.3.17-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused |  |
| `oracle/shogi-neoforge-26.3-26.3.0.3.jar` | MATCH | refused / refused |  |
| `oracle/visualworkbench-v26.3.0-mc26.3.x+neoforge.jar` | DIVERGENT | refused / refused |  |
| `oracle/waystones-neoforge-26.3-26.3.0.2.jar` | HOTSPOT_WORSE | hollow / refused |  |

</details>

## Reproducing and interpreting a run

```sh
python3 tools/hotspot_parity.py --agentbox
```

The command builds the fast-profile interpreter and release driver, downloads and verifies H3’s pinned
`70d9b323f/{fabric,neoforge,servux}.tgz` archives, and reads the 40 Fabric, 20 NeoForge and 10 oracle jars from agentbox
storage. The pack-selected networking modules apply to the audited Servux digest only. The pulled `scratch/results/parity.json`
records jar and shim hashes, both normalized runs, residual count differences, per-jar outcomes and warm samples. Release
the sandbox afterward with `agentbox destroy decaf-hs-parity`. [H3 artifact verification](shims.md#follow-up-verification-on-h1)

Fabric tries main, server, then client. Client-only metadata selects client-role main, then client. NeoForge tries
dedicated server then client. Only an absent entrypoint advances discovery. Cold samples use separate working
directories, isolated networking and per-process deadlines.

Cold samples and warm workers run with `LANG=C.UTF-8` and `TZ=UTC`. For HotSpot, the harness appends
`-Duser.language=en -Duser.country=US -Duser.timezone=UTC` to `DECAF_JVM_OPTS` so host defaults cannot change the
result. H6 will pass the player’s locale and timezone in production.

```sh
decaf-hotspot run --facts-json --report-file facts.json --facts "$facts" --cp "$classpath" --kind "$kind" "$jar"
horizon-native-java --parity-facts "$jar" "$kind"
python3 tools/hotspot_parity.py --self-test
```

The v2 facts contract carries verdict and reason, ordered registration triples, supported and unsupported subscription
multiplicities, counts, phase checkpoints and stops. Both loaders publish it: Fabric and NeoForge name the phases they
ran in the interpreter's terms (`bootstrap_mixins`, `entrypoints`, `inject_event_subscribers`, `lifecycle.<Stage>`,
`content_defaults`) and report a phase as missing when they did not run it. A NeoForge load never runs
`bootstrap_mixins` or `content_defaults`; a load with no entrypoint names every phase missing. Each checkpoint records
the failures since the previous one and the host's registrations and subscriptions at its end. H3 constructor refusals
enter the paired `owner#<init>(args)V` histogram. The separate H3 Java/JNI fixture reported
`Surface$ExternalThread#<init>()V` once through `--facts-json`. The 70 corpus jars produced zero constructor-refusal
keys. Descriptorless and decorated keys and generic bridge refusals stay in `unpaired_counts`. The opt-in census
preserves the legacy interpreter `--json` output.

A registration prefix and event sub-multiset with a concrete output difference grades NOT_REACHED if the shorter side
stopped earlier, failed in a phase the other passed, or explicitly omitted the first phase producing excess output. This
works in either direction. A subset alone gives DIVERGENT. Conflicting rows at the same index, incompatible event
multiplicities and equally progressed different normalized stops also give DIVERGENT. The first differing fact remains in
the record.

MATCH requires equal concrete outputs. Two refused runs match on their full normalized stop sequence, with count
discrepancies explicitly retained. Completed matches require equal verdicts and paired counts. Stops retain raw detail,
but compare the first frame outside `java.base` and omit the JDK helpful-NPE “because” suffix. For an inherited
null-receiver call routed through H3, the site is the caller above the transparent `SymbolicCall` adapter. A
zero-argument method-handle failure retains the invoked owner and method. An earlier HotSpot refusal with equal concrete
outputs grades WORSE when the interpreter progresses further. An increase in paired HotSpot counts with equal outputs and
stops also grades WORSE. A count reduction, unpairable diagnostics or increased progress without a checked answer and
side-effect oracle grades UNVERIFIED. BETTER is reserved for that oracle.

Refusal identity for #705: the interpreter reports `unknown value from counted host call <member> was used`; the bridge
reports the same text prefixed by the call site whose receiver or argument carried the placeholder
(`<member>: host: unknown value…`, or `decaf.rt.Refused: …`). Those two stops are the same refusal, so their identity is
the stage, the refusal kind and the counted member. The call-site prefix, the `decaf.rt.Refused` wrapper and the raw
wording are not portable and no longer separate the sides. Every other stop keeps stage, site, error class, entry,
message and causes, plus the raw detail when the site or class is opaque. This changes no grade rule: both sides must
still refuse at the same counted member, the sequence must still be equal, and the bridge's own diagnostic row stays in
`residual_counts` rather than being excused.

PROCESS_FAILURE records a crash or deadline, including shutdown failures after H1 publishes facts. UNSTABLE preserves
differing non-metric samples across repetitions. Timings and allocation deltas do not affect grades.
