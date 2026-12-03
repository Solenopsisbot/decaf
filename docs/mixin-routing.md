<!-- Adapted from sunrise-org/sunrise branch java-mods (commit c2a2acb5e1), MIT, by UMCEKO; used with permission. -->

# Mixin routing against Sunrise

This report joins Decaf game-class mixin plans to Sunrise's port ledger.
A `lost` row targets a method Sunrise owns and has no fitting bound hook site.
A `hooked` row fits a currently bound mod API/Java-tier site (static coverage only).
`not-ported` means an explicit ledger/verdict decision says native does not own it. `client-gui` marks client surfaces.
`undecided` preserves weak ledger evidence or an unresolved verdict map row.

Measured on Decaf `92765b4d4` with a fixed **60-jar slice**: 40 Fabric jars and
20 NeoForge jars, representing 50 distinct manifest mod slugs. These are not the
complete wide/mega/NeoForge corpora, and their totals must not be substituted for
the skipped-plan totals in `java-mod-compat-status.md`. The resumed task was
restricted to this existing slice; no additional jars were downloaded.

Fabric versions came from the 26.3 versions of projects named in the committed
corpus ledgers/status tables, with mixin-heavy entries preferred (the existing
selection sorted available jars by size and kept 40). NeoForge versions came
from `tools/real_mod_fixtures/neoforge_corpus.lock.json`, selected by the existing
skipped-plan ranking. Both variants of a project share its manifest slug when
counting distinct mods; their individual jar plans remain separate.

There are **2,475 game-target plans**: **622 lost**, **18 hooked**, **47
not-ported**, **1,511 client-gui**, and **277 undecided**. The 153 unresolved
probe rows (93 Fabric, 60 NeoForge) remain in the counts and are never labelled
hooked. Every one of the 60 jars was probed successfully, and a ZIP entry check
found none of these game targets packaged in its originating jar. All 60 jar
SHA-512 values match the existing manifest.

## Method

The native status follows Sunrise's ledger precedence. The adapted `route` rule requires a real Rust function for `ported`, `mapped`, `named`, `structural`, and `linked` ownership. Weak statuses use `tools/port_map/*.tsv` (`Class.method`, then nested-class fallback): `port`/`inline` route to Java, `missing`/`skip:*` mean not-ported, and no decision stays undecided. The ledger groups overloads by class and method; the report preserves the probe descriptor, with `(unspecified)` for a name-only selector.

Hook coverage reads the explicit `GAME_HOOK_SITES`/`JAVA_TIER_SITES` mappings, checks the public contract against `native-hooks.json`, and requires a host `BOUND` entry in `mod/src/game_hooks.rs`. It checks injector family, anchor, side, cancellation, selector modifiers and callback arguments/return type. Name-only selectors may resolve to the hook's descriptor only when the callback fits, as the runtime does. A runtime-known but unbound site stays lost. Event listeners in `docs/mod-hooks.md` do not by themselves implement mixin callbacks at the same-named point.

## Counts

| corpus | plans | lost | hooked | not-ported | client-gui | undecided |
|---|---:|---:|---:|---:|---:|---:|
| fabric | 1466 | 353 | 13 | 23 | 939 | 138 |
| neoforge | 1009 | 269 | 5 | 24 | 572 | 139 |

## Top 50 hook backlog

Lost targets ranked by distinct mods, then plans. A known site names a mapping to repair or extend; it does not promise coverage of these plans.

