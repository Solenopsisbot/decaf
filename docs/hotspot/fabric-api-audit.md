# Fabric API audit: file-inert entrypoints (realpack-r20)

Decaf counts 17 Fabric API entrypoints served by generated shims
([shims.md](shims.md), `Entrypoints.run`'s `hostShim` branch). It runs the other two
`main` entrypoints, `BiomeModifiersImpl` and `ModProtocolInit`. Before r20 every counted
shim entrypoint marked the launch's file state unknown, setting the **file epoch**.
Subsequent file calls count because the earlier call might have changed a file
([sandbox.md](sandbox.md), “File epoch”).

In the original 30-mod scan, the first recorded transition came from
`ApiLookupImpl#onInitialize` in 18 launches and `LifecycleEventsImpl#onInitialize` in one.
The earlier estimate of 20 included Almanac and Better Combat, whose traces start elsewhere,
and missed Traveler's Backpack. The [r20 results](scale.md#realpack-r20) keep the original
20-mod group separate from this trace count.

The original server analysis identified 17 candidates. The runtime now exempts at most
**six** event registrations from setting the epoch. All 17 still count. A missed condition,
including an incomplete bootstrap proof for the other eleven, takes the ordinary counted-call
path. No audit outcome clears an existing epoch.

**File-inert** means: no write, create, delete, rename or attribute change on any path a mod can
see. Reads of jar or class-file bytes are allowed. Logging is not a file write in Decaf: slf4j and
log4j are the TAINT family (docs/hotspot/sandbox.md).

The pieces:

| What | Where |
| --- | --- |
| The analysis | `tools/fabric_api_audit.py` |
| Historical pre-init class set | `tools/trace_fabric_preinit_classes.py` → `crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt` (3057 classes) |
| Historical candidate data and runtime pins | `crates/decaf-hotspot/data/fabric-api-audit.json` (generated; members, closures, callback tier, pins, mod-scan rules) |
| Historical closures, flags and open sites | `docs/hotspot/fabric-api-audit-closures.md` (generated) |
| The runtime gate | `crates/decaf-hotspot/src/fabric_api_audit.rs`, `sandbox.rs` (`countAudited`), `Entrypoints.java`, `Models.propertyPresent`, `Configs.auditRow`, `MixinWeaver.auditRows` |
| Tests | unit tests in `fabric_api_audit.rs`; the real launch `tests/fabric_api_audit.rs` (`#[ignore]`, `fabric_runes`'s inputs) |

Check the event-only core on the pinned API without a server jar or pre-init trace.

```
python3 -I tools/fabric_api_audit.py --fabric-api fabric-api-0.168.0+26.3.jar \
  --check-events crates/decaf-hotspot/data/fabric-api-audit.json
```

To reproduce the historical candidate data and report, use the original trace and inputs.

```
python3 -I tools/fabric_api_audit.py --fabric-api fabric-api-0.168.0+26.3.jar \
  --server server-26.3.jar --preinit crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt \
  --facts <shim release>/facts.txt --out /tmp/audit.json \
  --data crates/decaf-hotspot/data/fabric-api-audit.json \
  --report docs/hotspot/fabric-api-audit-closures.md
```

The server jar is the bundled `META-INF/versions/26.3/server-26.3.jar` (SHA-256 recorded in the
data as `minecraft_server_sha256`).

## Runtime conditions

- **Canonical execution.** Only server `main`, alone or followed by `server`, can qualify.
  The loader builds a table from the same six-column rows it gives Java. Each candidate needs
  its audited provider, default adapter, binary name, class or explicit method form, and exact
  definition. The declaration slot travels through `Entrypoints` and the trusted native.
  The session consumes it once, including on a failed property or mixin check. A foreign
  declaration has a different slot. A foreign main ends eligibility for later declarations.
  Reordered or repeated stages, client roles and a second install in one session all veto.
- **Selected bytes.** The outer `fabric-api` and each of the 38 universal modules must be
  present once and match the SHA-256 pins. The seven client-only modules are excluded on this
  side. The 45 nested metadata documents are checked against that split in the real-input
  unit test. Every other selected jar must pass a scan of the same file handle that was hashed.
  Before opening the loader, recheck the ordered paths and hashes for a potentially eligible
  plan. This catches replacement between prepare and start. As elsewhere in the loader, the
  host owns the files and keeps them immutable during resolution and execution. This check
  does not make concurrent changes safe.
- **Trusted runtime.** The resolver pins Loader 0.20.1, Minecraft 26.3 and the resolver ASM
  jars. The launcher must supply the corresponding trusted parent class path. The audit checks
  the declared shim facts digest `c7d02f8d…44cd` from the `fdcd7c055` Fabric release.
  A facts header alone cannot authenticate the jar an embedder placed on that class path.
- **Passive additional inputs.** The scan examines ZIP names and class-file `this_class`,
  including every multi-release version, and rejects mismatches, unreadable input and any
  definition under the Fabric, game or protected library prefixes. It retains the codec,
  addon/listener and registry scan rules described below. Only class files, directories and
  Fabric metadata are accepted. Even manifests, service providers, resource overrides,
  custom metadata, mixin configs without applying rows, access changes, language adapters
  and extra lifecycle keys can change boot assumptions or introduce alternate inputs.
  This deliberately vetoes many ordinary packaged mods. Mixin rows must be known when a
  config was selected. Any foreign row vetoes, including one outside the old closure sets.
  The historical tier checks still provide specific diagnostics.
- **Property history.** The launch host must report `fabric.event.dumpInvokers` absent
  and the active overlay must report `UNSET`. `SET` and `UNKNOWN` both veto. Per-key
  operations can allocate the table internally without exposing it. Handing it to mod
  code, or attempting a direct write or clear of the dump key, vetoes the rest of
  this loader's launch. A cached flag could outlive a later removal through a Map
  alias or a clean `System.setProperties(null)` reset. History therefore belongs to
  the loader state and survives replacement of the live table. Closing the bridge
  clears the overlay. History lives as long as the loader. A counted
  `System.setProperty`, `clearProperty` or `setProperties`
  independently vetoes the remaining Rust session. No query consults past loaders.

## Evidence independent of the pre-init trace

`--check-events` checks the outer and nested hashes, the 15 class-form constructors
(only `Object.<init>` in their references) and the two static method forms. It starts each
of the six class-form roots with its constructor and method. It assumes no Fabric class was
already initialized and dispatches to all concrete Fabric subtypes, including receivers
absent from the trace. It reports the external flags and virtual sites for review. The
following counts include the constructors and additional static initializers.

| Eligible owner | Core methods |
| --- | ---: |
| ApiLookupImpl | 106 |
| AttachmentEntrypoint | 112 |
| DimensionModificationImpl | 106 |
| InteractionEventsRouter | 102 |
| LifecycleEventsImpl | 106 |
| TranslationConventionLogWarnings | 113 |

These roots create or read Fabric-owned events and register listeners. The event receivers
are the array-backed implementations created by the pinned factories. Phase data comes
from that implementation. The factories build invokers and the sort operates on phase
nodes. The registration stores the listener without invoking it. The maps involved use
phase identifiers and Fabric-owned objects, with no earlier foreign main or bootstrap hook
to supply a receiver or callback. Loader 0.20.1's `invokeEntrypoints` gets each container's
entry immediately before its consumer call. The permitted schema-1 declarations use the
ordinary adapter. The extra cold initializers create the default phase, weak event set and
single-thread executor. The executor's task and dump guard are discussed below.

The only game calls found by this check are `Identifier.fromNamespaceAndPath` and
`Identifier.toString`. In the dedicated server entry path the loader inserts main after
`Bootstrap.bootStrap` and validation. Bootstrap reads `BuiltInRegistries.REGISTRY`.
Its initialization reads `Registries.ROOT_REGISTRY_NAME`, whose initialization calls
`Identifier.withDefaultNamespace`. Thus `Identifier` is initialized on the path to main,
independent of trace completeness. Its phase construction, validation, equality, ordering,
hashing and string conversion are value operations. This reasoning assumes the pinned
server and its own pinned transformations. The gate excludes foreign bootstrap changes.
The external JDK, Guava and logging calls still require manual review. This is a scoped
effect argument, not a general proof for arbitrary callbacks, class paths or other boots.

## Historical analysis of all 17 candidates

The rest of the method and original member table describe the r20 report. Its 3,057 names
come from a JDK 27 server boot. The boundary was initialization of the first of 17 monitored
classes, before the first observed candidate, and omitted two executed mains. It does not
measure a JDK 25 invocation boundary. A changed bootstrap may skip initializers or introduce
new live classes. The original receiver set and callback flags cannot establish eligibility
for the remaining eleven. Reproduction checks the trace, API and server digests.

`tools/fabric_api_audit.py` is a whole-program reachability analysis over class files: Fabric
API's 45 nested modules and the Minecraft server's `net/minecraft` and `com/mojang` classes. The
JDK is the boundary. Calls into it are recorded and matched against a flag list (file I/O,
properties, reflection, method handles, executors, functional interfaces).

- **Dispatch (rapid type analysis).** A virtual or interface call goes to the subtypes that are
  instantiated. That set is: the classes the closure itself constructs, the concrete classes of
  the measured pre-init set, and `CombinedInvokerFactory`, which is assumed live
  (`ASSUMED_LIVE`) because any mod can create such an event through `EventFactory`.
- **Pre-init.** Fabric Loader 0.20.1's `EntrypointPatch` runs the `main` entrypoints from
  `net.minecraft.server.Main`, after `Bootstrap.bootStrap()` and `validate()`.
  `trace_fabric_preinit_classes.py` runs the real KnotServer with Fabric API under
  `-Xlog:class+init` and records every class initialized on the main thread before the first
  audited entrypoint class: 3057 classes, identical on two runs. Hidden and generated classes are
  left out. Those classes' `<clinit>`s already ran, so the closure does not include them. Their
  classes were treated as potentially instantiated for that report.
- **Lambdas.** An `invokedynamic` lambda is matched to calls of its interface method name, or to
  the library interface it is handed to.
- **Fabric API's mixins.** A mixin's members merge into its targets. An injector handler is
  reached only when the method its selector names is reached. Overwrites, `<init>` and `<clinit>`
  merge. An `@Invoker` maps to its target method. A mixin's interfaces become its targets'
  interfaces. Mixin classes are never initialized themselves.
- **Two tiers.** The **core** tier is what the member's own code reaches. The **callback** tier
  is everything the JDK may call back on any instantiated object: `hashCode`, `equals`,
  `toString`, `compareTo` (a `HashMap` key, a string concatenation). The callback tier is huge
  (962 classes in the union). The runtime JSON stores method names, so it cannot establish
  a descriptor count. The report classified its file calls as reads only, including `ModNioPackResources`
  namespaces and the `LanguageMixin` resource reads, reached through `Enchantment#toString` →
  `Language.loadDefault`. The historical mixin check keeps
  mods out of both tiers. A mod mixin that adds or injects into any of the four callback names
  fails it, whatever it targets.
- **The closure class set** in the historical report has three parts: the classes whose code
  the core runs; the receiver classes of its dispatches; and the owners of the static fields the
  core reads (`getstatic`). Field-only access to an instance field does not add a class.

## The one file write: `CombinedInvokerFactory#dump`

Across all 17 core closures and the whole callback tier, the only mutating file calls are
`Files.createDirectories` and `Files.write` in `CombinedInvokerFactory#dump([BLjava/lang/String;)V`
(fabric-api-base). Thirteen historical cores reach it through event registration
(`ArrayBackedEvent#register` → `update` → `scheduleUpgrade` → executor task
`lambda$scheduleUpgrade$0` → `CombinedInvokerFactory#generateUnrolled`, and the loop class in
`generateLoopClass`).

Both call sites are guarded by the static `DUMP_DIR` (javap of the audited jar):

```
generateUnrolled([Ljava/lang/Object;)Ljava/lang/Object;
  46: getstatic     DUMP_DIR:Ljava/nio/file/Path;
  49: ifnull        63
  ...
  60: invokevirtual dump:([BLjava/lang/String;)V
  63: new           java/util/ArrayList

generateLoopClass()…LoopClass;
  85: getstatic     DUMP_DIR:Ljava/nio/file/Path;
  88: ifnull        100
  ...
  97: invokevirtual dump:([BLjava/lang/String;)V
```

`DUMP_DIR` is `private static final`, with exactly one `putstatic`, in `<clinit>`:

```
   9: ldc_w         "fabric.event.dumpInvokers"
  12: invokestatic  java/lang/System.getProperty:(Ljava/lang/String;)Ljava/lang/String;
  15: ifnull        34
  ...
  28: invokestatic  java/nio/file/Path.of:(Ljava/lang/String;[Ljava/lang/String;)Ljava/nio/file/Path;
  31: goto          35
  34: aconst_null
  35: putstatic     DUMP_DIR:Ljava/nio/file/Path;
```

With the property absent throughout initialization the guards skip `dump`. `dump` itself is the only method that
reads `DUMP_DIR` without the guard (`dump@0`), and it has no other callers.

**The invoker-rebuild executor.** `ArrayBackedEvent.UPGRADES` is a daemon `ExecutorService` set
in `ArrayBackedEvent.<clinit>`. Its only task is `lambda$scheduleUpgrade$0([Ljava/lang/Object;
…CombinedInvokerFactory;)V`, which:

1. returns if the handler array changed;
2. calls `CombinedInvokerFactory#generateUnrolled`, which builds class bytes with
   `java.lang.classfile` and defines them through a `MethodHandles.Lookup` (no file);
3. installs the result under the event's lock.

Its file behaviour is exactly `generateUnrolled`'s: inert without the property. The audit keeps
it in the core tier, including the task in the historical mixin checks.

## Historical open-site checks

**`ListenableRegistry#fabric_getAddObjectEvent`** (reached from
`RegistryEntryAddedCallback.event`, in `menu/Networking`). `ListenableRegistry` is an interface
that Fabric API's `MappedRegistryMixin` implements on `MappedRegistry`. The audit merges the
mixin into its target, so the call resolves to the mixin's plain getter of the
`fabric_addObjectEvent` field, which `MappedRegistryMixin`'s `<init>` merge creates with
`EventFactory.createArrayBacked`. Resolved: it is inside the closure, and `MappedRegistry` is a
closure class, so a mod mixin into it fails the historical mixin check.

**`AbstractNetworkAddon#registerChannel`** (reached from
`GlobalReceiverRegistry#handleRegistration`, in every member that registers a global receiver).
`handleRegistration` iterates `trackedAddons`. Only `GlobalReceiverRegistry#startSession` adds
to it, and `startSession` is called only from `AbstractNetworkAddon`'s own methods. Addons are
constructed only in Fabric API's packet-listener mixins: the constructors of vanilla
`ServerGamePacketListenerImpl`, `ServerConfigurationPacketListenerImpl`,
`ServerLoginPacketListenerImpl` and the client listeners. None of those exist before the server
does, so at entrypoint time the set is empty and the loop body does not run. A mod could break
that by constructing a listener or an addon, or by calling `startSession`. The scan checks
those (`mod_scan.constructs`, `mod_scan.calls`). Resolved under the mod scan.

## Open sites

An open site is a call whose receiver the closure did not create (the generated report lists
them per member). Most are Fabric API objects made in pre-init: the `Event`s in Fabric API's
static fields, `PayloadTypeRegistryImpl`'s instances, Minecraft's `StreamCodec`s. RTA covers
those, because their classes are in the measured instantiated set. Mod objects are not in that
set, so each site where a mod object could be the receiver was checked by hand:

- `menu/Networking#onInitialize` iterates `BuiltInRegistries.MENU` and calls
  `ExtendedMenuType#getStreamCodec()` on each entry that is an `ExtendedMenuType`. That entry
  can be a mod's, registered by an earlier entrypoint, and `getStreamCodec` is not final.
  The scan vetoes the exemption if any mod class declares `getStreamCodec()` with that
  descriptor.
- `MappedRegistry#getKey` uses `byValue`, an `IdentityHashMap`, so it calls no `hashCode` or
  `equals` on a mod's object. `iterator()` maps `Holder$Reference#value`, which is a plain field
  read.
- `Event#register` receivers are the `ArrayBackedEvent`s of Fabric API's own static fields.
- No core path fires an event: the core never calls `Event#invoker`, nor `MappedRegistry#register`
  (which would fire `RegistryEntryAddedCallback`). So no listener a mod registered runs inside
  these members.

## The members

Thirteen historical cores include the invoker machinery above (`EventFactory`, `ArrayBackedEvent`, `StableInvoker`,
`CombinedInvokerFactory`, `NodeSorting`). Its flags are the reflection and `MethodHandle` calls
of invoker generation, `Array.newInstance`, `ExecutorService#execute` (the upgrade task), the
`DUMP_DIR` read of `System.getProperty`, and the guarded `dump`. `NetworkingImpl`, `CustomIngredientInit`,
`ResourceConditionsImpl` and `TagInit` do not include `CombinedInvokerFactory` in their historical core. The table records the
original decisions under the old bootstrap assumptions. "Core" counts methods and
"classes" counts the classes used for historical mixin checks. Every member's full core method list, flags and open sites are in
`fabric-api-audit-closures.md`.

| Member | Module | Core | Classes | Beyond the event machinery | Historical assessment |
| --- | --- | --- | --- | --- | --- |
| `attachment/AttachmentEntrypoint#onInitialize` | data-attachment-api-v1 | 105 | 20 | `ServerPlayerEvents`/`ServerLivingEntityEvents`/`ServerEntityLevelChangeEvents` `<clinit>`s, registers listeners | events only |
| `attachment/sync/AttachmentSync#onInitialize` | data-attachment-api-v1 | 179 | 109 | `AttachmentChange.<clinit>` reads a property (`System.getProperty`, read only); `PayloadTypeRegistry#register`/`registerLarge`; global receivers (`GlobalReceiverRegistry`, gap 2) | payload and receiver registration is in-memory maps; gap 2 closed by the mod scan |
| `dimension/DimensionModificationImpl#onInitialize` | dimensions-v1 | 99 | 18 | registers one listener | events only |
| `event/interaction/InteractionEventsRouter#onInitialize` | events-interaction-v0 | 95 | 19 | registers listeners | events only |
| `event/lifecycle/LifecycleEventsImpl#onInitialize` | lifecycle-events-v1 | 99 | 19 | registers listeners | events only |
| `lookup/ApiLookupImpl#onInitialize` | api-lookup-api-v1 | 99 | 18 | registers one listener | events only |
| `menu/Networking#onInitialize` | menu-api-v1 | 98 | 96 | `PayloadTypeRegistry#register`; iterates `BuiltInRegistries.MENU`; `ExtendedMenuType#getStreamCodec`; `RegistryEntryAddedCallback.event` → `ListenableRegistry` (gap 1) | registry reads and in-memory registration; mod `getStreamCodec` closed by the mod scan; gap 1 resolved |
| `networking/CommonPacketsImpl#init` | networking-api-v1 | 149 | 100 | `CommonRegisterPayload`/`CommonVersionPayload` codecs; payload and receiver registration (gap 2) | codec construction and maps; gap 2 closed by the mod scan |
| `networking/NetworkingImpl#init` | networking-api-v1 | 39 | 78 | `PayloadTypeRegistry#register` | maps only |
| `particle/ExtendedBlockParticleOptionSync#onInitialize` | particles-v1 | 127 | 94 | payload registration, one listener | maps and events |
| `recipe/ingredient/CustomIngredientInit#onInitialize` | recipe-api-v1 | 57 | 85 | builds the built-in ingredient serializers' `MapCodec`s/`StreamCodec`s; `CustomIngredientImpl#registerSerializer` | codec construction, one map |
| `recipe/ingredient/CustomIngredientSync#onInitialize` | recipe-api-v1 | 153 | 100 | payload and receiver registration (gap 2), listeners | maps and events; gap 2 closed by the mod scan |
| `recipe/sync/RecipeSyncImpl#onInitialize` | recipe-api-v1 | 171 | 100 | `ClientboundRecipeSyncPayload` codec, `registerLarge`, phase ordering, receivers (gap 2) | maps and events; gap 2 closed by the mod scan |
| `registry/sync/FabricRegistryInit#onInitialize` | registry-sync-v0 | 158 | 108 | `RegistryAttributeHolder#addAttribute` on built-in registries; registry-sync payloads; receivers (gap 2) | in-memory attribute sets; gap 2 closed by the mod scan |
| `resource/conditions/ResourceConditionsImpl#onInitialize` | resource-conditions-api-v1 | 67 | 21 | `ResourceConditions#register` of the built-in condition types (codecs, `Optionull#mapOrElse`) | codec construction, one map |
| `tag/TagInit#onInitialize` | tag-api-v1 | 31 | 11 | `ResourceLoader#registerReloadListener` | records the listener; it runs at reload, not here |
| `tag/convention/v2/TranslationConventionLogWarnings#onInitialize` | convention-tags-v2 | 106 | 19 | `System.getProperty("fabric-tag-conventions-v2.missingTagTranslationWarning", …)` (read), one listener | property read and events |

The core tiers' flagged JDK calls, all members together, are:

- `System#getProperty`, which reads;
- reflection and `MethodHandle` calls on Fabric API's own invoker classes;
- `ExecutorService#execute` (the upgrade task above);
- `Function`/`Supplier`/`BiConsumer` lambdas, all resolved to Fabric API or Minecraft code in
  the closure;
- `Path.of`/`Path#resolve`, which are path arithmetic;
- the guarded `Files.createDirectories`/`Files.write` in `dump`.

## Regression tests and interpretation

`crates/decaf-hotspot/scripts/gate_fabric_api_audit.sh` runs the real launches in arcbox. It leaves
out two tests by name, because they need the overlay built from the client jar (`shims.md`), which
stays local.

To run them by hand, start from `crates/decaf-hotspot` with the runtime compiled, the pinned resolver class path,
`DECAF_FABRIC_API_JAR`, `DECAF_MODMETA_SHIMS` and `DECAF_FABRIC_CP` set as for the real
launch. Explicit ignored tests fail on missing inputs. The client tests also need
`DECAF_FABRIC_LOADER_JAR`, `DECAF_CLIENT_MODS` and `DECAF_LATTICE_JAR`.

```
unset DECAF_AUDIT_MINIMAL_CP
unshare -rn env -u RUSTC_WRAPPER cargo test --offline --lib loader::fabric::
unshare -rn env -u RUSTC_WRAPPER cargo test --offline --lib fabric_api_audit -- --include-ignored
unshare -rn env -u RUSTC_WRAPPER cargo test --offline --test fabric_api_audit -- --ignored --test-threads=1
```

The baseline checks all 17 counts and exactly eleven vetoes. An early probe sorts between
lookup and biome. A counted System writer supplies a prior-unknown control.

Every launch with Fabric API opens with the file root unknown, so the early probe's file read is
counted too. Real Fabric API has callbacks in `Bootstrap.bootStrap()`, which Decaf doesn't run.
Four of them hook the end of a game class initializer that the bootstrap reaches, and each marks the
root, because it reaches game members a Mixin may hook. The tests check those four:

- `BlocksMixin#initShapeCache` is counted. It registers a listener that every later block registration
  runs (`BlockState.initCache()` on each new state), and Decaf doesn't run that listener.
- `EntityDataSerializersMixin#storeVanillaHandlers`, `IngredientMixin#injectCodec` and
  `TheEndBiomeSourceMixin#modifyCodec` are not counted. They change only what is counted where a mod
  reads it (fabric.md, the selected bootstrap pass; `src/loader/bootstrap_unobservable.rs`).

The report's cause names `TheEndBiomeSourceMixin#clearLookup`. That is the first callback Decaf's
pass counts, not the first the game runs: it hooks `TheEndBiomeSource.create`, which a production
server first calls when it decodes world presets, after the `main` entrypoints. A config plugin's
counted write comes before all of these, because Fabric selects Mixins before the bootstrap.

What the audit decides shows in the ladder (`--fabric-epoch-ladder`): the first entrypoint that
tries to set the epoch. A vetoed lookup entry is that entrypoint. An exempt one makes no attempt.

Separate cases cover a duplicate class, a second declaration, a server method declaration,
repeated stages, a client and server without the weaver, a plugin with no applying mixins,
a targeting mixin, escape alone, set, set then remove via an alias, and repacking the outer
jar. The property probe asks for class loading. A parent shim need not initialize the real
factory. The test establishes conservative history handling and makes no dump-write claim.
The embedder fixture retains old loaders across alternating plain launches, with one woven
launch per JVM, and replaces a prepared root in an independent process.

The full-library baseline expects `DynamicRegistries.register` as the first entrypoint
attempt. The deliberately repeated `main,main` control invokes each of the 17 audited members twice. All 34 calls
count and take the ordinary epoch path. There is exactly one initializer failure.
In the pinned biome module (SHA-256 `defe40b4…9d74`), `BiomeModifiersImpl` registers
`fabric:add_features` first. Its `registerType` calls `TYPES.putIfAbsent` and throws
`IllegalArgumentException` at line 49 on a duplicate. The test checks that exact report
on the full class path. Single-main launches still require zero failures.

For the embedder control, standalone r20 runs the woven launch first. On a separate
minimal-library reproduction with the same pair of patches, running the woven launch
after four plain launches stalled in refusal logging during `ModProtocolInit`. The
HotSpot bridge lifecycle correction belongs to the integration branch. Verify each order
in a fresh JVM there, with one woven launch and four plain launches alternating escaped
and unescaped property tables. Keep the loader references live and rerun the changed-root
child for each order. The standalone result only covers the woven-first order.

When testing without the Mojang libraries, set `DECAF_AUDIT_MINIMAL_CP=1` explicitly. This
requires `Identifier.CODEC` as the first entrypoint attempt and the two known failures in biome
and mod protocol (missing codec answer and Brigadier). It cannot establish a full-library
launch. In either setting the property case requires lookup as the first entrypoint attempt.

On `7e7bd8fe1` the codec model covers `ExtraCodecs#idResolverCodec`, the previous suspect
in `BiomeModifiersImpl`. The first recorded transition in 14 of the 29 standalone traces
was `DynamicRegistries#register(ResourceKey, Codec)`. That call is outside this audit.
The [stricter server-prefix check](scale.md#standalone-r20-after-the-mixin-and-fabric-api-corrections)
moves those 14 back to lookup. No launch in the original 20-mod group kept file
state known throughout.

### Integration with the calls property model

On the combined tree a plugin setting the protected dump key records
`java/util/Properties#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object; Other`
as the cause of the root mark the launch opens with. The setter counts once. Removal
through a retained Map alias also counts once. The plugin discards those results, since consuming a placeholder
would stop the launch before the audited entries. The real-input fixture checks each
of the 17 entries and the later `Files.exists` count. A separate test forces
`CombinedInvokerFactory` to initialize after the write. Its tainted String read
refuses before alias removal or entrypoint dispatch.

An escape alone vetoes from `ApiLookupImpl`. With a subsequent null reset, the
process trace starts earlier with `System#setProperties` at tier `Pure` during
config-plugin analysis. The loader restores file state after that pass. The JNI
control verifies that the Java reset itself adds no count, the overlay returns
`UNSET`, and the escape still vetoes. The repacked
jar remains a separate provenance failure. The prepared-launch fixture keeps old
loaders live while testing both orders and a root replaced after preparation.

In the combined scan, 20 of 37 file cases first recorded the same
`DynamicRegistries#register` call (12 failed contributions and 8 with counts only).
Fabric API alone also recorded it first. The 20 are a subset of the 37. Before changing
its treatment, the realpack and game-model work needs to establish how registration
uses the registry and codec, which callbacks can run and whether any can change files.
The first transition in a process can occur before the loader restores the file state
after config-plugin analysis. It does not by itself prove what caused a later file stop.
The full 198-mod launch stops during Mixin selection, before this audit runs.
