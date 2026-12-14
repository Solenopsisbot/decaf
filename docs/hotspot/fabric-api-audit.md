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

r20 audits those 17 members over the real code: Fabric API 0.168.0+26.3 and the Minecraft 26.3
server. Each one is **file-inert** when the conditions below hold. When they hold, the call is
still counted (Decaf still has no answer for what it did), but it does not set the epoch. When any
condition fails, the call counts exactly as before.

**File-inert** means: no write, create, delete, rename or attribute change on any path a mod can
see. Reads of jar or class-file bytes are allowed. Logging is not a file write in Decaf: slf4j and
log4j are the TAINT family (docs/hotspot/sandbox.md).

The pieces:

| What | Where |
| --- | --- |
| The analysis | `tools/fabric_api_audit.py` |
| The measured pre-init class set | `tools/trace_fabric_preinit_classes.py` → `crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt` (3057 classes) |
| The data the runtime checks | `crates/decaf-hotspot/data/fabric-api-audit.json` (generated; members, closures, callback tier, pins, mod-scan rules) |
| Every member's closure, flags and open sites | `docs/hotspot/fabric-api-audit-closures.md` (generated) |
| The runtime gate | `crates/decaf-hotspot/src/fabric_api_audit.rs`, `sandbox.rs` (`countAudited`), `Entrypoints.java`, `Models.propertyPresent`, `Configs.auditRow`, `MixinWeaver.auditRows` |
| Tests | unit tests in `fabric_api_audit.rs`; the real launch `tests/fabric_api_audit.rs` (`#[ignore]`, `fabric_runes`'s inputs) |

Regenerate the data and the closures report with:

```
python3 -I tools/fabric_api_audit.py --fabric-api fabric-api-0.168.0+26.3.jar \
  --server server-26.3.jar --preinit crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt \
  --facts <shim release>/facts.txt --out /tmp/audit.json \
  --data crates/decaf-hotspot/data/fabric-api-audit.json \
  --report docs/hotspot/fabric-api-audit-closures.md
```

The server jar is the bundled `META-INF/versions/26.3/server-26.3.jar` (SHA-256 recorded in the
data as `minecraft_server_sha256`).

## The conditions

Every one must hold, or the entry does not apply (`fabric_api_audit::decide`, checked in this
order; the first failure is the reason `DECAF_FABRIC_API_AUDIT_LOG=1` prints on stderr).

1. **Exact member.** Owner, name and descriptor match one of the 17 audited members.
2. **Pinned inputs.** At plan time (`fabric_api_audit::pins`), every launch jar whose mod id is
   `fabric-api` or one of the 45 audited modules hashes to the audited SHA-256. The outer jar is
   `74a96ced…f94f`, and each nested module has its own entry. A launch without the outer
   `fabric-api` jar fails this condition. At decision time, the shim facts' `# decaf-shims 1`
   digest is the audited `c7d02f8d…44cd` (Fabric shim release `fdcd7c055`). The unit test
   `pins_are_the_audited_inputs` fails if either pin changes. A new Fabric API version, or a new
   shim release, needs a new audit. Re-auditing on `fdcd7c055` (it replaced `70d9b323f`, whose
   digest `a38186c5…a436` the runtime now refuses as a stale surface) changed only this digest:
   the members, the callback tier and the closures report are identical.
3. **No dump property.** `fabric.event.dumpInvokers` is unset in the launch's own property
   state at the moment of the call (`Models.propertyPresent`). That state is the host's launch
   properties plus every `System.getProperties()` copy a mod loader handed out, because a mod can
   change its copy without a counted call. The host JVM's own properties are not consulted. Also,
   no `System#setProperty`, `#clearProperty` or `#setProperties` may have been counted earlier in
   the session (`Session::note_counted`). The calls lane's `setProperty` overlay (calls-r3) will
   replace that half with the overlay's state.
4. **No mixin into the closure.** Java hands over one row per mixin that applies in the launch,
   listed or plugin-added and kept or dropped (`Weaving.auditRows`). The rows are
   `mod id, mixin, targets, method names`, where the names are those the injectors select plus
   the methods the mixin declares. Fabric API's own modules are exempt, because the audit already
   follows their injectors and the pins fix them. Any other row fails the condition when:
   - it targets a class in the member's closure;
   - it touches `hashCode`, `equals`, `toString` or `compareTo` anywhere (see "callback tier");
   - it touches a method the callback tier reaches in its target;
   - its targets are unreadable (`?`), or an injector's selector is not a plain name (`*`)
     on a target the callback tier reaches.

   If the launch's mixins are unknown (the weaver did not start, or failed), the condition
   fails.
5. **No mod reaches an open site.** Every non-Fabric-API launch jar is scanned (`scan_mods`). A
   class that declares `getStreamCodec()Lnet/minecraft/network/codec/StreamCodec;`, constructs a
   network addon or a packet listener class, or calls `GlobalReceiverRegistry#startSession`
   fails the condition. So does a class file the scan cannot read. See "Open sites" below.

## Method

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
  objects are live, so they count as instantiated.
- **Lambdas.** An `invokedynamic` lambda is matched to calls of its interface method name, or to
  the library interface it is handed to.
- **Fabric API's mixins.** A mixin's members merge into its targets. An injector handler is
  reached only when the method its selector names is reached. Overwrites, `<init>` and `<clinit>`
  merge. An `@Invoker` maps to its target method. A mixin's interfaces become its targets'
  interfaces. Mixin classes are never initialized themselves.
- **Two tiers.** The **core** tier is what the member's own code reaches. The **callback** tier
  is everything the JDK may call back on any instantiated object: `hashCode`, `equals`,
  `toString`, `compareTo` (a `HashMap` key, a string concatenation). The callback tier is huge
  (2716 methods over 962 classes, the union over all members) because it includes every record
  and enum Minecraft has made by then. Its file calls are reads only: `ModNioPackResources`
  namespaces and the `LanguageMixin` resource reads, reached through `Enchantment#toString` →
  `Language.loadDefault`. That chain is absurd, but it is reads in any case. Condition 4 keeps
  mods out of both tiers. A mod mixin that adds or injects into any of the four callback names
  fails it, whatever it targets.
- **The closure class set** (what condition 4 checks) has three parts: the classes whose code
  the core runs; the receiver classes of its dispatches; and the owners of the static fields the
  core reads (`getstatic`). Field-only access to an instance field does not add a class.

## The one file write: `CombinedInvokerFactory#dump`

Across all 17 core closures and the whole callback tier, the only mutating file calls are
`Files.createDirectories` and `Files.write` in `CombinedInvokerFactory#dump([BLjava/lang/String;)V`
(fabric-api-base). Every member reaches it, through event registration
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

So with the property unset, `dump` never runs: condition 3. `dump` itself is the only method that
reads `DUMP_DIR` without the guard (`dump@0`), and it has no other callers.

**The invoker-rebuild executor.** `ArrayBackedEvent.UPGRADES` is a daemon `ExecutorService` set
in `ArrayBackedEvent.<clinit>`. Its only task is `lambda$scheduleUpgrade$0([Ljava/lang/Object;
…CombinedInvokerFactory;)V`, which:

1. returns if the handler array changed;
2. calls `CombinedInvokerFactory#generateUnrolled`, which builds class bytes with
   `java.lang.classfile` and defines them through a `MethodHandles.Lookup` (no file);
3. installs the result under the event's lock.

Its file behaviour is exactly `generateUnrolled`'s: inert without the property. The audit keeps
it in the core tier, so the task is covered by condition 4 as well.

## The two gaps the go-ahead named

**`ListenableRegistry#fabric_getAddObjectEvent`** (reached from
`RegistryEntryAddedCallback.event`, in `menu/Networking`). `ListenableRegistry` is an interface
that Fabric API's `MappedRegistryMixin` implements on `MappedRegistry`. The audit merges the
mixin into its target, so the call resolves to the mixin's plain getter of the
`fabric_addObjectEvent` field, which `MappedRegistryMixin`'s `<init>` merge creates with
`EventFactory.createArrayBacked`. Resolved: it is inside the closure, and `MappedRegistry` is a
closure class, so a mod mixin into it fails condition 4.

**`AbstractNetworkAddon#registerChannel`** (reached from
`GlobalReceiverRegistry#handleRegistration`, in every member that registers a global receiver).
`handleRegistration` iterates `trackedAddons`. Only `GlobalReceiverRegistry#startSession` adds
to it, and `startSession` is called only from `AbstractNetworkAddon`'s own methods. Addons are
constructed only in Fabric API's packet-listener mixins: the constructors of vanilla
`ServerGamePacketListenerImpl`, `ServerConfigurationPacketListenerImpl`,
`ServerLoginPacketListenerImpl` and the client listeners. None of those exist before the server
does, so at entrypoint time the set is empty and the loop body does not run. A mod could break
that by constructing a listener or an addon, or by calling `startSession`. Condition 5 scans for
those (`mod_scan.constructs`, `mod_scan.calls`). Resolved under condition 5.

## Open sites

An open site is a call whose receiver the closure did not create (the generated report lists
them per member). Most are Fabric API objects made in pre-init: the `Event`s in Fabric API's
static fields, `PayloadTypeRegistryImpl`'s instances, Minecraft's `StreamCodec`s. RTA covers
those, because their classes are in the measured instantiated set. Mod objects are not in that
set, so each site where a mod object could be the receiver was checked by hand:

- `menu/Networking#onInitialize` iterates `BuiltInRegistries.MENU` and calls
  `ExtendedMenuType#getStreamCodec()` on each entry that is an `ExtendedMenuType`. That entry
  can be a mod's, registered by an earlier entrypoint, and `getStreamCodec` is not final.
  Condition 5 fails the launch if any mod class declares `getStreamCodec()` with that
  descriptor.
- `MappedRegistry#getKey` uses `byValue`, an `IdentityHashMap`, so it calls no `hashCode` or
  `equals` on a mod's object. `iterator()` maps `Holder$Reference#value`, which is a plain field
  read.
- `Event#register` receivers are the `ArrayBackedEvent`s of Fabric API's own static fields.
- No core path fires an event: the core never calls `Event#invoker`, nor `MappedRegistry#register`
  (which would fire `RegistryEntryAddedCallback`). So no listener a mod registered runs inside
  these members.

## The members

All 17 share the event machinery above (`EventFactory`, `ArrayBackedEvent`, `StableInvoker`,
`CombinedInvokerFactory`, `NodeSorting`). Its flags are the reflection and `MethodHandle` calls
of invoker generation, `Array.newInstance`, `ExecutorService#execute` (the upgrade task), the
`DUMP_DIR` read of `System.getProperty`, and the guarded `dump`. The table lists what each member
adds. "Core" is the number of core methods; "classes" is the size of the class set condition 4
checks. Every member's full core method list, flags and open sites are in
`fabric-api-audit-closures.md`.

| Member | Module | Core | Classes | Beyond the event machinery | Why inert |
| --- | --- | --- | --- | --- | --- |
| `attachment/AttachmentEntrypoint#onInitialize` | data-attachment-api-v1 | 105 | 20 | `ServerPlayerEvents`/`ServerLivingEntityEvents`/`ServerEntityLevelChangeEvents` `<clinit>`s, registers listeners | events only |
| `attachment/sync/AttachmentSync#onInitialize` | data-attachment-api-v1 | 179 | 109 | `AttachmentChange.<clinit>` reads a property (`System.getProperty`, read only); `PayloadTypeRegistry#register`/`registerLarge`; global receivers (`GlobalReceiverRegistry`, gap 2) | payload and receiver registration is in-memory maps; gap 2 closed by condition 5 |
| `dimension/DimensionModificationImpl#onInitialize` | dimensions-v1 | 99 | 18 | registers one listener | events only |
| `event/interaction/InteractionEventsRouter#onInitialize` | events-interaction-v0 | 95 | 19 | registers listeners | events only |
| `event/lifecycle/LifecycleEventsImpl#onInitialize` | lifecycle-events-v1 | 99 | 19 | registers listeners | events only |
| `lookup/ApiLookupImpl#onInitialize` | api-lookup-api-v1 | 99 | 18 | registers one listener | events only |
| `menu/Networking#onInitialize` | menu-api-v1 | 98 | 96 | `PayloadTypeRegistry#register`; iterates `BuiltInRegistries.MENU`; `ExtendedMenuType#getStreamCodec`; `RegistryEntryAddedCallback.event` → `ListenableRegistry` (gap 1) | registry reads and in-memory registration; mod `getStreamCodec` closed by condition 5; gap 1 resolved |
| `networking/CommonPacketsImpl#init` | networking-api-v1 | 149 | 100 | `CommonRegisterPayload`/`CommonVersionPayload` codecs; payload and receiver registration (gap 2) | codec construction and maps; gap 2 closed by condition 5 |
| `networking/NetworkingImpl#init` | networking-api-v1 | 39 | 78 | `PayloadTypeRegistry#register` | maps only |
| `particle/ExtendedBlockParticleOptionSync#onInitialize` | particles-v1 | 127 | 94 | payload registration, one listener | maps and events |
| `recipe/ingredient/CustomIngredientInit#onInitialize` | recipe-api-v1 | 57 | 85 | builds the built-in ingredient serializers' `MapCodec`s/`StreamCodec`s; `CustomIngredientImpl#registerSerializer` | codec construction, one map |
| `recipe/ingredient/CustomIngredientSync#onInitialize` | recipe-api-v1 | 153 | 100 | payload and receiver registration (gap 2), listeners | maps and events; gap 2 closed by condition 5 |
| `recipe/sync/RecipeSyncImpl#onInitialize` | recipe-api-v1 | 171 | 100 | `ClientboundRecipeSyncPayload` codec, `registerLarge`, phase ordering, receivers (gap 2) | maps and events; gap 2 closed by condition 5 |
| `registry/sync/FabricRegistryInit#onInitialize` | registry-sync-v0 | 158 | 108 | `RegistryAttributeHolder#addAttribute` on built-in registries; registry-sync payloads; receivers (gap 2) | in-memory attribute sets; gap 2 closed by condition 5 |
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

## What it does to the epoch

The audit can prevent a specific count from setting the epoch. It never clears an earlier
epoch. A later call can still mark file state unknown. The real-launch test checks that
all 17 members count and that none of them sets the baseline epoch. It does not require
a particular later setter.

On `7e7bd8fe1` the codec model covers `ExtraCodecs#idResolverCodec`, the previous suspect
in `BiomeModifiersImpl`. The first recorded transition in 14 of the 29 standalone traces
is now `DynamicRegistries#register(ResourceKey, Codec)`. That call is outside this audit.
No launch in the original 20-mod group kept file state known throughout.

### Integration with the calls property model

The separate combined build `547819cae` on 2026-12-14 changed the first transition in the
real-input fixture's dump-property case. On standalone r20 the plugin changes its properties
copy and the first transition is `ApiLookupImpl#onInitialize`. With calls r4, the plugin's
`java/util/Properties#setProperty(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;`
already counts once and sets the epoch. The combined run passed the baseline and mixin
cases and checked that all 17 property-case entries counted with the epoch. Its
`Files#exists` probe counted once. The first-event assertion at
`tests/fabric_api_audit.rs:412` then failed, so that run never exercised the repacked jar.

Keep the earlier property count. When integrating, assert that exact first event on the
combined tree and rerun through the repacked-jar case. Standalone r20 retains its own
assertions. The integrated property check must require a known-unset overlay value as
well as the host-model check. A set or unknown value prevents the exemption.

In the combined scan, 20 of 37 file cases first recorded the same
`DynamicRegistries#register` call (12 failed contributions and 8 with counts only).
Fabric API alone also recorded it first. The 20 are a subset of the 37. Before changing
its treatment, the realpack and game-model work needs to establish how registration
uses the registry and codec, which callbacks can run and whether any can change files.
The first transition in a process can occur before the loader restores the file state
after config-plugin analysis. It does not by itself prove what caused a later file stop.
The full 198-mod launch stops during Mixin selection, before this audit runs.

## Residual assumptions

- **Fabric API's own mixins are the audited ones.** The exemption in condition 4 rests on the
  pins in condition 2.
- **Mods are not in the instantiated set.** Mod objects reach the core only at the open sites
  above, which were checked by hand. A new open site means a new audit, which a new Fabric API
  version forces anyway.
- **The property is checked at the call.** `CombinedInvokerFactory.<clinit>` reads it once. A
  mod could set it through its `getProperties()` copy, let something initialize
  `CombinedInvokerFactory`, and remove it again through the same copy (`Properties#remove`, which
  is not counted) before the entrypoint. Decaf would then see it unset. On a real launch
  `CombinedInvokerFactory` would then dump invokers, but only when an event with that
  factory gets its handlers upgraded. The calls-r3 overlay can record "ever set" and close this.
- **The pre-init set is measured, not derived.** It is pinned to the jars in its header
  (`fabric-api-preinit-26.3.txt`). A different Minecraft or Loader version needs a new trace.