| rank | target | descriptor | injectors | anchors | mods | plans | known sites |
|---:|---|---|---|---|---:|---:|---|
| 1 | `net/minecraft/world/entity/LivingEntity#die` | `(unspecified)` | inject | HEAD, TAIL | 3 | 5 | java_living_died, living_death |
| 2 | `net/minecraft/world/entity/item/ItemEntity#playerTouch` | `(unspecified)` | inject | INVOKE | 3 | 5 | item_picked_up |
| 3 | `net/minecraft/server/level/ServerPlayer#tick` | `(unspecified)` | inject | HEAD, TAIL | 3 | 4 | java_player_tick_head, player_tick |
| 4 | `net/minecraft/world/level/block/entity/BlockEntity#setRemoved` | `()V` | inject | HEAD, RETURN, TAIL | 2 | 10 | — |
| 5 | `net/minecraft/server/level/ServerEntity#addPairing` | `(Lnet/minecraft/server/level/ServerPlayer;)V` | inject | RETURN, TAIL | 2 | 3 | player_start_tracking |
| 6 | `net/minecraft/server/level/ServerLevel#<init>` | `(unspecified)` | inject | RETURN, TAIL | 2 | 3 | — |
| 7 | `net/minecraft/server/level/ServerLevel#addEntity` | `(unspecified)` | inject | INVOKE, RETURN | 2 | 3 | — |
| 8 | `net/minecraft/server/level/ServerPlayer#die` | `(unspecified)` | inject | HEAD, TAIL | 2 | 3 | player_died |
| 9 | `net/minecraft/server/players/PlayerList#remove` | `(unspecified)` | inject | HEAD | 2 | 3 | java_player_list_remove |
| 10 | `net/minecraft/world/entity/player/Player#getDestroySpeed` | `(unspecified)` | inject | RETURN | 2 | 3 | java_destroy_speed |
| 11 | `net/minecraft/world/item/BlockItem#place` | `(unspecified)` | inject | HEAD, INVOKE | 2 | 3 | — |
| 12 | `net/minecraft/world/level/NaturalSpawner#spawnCategoryForPosition` | `(Lnet/minecraft/world/entity/MobCategory;Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/world/level/chunk/ChunkAccess;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/NaturalSpawner$SpawnPredicate;Lnet/minecraft/world/level/NaturalSpawner$AfterSpawnCallback;)V` | modify-variable, redirect | INVOKE, INVOKE_ASSIGN | 2 | 3 | — |
| 13 | `net/minecraft/server/dedicated/DedicatedServer#initServer` | `(unspecified)` | inject | INVOKE, RETURN | 2 | 2 | — |
| 14 | `net/minecraft/server/players/PlayerList#respawn` | `(unspecified)` | inject | RETURN | 2 | 2 | — |
| 15 | `net/minecraft/server/players/PlayerList#sendLevelInfo` | `(unspecified)` | inject | HEAD | 2 | 2 | — |
| 16 | `net/minecraft/world/entity/LivingEntity#hurtServer` | `(unspecified)` | inject | HEAD, RETURN | 2 | 2 | java_living_hurt |
| 17 | `net/minecraft/server/network/ServerLoginPacketListenerImpl#handleKey` | `(Lnet/minecraft/network/protocol/login/ServerboundKeyPacket;)V` | modify-arg, redirect | INVOKE | 1 | 12 | — |
| 18 | `net/minecraft/world/level/chunk/LevelChunk#setBlockState` | `(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;I)Lnet/minecraft/world/level/block/state/BlockState;` | inject, redirect | INVOKE | 1 | 8 | — |
| 19 | `net/minecraft/server/level/ServerLevel#tickChunk` | `(Lnet/minecraft/world/level/chunk/LevelChunk;I)V` | modify-arg, redirect | INVOKE | 1 | 6 | — |
| 20 | `net/minecraft/server/network/ServerConnectionListener#startTcpServerListener` | `(Ljava/net/InetAddress;I)V` | inject, modify-arg | INVOKE, TAIL | 1 | 6 | — |
| 21 | `net/minecraft/world/entity/Entity#checkSupportingBlock` | `(ZLnet/minecraft/world/phys/Vec3;)V` | inject | INVOKE | 1 | 6 | — |
| 22 | `net/minecraft/world/entity/Entity#collide` | `(Lnet/minecraft/world/phys/Vec3;)Lnet/minecraft/world/phys/Vec3;` | modify-arg, redirect | INVOKE | 1 | 6 | — |
| 23 | `net/minecraft/world/entity/Entity#load` | `(Lnet/minecraft/world/level/storage/ValueInput;)V` | inject | TAIL | 1 | 6 | — |
| 24 | `net/minecraft/world/entity/Entity#saveWithoutId` | `(Lnet/minecraft/world/level/storage/ValueOutput;)V` | inject | TAIL | 1 | 6 | — |
| 25 | `net/minecraft/world/entity/LivingEntity#tryAddFrost` | `()V` | redirect | INVOKE | 1 | 6 | — |
| 26 | `net/minecraft/world/entity/ai/village/VillageSiege#trySpawn` | `(Lnet/minecraft/server/level/ServerLevel;)V` | modify-variable | INVOKE_ASSIGN | 1 | 6 | — |
| 27 | `net/minecraft/world/item/BlockItem#placeBlock` | `(unspecified)` | inject | RETURN | 1 | 6 | — |
| 28 | `net/minecraft/world/item/BoneMealItem#growCrop` | `(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;)Z` | inject | HEAD | 1 | 6 | java_grow_crop |
| 29 | `net/minecraft/world/item/BoneMealItem#useOn` | `(unspecified)` | inject | HEAD | 1 | 6 | — |
| 30 | `net/minecraft/world/level/ServerExplosion#getSeenPercent` | `(unspecified)` | inject, redirect | HEAD, INVOKE, NEW | 1 | 6 | — |
| 31 | `net/minecraft/world/level/block/NetherPortalBlock#randomTick` | `(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/core/BlockPos;Lnet/minecraft/util/RandomSource;)V` | inject | INVOKE | 1 | 6 | — |
| 32 | `net/minecraft/world/level/block/entity/HopperBlockEntity#tryMoveItems` | `(Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/HopperBlockEntity;Ljava/util/function/BooleanSupplier;)Z` | inject, redirect | INVOKE, RETURN | 1 | 6 | — |
| 33 | `net/minecraft/world/level/gameevent/GameEventDispatcher#post` | `(unspecified)` | redirect | INVOKE | 1 | 6 | — |
| 34 | `net/minecraft/world/level/levelgen/PatrolSpawner#spawnPatrolMember` | `(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/core/BlockPos;Lnet/minecraft/util/RandomSource;Z)Z` | inject | INVOKE | 1 | 6 | — |
| 35 | `net/minecraft/server/level/ServerLevel#addEntity` | `(Lnet/minecraft/world/entity/Entity;)Z` | inject | HEAD, RETURN | 1 | 4 | — |
| 36 | `net/minecraft/server/level/ServerLevel#sendBlockUpdated` | `(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/state/BlockState;I)V` | inject, redirect | INVOKE | 1 | 4 | — |
| 37 | `net/minecraft/world/entity/ai/Brain#<init>` | `(Ljava/util/Collection;Ljava/util/Collection;Ljava/util/List;Lnet/minecraft/world/entity/ai/memory/MemoryMap;Lnet/minecraft/util/RandomSource;)V` | inject | RETURN | 1 | 4 | — |
| 38 | `net/minecraft/world/entity/ai/sensing/FrogAttackablesSensor#isMatchingEntity` | `(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/world/entity/LivingEntity;Lnet/minecraft/world/entity/LivingEntity;)Z` | redirect | INVOKE | 1 | 4 | — |
| 39 | `net/minecraft/world/entity/player/Player#interactOn` | `(Lnet/minecraft/world/entity/Entity;Lnet/minecraft/world/InteractionHand;Lnet/minecraft/world/phys/Vec3;)Lnet/minecraft/world/InteractionResult;` | modify-variable | INVOKE, INVOKE_ASSIGN | 1 | 4 | — |
| 40 | `net/minecraft/world/entity/vehicle/minecart/OldMinecartBehavior#moveAlongTrack` | `(unspecified)` | inject | HEAD, RETURN | 1 | 4 | — |
| 41 | `net/minecraft/world/level/Level#tickBlockEntities` | `(unspecified)` | inject, redirect | HEAD, INVOKE | 1 | 4 | — |
| 42 | `net/minecraft/world/level/ServerExplosion#calculateExplodedPositions` | `(unspecified)` | inject, redirect | NEW, RETURN | 1 | 4 | — |
| 43 | `net/minecraft/world/level/block/entity/BrewingStandBlockEntity#serverTick` | `(Lnet/minecraft/server/level/ServerLevel;Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/block/entity/BrewingStandBlockEntity;)V` | inject | HEAD, INVOKE | 1 | 4 | — |
| 44 | `net/minecraft/world/level/block/entity/HopperBlockEntity#suckInItems` | `(unspecified)` | redirect | INVOKE | 1 | 4 | — |
| 45 | `net/minecraft/world/level/block/piston/PistonBaseBlock#triggerEvent` | `(Lnet/minecraft/world/level/block/state/BlockState;Lnet/minecraft/world/level/Level;Lnet/minecraft/core/BlockPos;II)Z` | inject | INVOKE | 1 | 4 | — |
| 46 | `net/minecraft/world/level/chunk/LevelChunkSection#setBlockState` | `(IIILnet/minecraft/world/level/block/state/BlockState;Z)Lnet/minecraft/world/level/block/state/BlockState;` | inject | RETURN | 1 | 4 | — |
| 47 | `net/minecraft/server/MinecraftServer#setInitialSpawn` | `(unspecified)` | inject | INVOKE, RETURN | 1 | 3 | — |
| 48 | `net/minecraft/world/level/block/entity/HopperBlockEntity#ejectItems` | `(unspecified)` | redirect | INVOKE | 1 | 3 | — |
| 49 | `net/minecraft/advancements/triggers/FishingRodHookedTrigger#trigger` | `(Lnet/minecraft/server/level/ServerPlayer;Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/entity/projectile/FishingHook;Ljava/util/Collection;)V` | inject | HEAD | 1 | 2 | — |
| 50 | `net/minecraft/commands/Commands#finishParsing` | `(unspecified)` | inject, modify-variable | INVOKE | 1 | 2 | — |

These are static candidate plans, including unresolved discovery rows. Counts preserve each corpus, source jar, callback and selector; only exact duplicate rows collapse. They do not prove activation, successful callback execution, behaviour parity, or a whole mod working. A missing capture fails the run rather than counting as zero. Unknown ledger methods remain undecided. Client surfaces are separated before ranking the server hook backlog.

## Reading the backlog

`LivingEntity.die` and `ItemEntity.playerTouch` lead by distinct mods (3 each,
5 plans each): their HEAD/TAIL cancellation and interior INVOKE requirements
need precise contracts. `ServerPlayer.tick` needs hooks at its own HEAD/TAIL moment (3 mods, 4 name-only
plans). The existing `player_tick` and `java_player_tick_head` mappings are
explicitly unbound: `Player.tick` happens at a different moment.
`BlockEntity.setRemoved` is the strongest new lifecycle point by plan volume
(2 distinct mods, 10 plans); a before/after removal contract would address its
HEAD/RETURN/TAIL requests. The top rows also expose existing hook contract gaps:
`ServerEntity.addPairing` needs synchronous tracking completion rather than a
deferred batch, `PlayerList.remove` needs the point before removal rather than
logout after it, and `Player.getDestroySpeed` needs the actual float result at
RETURN. Their unbound reasons are retained in each JSON row's `hook_candidates`.

The table ranks demand, not implementation cost or guaranteed recoveries. An
INVOKE/INVOKE_ASSIGN, redirect or local-variable plan can need an exact interior
operation, arguments, locals, cancellation or a result; a broad before/after
event does not supply it. A name-only target is left `(unspecified)` in the
backlog rather than inventing an overload. The ledger itself has no descriptor
keys, so even an explicit probe descriptor has method-level ownership evidence,
not a proof of that exact overload's native parity.

`client-gui` is the requested client bucket, including rendering, sound and
client-only mixin configurations targeting shared classes, not just GUI methods.
It says these rows need a client surface analysis; it does not say their
behaviour is preserved. The ledger's `client` flag only records calls to client
effects (even `LivingEntity.die` has it), so it is not used to classify a method
as client-only. `not-ported` includes explicit `skip:*` decisions such as
Java plumbing and data; it does not turn missing/unknown evidence into proof
that a method is absent. In particular, 277 rows remain undecided.

The 18 hooked rows fit six bound sites: `player_clone` (8), `player_logged_in`
(5), `player_died` (2), `java_base_player_tick_head` (1),
`server_stopping` (1), and `java_server_stopped` (1).
The audited late `java_base_player_tick_tail` and the single-player-only
`java_server_tick_head`/`java_server_tick_tail` bindings remain lost in this
server-wide view; their departures are recorded in `HOOK_DEPARTURES` and each
candidate's JSON evidence. This is opt-in static hook coverage (`HORIZON_JAVA_GAME_HOOKS=1`), not an
entrypoint run or a parity result. Object-model calls inside a callback can
still be counted. Config plugins, required-mixin failures and other activation
gates are not evaluated by this report. `docs/mod-hooks.md` describes event
listeners, which are a different mechanism from these mixin handlers. A nearby
hook name or event-listener mapping alone never produces a hooked verdict.

## Evidence and reproduction

The routing rule, status precedence and `Class.method` verdict lookup were
adapted from `sunrise-org/sunrise` branch `java-mods`, commit `c2a2acb5e1`, MIT,
by UMCEKO, used with permission. `tools/mod_replaces.py` defines native
ownership and `java`/`java-already`/`undecided`; `tools/mod_routing.py` separates
edge changes from interior body changes; `tools/mod_parity.py::scan_install`
counts static handlers independently of execution. This report uses Decaf's
static probe output rather than copying the upstream ASM scanner. There are no
runtime Rust changes.

Sunrise main was indexed at `4198d23ea51c3ae3fffa417908f1d626acd3231a`.
The existing ledger is
`/home/solenopsisbot/coding/hj-scratch/sunrise-ledger/.local/port-ledger/ledger.json`.
Its recorded inputs are one unobfuscated 26.3 server bytecode jar,
`/home/solenopsisbot/coding/hj-scratch/mc263-server/META-INF/versions/26.3/server-26.3.jar`,
and **zero decompiled source directories**. This was the smallest viable path:
no decompiler or client download. The ledger has 55,737 method keys; 14,913
verdict-map keys were read from that checkout's `tools/port_map/*.tsv`. Reuse
this pinned ledger when reproducing these counts rather than rebuilding it
against a newer Sunrise tree.

Ledger SHA-256:
`459f4eab0bd15cd7e1f73cb27861c77db07334aceaa02a57993dbdd4c2d36577`.
Sample manifest SHA-256:
`e8db705510808227853784db3d512c5e9545c027b31c4017bb90301655076a5c`.
The manifest is at
`/home/solenopsisbot/coding/hj-scratch/mixin-routing-corpus/manifest.json`;
the filenames below make the evidence slice reviewable without committing jars.

Build the probe with the task's agentbox recipe (never local cargo), copy it
into sandbox `scratch/`, then pull that artifact into checkout `scratch/`.
From the checkout, rerun the jar scan without any network access:

```sh
python3 tools/mixin_routing.py \
  --probe scratch/horizon-native-java \
  --corpus /home/solenopsisbot/coding/hj-scratch/mixin-routing-corpus/fabric \
  --corpus /home/solenopsisbot/coding/hj-scratch/mixin-routing-corpus/neoforge \
  --manifest /home/solenopsisbot/coding/hj-scratch/mixin-routing-corpus/manifest.json \
  --ledger /home/solenopsisbot/coding/hj-scratch/sunrise-ledger/.local/port-ledger/ledger.json \
  --port-map /home/solenopsisbot/coding/hj-scratch/sunrise-ledger/tools/port_map \
  --root . --output scratch/mixin-routing.md \
  --json-output scratch/mixin-routing.json
```

The probe invocation per jar is `horizon-native-java --json --mixin-plans JAR`.
For saved probe captures instead, omit `--probe` and pass each capture directory
as `--corpus` (or individual files with `--plans`). Each capture must retain the
jar stem as its filename for the manifest join. The generated report contains
the method, counts and top-50 table; this document also records the pinned
sample and interpretation. No jars, ledger blobs or captures are committed.

The probe reports Inject (including INVOKE), anchor/redirect, ModifyArg and
ModifyVariable plans plus their unresolved groups. The current probe does not
emit overwrite plans in `mixin_plans_json` (`src/main.rs`), so this analysis
cannot rank them. For example, `javap -p -v` on Lithium's
`net.caffeinemc.mods.lithium.mixin.ai.pathing.PathNavigationRegionMixin` shows
`@Overwrite` on `getBlockState` and `getFluidState`, while its `--mixin-plans`
capture reports only `init`. This CLI reporting gap is out of scope for this
tools-only change; interface-only additions and accessor-only changes are also
outside these behavioural-plan counts. Nested dependency jars are not scanned
separately here. This is a ranked evidence slice, not the entire upstream
`scan_install` mechanism census.

Run synthetic tests with `python3 -m unittest tests.test_mixin_routing`.
They use no network or third-party jars and cover routing precedence, weak
verdicts, hook shape/binding/cancellation, sides, selector preservation,
mod identity, ranking, input failures and CLI output.

## Sample manifest

SHA-512 prefixes below are identifiers; full digests are in the pinned manifest.

| corpus | mod | jar | SHA-512 prefix |
|---|---|---|---|
| fabric | advancementscreenshot | `AdvancementScreenshot+26.2-1.2.0.jar` | `6092847c1e59f055` |
| fabric | appleskin | `appleskin-fabric-mc26.3-3.0.10.jar` | `17d257af419b7530` |
| fabric | architectury-api | `architectury-fabric-22.1.7.jar` | `fb3f351c63ce6dea` |
| fabric | armor-stand-poses | `armor-stand-poses-fabric-26.3-1.4.0.jar` | `d3b21153a4a72195` |
| fabric | baguettelib | `baguettelib-26.3-Fabric-2.0.8.jar` | `d20b4f1483deb403` |
| fabric | bannerpoint | `bannerpoint-fabric-1.2.0+26.3.jar` | `8e21641e1397b547` |
| fabric | bedrock-skins | `BedrockSkins-26.3-2.2.0.jar` | `59bc24a0e75a023a` |
| fabric | clientsort | `clientsort-fabric-3.104.1+26.3.jar` | `99554db1c60c149f` |
| fabric | cloth-config | `cloth-config-fabric-26.3.161.jar` | `6c258fd152cc37d5` |
| fabric | collective | `collective-26.3.0-8.88.jar` | `4427b9faecd50b4e` |
| fabric | combat-hitboxes | `combat-hitbox-1.0.11.jar` | `459a2f5002332aea` |
| fabric | crash-assistant | `CrashAssistant-fabric-26.2-26.3-1.11.14.jar` | `eab56ff4773821ea` |
| fabric | custom-player-models | `CustomPlayerModels-Fabric-26.3-0.6.27f.jar` | `bf5c8f2b6ad7774a` |
| fabric | e4mc | `e4mc-fabric-6.2.3-modern.jar` | `4e5dac0458cd5333` |
| fabric | entity-model-features | `entity_model_features-3.3.15-26.3-fabric.jar` | `55866b8c2513d48b` |
| fabric | entityculling | `entityculling-fabric-1.12.2-mc26.3.jar` | `501bd756285ebbd8` |
| fabric | fancymenu | `fancymenu_fabric_3.11.0_MC_26.3.jar` | `34d7644b2b21d22c` |
| fabric | immediatelyfast | `ImmediatelyFast-Fabric-1.17.1+26.3.jar` | `8e139589fd995bce` |
| fabric | inventory-profiles-next | `InventoryProfilesNext-fabric-26.3-2.3.8.jar` | `dbd7d0eeb71108f5` |
| fabric | iris | `iris-fabric-1.11.7+mc26.3.jar` | `d8d3312f77fc52a4` |
| fabric | jade | `Jade-mc26.3-Fabric-26.3.5.jar` | `2e7331e62eb66582` |
| fabric | jei | `jei-26.3-fabric-31.14.0.72.jar` | `5bbf0499207292d1` |
| fabric | konkrete | `konkrete_fabric_1.11.1_MC_26.3.jar` | `ef6b12dbf3f616ba` |
| fabric | lithium | `lithium-fabric-0.26.4+mc26.3.jar` | `033f85813b0bcafe` |
| fabric | locator-heads | `locator-heads-2.5.0.jar` | `a39ec72edc388c49` |
| fabric | mcwifipnp | `mcwifipnp-2.1.4-26.3-fabric.jar` | `bf0f6c5b6ccf27e0` |
| fabric | midnightlib | `midnightlib-fabric-1.10.0+26.3.jar` | `e9988e031aca82ea` |
| fabric | modernregsyncfix | `modernregsyncfix-2.0.0.jar` | `f9fa6b3217f229a9` |
| fabric | moreculling | `moreculling-fabric-26.3-1.9.2.jar` | `af1671ac30eee64b` |
| fabric | naturally-trimmed | `naturally_trimmed-3.6.1+26.3-fabric.jar` | `fc6aea242d919658` |
| fabric | no-chat-restrictions | `NoChatRestrictions-Fabric-MC26.3-v1.4.0.jar` | `6e31a47d6eac68a2` |
| fabric | patpat | `PatPat-1.3.2+26.3+fabric.jar` | `dce5f88145093640` |
| fabric | runes | `runes-fabric-1.3.2+26.3.jar` | `a2b3d1af9a2eaf91` |
| fabric | servux | `servux-fabric-26.3-0.12.3.jar` | `a6c399ae164a4932` |
| fabric | shogi | `shogi-fabric-26.3-26.3.0.3.jar` | `f050b6360b188a82` |
| fabric | sodium | `sodium-fabric-0.9.3+mc26.3.jar` | `fa087631e4677b57` |
| fabric | sodium-extra | `sodium-extra-fabric-0.9.6+mc26.3.jar` | `6ce614d734a6e1f3` |
| fabric | string-dupers-return | `StringDupersReturn-1.0.0-Fabric-26.3.jar` | `a2df105c8da946e0` |
| fabric | swinging-lanterns | `swinginglanterns-fabric-26.3-2.1.1.jar` | `1f26f3de64a3957c` |
| fabric | takeitout | `takeitout-1.2.1-26.3.jar` | `631dc81f0c365e08` |
| neoforge | 3dskinlayers | `skinlayers3d-neoforge-1.11.4-mc26.3.jar` | `26cca52dc5f50e02` |
| neoforge | badoptimizations | `BadOptimizations-2.4.1-26.3-forge.jar` | `6071978396abbadf` |
| neoforge | betterf3 | `BetterF3-20.0.0-NeoForge-26.3.jar` | `84218e4095728c31` |
| neoforge | bookshelf-lib | `Bookshelf-neoforge-MC26.3-26.3.0.4.jar` | `cf721b12b6f1aa10` |
| neoforge | chat-heads | `chat_heads-1.3.2-neoforge-26.3.jar` | `df4233e5b26cfc0e` |
| neoforge | collective | `collective-26.3.0-8.82.jar` | `5b489e8495c934e8` |
| neoforge | e4mc | `e4mc-neoforge-6.2.3.jar` | `6d029c61c71503db` |
| neoforge | entity-model-features | `entity_model_features-3.3.12-26.3-neoforge.jar` | `a663bc6598149015` |
| neoforge | fancymenu | `fancymenu_neoforge_3.9.14_MC_26.3.jar` | `f124180409d46a40` |
| neoforge | immediatelyfast | `ImmediatelyFast-NeoForge-1.17.1+26.3.jar` | `6fddcf7e9de2bf17` |
| neoforge | inventory-profiles-next | `InventoryProfilesNext-neoforge-26.3-2.3.8.jar` | `e60ad4f04a02b85a` |
| neoforge | jade | `Jade-mc26.3-NeoForge-26.3.5.jar` | `32219fb2a8b004d0` |
| neoforge | lithium | `lithium-neoforge-0.26.3+mc26.3.jar` | `0f184d76b54a3dde` |
| neoforge | lithostitched | `lithostitched-2.0.6-neoforge-26.3.jar` | `0d085656fae32b09` |
| neoforge | moreculling | `moreculling-neoforge-26.3-1.9.1.jar` | `08b00c5d1554f6ce` |
| neoforge | no-chat-reports | `NoChatReports-NEOFORGE-26.3-v2.21.0.jar` | `754354a68e596f67` |
| neoforge | sodium-extra | `sodium-extra-neoforge-0.9.5+mc26.3.jar` | `18efc0517055469a` |
| neoforge | sound-physics-remastered | `sound-physics-remastered-neoforge-1.5.2+26.3.jar` | `4d2a7e73982c74e5` |
| neoforge | xaeros-minimap | `xaerominimap-neoforge-26.3-26.6.2.jar` | `6fbe6d09e48d14ed` |
| neoforge | xaeros-world-map | `xaeroworldmap-neoforge-26.3-1.47.2.jar` | `00c77fc7f9bbf198` |
