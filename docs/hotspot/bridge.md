# HotSpot bridge

A shim embeds a signed Java `int` route ID. Rust checks every member's descriptor when it installs the route table, and resolves a member's argument and result shapes the first time its ID is called ("The route table at pack scale", below). The native receives an ID, reads the linked entry by index, and calls Decaf with the original member and decoded operands.

The bridge's rule is Decaf's: every answer is exactly what the interpreter gives, or the call is counted. A refusal is counted too. Nothing below guesses.

## Session

One bridge session serves one JVM owner thread. The CLI's driver opens it with `bridge::scope`, which registers the natives, admits the calling thread, runs the command's Java work, and then closes admission, releases the state and stops Java's reaper on the attached owner. Native methods stay registered, so a Java shutdown hook that calls one receives a counted `Refused`.

```rust
let state = State::try_new(host, facts)?.with_routes(routes)?;
bridge::scope(&mut env, |env| {
    let _installation = bridge::try_install(state)?;
    run_mods(env)
})?;
```

Three more entry points serve an embedder that drives Java itself, as H6's sandbox fixture does:

- `bridge::register(env)` registers the natives and admits the calling thread. The thread stays admitted.
- `bridge::install(state)` opens a session and returns an `Installation`. Dropping it closes the session on the thread that opened it, which must be attached to HotSpot.
- `bridge::with(|state| …)` borrows the state from Rust on an admitted thread.

`State::new` is for a route table known to be well formed. A table read from a file goes through `State::try_new`.

The state's backend is reached as the state's own, so the loader, the sandbox and the parity report read `s.host`, `s.host_calls` and the rest unchanged.

### Reinstalling on the same attachment

Keep one `bridge::scope` open across sequential installations. Drop each
`Installation` before calling `try_install` again, even after moving its host
out with `close_with_host`. The old guard owns the bridge state until drop.
The next installation resets handle generations and dispatch identity. A
non-null handle for a retained object gets a new ID. Ending the scope calls
`Bridge.shutdown`, which permanently stops the Java handle reaper. Opening a
second scope in that JVM does not restore a usable handle table.

Stage 1 leaves mod starts gated. Its trusted supervision tests run real workers.
At finish, new submissions close and the supervisor drains registered tasks and
checks for JDK idle parks or clean worker exit. It classifies raw threads without
waiting for their exit. Only a mod-observed untimed join can establish that
edge. An unobserved task is charged to its submitter. A worker blocked in a queue
callback is charged to its pool owner. For a terminated worker, the supervisor
compares its own counts and refusals at normal return from the pool runnable
and after termination. The pool retains numeric identities and exit evidence
through classification even if the JVM collects the worker. New factory
effects invalidate the marker and incur a pool-owner charge. Effects imported
by observing an already completed task are excluded.

The trusted submit and async hooks retain factory results until the submitting
call returns. Shutdown can abandon a worker even when submission returns
a pending future. The hooks discard a provisional registration only after
checking that the same thread is still NEW. The submitter must still observe
the future, even after cancellation. A started worker with no return marker
still prevents reuse. Only synchronous factory calls within a submission
have this rollback. A direct `prestartCoreThread()` racing `shutdownNow()`
has no submission frame and can still conservatively block reuse.

A tagged factory worker can use the count, refusal and console natives or
observe a future before entering the pool runnable. Its first such operation
binds the original session and pool owner by thread identity. Poll checks,
inherited observations and result imports use that identity from the first
context lookup. A foreign thread without a tag cannot read or modify
dispatch's observation state.

Queues must be physically empty, including cancelled entries. A custom queue
or a queue with a potentially contended lock is queried on a daemon under
the shared deadline. A failed or blocked query cannot certify reuse. Once
the budget expires, no further queue helper is started. A worker leaving
a timed park may still prove clean exit within that same budget. This is
a snapshot and assumes a truthful queue implementation. Fork/join counts
are the JDK's estimates. The supervisor also checks worker parks and joins.

The trusted future hooks distinguish manual completion from completion by the
underlying function. An untimed wait for a manually completed stage imports
neither the function's effects nor the effects of its inputs. The hooks reject
`completeAsync`, `obtrudeValue` and `obtrudeException` with
`UnsupportedOperationException`. Real asynchronous mod starts remain gated.

The embedder shares its launch deadline with both drain and teardown. A standalone
launch with no deadline gives those two steps one second together. A surviving
worker, an unobserved task or an uncertified shutdown prevents JVM reuse, even
if the worker exits later. Native admission closes before VM destruction waits
for the last in-flight callback.

Dispatch waits for shutdown through a private latch. A queue callback holding
the teardown thread's monitor cannot prevent that wait from expiring. A rename
takes the target monitor before updating session metadata and rechecks the
binding. On a poisoned JVM, restoring the host's Java thread name is best effort.
If a survivor holds the monitor for over 50 ms or half the remaining budget,
whichever is shorter, close cancels the pending rename and proceeds.

The CLI and `FabricStart` take the worker failure list under the same lock as
the host report. A refusal logged by its constructor is charged once. A
placeholder diagnostic remains visible to stage guards and adds no second
charge. Tagged callbacks after the cutoff report to the originating ledger.
Through the post-teardown snapshot, each late event adds one unknown call
and one failure per attributed owner. CLI, facts and embedded reports use the
same count key. A launch with a successful stage and a late failure becomes
partial unless the report was already refused. Later events remain in the
durable ledger and cannot amend an already returned report. A raw runner
starting its body after close can still bind to that ledger for reporting.
Model access requires the matching active session and an unsealed report.
If sealing wins a race with a tagged count, the native records the original
member in the late ledger. A request for a result then raises an already
counted refusal. In the CLI only workers in pools selected for shutdown
produce teardown diagnostics. Raw survivors and skipped pools still report
late events. Multi-session teardown treats the entire shutdown interval as
diagnostic. Production teardown shuts down pools and drains native calls.
It does not interrupt raw survivors. The embedded interval test injects an
interrupt into its own waiting raw thread to check diagnostic filtering.

The Fabric CLI sends owned JSON to the process main thread before the JVM
owner detaches. Detach may need the dispatch thread's public monitor. Once
the output is flushed, the main thread waits at most five seconds for detach
before exiting with status 124. Only the JVM owner handles JNI references,
detaches, and then invokes bounded VM destruction. This process-level fallback
does not cover an embedder's own detach or a blocked output stream.

### Native admission and unwind handling

A native is answered on a thread the bridge admitted. A Java-managed thread without admission, or a call after the session closed, raises a counted `Refused` and counts in `outside_context_refusals`. The sandbox's natives give the same answer. Mod code can reach one from a thread the bridge did not admit, such as a JDK thread running a callback. The bridge used to fail there with an uncounted `InternalError`; the call is now refused and counted once, in `outside_context_refusals` (or `reentrant_refusals` for a call that came back while the state was borrowed). The `Refused` it throws is marked as already counted, so its constructor does not list it again with the bridge's refusals; the CLI's verdict, the NeoForge census and `embed::take_host` add those counters to the refusals, and before this round they counted a foreign thread's refusal twice. The Java reaper can only release handles, and Rust verifies that the caller is the reaper before inspecting the slab. The registered JNI callbacks use H1's `decaf_hotspot::native::boundary` for worker admission and panic handling, including the benchmark's `BridgeProbe.upcallLoop`. The sole exception is `Carriers.factsEpoch`, which only loads an atomic counter and touches neither JNI nor the session. Inside the boundary a Rust panic becomes an `InternalError` unless a Java exception is already pending.

The session lock serializes calls from attached threads and drains in-flight work at shutdown. The owner holds it for the whole of each native call, a model call included, and the reaper waits on it for every handle it releases. A waiter spins for about a microsecond, which catches the gap between two short calls, and then parks until the holder releases the lock. It used to spin and yield for as long as the holder held it, which burned up to a core during long host calls (H9, `scale.md` item 9). The uncontended path is still an exchange to take the lock and a plain store to release it, plus one relaxed load of the parked-waiter count. Because that load is not ordered after the store, a release can miss a waiter that is parking at that instant, so a parked waiter also wakes every millisecond and looks again: a missed wakeup costs it at most that, never the lock. `std::Mutex` was not used: its release is a second atomic exchange, and an uncontended lock and unlock measured 16 ns with it against about 5 ns here.

### Refusals

`decaf.rt.Refused` logs itself when Java constructs it, through `Boundary.logRefusal` and `bridge::log_refusal`. A refusal thrown by rewritten mod code is therefore counted like one from a native. Because of that, the bridge builds every exception after it releases the state: the constructor's native must find the lock free.

A counted reference result is not counted twice. When the host counts a call and answers `null`, that one exception is marked as already counted and its constructor does not log.

Since main's #705 the session's host answers a counted reference call with its placeholder, `HostKind::UnknownValue`, whose key names the call. The interpreter lets a mod store, pass and return it and refuses its first use. The bridge hands Java an object that does the same ("Placeholders" below). Every refusal of a placeholder reads `<site>: unknown value from counted host call <owner#name descriptor> was used`, the interpreter's `UnknownValueUsed` text after the site, which is what H8's harness matches a #705 stop by. The call was counted when it returned, so a placeholder's refusal is not logged as a second count.

Every refusal raised to Java, counted or not, also goes into the session's `raised` log, in order. `Boundary.refusalCount` and `refusalAt` read that log, and so do the stage guards built on them: `Boundary.stageGuard`, Fabric's `Entrypoints.invoke`, `Driver.fabric` and the Mixin weaver. A mod that catches a refusal (`try { spec.name(); } catch (Throwable t) {}`) therefore still fails its stage, as the interpreter stops there. The verdict's count reads `refusals`, which holds only the refusals the host has not already counted, so a refusal is never counted twice. Java logs a use refusal through `Boundary.logRaised` (`Refused.alreadyCounted`), and a native's already-counted refusal is marked by `ALREADY_COUNTED`; both reach `raised` but not `refusals`.

Model errors go through `hotspot_api::classify`: only a Java exception the model threw reaches the mod as one, and the use of a placeholder (`UnknownValueUsed`) is a refusal.

### Placeholders

The README's decision ("counted placeholders on HotSpot", 2026-12-04), as built. `encode_value` is the one place host values go out to Java, and a placeholder goes through `encode_placeholder`, by the type the route declares:

| Declared type | What Java gets |
|---|---|
| An interface, an abstract class, `Object`, a non-final shim class | A generated `decaf.rt.placeholder.<binary name>$$Placeholder` that implements or extends the type and the marker `decaf.rt.Placeholder`. Every method it can override, `toString`, `hashCode` and `equals` included, throws the refusal, with the method as the site. It is allocated with `Unsafe.allocateInstance`, so no constructor runs, the shim's or a superclass's. A shim class is initialized first. |
| The sealed `Holder` interface on pinned Fabric 26.3 | A generated placeholder extends its permitted, non-final `Holder.Reference` shim. This requires matching facts, routes, parent-loaded class bytes and enabled placeholder guards. Its methods refuse observation and its host value remains the original counted unknown. The session retains one placeholder per counted public static final `Holder` field on the six verified owners (222 eligible declarations). Results of method calls stay weak. No registry key, binding or decoration is inferred. Other sealed interfaces still refuse at return. |
| A final shim class | The shim class itself, allocated without its constructor. It cannot implement the marker, so `Placeholders` marks it in a weak identity table instead. `Placeholders.isPlaceholder` answers for both kinds. |
| `String`, a box, an array, a primitive, an enum, a final or sealed JDK or library class, any other concrete non-shim class | No placeholder: the call refuses at return (`Fail::Placeholder`, site `encoding an answer`), as before. |
| A non-shim interface or abstract class with an instance field anywhere above it, a final or package-private method, or that is not public, hidden, or in a package its module does not export | The same: an unconstructed object would answer from default fields, or a method could not be overridden to refuse. `URLConnection` and `Process` are two. |

`decaf.rt.Placeholders` (`java/decaf/rt/`) generates the classes with `java.lang.classfile`, one per declared type, cached in a `ClassValue`, each in its own small loader whose parent is the type's loader. The object carries the call's interpreter key and text in two private fields. The same placeholder crossing twice is the same Java object while it is reachable (the handle slab's reverse index), so two reads of a `static final` agree.

A read of `BlockState.CODEC`, `UUIDUtil.CODEC` or `UUIDUtil.AUTHLIB_CODEC` still counts. On the pinned Fabric surface, the bridge records the exact placeholder from the static field route in `DfuCodecs` for this loader and bridge epoch. The 26.3 oracle identified all three as distinct, non-null DFU `Codec$2` instances. The bridge can format the BlockState name through DFU. Both UUID names remain unknown.

Three methods can wrap that reference without inspecting it. `fieldOf(String)`, `optionalFieldOf(String)` and `listOf()` call the original parent DFU 10.0.21 interface defaults after verifying the class digests and receiver identity. The resulting DFU wrappers retain the same reference, including through storage and record construction. Empty lists and absent optionals can decode without using it. A conversion that reaches the counted leaf raises the producer's original refusal. Name requests also refuse unless the pinned construction is known.

The bridge runs the matching parent DFU constructors to obtain the names of `BlockState.CODEC`, `Item.CODEC`, `ParticleTypes.CODEC` and `Level.RESOURCE_KEY_CODEC`. In particular, BlockState uses two distinct registry wrappers and a dispatch on `id`. Item and DataComponentPatch share their naming objects with ItemStackTemplate. The optional stack name carries the JVM identity of the pinned ExtraCodecs wrapper. The sound holder formats its registry key and the same direct record used by SoundEvent. These names do not authorize any leaf conversions.

`SoundEvent.DIRECT_CODEC` has the same counted registration support. The [recorded Fabric 26.3 server launch](scale.md#settling-the-pack-on-vanilla) completed the BetterNether initializer. Its call to `BlockEntitiesRegistry.register` requires initialization of `NetherFurnitureBlocks`, `MaterialValues`, `WoverCodecs` and `WoverCodecs$SoundTypeData` in turn. DFU's `RecordCodecBuilder.create` immediately runs that last class's builder, which calls `fieldOf(String)` on `DIRECT_CODEC` five times. A null field would have prevented startup.

The Fabric static fields `Direction.CODEC` and `DyeColor.CODEC` retain distinct EnumCodec instances per loader. The shim inherits DFU's field and list defaults. Enum lookup, decoding and encoding remain counted. `LootTable.KEY_CODEC` and `Level.RESOURCE_KEY_CODEC` use separate ResourceKey codec names, each built by mapping the same Identifier codec.

The direct loot-condition codec can be captured in a list. The untouched parent decoder handles empty input, and a present element still reaches the counted leaf. For two more registration pairs, `DataComponentMap.CODEC` with `EMPTY` and `MapDecorationType.CODEC` with `MapDecorationTypes.TARGET_X`, the bridge checks both static results by identity within one loader and facts epoch. Both reads and `optionalFieldOf` count. Only the deferred `forGetter` capture can use its result.

The 26.3 processor list name uses a single mapped list in both alternatives, with the first nested under `processors`. The bridge retains the parent codec for that name and builds the enclosing registry-file string on each call. The color codec `ExtraCodecs.STRING_RGB_COLOR` has a stored DFU name. Its one-argument `withAlternative` method delegates to DFU, including eager formatting of the other operand. Neither name exposes the conversion functions.

The same launch also exercised `ExtraCodecs.JSON`. Hardcore Revival initializes its rules through Balm's Fabric runtime. Shogi 26.3.0.3 supplies the full factory, whose first scope registers the default effects. This initializes `ConstantEffect`, whose `RecordCodecBuilder.mapCodec` builder immediately calls `ExtraCodecs.JSON.fieldOf("value")`. On the pinned Fabric surface the bridge builds this field once using 26.3's `converter(JsonOps.INSTANCE)` construction. The two functions passed to `Codec.PASSTHROUGH.xmap` each capture the same ops object. Decoding calls `Dynamic.convert` and `getValue`, and encoding constructs a Dynamic. Validation runs through DFU with the caller's original function.

The 26.3 server and client parity runs dereferenced `FloatProviders.CODEC` in `VanillaValueProviderOracle` and `PlacementModifier.CODEC` in `VanillaPlacementOracle`. The `ItemStack` initializer stores the non-null result of DFU's `Codec.xmap` in `OPTIONAL_CODEC` at bytecode offset 139. Each read still counts. The three deferred defaults can wrap these fields. For a verified FloatProviders range and ConstantFloat default the bridge also retains a counted registration through the record getter. Attempts to decode or inspect that registration still refuse.

`ExtraCodecs.nonEmptyList` applied to `PlacementModifier.CODEC.listOf()` or `PlacedFeature.CODEC.listOf()` counts both the field read and the factory call. The exact parent `ListCodec` must contain the admitted field with bounds zero and `Integer.MAX_VALUE`. DFU's `validate` passes the same checker to both sides of `flatXmap`. The bridge keeps the resulting encoder and decoder on a fresh placeholder because the list name remains unknown. Only `fieldOf(String)` can wrap it. The placeholder refuses even an empty input, and a direct call to `validate` still has its original behavior.

An initializer can use `UUIDUtil.AUTHLIB_CODEC.listOf().xmap(to, from)` for registration. The pinned parent `ListCodec` must have the original unbounded size range and the exact admitted field as its element. DFU captures both functions before computing a name used only by `Codec$2`. The field read, the eager Codec$2 name read and the mapping count separately. The mapping returns a fresh placeholder retaining the real encoder and decoder. Only `fieldOf(String)` can wrap this result. Other receivers keep original interface dispatch.

The retained encoder can run `encodeStart(JsonOps.INSTANCE, Set.of())` if the actual from-function is the noncapturing parent Guava `Lists::newArrayList` method reference from `Set` to `List`. The bootstrap verifies its direct target and signature. The bridge checks the active field, object identities and class digests. DFU executes the original encoder and builds the JSON array. Its loop over the empty copy never asks the unknown UUID codec for an element. Other inputs, decodes, name and identity observations still refuse.

A separate `RecordCodecBuilder` path handles an unbounded list of two paired fields. A straight-line registration must call `fieldOf` twice on the same final wrapper and use the mapped result immediately for another field. The loader verifies the wrapper's defined bytecode, including its string guards, and checks that its one final capture is the bridge's admitted `BlockState.CODEC`. Its name must be formed solely by formatting that capture with constant text. Direct requests for either name still refuse. As with the UUID list, both the source and the mapping count.

The `TagEntry.CODEC` field has no registration defaults. A direct `Codec.either(first, TagEntry.CODEC).xmap(...)` may flow immediately to a write that the class tweaker already counts as mutable. The pinned parent captures the functions. The first branch must inherit both `Object.toString` and `Object.hashCode`. The second name remains unknown. The static read, eager Codec$2 name read, mapping and write each count. As with other counted class-tweaker writes, this does not install a codec in the host. Later reads still count and refuse observations.

The same defaults apply to `LootItemCondition.CODEC`. Vanilla's `LootItemConditionalFunction.commonFields` calls `optionalFieldOf(String)` on this field. The pinned Fabric declarations and DFU 10.0.21 contain no override of these three methods applicable to a `Codec` implementation.

The pinned `BlockState.CODEC` also admits `optionalFieldOf(String, default)`. Parent DFU captures the actual default and defers the codec name. A placeholder as the default is refused. Absent values can use the captured default, and present values still reach the original leaf refusal.

The same lazy defaults apply to `UUIDUtil.STRING_CODEC`, a distinct `Codec$2` in the saved 26.3 oracle.

Pinned Fabric registration also admits three counted leaves identified from the 26.3 static initializers. `Heightmap.Types.CODEC` comes from `StringRepresentable.fromEnum`, `TreeDecorator.CODEC` from registry dispatch and `Item.CODEC` from validating a holder codec. The field reads still count. Only the same lazy parent defaults can wrap them.

`Heightmap.Types.CODEC` also admits `optionalFieldOf(String, default)`. Wover's `PlatformLevel.CODEC` declares `optionalFieldOf("heightmap", WORLD_SURFACE_WG)` while `LibWoverStructure` registers a record that starts with `Structure.settingsCodec`. The 26.3 `<clinit>` stores the `EnumCodec` from `StringRepresentable.fromEnum`, and neither it nor its superclass overrides the DFU default, which captures the constant and defers the codec. The read counts. An absent field gives the captured constant, and names, present values, a placeholder as the default, mappings and the lenient and lifecycle forms refuse. The permission needs `StdHost::heightmap_codec_kept`: no selected Mixin has code in the `<clinit>` or the two factory methods, takes `final` off the field, or targets the codec's classes. This is weaker than `game_static_exact`, because C2ME's `HeightMapTypeMixin` adds an interface and a field to the constants and hooks their constructor. Under any other Mixin the three lazy defaults above are as before and the default-valued field refuses.

Wover's generator initializer also establishes two required codec reads in the recorded server launch. The client and server paths rejoin before `ChunkGeneratorManagerImpl.initialize()` loads `WoverChunkGenerator`. Its record builder invokes `BiomeSource.CODEC.fieldOf("biome_source")` and `NoiseGeneratorSettings.CODEC.fieldOf("settings")` in sequence without a conditional or an exception handler. Both reads remain counted. The pinned DFU defaults can register fields without calling the getter, formatting the receiver or decoding the value.

Wover's feature initializer in the recorded Fabric launch also establishes non-null registration for four fields. Its placement modifiers initialize `NotInStructure`, which calls `BoundingBox.CODEC.listOf()`. Its feature manager initializes `SequenceFeature`, `PillarFeature` and `TemplateFeature`. Their record builders call `PlacedFeature.CODEC.listOf()`, `BlockStateProvider.DIRECT_CODEC.fieldOf("state")` and `Rotation.CODEC.optionalFieldOf("rotation")`, respectively. The same three lazy defaults keep all four reads counted.

The three lazy defaults also wrap counted reads of `Criterion.CODEC`, `Climate.ParameterPoint.CODEC`, `BlockStateProvider.CODEC`, `Level.RESOURCE_KEY_CODEC` and `Vec3.CODEC`. Their pinned declarations are public static final. Registration code calls `fieldOf` or `listOf` directly on them, which supports an inference that the fields are non-null. Their concrete types, names and conversions remain unknown. Each read still counts, and an operation that needs the leaf still refuses.

A separate path handles the counted `Structure.StructureSettings.CODEC` read. The pinned declaration is a public static final `MapCodec`. Its non-null initialization and that of `StructureTemplatePool.CODEC` are inferred from registration sites. The latter uses the same three lazy `Codec` defaults. The former static field can create a dedicated `MapCodec` placeholder, with the bridge lock released. So can `CraftingRecipe.CraftingBookInfo.MAP_CODEC` and `ShapedRecipePattern.MAP_CODEC`, which 26.3 stores non-null in straight-line initializers, as long as no selected Mixin could change the stored codec. It calls the real parent constructor to initialize `CompressorHolder` and inherits the pinned final `forGetter(Function)`, which captures references in a real `RecordCodecBuilder`. Every overridable method still refuses, including `keys`, `compressor`, `toString` and data operations. The original host value is retained and each read counts. Ordinary `MapCodec` placeholder plans still refuse at return.

The same three deferred defaults also apply to `DataComponentPatch.CODEC`, still counted. The 26.3 `ItemStackTemplate` oracle captures a components codec with a `DataComponentPatch` value function. It supports a non-null field at registration. The empty patch uses the pinned final shim for the single static `EMPTY` key. A missing optional field can return that same object. Patch conversions still refuse.

The inherited loot helper `UniformContainerBase.uniformFields` stays counted. On a verified DFU builder instance it can supply a fresh parent product of four record builders, in the order used by the game. Each field is opaque. Getting its keys, formatting it, encoding or decoding reaches a refusal for the original helper. The only supported alias is `SingleEntryContainerBase`.

`LootItemConditionalFunction.commonFields` likewise stays counted. On the pinned Fabric surface, with complete Mixin selection and no edits on the helper or `LootItemCondition`, the real DFU instance groups a single opaque condition builder. This lets a mod assemble its own loot function codec. Keys, names, encoding and decoding still refuse, even if the input would omit the condition.

The same counted path supports `TrunkPlacer.trunkPlacerParts` when the helper and the DFU types used for grouping have no selected Mixins. In 26.3 the helper groups three integer fields (`base_height`, `height_rand_a`, `height_rand_b`). The bridge supplies three fresh opaque builders in a pinned DFU `Products.P3` so a subclass can declare its codec. Inspecting the fields or using the codec for world data still refuses against the counted helper.

`Structure.settingsCodec` stays counted too. The game method passes a static `MapCodec` and a getter to `forGetter`, so each call makes a new `RecordCodecBuilder` and never reads its instance argument. On a verified DFU builder instance the bridge returns a fresh parent builder over one opaque field, which registration can compose. Its keys, name, encoding and decoding refuse against the original call. Null or foreign instances, unpinned facts and calls through any other owner still refuse at return.

A separate weighted spawn registration also uses the pinned `MapCodec.forGetter` plan. It keeps four independent counts for `WeightedList.codec(MapCodec)` on the actual cached `SpawnerData.CODEC`, `WeightedList.builder()`, `WeightedList.Builder.build()` and `Codec.optionalFieldOf(String, default)`. A builder cannot accept additions. The final weighted list stays a marked placeholder bound to the counted call. When the exact codec and a fresh builder's result meet in the same pinned session, the optional field captures the two unknowns and its name. Only the record getter is available. Reads, conversions and unverified operands still refuse, and a second call with a different map codec cannot reuse the first call's permission.

The `WeightedList.codec(Codec)` overload has one eligible operand, the live counted `BlockState.CODEC` placeholder (VillagersPlus' ore vein processor). The game's result comes from `Codec.xmap`, so it is a non-null `Codec$2` with DFU's own `fieldOf`. Both reads count, and each call returns its own placeholder. Only `fieldOf(String)` can wrap it. Its name, data, `optionalFieldOf`, `listOf` and mappings still refuse. A selected Mixin with code in the static factories (`StdHost::weighted_list_codec_exact`), other facts, another session or another element codec leaves the ordinary placeholder, which refuses `fieldOf` too.

`WeightedList.nonEmptyCodec(MapCodec)` has one use, Athena's variant models. `MultiVariantBlockModel.<clinit>` maps `Codec.either(CODEC.codec(), WeightedList.nonEmptyCodec(CODEC))` with `xmap`. The game's result is a non-null `Codec$2` from `Codec.validate`, whose name is unknown and which `xmap` reads. The factory counts. When the first branch is DFU's own wrapper of the very `MapCodec` object the factory received, the mapping formats that branch, as DFU does, then counts the read of the second name and the `xmap`, and returns a fresh placeholder. That placeholder admits no method. DFU can only store it, here as the element of an unbounded map. The factory's result admits none either. A `MapCodec` class of the mod's own, another first branch, a mapping outside `<clinit>`, other facts, another session or a selected Mixin with code in the static factories (`StdHost::weighted_nonempty_codec_exact`) leaves the refusal in place.

`Unit.CODEC` admits only `Codec.orElse(value)` (LeavesBeGone's chunk attachment). 26.3 `Unit.<clinit>` stores `MapCodec.unitCodec(INSTANCE)`, and the runtime asks the parent DFU whether the class that factory returns inherits `orElse` and `mapResult`. The read counts and the parent default runs on the placeholder. `mapResult` is open only to a function that `Codec` declares itself. Names, data, the three registration defaults, a placeholder as the value and a mod's own result function refuse. A selected Mixin that could change the field (`game_static_exact`) leaves an ordinary placeholder.

The existing attachment model identifies `CompoundTag.CODEC` as a non-null base. Reading it counts. The same treatment applies to `EntityType.CODEC`, whose non-null initialization is inferred from a direct mapping call during registration. The client's `Material.CODEC` joins them. Its 26.3 initializer stores `Codec.either(...).xmap(...)`, whose name holds a record constructor lambda. `ItemStack.OPTIONAL_CODEC` is the fourth: its initializer stores the `Codec$2` that `ExtraCodecs.optionalEmptyMap(CODEC).xmap(...)` makes, and it needs `game_static_exact` with that field's pinned dataflow, since many mods have a Mixin on `ItemStack`. Only these four fields admit the parent encoder and decoder captures for `xmap` and `flatXmap`. An attachment's `persistent` may store such a mapping of `CompoundTag.CODEC` or `ItemStack.OPTIONAL_CODEC`. DFU's `validate` passes its checker twice to `flatXmap`, so it runs the parent default and counts there. The next DFU step builds an eager codec name, known only for `Material.CODEC`. Each such mapping therefore counts separately under its own method and returns a fresh placeholder retaining both captures. No data conversion runs. Only the three lazy constructors and `optionalFieldOf(String, default)` can wrap the result. Direct inspection, mapping a second time, using placeholders as default values and reaching the leaf during data operations all refuse. Captures are owned by the result and their authority expires with the source field.

`Material.CODEC`, `Vec2.CODEC`, `Style$Serializer.CODEC`, `ExtraCodecs.POSITIVE_FLOAT` and `ExtraCodecs.NON_EMPTY_STRING` also admit the three deferred defaults, and the two `ExtraCodecs` fields admit `optionalFieldOf(String, default)`. Their reads count. All five require that no selected Mixin could change the stored field (`game_static_exact`). Otherwise the read stays an ordinary counted placeholder. The same check, with the pinned dataflow of `CompoundTag.<clinit>`, guards the name returned by `CompoundTag.CODEC.toString()`. It answers DFU's stored `passthrough[comapFlatMapped]`, which `Codec.either(...).xmap(...)` reads eagerly. `Material.CODEC` has a name for the same eager reads. The parent DFU formats the graph `Material.<clinit>` builds, with the record constructor linked in `Material`, and a counted `xmap` or `flatXmap` of the field adds DFU's suffix. That name also requires no selected Mixin in `Identifier.<clinit>`. A direct `toString()` in mod code still refuses, as do encoding and decoding through any of the six.

`DensityFunction.CODEC`, `NormalNoise.CODEC`, `VerticalAnchor.CODEC` and `DimensionType.CODEC` (Tectonic) and `Biome.CODEC` and `Biome.LIST_CODEC` (Lithostitched) admit the three deferred defaults and nothing else. Their 26.3 initializers store a `Codec$2` from `xmap` (density function, anchor), a `RegistryFileCodec` from `RegistryCodecs.holder(...)` (noise, dimension type, biome) and a `HolderSetCodec` from `RegistryCodecs.holderSet(...)` (biome list). None of the three classes overrides a default. Each read counts. Names, mappings, default values and data refuse. The first four have the same Mixin check as above, `DimensionType` with the pinned dataflow of its `<clinit>`, because Fabric API, Lithostitched and Tectonic add `@Mutable` accessors for its instance fields. The biome fields have a weaker one, `game_biome_codec_kept`, with the pinned dataflow of `Biome.<clinit>`. Lithostitched's own `BiomeMixin` wraps each `RecordCodecBuilder.create` result there in a `Codec.lazyInitialized`. The codecs built over it are still non-null with DFU's defaults, but their data is not vanilla's, so `game_static_exact` stays false. That Mixin and its helper `CodecExtender` are known by their SHA-256. Changed bytes, a config plugin that may edit `Biome`, a Mixin on the helper or any other Mixin on the dataflow leave an ordinary counted placeholder.

`PlacedFeature.LIST_CODEC`, `StructureProcessorType.SINGLE_CODEC`, `StructureProcessorType.LIST_OBJECT_CODEC` and `StructureSet$StructureSelectionEntry.CODEC` (Lithostitched's modifiers) admit the same three defaults and nothing else, with the `game_static_exact` check. Their 26.3 initializers store a `HolderSetCodec`, a `MapCodecCodec` from `dispatch`, a `Codec$2` from `xmap` and a record codec. `PlacedFeature` has the pinned dataflow of its `<clinit>`, because Lithostitched makes its `feature` mutable.

`StructurePoolElement.CODEC` (Lithostitched's `AddTemplatePoolElementsModifier` and `DelegatingConfig`) admits the same three defaults and nothing else. Its 26.3 initializer stores a `MapCodecCodec` from `byNameCodec().dispatch(...)`. C2ME's `MixinStructurePoolElement` replaces that with its own `SynchronizedCodec` around it, which declares only `decode` and `encode`. Both are non-null and have DFU's `fieldOf`, `optionalFieldOf` and `listOf`, so the answer is the same whether or not the launch knows that the Mixin was applied. Names and data differ, and refuse. The check is `game_pool_element_codec_kept`. C2ME's Mixin and `SynchronizedCodec` are known by their SHA-256. Changed bytes, a config plugin that may edit the class, a Mixin on `SynchronizedCodec`, unseen Mixins on either class or any other Mixin that does more than read leave an ordinary counted placeholder. Each read counts.

`Structure.CODEC`, `Biome$TemperatureModifier.CODEC`, `BiomeSpecialEffects$GrassColorModifier.CODEC`, `Timeline.CODEC`, `EnvironmentAttributeMap.CODEC` and `MaterialRule.HOLDER_CODEC` (Lithostitched's modifiers, from `RemoveStructureSetEntriesModifier` on) admit the same three defaults and nothing else, with the `game_static_exact` check. Their 26.3 initializers store a `RegistryFileCodec` (structure, material rule), a `RegistryFixedCodec` (timeline), an `EnumCodec` (the two modifiers) and DFU's `RecursiveCodec`. None declares or inherits an override of a default. Each read counts. Names, mappings, default values and data refuse. `Structure` and `Timeline` have the pinned dataflow of `CODEC` in their `<clinit>`: Not Enough Crashes and Villages & Pillages wrap `Structure.generate`, and Lithostitched makes `Timeline.tracks` mutable. Neither reaches the codec. `PoolAliasBinding.CODEC` and `EnvironmentAttributes.CODEC` have no permission. Lithostitched passes them to `Codec.list` and `Codec.dispatchedMap`, whose record constructors only store them.

Farmer's Delight builds its cooking pot recipe display with the same three lazy operations on
`SlotDisplay.CODEC`. Kiwi and JEI also use this field. In 26.3, the initializer dispatches
the registry's by-name codec. Each read still counts. Names, mappings, defaults and operations
that need actual slot data refuse. The field must pass `game_static_exact`.

One default is admitted. JEI's `JeiSmeltingRecipe` calls `SlotDisplay.CODEC.optionalFieldOf("fuel",
SlotDisplay.AnyFuel.INSTANCE)`. This is a registration pair like `DataComponentMap.CODEC` with `EMPTY`:
both static results are checked by identity within one loader and facts epoch, both reads and the call
count, and the counted result only allows `forGetter`. Decoding an empty record through it refuses too,
since the default is unknown. The pair needs `StdHost::fuel_slot_default_kept`: both fields pass
`game_static_exact`, and no selected Mixin has code in `Registry.byNameCodec` or targets `Codec`,
`MapCodec`, `MapCodecCodec` or `KeyDispatchCodec`. Any other default or codec refuses as before.

`CraftingBookCategory.CODEC` (JEI's `JeiShapedRecipe`) admits the same three lazy operations and
nothing else. JEI calls `fieldOf("category")` and gives the resulting field a default itself. In
26.3, the initializer stores the `EnumCodec` from `StringRepresentable.fromEnum`. Each read still
counts. Names, mappings, defaults on the codec and data refuse. The permission needs
`StdHost::crafting_category_codec_kept`: the field passes `game_static_exact`, and no selected Mixin
has code in the two factory methods or targets the codec's classes.

The same `SlotDisplay` initializer builds `SlotDisplay.STREAM_CODEC` with `ByteBufCodecs.registry` followed
by `StreamCodec.dispatch`. The registry codec (`ByteBufCodecs$32`) inherits that method, which
creates a `StreamCodec$6`. On the pinned surface we check the field, both classes, the factory
and the stream interface for Mixin changes. This gives the static object its identity and class
for composition. Encoding and decoding still count or refuse.

`ExtraCodecs.compactListCodec(Codec)` returns the game's own value for any element codec that is no placeholder: the parent DFU's `either(element.listOf(), element).xmap(...)`, with 26.3's conversions. The element, a mod's too, is asked for its list codec once and then for its name twice, as in the game. Like the other exact codec factories, the call does not count. A counted codec inside the element refuses when DFU reads its name. A placeholder element keeps the counted call. Only the live, admitted `StructureProcessorType.SINGLE_CODEC` (Lithostitched's `ConditionProcessor`) then gives a result that `fieldOf(String)` can wrap. Its name, data, `optionalFieldOf`, `listOf` and mappings refuse, as does every use of the result for another placeholder. Other facts, or a selected Mixin with code in the factory, its overload or its three lambdas (`StdHost::compact_list_codec_exact`), leave the ordinary placeholder for every element.

`RegistryCodecs.holder(ResourceKey)` counts once per call. On the pinned Fabric surface, 26.3's `RegistryFixedCodec.create` stores the key without a registry lookup. Each result keeps its own key and may use DFU's `fieldOf(String)`, `optionalFieldOf(String)` and `listOf()` defaults during the same session and facts epoch. Lithostitched uses the first to declare `target_function`. A Mixin targeting either registry class, the DFU defaults or their wrapper construction path blocks this admission. Parent library digests alone cannot detect an edit Fabric would apply. The other overloads have no such permission. Encoding, decoding and the codec's name remain unavailable.

`ExtraCodecs.nonEmptyHolderSet(Codec)` always counts. For the live, admitted `PlacedFeature.LIST_CODEC` (Repurposed Structures' `OceanTemperatureRandomSelector`) the call gives a fresh result that `fieldOf(String)` can wrap. The game's method is `Codec.validate` alone, so its result is a non-null `Codec$2` that inherits that default. Its name holds the identity hash of a `HolderSetCodec`. The name, data, `optionalFieldOf`, `listOf` and mappings refuse, and the non-empty check never runs. Any other operand, other facts, or a selected Mixin with code in the factory or its two lambdas (`StdHost::nonempty_holder_set_codec_exact`) leaves the ordinary placeholder.

`InclusiveRange.INT` and `InclusiveRange.codec(Codec)` over DFU's own `Codec.INT`, `DOUBLE` or `FLOAT` have a known name (Lithostitched's `LithostitchedCodecs`). The game's result is a `Codec$2` whose name String DFU makes from `ExtraCodecs.intervalCodec`'s graph. The bridge has the parent DFU format the same graph, with `Pair::of` linked in `ExtraCodecs`, since `UnitDecoder` prints that function. The one-argument `withAlternative` then runs DFU's default, which reads both names and keeps the counted codec. The read and each call count, and each call returns its own placeholder. Decoding, encoding, mappings and the two-argument `withAlternative` refuse. The field also gets the three lazy defaults. Any other element codec, other facts, another session, or a selected Mixin with code in the factories (`StdHost::inclusive_range_codec_exact`) or one that could change `INT` leaves the ordinary placeholder.

`Climate.ParameterList.codec(MapCodec)` has one eligible operand, DFU's own `fieldOf(String)` over the live counted `Biome.CODEC` placeholder (Lithostitched's `AddPoints` and `DispatchAlternateLayout`). The bridge checks the field encoder's and decoder's captures without calling the codec. The game's result comes from `Codec.xmap`, a non-null `Codec$2`. The read and the call both count, each call returns its own placeholder, and only `fieldOf(String)` can wrap it. Its name, data, `optionalFieldOf`, `listOf` and mappings refuse, as does the result for any other operand. A selected Mixin with code in the static factories or one that could change `Climate.ParameterPoint.CODEC` (`StdHost::climate_list_codec_exact`), other facts or another session leaves the ordinary placeholder. ModernFix's `ParameterMixin` redirects `new Climate$Parameter` in every method of `ParameterPoint`. Its initializer and the one lambda that runs there have no such instruction, so that Mixin, known by its SHA-256, leaves the permission in place. The call still counts.

Back across the boundary, `mint` recognises a generated placeholder by its package and decodes it to the same `UnknownValue` (`Placeholders.key`); a final shim placeholder is already bound to it in the slab (`adopt`). A native then:

- refuses a placeholder receiver before the host runs, as the interpreter's `invoke_host_instance` does. That includes H3's instance field accessors, so reading a field of a shim placeholder refuses.
- checks arguments as the interpreter does. The model session (`HostContext::call_keeping_placeholder`, H4) checks them itself, as `StdHost` does: a modelled owner refuses a placeholder argument unless the call only stores it. The bridge's own doors (linked instance calls, allocating models, NeoForge listeners, static fields) finish as `finish_host_call` does: when a reference-producing call was counted during the call, the answer is that call's placeholder, and otherwise the first placeholder argument is refused. A placeholder passed to a route no model knows is counted with that call, on both runtimes.
- returns a host answer that is itself a placeholder as a placeholder. `HostContext::call` still refuses one for H4's other callers.

Item 6 of the H2 review, cheap hardening: a mod class in a `decaf.rt.*` package is never defined (`ModClassLoader.findClass`; Fabric's loader is parent-first for `decaf.` already), so a mod cannot forge a placeholder class or reach runtime package-private members.

H6/H7's SELECT sites: a generated placeholder's class is the runtime's own (`decaf/rt/placeholder/`). `Policy` treats it as trusted, and since `hotspot-sandbox-4` a selection that lands on a `decaf/` class takes the policy of the library or JDK method it implements (`Boundary.published`). `Boundary.Site.select` therefore runs a placeholder receiver's own method directly, before either applies, so the placeholder refuses with the interpreter's text instead of being gated as a runtime member or as the JDK method it overrides. A gated JDK member (COUNT, MODEL, GUARD, REFUSE) refuses a placeholder receiver of either kind before its plan runs, as the interpreter refuses an unknown receiver.

H6's sandbox: `Boundary.counted` answers `PLACEHOLDER` with `Placeholders.forCall(declared type, call)`, so `ProcessBuilder#start` is still refused at return (`Process` has fields), while `Method#invoke`, `ScheduledExecutorService#schedule` and `Preferences#userRoot` hand back a placeholder. The `model` native still refuses a placeholder result at return, naming the counted call that produced it: `Models.java` casts its results to `String` and arrays. A primitive result keeps its counted neutral answer, as in the interpreter.

#### Deferred enum lookup during registration

For the pinned `StringRepresentable.fromEnum` factory, both call transports keep the original supplier until the fresh result is linked. The bridge then invokes it once in Java outside the host lock and any retry. The supplier's exception propagates unchanged. The 26.3 resolver captures the returned array for up to 16 values. Above that threshold the game builds an eager name map, so the bridge refuses. Unverified routes and the interpreter count the factory even if the caller discards its result. A verified live carrier with the original array can run the inherited DFU 10.0.21 `fieldOf`, `optionalFieldOf`, `listOf()` and named `dispatch` defaults. EnumCodec inherits Object's hash and string methods, so the bridge uses the live receiver identity and the declared game class name. The tests compare the complete key streams to the pinned defaults, including repeated keys. `parse` and `decode` over a `DynamicOps` run too, when the enum is the mod's own and no class in the ops' hierarchy is a shim. They use DFU's `Codec.stringResolver` over the captured array, or the ordinal codec when the ops compress maps, so unknown names, wrong types and the mod's own exceptions come out as in the game. Each read still makes the hooked-Mixin note for the game members it answers. `withAlternative(Codec, Function)` runs DFU's default as well (Waystones), which formats both codecs at once and captures the function, when the other codec is neither a host object nor a placeholder and DFU's `EitherCodec` is the pinned one. Like the other defaults on a live carrier it is not counted. The one-argument overload and other operands stay counted. Other enums and ops, encoding and `byName` stay counted.

Each `Util.createIndexLookup(List)` call still counts and returns the ordinary opaque `ToIntFunction` placeholder. The pinned integer overload of `ExtraCodecs.idResolverCodec` can retain it as the first argument when the producer received an exact JDK `Arrays.asList` containing one enum type in ordinal order starting at zero. The guard checks the active facts, route, shim and DFU class digests and the handle generation. If the same live placeholder also represents an ineligible call, it loses this permission until the handle is retired.

The resolver uses the existing DFU `Codec.INT.flatXmap` implementation. Registration and reverse decoding can proceed without evaluating the forward lookup. Calling the function directly or encoding through it raises the original counted refusal. The bridge gives no answer for any key.

The pinned `ExtraCodecs.orCompressed(Codec, Codec)` factory stores both codecs on a fresh verified `ExtraCodecs$2`. DFU registration defaults can retain it. The three unaudited methods `encode`, `decode` and `toString` count and refuse when reached. The MapCodec overload stays unsupported.

#### The container manipulator map

`ContainerComponentManipulators.ALL_MANIPULATORS` is a counted read, and its placeholder (`decaf.rt.placeholder.ManipulatorWrites`) refuses every use but two. bundle-api 5.0.0, nested in Runes 1.3.2, needs exactly those: `synchronized (ALL_MANIPULATORS) { ALL_MANIPULATORS.put(type, manipulator); }`.

The facts, from javap of the 26.3 server and client and a run of the server's initializer: `<clinit>` stores one `HashMap` in the public static final field, so it is non-null, never replaced and writable. The game reads it only in the lookup behind `CODEC` and never locks it. The only component type class, `DataComponentType$Builder$SimpleType`, compares by identity.

- **The lock.** The bridge roots one object for the field per session, as it does for the counted `Holder` fields, so every reader locks the same monitor. `Placeholders.checked` hands it back for `monitorenter` only.
- **The write.** `put` with a component type the host made returns normally whatever the map holds, and never looks at the value. Loot functions would find the new manipulator in the real game and won't here, so the write counts under `ALL_MANIPULATORS.put`. The previous mapping is a counted placeholder. A null key or a mod's own `DataComponentType` refuses.

Rust admits the object after a real read of the pinned field, for one loader and facts epoch, with the guards on. A selected Mixin that names the map's owner or a component type class takes the permission away.

#### A mod's own write to `Item.BY_BLOCK`

`Item.BY_BLOCK` is a counted read whose placeholder refuses every use. One call that takes it is answered: `item.registerBlocks(Item.BY_BLOCK, item)`, which Wover's `TerrainMarkerBlock` and `SpaceMarkerBlock` make themselves because they skip `Items.registerItem`.

From javap of 26.3, `BlockItem.registerBlocks(map, item)` is `map.put(getBlock(), item)` with the result dropped, and `Item.<clinit>` stores one `HashMap` in the public static final field. No vanilla block class overrides `hashCode` or `equals`, so the write replaces that block's row and does nothing else, whatever the map holds. The host has the row (`StdHost::block_items`, what `Block.asItem()` answers from), so the write is made there and not counted. The read before it still is.

`State::block_item_put` answers when all of these hold:

- the pinned Fabric surface, the placeholder of that field, and the receiver itself as the item;
- a mod's own block, seen in the item's `BlockItem` or `GameMasterBlockItem` constructor (the second stays counted);
- no override of `getBlock` in the item's class, nor of `hashCode` or `equals` in the block's, which must not be `Comparable`;
- a settled Mixin selection that leaves those methods, the constructors, the item's `block` field and the store to `BY_BLOCK` alone.

Any other call is refused as before: a vanilla block, another item, `BY_BLOCK.put` or `get` called directly.

Fabric API's `BlockItemTracker` makes the same call for every `BlockItem` registered. An item with a `registerBlocks` of its own (Farmer's Delight's tomato seeds, which file a second block) therefore runs that method inside `Registry.register`. When the pinned registry sync is selected and the item meets the conditions above, `block_item_put::write_rows` runs it there too, after the host recorded the registration and with the state released. The map it gets is `placeholder/BlockItemRows`, a placeholder of the field that takes one call: `put` of a mod's own block, which keeps the row. That `put` answers null when no `BlockItem` was built or filed for the block before, and a counted placeholder otherwise. Everything else is refused, and the host then gives up vanilla's rows, as it does for an item it cannot run.

#### `BlockBehaviour.Properties.drops`

The constructor stores a lambda that captures nothing, so every builder starts with the same object. `Tweaks.counted` asks `Bridge.blockDrops` before it counts a tweaker-opened read of the field (Core Lib keeps the function in its own block classes). The answer is that object while the builder has all its rows, saw no `noLootTable`, `overrideLootTable`, `ofFullCopy` or unknown call, was made after the last counted access of a builder's field, and no selected Mixin may store the field. Its class and `get` stay counted.

#### `BlockEntityType.validBlocks` of `BEEHIVE`

Friends & Foes opens the field with an access widener, copies the set of `BlockEntityTypes.BEEHIVE`, adds its own beehives and stores the copy. `Tweaks.counted` asks `Bridge.validBlocks` or `Bridge.putValidBlocks` before it counts such a site. For BEEHIVE alone, the first read makes the `HashSet` of `Blocks.BEE_NEST` and `Blocks.BEEHIVE` that Fabric API's constructor hook leaves in the field. Later reads answer the same object, or the `HashSet` a mod stored.

This needs a main entrypoint before the registry freeze, the pinned Fabric surface, Fabric's `BlockEntityTypeMixin` and no unaudited Mixin on the class, and a selection that leaves the BEEHIVE field, both blocks and the `hashCode` and `equals` of their classes alone.

The game sees none of a mod's changes. Each answered read therefore counts `decaf/BlockEntityType#<valid blocks exposed>()V`, and each kept write `<valid blocks not delivered>`. `isValid` and `addValidBlock` of BEEHIVE count as before. After an `addValidBlock` that may be on BEEHIVE, any counted or refused reflective access, an unanswered access to the field, or a write that is not kept, the field may differ from the kept object, and every later access counts for the rest of the session (`bridge/valid_blocks.rs`). All other types count as before.

#### `BeaconBlockEntity.BEACON_EFFECTS` and `VALID_EFFECTS`

Friends & Foes copies the public list, adds its effect to the first tier and stores the copy through a `@Mutable` accessor, then does the same to the private set. 26.3's `<clinit>` stores nested `List.of` lists of six `MobEffects` holders, and a `HashSet` of the same six. The first read of either makes that object from the holders the `MobEffects` getters answer. Later reads answer the same object, or the one a mod stored. The accessor's calls reach the bridge through `BeaconAccessor` ([mixin.md](mixin.md)).

This needs a main entrypoint before the registry freeze, the pinned Fabric surface and a settled selection. The pinned accessor is the only Mixin allowed on `BeaconBlockEntity`. A Mixin on `MobEffects` may only replace a `MobEffectCategory` in passing, as Debugify's two do. None may give `Holder.Reference` a `hashCode` or an `equals`.

The game sees none of a mod's changes. Each kept write counts `decaf/BeaconBlockEntity#<beacon effects not delivered>()V` or `<valid effects not delivered>`. A read of the set counts `<valid effects exposed>`, and one of a stored list `<beacon effects exposed>`. Vanilla's lists are immutable, so reads of them count nothing. A write of null or of a counted value is counted and refused. That refusal ends both answers for the session. So do counted or refused reflective access, a counted access through a class tweaker, an unanswered set read and any other refusal naming `BeaconBlockEntity` (`bridge/beacon_effects.rs`).

#### `GiveGiftToHero.GIFTS`

Friends & Foes copies the private map through an accessor, adds its beekeeper's gift and stores the copy. 26.3's `<clinit>` stores an `ImmutableMap` of 13 professions and loot tables, and Fabric API's `GiveGiftToHeroMixin` replaces it with a `HashMap` when `<clinit>` ends. The first read makes that `HashMap`, with the keys `ResourceKey.create` answers. Later reads answer the same object, or the one a mod stored. The accessor's calls reach the bridge through `GiftAccessor` ([mixin.md](mixin.md)).

This needs a main entrypoint before the registry freeze, the pinned Fabric surface and a settled selection. Fabric's Mixin must be selected, with the bytes that were read. Besides it, only the two accessors (Fabric API's and Friends & Foes') and AdventureZ's `isHero` handler may be on `GiveGiftToHero`. No Mixin may be on `VillagerProfession` or `BuiltInLootTables`, and those on `ResourceKey` must be the listed ones, which keep it interned.

The game sees none of a mod's changes. Each kept write counts `decaf/GiveGiftToHero#<gifts not delivered>()V`, and each answered read `<gifts exposed>`. A write of null or of a counted value is counted and refused. That ends the answers for the session. So do an unanswered read, `VillagerInteractionRegistries.registerGiftLootTable`, counted or refused reflective access, a counted access through a class tweaker and any other refusal naming `GiveGiftToHero` (`bridge/villager_gifts.rs`).

#### Which calls refused a placement

A `getStateForPlacement` or `updateShape` run that counted a call is refused, even when the mod ignored what the call answered. The reason then names the calls:

```
2 calls without an exact answer while it ran [counted: net/minecraft/world/level/Level#getBlockState(Lnet/minecraft/core/BlockPos;)Lnet/minecraft/world/level/block/state/BlockState;, 1 not named]
```

`StdHost::start_counted_trace` keeps the first four distinct members counted during the run, each cut at 240 bytes. They are printed sorted, without how often each was counted. `not named` is the number of counted calls that are of a fifth or later member, that only the bridge counted, or whose key is not a member. Such a key can hold text of the run, so it is not repeated here. A refusal that has a reason of its own gets the list only for members that reason does not name.

The trace decides nothing: the counts, the answers and the counted-call table are the same without it. A run that counts nothing allocates nothing for it, and the table is never copied. The reason goes to the log and the report's `reasons`, which are kept per distinct text, so two placements refused over different members are now two reasons.

#### The random argument of `updateShape`

`embed::placement::reshape` runs a mod block's own `updateShape`. The game passes the level's live random stream as the last argument, and the engine does not lend it to this call. Java therefore gets the ordinary `RandomSource` placeholder, named `BlockBehaviour#updateShape(random)`, rather than `null` or a source of Decaf's own.

This is the one placeholder that no counted call produced. `reshape` reads the run's `raised` log and, when a use of the placeholder is in it, counts once and refuses the whole update, even if the mod caught the refusal. Storing or forwarding the reference costs nothing. A use after the call has returned is refused in Java but not counted.

For that reason `reshape` has one permitted caller: the mod's roof hook, for the four `updateShape` overrides of Macaw's Roofs that were read and pinned by class digest, and only for a horizontal neighbour of the same block. None of them reads the random on that path. `reshape` cannot check the digests. It does check the direction, the neighbour position and that both states are the block's, before any code of the mod runs.

Of the level, only `getBlockState` is answered, from the live states the caller supplied. Any other call on it is counted and refused, so an update writes no block and schedules no tick. The event's own neighbour state is a separate argument and never replaces the live one.

#### The load-time guard

Some uses look at a reference without calling a method the placeholder can override, so it cannot refuse them itself. The interpreter refuses all of them on an unknown value. H6's `Rewrite` (a marked H2 hook) guards each one in mod code, and `Placeholders.isPlaceholder` recognises both kinds, so the guard covers final shim placeholders too.

| Mod code | Guard | Site in the refusal |
|---|---|---|
| `instanceof`, `checkcast`, `monitorenter` (but see the map above), `ifnull`, `ifnonnull` | `operand -> Placeholders.checked(operand, site)`, then the instruction | `instanceof <type>`, `checkcast <type>`, `monitorenter`, `ifnull`, `ifnonnull` |
| `if_acmpeq L` / `if_acmpne L` | `Placeholders.same(a, b); ifne L` / `ifeq L`, naming the left operand's call first | `==` |
| `getClass()`, `toString()`, `hashCode()`, `equals(Object)` through any owner (`invokevirtual`, `invokeinterface`) | `Placeholders.check` on a copy of the receiver (and the argument for `equals`), then the call or H6's site for it | `java/lang/Object#<name><descriptor>` |
| `System.identityHashCode`, `Objects.requireNonNull` (all three), `isNull`, `nonNull`, `hashCode`, `toString` (both), `equals` | `Placeholders.check` on the object operands, first operand first | the call's `owner#name descriptor` |
| `String.valueOf(Object)`, `StringBuilder#append(Object)`, `StringBuffer#append(Object)` | `Placeholders.check` on the argument. javac (JDK 19+) converts a concatenation's non-`String` operand with `String.valueOf` before the `invokedynamic`, so this is where a concatenation sees a placeholder | the call's `owner#name descriptor` |
| A bound method reference (`spec::name`) | javac's own `Objects.requireNonNull(spec)`, guarded as above | `java/util/Objects#requireNonNull(Ljava/lang/Object;)Ljava/lang/Object;` |
| `aastore` | `Placeholders.store(array, index, value)`: refused when the array's component is not `Object`, after the null and bounds checks, as the interpreter's store check does. An `Object[]` keeps it. | `aastore <component>` |
| `System.arraycopy` | `Placeholders.arraycopy`: a placeholder copied into an array whose component is not `Object` is refused | `java/lang/System#arraycopy` |
| String concatenation (`StringConcatFactory`) | `Placeholders.makeConcat` / `makeConcatWithConstants`: the JDK's concatenation, with every non-`String` reference operand checked. javac's own output only passes `String`s and primitives, so this guards other compilers' bytecode | `concat` |
| A pattern `switch` (`SwitchBootstraps.typeSwitch`) | `Placeholders.typeSwitch`: the selector is checked. javac checks the selector with `Objects.requireNonNull` first, which is guarded, so this guards other compilers' bytecode | `typeSwitch` |

One result may be null-checked: a `Consumable.Builder.build()` whose builder the bridge followed from `Consumables.defaultFood()` or `defaultDrink()`. 26.3's body returns `new Consumable(...)`, so `ifnull` and `ifnonnull` get the placeholder back and take the non-null branch. `Bridge.consumableBuilt` asks `StdHost::built_consumable` each time: the value must be this session's own captured build on the pinned Fabric surface, already counted, with no selected Mixin on the builder or the factory class. The call's name alone proves nothing. Every other use of that value in the table still refuses, and so does a null check of any other counted `Consumable`. The build stays counted, and so does the food omission at registration.

`new ItemStackTemplate(Item)` is answered on Fabric while the item's `builtInRegistryHolder()` is known: one of the game's own items that nothing registered again, or the object the run registered. No Mixin may target the record or `DataComponentPatch`, and none may change `Item`'s holder field, its getter, its constructor or `createIntrusiveHolder`. Only the `Item.<init>` handlers `item_constructors.rs` pins, each with every class it runs, are allowed. `item()` and `typeHolder()` then give that holder, `count()` 1 and `components()` the `EMPTY` object, and `Items.AIR` throws as in 26.3. Otherwise the constructor and the readers count. The other three constructors need the first rule only, that no Mixin targets the record or its patch. `State::remainder_template` (`bridge/item_templates.rs`) says whether an object came from that constructor with one of the game's own items, for BCLib's lowered remainder setter ([fabric.md](fabric.md#bclibs-potion-remainder)). It stops saying so after a counted or refused access that may have changed an item's holder (`derived_answers.rs`).

`-Ddecaf.placeholders.unguarded=true` leaves the guard out, only to measure it, and `RewriteCache` keys the switch.

**Cost.** Nearly every method with a cast or a null check is now rewritten, so more classes go through the rewrite and its stack-map regeneration on a cold load. Measured on agentbox standard-4 with `decaf-hotspot run` (release), H3's shims `70d9b323f`, `DECAF_JVM_OPTS="-XX:+UseSerialGC -XX:+UseCompactObjectHeaders -Xmx640m"`, median of 3 `load_and_entry_ms`. Each sample is `unshare -rn decaf-hotspot run --facts <side>/facts.txt --cp <runtime classes>:<side>/shims.jar:<libs> --kind main|neoforge <jar>`, with the parity board's inputs. Cold adds `-Ddecaf.rewrite.cache=off` to `DECAF_JVM_OPTS`. Warm points `-Ddecaf.rewrite.cache` at a directory of its own, which one discarded run fills first. The unguarded column also adds `-Ddecaf.placeholders.unguarded=true`.

| Jar | Classes rewritten, cold (guarded / unguarded) | Cold ms (guarded / unguarded) | Warm ms (guarded / unguarded) |
|---|---|---|---|
| BedrockSkins 2.2.0 | 19 / 15 | 621 / 548 | 556 / 544 |
| CrashAssistant 1.11.14 | 1 / 1 | 465 / 463 | 483 / 465 |
| CustomPlayerModels 0.6.27f | 43 / 22 | 5,096 / 4,913 | 5,014 / 4,779 |
| JEI 31.14.0.72 (Fabric) | 39 / 26 | 739 / 706 | 801 / 778 |
| Runes 1.3.2 | 17 / 16 | 2,803 / 2,755 | 2,673 / 2,722 |
| FancyMenu 3.9.14 (NeoForge) | 29 / 12 | 619 / 566 | 457 / 473 |
| Xaero's Minimap 26.6.2 (NeoForge) | 130 / 62 | 860 / 748 | 698 / 631 |

Measured again after the H2 review's guard extensions (2026-12-04, on `3ba8bcdbd` plus this branch). The extensions rewrite few more classes than the first round's guard (Xaero's Minimap 127 to 130); most classes that call `toString` or `Objects` methods already had a cast or a null check. The guard rewrites 1 to 2.6 times as many classes as no guard. The largest cold costs are Xaero's Minimap, +112 ms (+15%) for 68 more classes, CustomPlayerModels, +183 ms (+4%), and BedrockSkins, +73 ms (+13%); the first round measured Xaero's at +62 ms, so run-to-run spread is tens of milliseconds. Iris and Fabric FancyMenu are refused before timing on both settings. A warm run still rewrites the classes the cache cannot keep (Xaero's 80 / 29), so its column carries part of the cold cost.

**Cost while running.** The H2 review's loop runs 300M iterations of a null check, a `checkcast` and a reference `==` on ordinary objects, about 900M guarded uses. Measured on agentbox standard-4 with `decaf-hotspot run` (debug build, `-Ddecaf.rewrite.cache=off`), median of 3 `load_and_entry_ms`:

| Guard | Unguarded | Guarded, no final shim placeholder | Guarded, one final shim placeholder exists |
|---|---|---|---|
| `instanceof Placeholder` only (the first round's test) | 297 | 349 | 370 |
| `isPlaceholder` with marks (this round) | 279 | 363 | 407 |

The last column runs a second jar whose entrypoint first takes one final shim placeholder; the first row's guard ignores it. The two rows ran in separate launches; the unguarded column shows the run-to-run spread. The marks add about 14 ms with no final shim placeholder and 37 ms with one, on about 900M uses: at most 0.04 ns per guarded use. Everything else is the `instanceof` guard itself. The test for a marked class is a call site whose target is a chain of `Class.isInstance` on constant classes, so the JIT compiles it to class compares and deoptimises when a class is added. A volatile array of the marked classes cost about 0.7 ns per iteration instead, and was dropped.


#### Known gaps

The call is counted already, so a verdict is never clean. What still answers without a refusal, or refuses differently:

- **JDK and library code is not rewritten.** A placeholder handed to it is observed silently wherever the JDK looks at it without calling an overridable method:
  - `Optional.ofNullable(p).isPresent()` answers `true`. `List.of(p)` and `Set.of(p)` check for null and store it.
  - `IdentityHashMap` hashes and compares by identity. A `HashMap` or `HashSet` used as a value store (`map.put(k, p)`) stores it, and a final shim placeholder used as a key is hashed by its inherited `Object#hashCode`.
  - `new TreeMap(cmp)` with a placeholder `Comparator`, and a one-element sort with one, never call the comparator.
  - `Class#isInstance`, `Class#cast` and reflection on objects the mod did not get through a guarded `getClass()`.
- **Collections store what they are given.** The JDK's `ArrayList` stores a placeholder and gives it back, and the later use refuses naming the producing call. The interpreter's list model counts `List#add` with an unknown value, and its `get` answers that list's own counted placeholder (`tests/placeholders.rs`, `a_placeholder_in_a_collection`). The reviewer judged HotSpot's behaviour the honest one; the interpreter-side model change is tracked separately.
- **Concatenation names a different call.** The interpreter counts `String#valueOf(p)` (and `StringBuilder#append(p)`) as a host call with an unknown argument, and refuses its counted answer at the concatenation, naming `String#valueOf`. HotSpot's guard refuses the argument at that call site, naming the call that produced the placeholder, and counts nothing more. Both stop at the same point (`tests/placeholders.rs`, `concatenation_names_a_different_call`). A lone `String.valueOf(p)` whose answer the mod only keeps is the exception: the interpreter runs on with `valueOf`'s counted answer, and HotSpot refuses at the call. Inside JDK code, which is not guarded, the generated `toString` refuses instead, as `java/lang/Object#toString()Ljava/lang/String;`.
- **A final shim placeholder used inside the JDK.** Its inherited `Object` methods answer when the JDK calls them (`HashSet#add` hashes it), unless the shim declares them, since only mod code's call sites are guarded. Its own methods are bridge stubs and refuse it as a receiver.
- **No placeholder.** Types without one still refuse at return. Where a mod drops the answer (CrashAssistant's Mixin plugin drops `System.setProperty`'s `String`), the interpreter goes on and HotSpot stops. One case is handled at rewrite time. A direct static `CompletableFuture.runAsync(Runnable, Executor)` immediately followed by `pop` with no intervening label or other element links its normal site (GUARD or COUNT) with a void stack effect. When the executor is a real supervised pool (`ModThreads.supervised`, a pool built under a mod origin) and the runnable is a non-placeholder, the guarded site submits the task exactly as a held `runAsync` would: it runs on the pool's worker, owned by the submitting mod's window and attributed to it, and only the future is dropped, as the mod drops it. Nothing counts the submission. Its worker, any unobserved completion and anything still running at the window end count under the usual `ModThreads` rules (threads.md §4.1). A null executor or task throws what JDK 25 throws first (`Objects.requireNonNull(executor)`, then `Objects.requireNonNull(runnable)`: a message-less `NullPointerException`), and nothing counts. Every other executor takes the counted path below. In production `InlineExecutor` is never built (only test hooks build it), so there a discarded submission to anything but a supervised pool counts and refuses. For the inline proof only a non-null, non-placeholder runnable and an open, exact `InlineExecutor` with no prior drop qualify. The first such drop marks that executor for its remaining lifetime. A later submission, execution, shutdown, termination query, wait or close on it counts and refuses, even when the mod caught an earlier refusal. A skipped task could change both queue order and observable state. Other executors remain usable. Each call keeps its original member descriptor, operand tier, context charge and file epoch. The count covers omitted synchronous submission effects and errors (including any call to a pool's thread factory) as well as the task itself. No future is exposed and reaching the next instruction establishes nothing about scheduling success. A stored, passed, returned or inspected result still refuses at return, as do other executors and overloads. `throw` cannot happen: a `Throwable` has fields, so it has no placeholder.
- **Data back to the host.** A placeholder that Java hands back to the host as data, such as a supplier's answer or an argument a model stores, decodes to the same unknown value, and the host keeps it as the interpreter would. Its first use on the host side is then the interpreter's refusal.
- **A forged mark.** A mod class cannot be a placeholder: `decaf.rt.*` is refused at define time, and a final shim's mark lives in the runtime's own table.
- **Reflection-only differences on modelled codecs.** Codecs materialized by `decaf.rt.DfuCodecs` and `stream_codec.rs` match Minecraft 26.3 on runtime class, `toString()` shape, cross-codec instance and hidden-lambda class identity, `equals`/`hashCode`, combinators, error messages, `DataResult.Error#messageSupplier()` owner/shape, and counted refusal on unmodelled decode/encode, with two remaining caveats:
  1. On surfaces outside the pinned Fabric declarations, `StreamCodec#dispatch` (`StreamCodec$6`) stores its receiver and functions only in the host model. On pinned Fabric the fresh shim also holds the original Java references in `this$0`, `val$type` and `val$codec`.
  2. Lazy-refusing inner codec leaves (`EnvironmentAttributeMap.CODEC_ONLY_POSITIONAL`, `MobSpawnSettings$SpawnerData.CODEC`, `Variant.MAP_CODEC`, `Variant$SimpleModelState.MAP_CODEC`, `CuboidItemModelWrapper$Unbaked.MAP_CODEC`, `ComponentSerialization.CODEC`, `SinglePoolElement.processorsCodec()`, `WithLifecycle` in `IntProviders.CODEC`/`ItemStackTemplate.CODEC`/`BlockPredicate.CODEC`) use a `java.lang.reflect.Proxy` reachable only through deep reflection on wrapper fields (`Field#setAccessible`, which is REFUSED on HotSpot). Every Decaf-defined hidden lambda (`Owner$$Lambda/0x...`, defined via `MethodHandles.privateLookupIn(owner)` + `ClassOption.NESTMATE`) is emitted by `DfuCodecs.defineExactLambda` with the exact `InnerClassLambdaMetafactory` shape (flags `0x1010`, `private final arg$1..N` fields with real capture types, `private` constructor with matching descriptor, single `public` SAM method, exact interfaces, exact nest host, and sharing the owner class's `ProtectionDomain` — the shims jar rather than the game jar, a shim-wide property). On the production shim surface (`fdcd7c055`), `net.minecraft.IdentifierException` replays MC 26.3's exact `super(StringEscapeUtils.escapeJava(msg)[, cause])` prologue and constructs with zero counted calls (no bridge special case: the carrier test removes none and asserts it on a ShimGen-compiled production surface), so `Identifier.CODEC`'s error supplier also takes the verified `[String, IdentifierException]` shape. As a safety net (B1/B1″), `Policy`, `LibraryPolicy`, and `Boundary` guard both direct/reflective `Class#getDeclared*` / `getRecordComponents` / `getNestMembers` and unrewritten parent-library reflection readers (`FieldUtils`, `MethodUtils`, `ConstructorUtils`, `ClassUtils`, `Gson`, `TypeToken`, etc.) so any Decaf-defined hidden class NOT in the oracle-verified set is **COUNTED** rather than exposing a synthetic shape (while normal DTOs and verified hidden classes pass with zero counts). The one unverified hidden class Decaf builds is `Identifier.CODEC`'s error supplier on a surface without a verified `IdentifierException(String)` constructor, and building it counts `net/minecraft/IdentifierException#<init>(Ljava/lang/String;)V` every time (review r5): that is the closed guarantee. The walk below is defence in depth only, and it does not fail closed: a hidden class reached through a route it doesn't follow (a static field, a mod `ParameterizedType`, an array class, a serializer registered on a `GsonBuilder`, `getAdapter(Object.class)`) is seen without a count at that call, already covered by the construction count. The guard finds the hidden class by walking the call's arguments, and the walk never runs mod or library code: it reads mod and library objects' fields reflectively, iterates only JDK containers whose iteration is pure (`ArrayList`, `HashMap`, `List.of`, ...), and counts the call on a JDK wrapper or view (`Collections.unmodifiableList`, `keySet()`), a field it cannot open, or a graph past 16 levels or 4096 objects. A receiver counts only when its own class is unverified or it carries a type (`Type`, Gson's or Guava's `TypeToken`): a receiver could only have absorbed a hidden class through an earlier guarded call, which was already counted. A session that never built an unverified hidden class skips the walk entirely.

### Pinned Fabric stream codec construction

On the paired Fabric facts and routes, `bridge/stream_captures.rs` fills the synthetic final fields of each fresh, already admitted codec. This covers `StreamCodec.unit`, `map`, `dispatch`, all fourteen `composite` overloads, the two-argument `ByteBufCodecs.idMapper` and `collection` factories, `optional`, and the one-argument `fromCodec`, `fromCodecTrusted`, `fromCodecWithRegistries` and `fromCodecWithRegistriesTrusted`. The returned object owns the Java references. Nested callbacks and codecs can collect with the wrapper.

The four `fromCodec` factories only store their codec in 26.3 (`ByteBufCodecs$19`, or `$20` with registries), so building one no longer counts on the verified Fabric route. Selected Mixins on the factory, the tag or DFU wrappers or `NbtOps` keep it counted, as does NeoForge. `encode` and `decode` still count, and nothing is sent. The shim fills `val$codec` only; its NBT codec and `NbtOps` fields stay null. A codec that is itself a counted placeholder, and the overloads taking an accounter supplier or `DynamicOps`, keep the counted path.

`TagKey.streamCodec` does not count on the pinned Fabric surface. 26.3 maps `Identifier.STREAM_CODEC` with a function that captures the registry key and with `TagKey::location`, so each call returns a fresh `StreamCodec$4`, as `ResourceKey.streamCodec` does. Farmer's Delight puts one in a two-part composite and passes that to `ConsumeEffect.Type`. The constructor, its accessors, `encode` and `decode` still count. A selected Mixin that may change the factory or its function leaves the call counted.

A mod's own `StreamCodec` inherits the default `cast`, `map` and `dispatch`. These answer on the mod's object itself: `cast` returns it, and the built codec keeps it as `this$0`. `encode` and `decode` on the built codec still count.

Three fields still count because their exact runtime classes are unknown. These are the `STREAM_CODEC` fields of `Vec3`, `SuspiciousStewEffects.Entry` and `DataComponentPatch`. For each, the session can retain the canonical host value together with its original guarded Java object. The bridge checks the static route, the pinned declaring classes, handle provenance, object identity and argument role. Only a codec parameter of a two- or five-part composite or a two-argument collection can use that association. The Java field retains the original guarded object. Mixed unknowns follow the ordinary counted path. Direct use of a leaf and unsupported wire operations still refuse.

`Variant.MAP_CODEC`, `Variant.SimpleModelState.MAP_CODEC` and `CuboidItemModelWrapper.Unbaked.MAP_CODEC` do not count on the pinned Fabric surface. Each is DFU's own record codec with 26.3's keys, so a mod can put it in a codec of its own, as Traveler's Backpack, Lootr and Farmer's Delight do. `Variant`'s record holds the state's keys inline. Decoding data, encoding and `toString()` still count and refuse. A selected Mixin that may change the field, or that has code in the class initializer or in the lambda that lists the keys, leaves the read counted. One that may change the state's codec leaves `Variant`'s counted too. `Variant.CODEC` still counts.

`ItemTintSources.CODEC` and `ExtraCodecs.ARGB_COLOR_CODEC` do not count there either. Traveler's Backpack puts them in its item model and tint source codecs. Both are the graphs 26.3 builds, so what DFU does alone is exact: names, a missing `type`, an integer colour. Looking up a tint source's id, encoding one and converting a vector colour still count and refuse. A selected Mixin that may change either field, or that has code in `LateBoundIdMapper.codec` or `ExtraCodecs.idResolverCodec`, leaves the read counted.

`FluidVariant.PACKET_CODEC` does not count on the pinned Fabric surface (`bridge/vanilla_statics.rs`). Fabric Transfer API 8.0.29 copies it from `VariantCodecs.FLUID_PACKET_CODEC`, a two-part composite, so its class is `StreamCodec$8`. A selected Mixin that may change either field leaves the read counted. `encode` and `decode` still count.

`ByIdMap.continuous` accepts dense enum tables for ZERO and WRAP. It recognizes a tracked `Enum.ordinal` reference, a verified ordinal adapter or a direct private final int read on a final enum. The loader checks adapter and getter bytecode after weaving. The bridge validates a private snapshot, releases bridge state, calls the actual getter once per element and checks each result. The returned lookup owns its sorted copy.

The bridge verifies the parent class loader and SHA-256 digests for `ByIdMap` and its strategy enum. The factory accepts only the original ZERO or WRAP static field object with its matching name and ordinal. Other getters, strategies and malformed inputs retain the counted path. A strategy crossing on any other host call still uses ordinary enum field dispatch.

### Stack observations during codec callbacks

The sandbox counts a mod's observation of a Decaf frame through `Throwable.getStackTrace`, printing to a writer or stream, `Thread.getStackTrace`, consumed `StackWalker` frames, throwable serialization, and the guarded Apache Commons and Guava trace readers. This includes the launcher tail under an entrypoint. `Thread.getAllStackTraces` counts outright. A walk that stops in the mod's own frames can remain exact.

A method reference can dispatch straight to a mod override. Its caller is the method applying the reference, even when the class that bound the reference has already returned. A private retaining walker identifies synthetic static forwarders at every application depth. The guard drops them from the mod's walk, including class-only walks, and skips them when finding the caller of an override. It preserves the original frames supplied by the mod's walker. A visible rewritten proxy or method-handle dispatch frame counts, as does an ambiguous alignment. A trace array containing a forwarder counts.

A nested observation inside an early-exit `forEach` action can see the JDK stream implementation. On JDK 25 a sequential stream head calls the action from `StackFrameTraverser.forEachRemaining`. Decaf's filter adds two `accept` frames there. The retaining walk identifies these calls only within a traversal marked by the guard. Nested callers and walks, including class-only walks, see the original traverser frame. A filter supplied by the mod keeps its own sink frame. A deeper observation of `AbstractPipeline.copyInto` can still count even when the mod filter would have put it there on the JDK. Reaching extra pipeline machinery below the traverser or an uncertain dispatch counts. Reading only the first mod frame stays exact.

A spliterator from the filtered stream can buffer a frame before calling the mod. By that point the original JDK traverser may have returned. Inside a guarded walk, an observation that reaches the JDK stream spliterator wrapper counts. This can also count an unrelated wrapper inside the callback. Ordinary spliterator callers outside a walk keep their JDK identity. For `forEachRemaining` the original traverser can still be present, but the extra pipeline beneath it counts even when there is no terminal sink.

With `SHOW_HIDDEN_FRAMES`, JDK 25 can expose the hidden `WrappingSpliterator` adapter for `consumer::accept`. A plain walker stream calls the action from the traverser. Decaf's filter adds the adapter, but the mod's own `unordered()` can also introduce it without leaving a sink frame. A walk reaching that adapter directly above the guard's filter counts in both cases. This loses a valid answer for `unordered()`. A visible mod filter on the outer source gives the adapter its own sink and keeps it observable. Filtering the adapter out of the inner walk still counts because that walk already reached the adapter. Reading only the action frame costs nothing, including with `DROP_METHOD_INFO`.

`StackWalker.getCallerClass` invokes the mod's walker first to preserve the JDK exception for missing `RETAIN_CLASS_REFERENCE`. The private walker uses default visibility for the answer. A Decaf caller or a method reference to `getCallerClass` itself counts. Reading a successful `StackFrame.getByteCodeIndex` counts even on a saved frame because the index can refer to rewritten bytecode. Class-only frames still throw the JDK's own exception. A reflective invocation runs the JDK accessor so that `Method.invoke` wraps the exception in `InvocationTargetException`. A successful reflective index read counts once under `Method.invoke` and returns a placeholder that refuses use. Looking up the method on the frame's package-private runtime class instead preserves the JDK's `IllegalAccessException` before the accessor runs.

Before printing, the guard checks the root, causes and suppressed throwables. It counts an uninspectable class or a trace accessor or formatter whose dispatch has not been verified. This includes an override of `getReason` called indirectly by the inherited JDK message formatter of `FileSystemException`, `InvalidPathException` or `URISyntaxException`. A callback in the header or the destination could append a suppressed exception after the check. The rewrite records exact JDK `PrintWriter` and `StringWriter` pairs and `PrintStream` and `ByteArrayOutputStream` pairs constructed directly with an optional auto-flush flag. Other print destinations count. A counted print writes nothing. The same checks apply to the actual argument array of a reflective trace reader.

The Commons Lang root-cause readers build a list using equality. They count a cause with custom `equals(Object)` before that callback can replace its trace. This applies to the array, list and print routes, including reflection. Direct JDK printing uses identity and still prints a fixed chain containing such a cause.

**Conservative counts.** Benign destinations built through `PrintWriter::new` or a `PrintStream` constructor with an explicit charset lack a verified constructor record. The formatter check also counts a fixed `MissingFormatArgumentException` even though its JDK message reads only a string. Each of these prints loses otherwise valid output and charges the call. The logging path still formats a throwable handed to a logger. Throwing and reading a message alone cost zero counts.

**Open (uncounted, and so on 659f6da3d too; listed for a later round):** (1) library code that reads the stack itself and hands the mod the answer: Log4j's public `StackLocatorUtil` (`getCallerClass(int)`, `getCurrentStackTrace()`, `getStackTraceElement(int)`) and slf4j's `Util.getCallingClass()`, called from an entrypoint, answer Decaf's launcher frames (`decaf.rt.fabric.Entrypoints`); (2) the mod class loader is unnamed, so a `ClassCastException`/`LinkageError` message names it `decaf.rt.fabric.FabricClassLoader @hash` where the game says `'knot' @hash`, and a mod frame's `StackTraceElement#toString()` lacks the game's `knot//` prefix: reading such a message is not exact; (3) an entrypoint class is initialised through a method handle rather than Fabric's `Class.forName(name, true, loader)`, so `getCallerClass()` in its static initialiser answers `jdk.internal.misc.Unsafe` where the game answers `java.lang.Class`.

`tests/placeholders.rs` runs each kind on both runtimes from a synthetic surface (`tests/placeholders/`; its `Token` shim is made final, as the full ShimGen keeps it). Each kind is stored, passed to jar code and to another host route, captured by a lambda, and held in a `static final`. It is then used through each of the following:

- a method, a field, `toString`, `hashCode`, `equals` and `getClass`;
- a cast, `instanceof`, a null check, `==` and `synchronized`;
- `System.identityHashCode` and the `Objects` checks;
- a bound method reference and an unnamed pattern switch;
- a typed array store and `System.arraycopy`;
- a refusal the mod catches.

The two runtimes agree on whether each one runs, which call a refusal names, and what is counted, except for the collection and concatenation cases above, which have tests of their own.

## Values across the boundary

Java → host: primitives by the descriptor; `String` → `Value::Ref(Some(text))`; boxes → the interpreter's box values; any other object → the value it already stands for, or the value Decaf would make for it the first time (a `Class` handle, a lambda's callback key, a shim enum constant, or a jar object `class#n`).

Host → Java, by the declared type:

- A `FileSystem` never crosses as a value: a `Path` crosses as the JDK's own path object, so `Path#getFileSystem` is answered by the JDK. H6 owns what a mod may then do with that path.
- `Optional` crosses as the JDK's `Optional`, with its payload converted the same way.
- A `String` is a new Java `String` on each answer, except a stored field's (below).
- For the 26.3 Fabric creative tab constructor, the JVM can supply the live `CreativeModeTab.Row.TOP` and `CreativeModeTab.Type.CATEGORY` singletons. The bridge checks pinned facts, the original route table, enum membership, an exact declared static field and JNI reference equality to that field. These objects keep their Java-origin handles. Only those same live objects can come back, with the ordinary type and lifetime checks. This gives no answer for enum order, lookup by name, new enum values or a host static query. Constructor calls and subsequent field writes still take their ordinary routes.
- A shim enum value crosses as the real enum constant. The constant is the one whose host value this is: the interpreter identifies two reference texts by their text and two handles by `same_object`. NeoForge's `Dist` constants arrive as `Ref("dist/DEDICATED_SERVER")`, which is text; 16 corpus jars used to stop on `FMLEnvironment#getDist` with "none of `Dist`'s constants".
- A counted call whose interpreter answer is `null` crosses as Java `null`. The call is already counted, and `null` is observable exactly as the interpreter's `null`. A modelled placeholder (a collection, an opaque codec) still refuses: its identity on the JVM is something the interpreter answers through its models.
- A Java array argument is read and imported into the runtime before a model call, so a varargs array a mod built reaches models that read its elements. `Component#translatable(String, Object[])` used to stop JEI with "array is not owned by this invocation".
- An object the *interpreter's* model allocated from a library class has no carrier. Curios' `ModConfigSpec$Builder#configure` answers an `ImmutablePair` allocated in the interpreter's heap. Crossing it needs the model's object fields, which is H4's "no Java object field replication". It is a counted refusal, as before.

### Fabric feature flags during menu registration

The Fabric 26.3 bridge carries two static feature sets on the pinned `fdcd7c055`
release. `FeatureFlags.DEFAULT_FLAGS` and `VANILLA_SET` share a host handle.
`FeatureFlagSet.of()` returns the separate empty singleton. Each Java object stays
pinned for one session. Fresh sets with the same bits have their own serials and
do not qualify for this route.

The check uses the verified Fabric facts and the route table built from them.
Before allocation, `Carriers.isFeatureFlagSetShim` checks the shape of the set
class and the SHA-256 pins for both the set and its static owner. The final set
has no interfaces.
The generated `equals` and `hashCode` call the host model. The inherited
`Object.toString` calls that same hash function. When refreshing the release, run
`feature_flag_set_static_identity` with the pinned shims and check both class files
before changing either pin.

The Runes test checks menu registration before the altar is constructed.
In the ordered 195-input replay,
CreativeCore registered `creativecore:container` and then failed to load
`ArgumentTypeInfosAccessor`. Easy Anvils reached a lookup on the unknown registry
of registries. These advances added one menu, bringing the total to 280 registrations.
Both entrypoints still failed, leaving 115 failures.

### Fabric registration and callbacks

Only the selected Fabric registry sync archive and its active mixin config establish the delayed-freeze phase during server-side main initialization. In that phase a verified `BuiltInRegistries.registerSimple` installs a fresh mapped registry and retains its key and bootstrap callback. The actual game defers that callback until content creation. The bridge models registration only. It keeps entry identity and insertion order, and allows a negative membership answer only while the new registry is complete. An intervening unknown host call or bridge refusal invalidates that proof, including a refusal on another thread in the same session. Reverse lookups through `getKey` and `getResourceKey` stay counted because the first interned identifier may differ from a later registration argument.

Registry-sync 8.0.7 installs an alias check on its private entry-added event and runs listeners synchronously. A registry that exposes this event or receives an alias operation can no longer prove that a write only binds the new entry. The bridge counts `registerSimple` after the root event escapes, and counts later entry writes to an affected simple registry. This proof covers the selected server pack's registration hooks. TerraBlender's injection only acts on the existing material-rule registry, which the known-key check excludes. Additional game mixins that change these writes require independent review.

A client has one reviewed selection, the 198-jar 26.3 pack. `client_simple_registry_plan` pins all 389 selected archives in class-path order, including those without Mixins, and the ordered config rows. Only that selection admits `registerSimple`, and only inside a main initializer, before registry sync's client `MinecraftMixin` freezes the registries. It opens none of the other server-only registry models. A changed, added or reordered archive keeps the call counted.

The built-in block entity registry keeps the exact Java product for the session after a successful registration, including calls that return a holder. This also applies to partial early Fabric runs, which have no registry sync. The constructor can create an intrusive holder only during verified registry initialization. That covers Fabric's product and a direct `new BlockEntityType(factory, set)` of exactly that class; a mod subclass stays counted and refused. The direct constructor also needs the pinned registry sync's delayed freeze, because the real one throws on a frozen registry. On a client only that ordering is established, so the direct constructor returns a product but keeps one count for the holder it lacks. Audited `BlockEntityType` Mixins keep that count on either side. Outside that window, a read of `builtInRegistryHolder()` counts even if a registry lookup can return the product. The `block_entity_builder_early_registration_lifetime` fixture checks both the loader's Fabric builder and the release shims under garbage collection.

`Block.builtInRegistryHolder()` answers for the game's own blocks on a Fabric surface. The 26.3 constructor stores the reference `createIntrusiveHolder` returned in a final field, and `register` binds that same reference, so the answer is the one `Registry.get` and `wrapAsHolder` give. It counts when a selected Mixin may change the getter, a `Block` constructor, the field or `createIntrusiveHolder`, and when the run saw another registration at the block's id. A mod's own block still counts, registered or not.

`BlockFamilies.getFamily(Block)` and `BlockFamily.get(Variant)` answer from the 61 families whose base block a `Blocks` constant holds, as the pinned 26.3 `BlockFamilies.<clinit>` builds them (`block_families_26_3.tsv`). A `Block`, `RotatedPillarBlock` or `NetherrackBlock` constant that is the base of none answers `null`. Each family is one Java object for the session, and its members are the blocks' own objects. Both count under any selected Mixin on `BlockFamilies`, `BlockFamily`, its builder or its variant enum. The lookup also counts under a Mixin that gives the block an `equals` or `hashCode`, for an id registered again, and after any call of `familyBuilder`, which Fabric's data generation API makes public. A mod's own block, the copper, wool and concrete families, blocks of other classes and every other `BlockFamily` member still count.

`EntityType$Builder.build` has its own window (`bridge/entity_freeze.rs`). It returns a product only when the pinned registry sync delays the freeze and a `main`, `client` or `server` entrypoint is running, since the loader runs all three before that freeze. Anywhere else the call counts, with the check `registry_phase` in the diagnostic report. A launch without registry sync is one such case, because bootstrap has already frozen the registry. The bridge keeps each product's Java object until the freeze, as `unregisteredIntrusiveHolders` does. After the last entrypoint, a product with no registration seen adds a `registry freeze` failure, so the run is never `ran-clean`. `builtInRegistryHolder()` still counts.

`BuiltInRegistries.acquireBootstrapRegistrationLookup(Registry)` uses the same window (`bridge/registration_lookup.rs`). For a vanilla registry it returns a new `MappedRegistry$1`, the game's own lookup, which is not counted. Its `getOrThrow(TagKey)` is counted and returns the counted placeholder: 26.3 always returns a `HolderSet.Named` there and never throws, but Decaf does not say whether the set is bound or what it holds, so every use of it refuses. The lookup's other members count and refuse. After the freeze, or under a Mixin in one of these bodies, the factory counts as before.

On verified mapped registries, `Registry.byNameCodec` and `Registry.holderByNameCodec` construct fresh DFU wrappers each time. Mod-owned MappedRegistry instances may also be captured after checking their exact class and digest. Their constructor stays counted. A data operation that requires a registry lookup still counts and refuses.

Fabric Loader 0.20.1 exposes a new unmodifiable list view of the resolved containers on each `getAllMods` call. For a complete resolver selection, the bridge materializes the ordered, session-pinned container references and runs streams on the JDK lists. `getContainedMods` uses the shared empty list for zero candidate IDs and a fresh ArrayList otherwise. Unverified origins and incomplete resolver data stay counted.

The registered `Stats.CUSTOM` type has one identity for the session. Its registry indexes identifiers. The item-stat lookup cannot establish the identity of a cached custom stat or the formatter it captured. These operations still count.

A component builder keeps the original explicit persistent and network codec inputs. Each build captures its own snapshot. A counted setter clears the corresponding evidence on the original builder even if its return value is discarded. With no known non-null input, a build counts if a slot is unknown. Two known null inputs throw `NullPointerException` with message `Missing Codec for component`. A cache wrapper or implicit stream adapter cannot be recovered by returning the input codec. Straight-line Fabric bytecode can feed the audited UUID, compound tag and custom data fields directly to their matching setters. Unknown results and unsupported observations stay counted.

The built-in root `BuiltInRegistries.REGISTRY` has a separate, session-pinned
identity. A positive lookup by identifier or matching root key can return a
captured built-in registry. The capture cannot prove missing entries, ordering
or the identity of the root's own key. These operations and root writes stay
counted. A jar-created registry with the same name has its own entries and
its own Fabric registry event.

For `Registry.register` with an identifier or resource key, the JVM can return
the original object if the host confirms the same origin and the argument kind
matches the overload. This preserves identity even when the host had to count
a gap in the object's settings. Such a registration can remain untyped.

The boxed `Optionull.mapOrDefault` route retains the original Java references.
It checks all three operands, releases the host borrow, and calls the mapper
once for a present input. It checks the result in the same session. The null
case returns the fallback without invoking the mapper. Closed levels and
unknown placeholders remain subject to the bridge's checks.

### Block state definitions

On the pinned Fabric boxed bridge, a JVM block constructor may establish a
verified state definition. The model checks a single side-effect-free
`StateDefinition.Builder.add` in the most specific linked override, and
checks that every static field resolves to a live, captured property.
A slot may also name a constant element of a mod's own `static final`
property array. The bridge reads that element from the live array after the
vanilla constructor call. A null array or element, an index past the end and
an array of another runtime class than its field declares publish nothing.
A mod's own scalar property field may lack `final` if the class whose
definition reads it declares it and stores it exactly once, in its own
`<clinit>`. The bridge reads the object the field holds at the constructor
call, so an earlier store by another class is seen and a null field publishes
nothing. A second store, a store in any other method, a `putstatic` method
handle, a non-final array and a non-final field of any other class stay
refused.
An explicit superclass call is accepted only when the 26.3 capture proves
that the direct vanilla superclass inherits Block's empty implementation.
The bridge checks selected mixins on the constructor owner, JVM bases,
state definition, builder and state classes before publishing a graph.
A hook on construction or a modeled state operation, or an unresolved
selector, counts the constructor and prevents publication. A hook on
`registerDefaultState` alone counts the explicit writes and
counts every default read unless the initial field is proved unchanged.
The writes inside the constructor count too, once it has ended, unless its
definition was published, the handler is proved below to leave that block
alone, and the state the vanilla constructor registers is known. Then the
stored default is the game's, reads answer it, and nothing is unknown
(`StdHost::constructor_default_kept`). A constructor that fails, publishes
nothing or runs under any other handler counts as before.
Before any explicit write, Block and HorizontalDirectionalBlock retain
the initial state if the sole RETURN handler exits on a property absent
from the complete graph. This requires an exact hasProperty branch and
a verified literal integer property initializer. A matching name, an
additional handler or any explicit write ends this proof. The definition
and `any()` remain independent of
those writes. Otherwise the constructor retains its existing counts.
Unsupported overrides or properties, duplicate names and unknown sources
stay counted. One `add` may name at most 11 properties. The whole graph is
built at once up to 128 combinations. A verified declaration
with the full pinned DyeColor domain can reach 512 combinations, covering
16 colors and at most 32 other combinations. The product is bounded before
allocation. Each non-result local reference is released inside the JNI loop.

A larger verified definition, up to 10240 combinations, is lazy: the
definition is bound to its block with no states, and a state gets its row and
its Java object when a call first names it. Only a state that gives every
property a value of its domain is a member. The definition then holds each
state handed out in a chain of two-element lists, so a repeated read is the
same reference for the life of the block. Only `getPossibleStates()` expands
the complete graph. A product above 10240 keeps the counted constructor.
The live constants must match the complete 26.3 order and captured labels.
BaseEntityBlock inherits the getter for this definition. Its route requires
a linked hierarchy without a getter override.

A verified definition and its states are exact shims. The Java block holds
its definition, which holds all canonical states (a lazy one, those handed
out so far). Reverse owner fields keep
the block alive from any state. This graph needs no session pin.

`hashCode()` on a verified state answers the identity hash of that Java object.
26.3 `StateHolder.hashCode` only calls `Object.hashCode`, and no subclass
overrides it. The graph above keeps the object, so the number holds for the
life of the block. A selected Mixin on `hashCode` of `StateHolder`,
`BlockStateBase` or `BlockState` counts the constructor. States known only by
text, and `toString` on any state, keep their counts.

`equals(Object)` on a verified state answers whether both references are one
object, because 26.3 `StateHolder.equals` is final and only calls
`Object.equals`. It is answered for `null` and for another verified state, and
counted for any other operand. A selected Mixin on `equals` of those three
classes counts the constructor too. `Set.copyOf` needs this whenever two
states land in one slot.

`LivingEntity.createLivingAttributes()`, `Mob.createMobAttributes()`,
`Monster.createMonsterAttributes()`, `Animal.createAnimalAttributes()` and
`AbstractHorse.createBaseHorseAttributes()` (`attribute_builders.rs`) are replayed
from their 26.3 bytecode on a real
`AttributeSupplier.Builder`. BetterEnd's Mixin at the return of the first is known by
its SHA-256 and has to be certain to apply. Its `EndAttributes` method then runs
there as the mod's own bytecode, and registers the mod's attribute. Any other
Mixin in these bodies keeps the count. `add` accepts the `Attributes` constants
and a holder of an attribute whose `Attribute` constructor was answered, and
refuses a placeholder. The horse factory is also answered through `SkeletonHorse`,
the owner a mod's subclass of it reaches the bridge with, unless a Mixin may add a
method of that name and descriptor there. A factory called through any other
subclass, and any other class's factory, stays counted. The builder does not
keep its rows: `build()`, `FabricDefaultAttributeRegistry.register` and every
read stay counted, so no attribute reaches the game this way.

`StatePropertiesPredicate.Builder.properties()` and `build()` (`state_predicates.rs`) are
exact while the builder has no matcher. In 26.3 the first is `new Builder()`, whose only
field is an empty `ImmutableList.Builder`. The second is
`Optional.of(new StatePropertiesPredicate(matchers.build()))`. The product is a real record
with the real empty `ImmutableList`, and `properties()` reads it back. The record's
constructor is one field store, so a mod's own list is kept too. `hasProperty` stays counted
and ends the builder's answers: a later `build()` counts and refuses at return. `matches`,
`checkState`, `toString`, `hashCode` and `equals` stay with the host. Any selected Mixin on
the record or the builder, or another surface, leaves all of it counted.
`StatePropertiesPredicate.CODEC` still counts each read. It admits the three registration
defaults and `optionalFieldOf(String, default)` (Athena's `ModelConnectionCondition.State`)
under `game_static_exact`. An absent field decodes to the captured default. A present one,
the codec's name and its mappings refuse.

`EntityTypeTest.forClass(Class)` (`entity_type_matchers.rs`) is exact. In 26.3 it is
`new EntityTypeTest$1(cls)`, whose only field is the class. The answer is that shim class with
the class in its real field, so a typed array, `==` and a map key see the game's object.
`getBaseClass()` reads the field. `tryCast` answers as a mod's own `Class.isInstance` does: a
placeholder, an interface only an unwoven Mixin adds and a host object of unknown class still
refuse. `forExactClass`, and `tryCast` of a test made for `null`, stay counted. Any selected
Mixin on `EntityTypeTest` or `EntityTypeTest$1`, or another surface, leaves all of it counted.
The world's `getEntities` calls stay counted, whatever test they get.

`EntityDataSerializer.forValueType(codec)` (`entity_data.rs`) is exact. In 26.3 it is one
capturing lambda of `EntityDataSerializer$ForValueType`. The answer is that lambda, linked in the
pinned shim interface by HotSpot with the game's own bootstrap arguments: one hidden class for
the session, a new object for each call. `codec()` hands back the captured codec, a `null` too,
and `ForValueType.copy(value)` the value. So `SynchedEntityData.defineId` and `createAccessor`
take it as they take a mod's own serializer. A codec that is a counted placeholder leaves the
call counted, and so does a placeholder given to `copy`. Any selected Mixin on either interface,
or another surface, leaves all of it counted. Nothing is registered:
`FabricEntityDataRegistry.register` stays counted once per call, and what it registers is not
delivered to the game.

A mod's own `new PoiType(states, tickets, range)` (`poi_types.rs`) keeps the real
`Set.copyOf(states)` and both numbers in the record's fields. The set must be a
`HashSet`, `LinkedHashSet`, or JDK or Guava immutable set of exactly that class,
and hold only verified states. Any other set keeps the counted constructor.
`matchingStates()` and `is(verified state)` then answer from the fields, and
`maxTickets()` and `validRange()` do when no counted number had been answered
before the constructor. `game_method_exact` gates each member, so lootr's and
wover's handlers on `is` count that call alone. `NONE`, `equals`, `hashCode` and
`toString` stay counted.

A mod's own `new SavedDataType(id, supplier, codec, dataFixType)` (`saved_data_types.rs`)
keeps those four objects in the record's fields, `null`s included, and its accessors
read them. `equals`, `hashCode` and `toString` use the id alone, through the id's own
members. A `DataFixTypes` constant has no host value and never crosses: it must be the
object the pinned enum's static field holds, which `game_static_final_kept` gates, so
Mixins on `update` (ModernFix, Cardinal Components) do not count it. `game_method_exact`
and `game_final_field_kept` gate the record's members. A counted placeholder is refused,
and any member not answered is counted and refused.
This is the type only. No saved data is read, made, kept or written: the host learns of no
type, so `SavedDataStorage.get`, `set` and `computeIfAbsent` stay unanswered.

`PoiTypes.getBlockStates(block)`, which VillagersPlus opens with an access widener
and passes to that constructor, is
`ImmutableSet.copyOf(block.getStateDefinition().getPossibleStates())` in 26.3.
For a verified block whose class inherits `getStateDefinition()`, the parent's own
Guava makes that copy from the definition's one list (below): the same state
objects, in the game's order, and a new set for each call, as in the game. A mod's
own `new BeehiveBlock(properties)` (Friends and Foes) is such a block: its
constructor stays counted, and its 24 states are `HONEY_LEVEL` and `FACING`. A
vanilla block, an unverified one, one with its own getter, and `null` keep the
count. For the private static method, the caller's access widener must specify
`accessible` for exactly that descriptor. This lets the mod call the bridged
method. Without the access change, the call site itself counts.
`game_method_exact` gates the method. Lithium 0.26.5's `PoiTypesMixin` is
let past it by its SHA-256: its one body, a static initializer, replaces the map
`TYPE_BY_STATE`, which this method never reads.

`PoiTypes.registerBlockStates(holder, states)`, when a static `@Invoker` calls it
(Balm under Waystones), keeps its writes. 26.3 puts each state in `TYPE_BY_STATE`
and throws `IllegalStateException` when `put` returns a holder. So a duplicate's
holder is already replaced, the states before it stay written, and those after it
are not. The set must pass the checks of `new PoiType` above and the holder must
not be a counted placeholder. Every Mixin on `PoiTypes` must be a class file read
whole (`READ_WHOLE` in `poi_states.rs`: Lithium's, Lootr's, Friends and Foes' two
and Balm's). Otherwise the call is counted and refused.
- The entries are not the map. `forState` and `hasPoi` answer only a state with an
  entry, and only in a launch with no game Mixins. A miss stays counted.
- After any routed read of `TYPE_BY_STATE`, or any call of `register`,
  `registerBlockStates`, `bootstrap` or Fabric API's `PoiHelper.register` that no rule
  here answers, the map may hold unseen states. From then on no entry
  answers, and `registerBlockStates` is refused.
- Sunrise gets no point of interest map. Each call that wrote a state counts
  `decaf/PoiTypes#<states not delivered>()V`.
- The duplicate's message prints the state. `StateHolder.toString` is still
  counted, so the call ends in that refusal, not in the `IllegalStateException`.
- A write by a mod whose entrypoint failed earlier is not seen.

`PoiTypes.register(registry, key, states, tickets, range)` (Magnum Torch, through
Puzzles Lib) and Fabric API's `PoiHelper.register(id, tickets, range, blocks...)`
(Chef's Delight), which calls it, run the 26.3 steps in the game's order, each through
its own route: `new PoiType`, `Registry.register`, `registry.getOrThrow(key)`, then the
writes above with that holder. The entries so hold the registry's own holder, and the
call returns the registered type. A duplicate state throws with the type already
registered. The states must pass the checks above, each block of the helper must be one
`getBlockStates` answers, the registry must be the built-in one, and every step's Mixin
gate is asked before the first step.
- A key already registered, or in the `minecraft` namespace, is counted. The game throws
  there. Friends and Foes' handler in `register` changes `minecraft:beehive` alone.
- It is also counted once the map may hold unseen states. The helper's `Iterable`
  overload is always counted.
- Each answered call counts `decaf/PoiTypes#<type not delivered>()V`, and
  `<states not delivered>` when it wrote a state.
- If a step is counted after all, so is the whole call. Its result is then the counted
  call's placeholder and the map is unseen.

`TYPE_BY_STATE.put(state, holder)`, when an access widener opens the field
(VillagersPlus), is that write without the duplicate check. The read's placeholder
(`PoiMapWrites`) keeps a put of a verified state and a real holder in the same entries,
under the same Mixin rule, so a later `registerBlockStates` finds it.
- The read is counted, because its value is not the game's `HashMap`, and JDK code that
  gets it can tell (`HashMap.class::isInstance`, an identity set, a weak reference).
- It is not counted where the mod's bytecode shows that one put gets the value and
  nothing else does (`PutReceivers`). From the `getstatic` to the put there is one
  straight run of instructions: no jump, switch or handler enters or leaves it, and
  each instruction takes only what was pushed above the value. The value is the
  receiver of `invokeinterface java/util/Map.put`, and a `pop` drops the result. A
  handler never sees the value, for no local holds it.
- Such a read still counts where a put cannot be kept: outside the `main`, `client` and
  `server` entrypoints before the freeze (there the read may initialize the class), on
  another thread, with an unread Mixin on `PoiTypes`, after a `putstatic`, once the map
  holds unseen states, and with the placeholder guards off. The put checks again after its
  arguments ran, and counts the read if it does not keep the write.
- `put` returns the previous holder, or `null`, while the map holds no unseen states.
  Afterwards the write is still kept, because it replaces the holder whatever was
  there. Its result is then a counted placeholder
  (`PoiTypes#TYPE_BY_STATE.put(..)`) that refuses every use.
- Each put counts `decaf/PoiTypes#<states not delivered>()V`.
- Any other operand or use of the map is refused, and leaves it with unseen states. So
  does passing it to a game method.
- After a `putstatic` of the field, every put is refused.

WorldWeaver's `PoiTypeMixin` adds `PoiTypeExtension` to `PoiType`. A mod's `instanceof` and cast to
that interface succeed for a type the constructor above answered and for a vanilla type (below), and
`wover_setTag(tag)` returns (`StdHost::jvm_poi_extension_exact`, `GameMixins.poiExtended`).
- The launch must surely apply WorldWeaver 26.302.2's Mixin. The only other one allowed on the class
  is Lootr 1.25.42.124's. Both, and the interface, are matched by SHA-256.
- The object stays the shim without the interface. The rewritten cast leaves it uncast, and the
  rewritten `wover_setTag` calls the bridge in place of the interface method.
- The tag is not kept. Each call counts `decaf/PoiTypes#<tag not delivered>()V`. The game would make
  the states of the tag's blocks points of interest of the type at world load.
- `wover_getTag` refuses, and `is` stays counted under that Mixin's handler. So do a tag that is a
  counted call's placeholder, a type whose constructor was counted, reflection,
  `Class` queries, lambdas and arrays of the interface: each keeps the refusal it had.

`BuiltInRegistries.POINT_OF_INTEREST_TYPE.get(key)` with one of the 21 keys of `PoiTypes` answers the
registry's own reference, and `value()` the one `PoiType` it is bound to (`vanilla_poi_types.rs`).
WorldWeaver's `PoiManagerImpl.registerAll` asks for 20 of them.
- The type is an identity only. It crosses as the exact pinned shim, one pinned object for each id
  (`Carriers.isPoiTypeSurface`). `matchingStates`, `maxTickets`, `validRange`, `is`, `hashCode`,
  `toString` and `equals` with another type stay counted, and a counted number is refused.
- It holds after bootstrap on pinned Fabric only, while every Mixin that may be on the registry,
  reference and key classes is a listed one, Fabric's binder is certain, and every Mixin on
  `PoiTypes` was read whole. A registration of the same id, `bindValue`, a setter a Mixin adds for it,
  `remap` or `unmap` ends it. `value()` and `isBound()` ask again at each call.
- Everything else is counted and never empty: another id, `get(Identifier)`, `getOrThrow`,
  `getValue`, `areComponentsBound()`, and any lookup in `preLaunch` or without a proven launch.

`keySet()` on a built-in registry stays counted. Its placeholder (`RegistryKeys`)
answers `contains(id)` with `true` for an id a mod registered in this session, as
Architectury's `RegistrarImpl.contains` asks (Better Archeology). It never answers
`false`: any other id, vanilla's included, is refused.
- The object must have been made by a Java constructor and be in no other row of that
  registry, since `register` throws for an id or object it already has.
- It holds only in an entrypoint before the delayed freeze, and only while every Mixin
  on the registry, key and identifier classes is a listed one (`helper_mixins.rs`).
- A use of an interface a Mixin adds to a registry, or a call of `unmap` or `remap`, ends
  it for the session. The game may then have taken ids out.
- Every other use of the set is refused.

`DispenserBlock.DISPENSER_REGISTRY` stays a counted read. Its placeholder
(`DispenserBehaviors`) answers `get(Items.BRUSH)` with one object that stands for the
behavior 26.3 registers for the brush, as Better Archeology asks. It never answers
`null`: any other key is refused.
- The game's bootstrap must have run, and no Mixin that may apply may change a step of
  that registration (`game_mixin_gate.rs`, `dispenser_registrations_kept`).
- Every class of the pack that can write the map by name, itself or through another mod's
  helper, must be one that was read, by SHA-256 (`dispenser_brush.rs`). This does not
  depend on which entrypoints ran or failed.
- A registration the bridge sees for an item that may be the brush, a second
  `DispenseItemBehavior.bootStrap`, or any refused use of the map ends it for the session.
- The object's class is unknown, so a use of it is counted or refused. `registerBehavior`
  is still counted: no registration is said to reach a dispenser.

`StateDefinition.getPossibleStates()` on a verified definition answers its one
`ImmutableList`, as the 26.3 method returns its `states` field. The states are
in the game's order: properties sorted by name, each in the order of
`getPossibleValues()`, the last one varying fastest. An eager definition has
that list from the start. The first read of a lazy one encodes every state, at
most 10240, keeping the objects already handed out, and then stores the
complete list in place of the chain. The chain itself is never returned. If
encoding fails, the chain stays and nothing is returned. A selected Mixin on
`getPossibleStates` counts the constructor like one on `any`. Any other
receiver, descriptor or surface keeps its count.

`any()` returns the first combination in the captured value domains, even
after `registerDefaultState`. Setters use the existing state model with
validated Boolean, Integer or JVM enum operands. Unmodeled observations still count.

For `BooleanProperty.create(name)` and `IntegerProperty.create(name,min,max)`
the boxed bridge admits simple names and domains found in the captured value
table. Every admitted call receives its own unpinned Java object. The model
uses the allocation identity of the object actually read from the declaring
field. A property with the same name or range cannot substitute for it.
Invalid ranges, uncertain property equality and unmodeled property methods
remain counted.

`getValue(property)` on a verified state answers the value its row holds, for
the exact property object of its definition. The game finds a property by `==`
and returns an element of its `getPossibleValues()`, so the answer is that
object: the live constant of a mod's enum or of DyeColor, the shim's static
field for a game enum, `Boolean.TRUE` or `FALSE`, or an `Integer` inside its
cache. The declared `Comparable` does not name a game enum, so that constant
crosses as its own class, and a class or constant the shims lack stays counted.
A property the definition does not hold stays counted too, even with the same
name and domain: the game throws there with the text of the Java block.
`getOptionalValue` and `getValueOrElse` are not answered. A selected Mixin on
`getValue` or `getNullableValue`, or an unproved one on a property class,
counts the constructor, so no state of that block exists to ask.

The initial default is known for Block, BaseEntityBlock,
HorizontalDirectionalBlock and AbstractChestBlock. Their constructors
leave the state registered by Block intact. Other verified graphs require
an explicit accepted default before this getter can answer. Unknown defaults
and rejected writes count on both transports.

### Block properties with counted settings

A prepared bridge route can pass a `BlockBehaviour.Properties` builder
a counted static
`MapColor`, `SoundType` or `PushReaction.POPPED` field on the single-argument
overloads that store the value without inspecting it. Ordinary interpreted
jar frames retain the counted boundary. The runtime checks the producing
field, the setter descriptor and the live factory builder. The call returns
that same builder with its other settings intact. The static read still
counts, and observing the placeholder still refuses. A later read of the
affected builder field counts even if a direct write preceded the setter.

Other unsupported settings also count on inference. These include map
color functions, light callbacks, instruments, offsets, push reactions
and flags such as replaceable. A live DyeColor can supply a verified
state property or the audited block constructors. Generic host dispatch
counts and refuses it, including the mapColor(DyeColor) overload.
A direct host call to this setter counts the unmodeled function.

One of them reaches the game. `mapColor(MapColor)` with a captured 26.3
constant gives every state that color, so on Fabric the declaration records
its id and the mod passes it as Sunrise's `BlockProperties.map_color`
(`block_map_color.rs`, `mod/src/map_colors.rs`). The registration is still
counted, since the runtime alone delivers nothing. The jar row's
`content.map_colors` splits that count into `delivered` and `undelivered`.
The color is left out, and the count kept, unless the launch's Mixin selection
is complete and leaves alone everything between the builder and
`BlockState.getMapColor`: the constructors of the block and state classes, the
getter, and the `properties` and `mapColor` fields. This is asked at the
registration and again at the declaration. A direct write of the builder's
`mapColor` field also drops the color until a later `mapColor(MapColor)`. Its
own count is as before.

An item's `cookingFuel(ResourceKey)` with one of 26.3's own `ContextIntProviders`
keys reaches the game the same way, as the exact `minecraft:cooking_fuel`
component of Sunrise's item declaration (`item_fuel.rs`,
`mod/src/item_fuels.rs`). The registration is still counted, and the jar row's
`content.item_fuels` says how many proven fuels were `delivered` and
`undelivered`. A fuel set any other way, and one the launch's Mixins may change
between the setter and the item's component map, is in the count alone. Fabric
API's `ItemMixin` is known by the file in the mods' jars, since the parent class
path has a Decaf shim of the same name and the loader then has no one answer.

The inferred block declaration omits the other settings, so the native SDK
uses the template values. Each successful inference counts each affected
kind once, even after repeated writes. A copy retains possible omissions
from the source block's construction settings and any later counted
writes on its original builder. Later writes leave the already constructed
block's own declaration unchanged. The usual refusal to infer a block
with unknown required settings still applies.

After a counted number or boolean, a setter's number is known only with a
proof (`docs/hotspot/README.md`, "Primitive placeholders carry no counted
mark"). `decaf.rt.BlockNumbers` gives one for the numeric block setters on the
pinned Fabric surface. It reads the bytes each mod class was defined from and
records the calls whose numbers are all constants pushed right before the
call, with no earlier jump, switch or return in the method other than the
loader's own null check after a static read. The setter's caller must be such
a call instruction with those numbers. A number from a local, field, parameter,
conversion, arithmetic, call or conditional expression leaves the setting
unknown, and so do one unknown number of two and a call through a method
reference. The method's own caller is not followed: whether the method runs at
all can still depend on a counted answer, as for any registration.

The seven vanilla `ToolMaterial` constants cross as the exact pinned shim, one
pinned object each (`tool_material.rs`, `Carriers.isToolMaterialShim`). Their
accessors answer the 26.3 `<clinit>` values, the two tag accessors with the very
`BlockTags` and `ItemTags` keys. `hashCode`, `toString` and `equals` with a mod's
own material stay counted. A selected Mixin that may change the class keeps them
refused.

`pickaxe`, `axe`, `hoe`, `shovel` and `sword` of `Item.Properties` read a mod's
own `ToolMaterial` from its JVM record (`offer_tool_material`,
`tool_inputs.rs`). The item's declaration then carries its maximum damage,
damage, enchantability and repair tag, and for a pickaxe also its mining rules,
weapon and attack attributes. `decaf.rt.ToolNumbers` gives the proof above for
the material's constructor and for the tool setter. There a number may also be a
parameter the method never stored to, if the method's own caller pushes a
constant for it; one such step is followed. Only `minecraft:max_damage` stops
being counted, when the declaration holds it. The mining rules, attributes and
repair tag still count, because only the loader can resolve their tags. A later
setter that may write one of these components drops them all. The live
declaration leaves out a component whose tag no installed package serves.
Sunrise applies the tool defaults for accepted items at client preload and server
data load through `modify_default_components`. This preserves JSON booleans
in the mining rules. The item's ordinary NBT component list encodes those as bytes.
A mod item's own methods still do not run in the game. One is read once, after
the entrypoints (`bridge/mining_speed.rs`, `decaf.rt.MiningSpeeds`): the
`getDestroySpeed` of Advanced Netherite 2.4.4's pickaxes, whose material says
1.0 and whose override multiplies that by its config. It runs on the registered
Java object for a correct and an incorrect tool. Three game methods are answered
as inputs for the measurement's own blank stack and state. The classes it enters
are pinned by hash, unchanged by any Mixin, and its config must be the jar's own
constants. The recorded component keeps the constructor's 1.0. Only the
delivered one says the measured speed, with a speed of 1.0 on the rule for
incorrect blocks, so that a block in both tags stays at 1.0. A measurement that
fails, asks anything else or counts a call is dropped and counted as `mining
speed of <id>`. Every other tool, item and version keeps its declared speed. A
stack with a `minecraft:tool` of its own, or another mod's edit of the default,
is not multiplied. Both sides need Decaf for the client to predict the same speed.

A copy of a vanilla block is unknown in the same way, except for
`Blocks.NETHERITE_BLOCK`, whose values are captured from the 26.3 server
(`vanilla_copy_sources.rs`). Its copy records hardness 50, resistance 1200,
friction 0.6 and the required tool, and still counts the copied map color and
sound. The 14 plain vanilla doors and 18 minerals (`STONE`, `ANDESITE`,
`SANDSTONE`, `DEEPSLATE` and the other bases of Stoneworks' families) are
captured the same way. This needs a settled Mixin selection that leaves the block's
`Blocks.<clinit>` dataflow, both block constructors and the builder methods
unchanged. It also ends once a counted member returns a
`BlockBehaviour.Properties` from outside the builder, because a jar could then
have changed the live one. A counted direct access to a builder's field ends it too.

A copy of a mod's own block is known only when the source is the exact object
built by `new Block(properties)`, its empty state definition was committed, and
its live builder still holds every setting the constructor read
(`hotspot_api/blocks/plain_copies.rs`). The same Mixin and exposure rules apply.
Copies of copies follow the same proof. Omitted settings stay with the copy and are
counted when it is registered. The proof declares nothing itself: a slab, stair,
wall or pillar built from such a copy needs its own proof.

`Registry.registerForHolder` declares a block as `register` does when it is an
object of exactly `Block` or a proven block entity, slab, stair, wall or rotated
pillar.
A plain block with an unknown setting, a state definition that is not known to
be empty, or its own collision, speed, jump or random ticks is counted once and
stays untyped. A jar's subclass stays untyped too.

An exact `SlabBlock` needs a known definition and default state, complete
settings, and unchanged slab behavior. Its `minecraft:stone_slab` template
provides shape, placement, merging and waterlogging. Color, instrument,
view blocking and any specified sound still count as omissions. Slabs
without a proof stay untyped.

An exact `StairBlock` is declared on `minecraft:stone_stairs`
(`hotspot_api/blocks/stairs.rs`) when its 80 states and default are the vanilla
ones and its builder is a known copy of the very block whose default state it
was given. The second condition is needed because
`StairBlock.getExplosionResistance` asks that base block, not the builder. Equal
settings of another block are no proof, and a resistance changed after the copy
is refused. The copy records its source block for this. No selected Mixin may
change `StairBlock`, its interfaces, `Half` or `StairsShape`, except a handler on
`mirror` alone (Axiom's, on the client), which is counted for each stair. Color,
instrument, view blocking and any specified sound count as they do for a slab. A
stair without the proof is counted once and stays untyped.

An exact `WallBlock` needs the proof a slab does (`walls.rs`). Its
`minecraft:stone_brick_wall` template owns `up`, the four sides, `waterlogged`,
the shapes and the joining. Color, instrument, forced solidity and any specified
sound count as omissions. Walls join each other by the block tag
`minecraft:walls`, which no declaration carries, so every declared wall counts
that too: the mod's own tag file has to reach both sides. A Mixin on
`Block.isExceptionForConnection` or `FenceGateBlock.connectsToDirection` adds one
count, because the template keeps the engine's rule. The only Mixin admitted on
`WallBlock` itself is ModernFix's shape cache, by content and without a refmap.

A direct `new RotatedPillarBlock(properties)` is declared by either road on the
`minecraft:purpur_pillar` template, which owns `axis`, the placement on the
clicked face and the rotation (`pillars.rs`). It needs the proven state
definition, a class no selected Mixin changes and the settings a plain block
needs. Hardness, resistance, friction, tool rule and occlusion are always
written out. The template's map color and instrument, and any sound the source
sets, are counted. If a selected handler hides the default state, it is left out
and the constructor's two writes are counted. A mod's subclass is not declared.

For the piston reaction, a real enum constant comes from the
generated JVM initializer. The host counts its conversion to a model
argument and makes no assumption about the enum's ordinal.

The captured MapColor fields ICE, WATER, WOOD and COLOR_GRAY and
the SoundType fields referenced by the captured block sets and woods keep
distinct Java identities throughout the bridge session. Inferred declarations
continue to count omitted sound and color settings. Other unaudited field
reads remain counted.

### Direction.Plane iteration on Fabric

`Direction.Plane.iterator()` is `Iterators.forArray(faces)` in 26.3. The bridge
fills a `Direction[]` from the live shim constants and calls that Guava method,
so the mod holds Guava's own iterator. `HORIZONTAL` walks NORTH, EAST, SOUTH,
WEST and `VERTICAL` walks UP, DOWN. `next()` past the end throws
`NoSuchElementException`, `remove()` always throws
`UnsupportedOperationException`, and every call starts a new cursor. The walk
does not enter the bridge again.

The receiver must be the shim's own constant on the pinned surface. Any
selected Mixin on `Direction.Plane`, or one on `Direction` not proved to keep
its constants, leaves the call counted. The plane's `stream()`, `length()`,
`shuffledCopy()` and random picks stay counted.

### Sound references and JVM-owned records on Fabric

The 26.3 bootstrap capture checks the 1,682 direct SoundEvents fields and
215 holder fields against the sound registry by identity. The static holder,
registry lookup and wrapAsHolder routes share the same reference for a
captured key. An equal fresh sound has no such identity. The reference
carries its key, while binding and value observations remain counted.

The static record graph uses the actual edges captured after running the
game's initializers. The pinned canonical shim constructors restore every
component of the 18 BlockSetType and 13 WoodType records, including shared
sound objects, sensitivity constants and interned names. The two ByState
records in Blocks.COPPER_CHEST retain the eight registered blocks in their
original order. Only these keys qualify for the two concrete copper chest
classes. The bridge checks all 16 class and interface digests before exact
allocation. For BlockBehaviour a second digest covers LaunchAccess clearing
only ACC_FINAL on getLootTable and getDescriptionId. These identities
give no permission to infer block settings. A JVM block without a verified
definition cannot fall back to an empty default state.

Blocks.SUSPICIOUS_SAND and SUSPICIOUS_GRAVEL are the only two of the 1,286
registered blocks whose class is BrushableBlock. A bootstrap of the original
server jar gives that class and, for both getters of each block, the very
BRUSH_SAND or BRUSH_GRAVEL object that Blocks.<clinit> passed twice. Neither
block uses a _COMPLETED event. The selected game Mixins on Blocks,
BrushableBlock and SoundEvents gate the class and each getter separately.
A Blocks.<clinit> handler whose expression requires another block's id, such as
Sodium's register(BIG_DRIPLEAF, ?, ?), cannot match either registration.
The bridge checks the class and interface digests before it allocates the
exact class. Without them the block keeps the carrier whose cast is counted.
A jar's own BrushableBlock has none of these answers.

ArmorMaterial stores the mod's original map, tag, holder and asset references.
Equippable builders retain the generic equipment sound and registered shear
sound from the ordinary JVM routes. Each build creates a record with the
current references. `setDamageOnHurt` stores its boolean once Mixin's selection
is complete. After a counted number or boolean it also needs a proof
(`decaf.rt.EquipmentLiterals`): a literal, given to the builder that
`Equippable.builder` returned earlier in the same straight-line code, through
`setEquipSound` and `setAsset` only. A jump before `Equippable.builder` is
allowed, unlike in the block setters' rule, because it can only choose whether
the whole builder is made. The other setters stay counted, and a selected Mixin
on Equippable or its builder leaves every call on them counted.
A counted builder mutation invalidates the snapshot.
Eligibility belongs to the live handle generation. No builder or freshly
constructed equipment record needs a session pin.

### Static block properties on Fabric

The pinned 26.3 bridge returns typed handles for the 51 boolean and 41 enum
fields captured on `BlockStateProperties`. Their names, kinds and ordered
values distinguish the fields, including `HALF` and `DOUBLE_BLOCK_HALF`.
The 32 integer fields still lack an audited exact shim. A handle names the
field, so a string spelling an old marker cannot impersonate it. The bridge
checks the facts and routes, the declaring class, the base property class and
the two concrete class files. Repeated reads share a Java object within one
session. The recorded property names and values determine their string form.
Self-equality and equality against null are known. Other comparisons and
class-dependent hashes stay counted, and the bridge refuses a counted
primitive result on both transports.

In the pinned Runes 1.3.2 test, the crafting altar, its item, six stones and
three pouches bring total registrations to 17. The nested Bundle API adds its
row to `ALL_MANIPULATORS`, which counts ("The container manipulator map"). The
altar item's description ID remains incomplete.
Registration alone does not establish that a game client can use the items.

### Exact-class-or-placeholder allow-list and residual carrier gaps

For the game-model families (`OpaqueCodec` and vanilla static `Codec` constants, `StreamCodec`/`ByteBufCodecs`, `StreamCodecOperation`, `Registry` for both `NeoForgeRegistries` and `BuiltInRegistries`, `ResourceKey`, `FabricVersion`, `ModelledCodec`, `DfuCodec`, and `DfuEither`), HotSpot enforces a strict allow-list (`bridge/mod.rs::requires_exact_shim` + `is_verified_exact_shim`, with both boxed and lane paths downgrading unshimmed answers to counted `#705` placeholders): a host value becomes a live Java object **only** when its exact runtime class is known, exists in `facts` as a concrete non-adapter shim with the real name and supertype hierarchy, and appears on the explicit audited `is_verified_exact_shim` allow-list:

- **Materialized as exact shims (with session pinning where strongly reachable in the real game):** `FMLLoader` (pinned on NeoForge only via `State::session_pins`, reachable from static `AtomicReference FMLLoader.current`), Fabric Loader exact shims folded from `loader/exact.rs` (`ModContainerImpl`, `V1ModMetadata`, `BuiltinMetadataWrapper`, `ModOriginImpl`, and metadata-owned `SemanticVersionImpl` — all pinned via `State::session_pins`, reachable from `FabricLoaderImpl.mods` for JVM lifetime). Fresh client `Version.parse` and `SemanticVersion.parse` results have distinct allocation numbers and stay weak. The model compares only two such numeric releases, padding missing components with zero and ignoring build text. Other comparisons and observations of a parsed friendly string stay counted. Other exact shims include `ResourceKey` (pinned by exact loader-scoped static-field tables: all 156 `Registries.*` including `Registries.BIOME` → `minecraft:worldgen/biome`, 43 `Enchantments.*`, 14 `CreativeModeTabs.*`, 51 `DamageTypes.*`, 3 `Level.*`, and on NeoForge only the 12 `NeoForgeRegistries$Keys.*`; dynamic `ResourceKey.create` matching any static field interns to the same pinned object, while all other dynamic keys stay weak matching real `ResourceKey.VALUES`), `AttachmentType` (pinned on NeoForge once registered into `NeoForgeRegistries.ATTACHMENT_TYPES`; unpinned while unregistered), loader-keyed `ByteBufCodecs$1..=37` / `StreamCodec$1..=20` / `ItemStack$1..=2` / `UUIDUtil$1` / `BlockPos$1` / `CustomPacketPayload$1` (pinned only for exact static `final` `HostKind::OpaqueCodec` fields; unpinned for non-static `opaque_codec`, `particle_unit_codec`, and `HostKind::StreamCodec` factory calls), and value-semantics shims (`Identifier` pinned iff `HostKind::FabricStaticIdentifier` on Fabric; `MutableComponent` pinned iff `CommonComponents.EMPTY`; `TagKey` pinned iff one of the 49 `EntityTypeTags.*` static fields interned through `TagKey.VALUES`; `PermissionType` pinned iff NeoForge `PermissionTypes.{BOOLEAN,INTEGER,STRING,COMPONENT}` on NeoForge; unpinned `Holder$Direct`, `InterModComms$IMCMessage`, `AABB`, and fresh per-call `HostKind::PayloadTypeAndCodec` for `CustomPacketPayload$TypeAndCodec`).
- **Static-field boundary:** Real Minecraft 26.3 declares 2,923 static `ResourceKey` fields across ~100 classes (`Biomes`, `BlockIds`, `ItemIds`, `EntityTypeIds`, `BuiltInLootTables`, `BuiltinDimensionTypes`, etc.), plus 4 NeoForge-only static `ResourceKey` fields (`NeoForgeMod.POISON_DAMAGE`, `PipelineModifier.MODIFIERS_KEY`, and two private `ROOT_REGISTRY_KEY` fields). Reading any unmodeled static field directly via `get_static` stays counted; a dynamic `ResourceKey.create(...)` for an unmodeled static key's id is unpinned (matching real MC whenever the declaring class has not been initialized yet, and differing only if real bootstrap already ran `<clinit>` on that class). The same boundary applies to unmodeled static `TagKey` classes (`BlockTags`, `ItemTags`, etc.).
- **`Item.BASE_ATTACK_DAMAGE_ID` and `Item.BASE_ATTACK_SPEED_ID` (Fabric only).** 26.3's `Item.<clinit>` stores `Identifier.withDefaultNamespace("base_attack_damage")` and `("base_attack_speed")` once each (offsets 58 to 73). Each read is one pinned object. An identifier made from the same text is equal and distinct. The read counts when the member gate (`game_member_gate.rs`) or a selected Mixin on `Item` or `Identifier` may change either store, when the selection is not known yet, and on NeoForge. Mixins on `Identifier` are NOT waived by `read_in_full` (C2ME's `MixinIdentifier` caches `toString()` and ModernFix's `MixinIdentifier` deduplicates `namespace`/`path`, changing `String` `==` identity).
- **Default game-member gate (`game_member_gate.rs`, `game_member_runs_26_3.tsv`, `bridge/member_gate.rs`).** Every game member answered by a model or bridge fast path (including worker threads in `worker_answers.rs` and version queries `exactVersionQuery`/`pinnedVersion`) passes through `StdHost::admits_game_call` / `admits_game_member` before answering. `GameMixins::Absent`, `GameMixins::Pending`, and `Backend.session == None` all fail closed (absent state means unknown, never "no Mixins"); `StdHost` installs `GameMixins::Pending`, `game_version`, and side-bound jar digest before any bootstrap injector, plugin, or mod code runs. `Routes::get_gated` requires a private `GateToken` constructible only inside `bridge/member_gate.rs`, so an ungated route-table reader cannot compile. `game_member_runs_26_3.tsv` (`tools/generate_game_member_runs.py`) records class/member names, access bits, call edges (including JLS 12.4 `<clinit>` edges on static methods, constructors, static field accesses, `new`, and static/ctor `MethodHandle`s, with whole-`<clinit>` walking and no slicing), 262 proven pure non-callback external methods, 76 bytecode-derived `intrusive_first` constructors, game version (`26.3`), and side-bound `client_jar` / `server_jar` SHA-256 digests only. Virtual dispatch (`v`) is admitted only for `final` classes or `final` methods (and counts if a class tweaker marks them `extendable`). Any missing (`None`), mismatched, or cross-side `game_jar_sha256` or `game_version`, any `u` row, any uncertain Mixin, any writing `@Inject` / `StaticInitializer` / `Overwrite` / unknown injection point, any direct or reflective / `MethodHandle` / `VarHandle` / `ConstantDynamic` / reflection-library / `Unsafe` field store, or any array-field read or Mixin `@Accessor` getter / mutator on an array-typed field (`FieldScan` + `game_member_gate.rs`) counts. Unadmitted constructors install a `Placeholder` and mark the JVM receiver via `Placeholders.markHandle` inside `install_constructor` so Java-side `equals`, `hashCode`, `toString`, `Map`/`Set` key operations, `Placeholders.check`, and `refuse_placeholder_object` refuse; post-freeze intrusive-holder constructors throw `IllegalStateException: Registry is already frozen` only after bootstrap when the table-backed `intrusive_first` chain and `BuiltInRegistries`/`MappedRegistry` are proven clean (otherwise counting).
- **`CookingFuel` from a constant time and a named speed (pinned Fabric only).** `new CookingFuel(new ResolvableInt.Constant(ticks), ResolvableFloat.fromKey(key))` runs as 26.3 does: `fromKey` makes a new `ResolvableFloat.Reference` each time, and the three records keep the mod's own references in their real fields (`item_values.rs`). `ResolvableFloat` is sealed, so a counted `fromKey` has no placeholder and ends the entrypoint. `fromKey` counts when a selected Mixin targets `ResolvableFloat` or its `Reference`, each constructor and accessor when one targets its own class, and all of them when a shim differs from its pinned digest. The two-key `CookingFuel` constructor, `ResolvableInt.fromKey`, `ResolvableInt.Reference`, `ResolvableFloat.Constant`, `get`, `equals`, `hashCode` and `toString` still count. An item given such a fuel through `component` keeps its omission count: `item_fuel.rs` declares only `cookingFuel(ResourceKey)`.
- The pinned Fabric `FileToIdConverter.json(String)` returns a fresh record. The original Java prefix and interned `.json` literal live in its private final fields. Accessors and routed field reads check the model's answer against those fields. A clone of the typed host value can recover its live record by construction origin. An equal key alone cannot create one. The bridge restricts prefixes to the resource path alphabet so the host's byte offsets agree with Java substring indices. `new FileToIdConverter(prefix, extension)` takes the same record route (`file_to_id.rs`, `construct_converter`): 26.3's constructor only stores its two arguments, so the record keeps the caller's own strings, with any extension in that alphabet. It needs the pinned shim, a new receiver and no selected Mixin with code in the constructor (Collective's handler in `listMatchingResources` and Fabric's `prefix` accessor leave it alone). A null string, another alphabet and a second construction are refused. Resource enumeration stays unsupported, and a reload listener given the record is counted as before: nothing is read or delivered.
- **Registries (r21):** `MappedRegistry` and `DefaultedMappedRegistry` (`BuiltInRegistries.*`, `NeoForgeRegistries.*`) are exact shims, pinned while the host keeps them strongly reachable. Their shims inherit `Iterable#forEach` and `Iterable#spliterator` unguarded, and so do the real 26.3 classes (and NeoForge 26.3.0.101's): `Class#getMethod` resolves both to `Iterable`'s own bodies, which then call the routed `iterator()` exactly as the game does. `REAL_INHERITED_DEFAULTS` lists those two per class, by name and descriptor (`java/lang/Iterable#forEach(Ljava/util/function/Consumer;)V`), and `B4B5Scanner.auditAllowlist` refuses every other non-shim default, an overload of the same name included. `ServerLevel` handles are pinned for the session as soon as they cross, rather than when first hashed, so `System.identityHashCode` and `IdentityHashMap` keys stay stable across firings as the real levels do for the server's life. `bridge/registry_tests.rs` reads `BuiltInRegistries.ITEM` and `SOUND_EVENT` as their exact classes, with no count. Before this, greedy-188 counted 47 `SOUND_EVENT` reads, 12 `PARTICLE_TYPE`, 10 `BLOCK` and 9 `ITEM`.
  - **Reverse lookups are by identity (r21 review F1).** 26.3's `MappedRegistry.byValue` is an `IdentityHashMap`, so `getKey`, `getResourceKey` and `wrapAsHolder` find only the very object registered: with `stat1 = Identifier.fromNamespaceAndPath("demo", "kills")` registered in `CUSTOM_STAT`, an equal `stat2` gets `null`, an empty `Optional` and a keyless `Holder$Direct` (live oracle `hj-scratch/rv21/OracleRegistryIdentity.java`). The host compared registered values structurally, and answered `stat2` with `demo:kills` in a clean run. `StdHost::registration_holding` now matches by `same_java_object`, which is `HostRef::same_object` for handles: a canonical kind's equal handles are one object (a `Component` or a jar object has a serial per allocation, a `ResourceKey` is interned), a non-canonical kind's only when they come from one construction (an `Identifier`'s origin). A `String`, a box or a legacy `Ref` marker carries no identity in its `Value`, so an equal one is unknown. A lookup answers only from the newest registration that holds the object itself; an entry that may or may not be it, and an object no registration holds, are counted, since the host holds none of vanilla's entries and so cannot prove the registry lacks it. The host's own reverse lookups (an item's id, a sound's, a data component type's, a menu type's) use the same rule. Tests: `host_registry_holder::tests::reverse_lookups_find_only_the_registered_object_itself`, and the reviewer's probes on both runtimes in `tests/gamemodel_carriers.rs` (`b1_registry_reverse_lookups_follow_java_identity_on_both_runtimes`).
- **Fabric registry builders:** `FabricRegistryBuilder` is final, so it has no carrier. On the pinned Fabric surface it crosses as its exact shim (`Carriers.isRegistryBuilderShim`), unpinned, one object per `create` or `from`. `buildAndRegister` writes the root registry. It is answered only inside an entrypoint before the proven delayed freeze, and only for an id the root does not have. Otherwise Java throws, and the call is counted. The root's listeners and the Mixins on `MappedRegistry.register` are not run: unless there are none, a build sets the file epoch, as `Registry.register` does (`fabric_registry.rs`, "Registration effects").
- **The player list and its players (r22).** `game/player-list` crosses as the server's exact list once the embedder says which server runs, and every server player whose session and life the façade knows (`game/player/<uuid>/<session>.<life>[/<id>]`) crosses as an exact `ServerPlayer`, one Java object per life. Before this, both were carriers: the list's `getClass()` was counted ("`PlayerList`: no shim class" in the in-game census), and so was each player's. The details, and what the in-game embedder calls, are in [the hand-off below](#hand-off-the-player-list-and-server-players-r22). `bridge/player_tests.rs` checks the list for both kinds of server, and a player through login, a dimension change, a death, the End exit, a relog and a logout.
- **Left as counted `#705` placeholders on HotSpot** (answered on the interpreter): the 13 DFU static `Codec` constants + `Identifier.CODEC` (`MapCodec$MapCodecCodec`, `Codec$RecursiveCodec`, `Codec$1`, `Codec$2` — real DFU library classes, not shims), `StringRepresentable$EnumCodec` (`AttributeModifier$Operation.CODEC` — inherits unguarded DFU `Codec` defaults on frozen `70d9b323f`), `StreamCodecOperation` (`ByteBufCodecs.list()` etc. — unshimmed anonymous `CodecOperation` classes), and `ONLY_REGISTRY` handles whose exact implementation class is unknown.
- **Carrier generation, unified bare-allocation gate, and session pinning (`Carriers.java`, `bridge/mod.rs`):** Every bare `env.alloc_object` requires a typed `Value::Host` handle (no raw legacy `Value::Ref` markers) on ONE explicit allow-list (`EXACT_SHIM_OBJECT_OVERRIDDEN` + `EXACT_SHIM_IDENTITY_OBJECT`, exact string literals rejecting `$+1`/`$01`) with a defense-in-depth `matches!(value, Value::Host(_)) && is_verified_exact_shim(carrier)` check immediately before `alloc_object` and no dead `$$Impl` branch in `require_carrier`. Each allow-list entry carries a `PinPolicy` (`Always`, `WhenHostStronglyReachable`, or `ValueObject`) backed by `State::session_pins` (one general session-pinning table that subsumes `hotspot-modmeta`'s `loader_pins`, released when `State` drops). `HostKind::DeferredWork` uses a monotonic per-host serial, creates a plain `CompletableFuture` and hand-written runner via `Lifecycle.createDeferredWork` matching JDK 25 `AsyncRun`/`AsyncSupply` (`isDone()` skip, `complete(v)`/`complete(null)` → `NIL`, `CompletionException` wrapping via `encodeThrowable` equivalence) while rethrowing `decaf.rt.Refused` immediately without completing the future or invoking mod `.exceptionally`/`.whenComplete`/`.handle` callbacks, pins both in `State::deferred_pins` until `loader::neoforge::run_work` drains them in a FIFO loop (matching `ConcurrentLinkedDeque.forEach` without removing from `State::handles` / `Bridge.IDS`), throws synchronous `NullPointerException` on `enqueueWork(null)`, and registers NeoForge's `exceptionally(captureException)` unconditionally before running (`DeferredWorkQueue.makeRunnable`). `Bridge.reap()` keeps the static `REAPER` alive across `Installation::drop` (exiting only when `closed == true`), retires handle slots at `Integer.MAX_VALUE`, `bridge::install` unconditionally clears `Bridge.IDS`/`OBJECTS`/`NAMED` with `BRIDGE_VM` initialized at the start of `register_on`, and `State::mint` refuses stale cross-session `decaf/impl/carrier/*` and unlinked exact-shim objects on `Bridge.linkHandle` while admitting freshly constructed `<init>` receivers on both the boxed path (`decode_constructor_receiver`) and the lane ABI (`BridgeLanes` → `Bridge.linkReceiver(this)` → `State::link_receiver`). `Carriers.java` queries `ACTIVE_FACTS` (short-held `std::sync::Mutex`, separate from `STATE`) via `Carriers.isShimClass` and `Carriers.shimDeclaresMethod`, bumps monotonic `FACTS_EPOCH` on every `bridge::install` / `Installation::drop` / `scope` exit, refuses all concrete non-shim superclasses, and overrides every overridable method on stateless non-shim ancestors and every non-shim interface `default` (verified at 0 skips and 0 leaks across all 7,958 Fabric and 7,809 NeoForge carrierable shims in `70d9b323f`, with `auditAllowlist` checking transitive non-shim interface defaults for both allow-list tables).

Pre-existing loader `ClassRule::Unknown` kinds (`FabricLoader` without the exact loader surface, `ModContainer`, `ModMetadata`, `DeferredRegister`, `DeferredHolder`, etc.) continue to use deterministic `decaf.impl.carrier.*` (`UnknownClassCarrier`) carriers so `Object` methods, direct `instanceof`/`checkcast`/`getClass`/`Class#isInstance`/`Class#cast`, and pattern `switch` (including enum-constant, `String`, and `Integer` labels) route through the host model. **Known residual leaks on those pre-existing loader carriers** wherever the JVM checks class identity outside rewritten direct bytecode:

- **F1 — Unbound/bound method references:** `Object::getClass`, `Class::isInstance`, and `Class::cast` (e.g. `Function f = Object::getClass`, `X.class::isInstance`, `X.class::cast`) bypass `Rewrite` because `Policy` marks those JDK methods `PASS`, so they observe the synthetic carrier class instead of routing through `Carriers`.
- **F2 — Reflection and `MethodHandles`:** `Object.class.getMethod("getClass").invoke(carrier)`, `MethodHandles.lookup().findVirtual(Object.class, "getClass", ...)`, and reflective/`MethodHandle` invocations of `Class#isInstance` / `Class#cast` bypass `Carriers` and observe the synthetic carrier class.
- **F3 — Typed array stores and JDK-internal type/identity checks:** `arr[0] = carrier` into a typed array, `System.arraycopy`, `Arrays.copyOf(..., T[].class)`, `Collections.checkedList(..., T.class).add(carrier)`, and `Objects.toIdentityString(carrier)` inspect the JVM runtime class of the carrier directly (`decaf.impl.carrier...`).

Closing F1–F3 for the pre-existing loader kinds requires migrating them from `ClassRule::Unknown` to their exact concrete shim classes (`FabricLoaderImpl`, `ModContainerImpl`, `V1ModMetadata`, `FMLModContainer`, `DeferredRegister`, `DeferredHolder`, etc.), which is tracked as a separate workstream.

### Hand-off: the player list and server players (r22)

The gamemodels lane builds these so the in-game lane can wire them into its join, leave and per-tick firings without reading the gamemodels branch. Everything is on `bridge::State`; nothing runs until the embedder calls it, and nothing an embedder already does changes.

**What vanilla 26.3 does.** A server holds one `PlayerList` for its run: an `IntegratedPlayerList` in a single player game, a `DedicatedPlayerList` on a dedicated server. `MinecraftServer.playerList` is not final, but `setPlayerList` assigns it once while the server starts (`DedicatedServer#initServer`, the `IntegratedServer` constructor), and nothing assigns it again. Neither class, nor `PlayerList`, overrides `toString`, `equals` or `hashCode` (javap, 26.3 client and server jars), so the list has `Object`'s identity. None of them has an interface on vanilla or Fabric 26.3. On NeoForge 26.3.0.101 `PlayerList` implements `IPlayerListExtension`, a NeoForge shim that overrides none of the three. The game makes a new `ServerPlayer` at each login (`PlayerList#placeNewPlayer`) and at each `PlayerList#respawn`: after a death (`KILLED`), and on the End exit that shows the credits (`keepAllPlayerData = true`, `CHANGED_DIMENSION`). The respawned one takes the old entity id (`setId`). A nether portal, a later End exit and a teleport keep the object (`ServerPlayer#teleport` returns `this`). `Entity#equals` is `instanceof Entity && getId() == getId()`, and `hashCode` is `getId()`. `Entity#toString` formats the live name, level and position (`%s['%s'/%d, l='%s', x=%.2f, y=%.2f, z=%.2f]`, with `removed=` once removed), which the host does not have, so it is counted, never made up; no class down to `ServerPlayer` overrides any of the three. `ServerPlayer`'s whole hierarchy (`Player`, `Avatar`, `LivingEntity`, `Entity`) and every interface it has, game or Fabric-injected, are shims, so no unguarded JDK default reaches it. On NeoForge 26.3.0.101 `Entity` extends `AttachmentHolder`, and the chain implements `IEntityExtension`, `ILivingEntityExtension` and `IPlayerExtension`: all NeoForge shims, none overriding the three.

**What the host already keys.** The Decaf mod counts a session at each `player_logged_in` and a life at each `player_clone` (`HorizonJava::next_life`, `cloned_life`), and the façade spells each player `game/player/<uuid>/<session>.<life>[/<id>]` (`horizon_native_java::game_object`). One key is one vanilla object. Sunrise fires `player_clone` for every death respawn and every credits End exit, for every player including the single player owner (who joins the integrated server as a hub guest and respawns through the same `ClientCommand`). It fires it before `player_respawned`, on its one respawn path, and never on a portal or a teleport. The respawn keeps the entity id. The only ways it skips the clone are defensive early returns in `restore_cloned_player`. (Read at Sunrise SDK `814d486`, which the in-game rig runs, and at `4198d23`: none of the 27 commits between them changes a respawn, clone, credits, entity id or login line. The sites: `modding/original_player.rs:275`, the one `native_player_clone`; `network/lan_actions/respawn_server.rs:586` and `:743`, the clone and then `player_respawned` in `place_cloned_player`; `world/server_travel.rs:748` and `:1274`, the credits End exit; `sunrise-sim/src/lan/hub/passage_cross.rs:162`, the kept id.) So `player_respawned` checks that a clone came first (`HorizonJava::respawned_life`). If none did, the life is counted then, and every jar counts `bridge: sunrise#player_clone:missed_before_respawn`: the firings between the new object and that check handed out the previous one, so they are not silently exact.

**The calls.**

| Call | When the embedder makes it | What it does |
|---|---|---|
| `State::start_server(dedicated)` | At each server's start, before its first firing (its command registration included), from the fact that names the server (`EventFacade::dedicated`): once on a dedicated server, once per world in a client. | Starts a real server and opens a fresh scope for its levels. Then names the list as `set_player_list_class` does, returning its refusals. It records every start, even if the previous stop was missed. A later start adds a marker. |
| `State::set_player_list_class(dedicated)` | Optional: at any firing of the running server (a no-op when it repeats the kind). | `game/player-list` crosses as `DedicatedPlayerList` (`true`) or `IntegratedPlayerList` (`false`), pinned while the server runs. Unsaid, the list crosses as before (a carrier). Refused with the reason, already counted (the embedder must not count it again): the other kind, as an object must not change class, so the first stays; any kind once the list has crossed as a carrier of this server, so that object stays a carrier, never pinned as an exact class (review M3); any kind after `end_server`, so a late firing or a client-side caller never re-opens a stopped server (review M2). |
| (nothing) | Every firing that hands out a player. | A player with a known session and life crosses as `ServerPlayer` (`State::exact_game_class`). The bridge holds the newest life's object per UUID (`State::player_pins`), as `PlayerList.players` does. A newer life (a respawn, the End exit, a relog) replaces the hold, and the old object is left to whoever still has it. An older life crossing again (the clone's `oldPlayer`) is the old object while anything holds it, and is never held by the bridge. A player whose session is unknown (`game/player/<uuid>`) stays a carrier, its identity counted. |
| `State::player_left(uuid)` | In the logout firing, after its listeners ran. | The bridge lets go of the player's object; a later crossing of that life holds nothing. Returns whether it held one. |
| `State::end_server()` | At each integrated `SERVER_STOPPED`, after its listeners ran (after `java_server_stopped`), in the final owner-thread window. Never on a dedicated server, whose stop ends the process. | See "One `end_server` hook" below. Returns how many handles went. |
| `State::pinned_player_life(uuid)` | Tests and diagnostics. | The key of the life whose object the bridge holds. |
| (Sunrise) | Facts above checked at SDK `814d486` (and `4198d23`). | Re-check `player_clone`'s call sites and its order against `player_respawned` when the rig's SDK moves. |

**One `end_server` hook (agreed with the in-game lane; ingame-r5 review M1).** In a client each single player world is a new `IntegratedServer` with its own `IntegratedPlayerList` and `ServerPlayer`s, but the host keys every world's objects alike. If nothing ended them, world 2 would be handed world 1's. Both lanes put their per-server state behind one call, `State::end_server(&mut self) -> usize`, which the in-game embedder makes once per integrated `SERVER_STOPPED`:

- **Handles.** Every handle that `ends_with_the_server(handle)` names goes, with its session pin, released to the host. The bridge's predicate is the host's one rule (`horizon_native_java::ends_with_the_server`, in `game_object.rs`); the bridge has no per-server kind of its own. The rule covers everything 26.3 builds per server:
  - **Entities:** `game/player/…` (known life or not), `game/entity/…` and `game/original-player/…`.
  - **Levels:** `game/level/…` (`MinecraftServer#createLevels` builds them per server). A dedicated server keeps its levels pinned for the run (r21), and `end_server` is never called there.
  - **One-per-server objects:** `game/server` (so the in-game `game/server` sweep is already covered), `game/player-list`, `game/commands`, `game/rules/main`, `game/saved-data/storage`, `game/world-border/<dim>` and `game/recipe-manager`.
  - **Registry access:** the dynamic `RegistryAccess` (`game/registries/main`) and `LayeredRegistryAccess` (`game/registries/layered`). Both are `MinecraftServer.registries`, loaded per world with that world's data packs, so they are per server, not per session.
  - **Data-pack registries:** a registry looked up through that access (`game/registry/<id>`) ends with the server only when it is not a built-in one (`minecraft:enchantment`, worldgen). For a built-in id the access hands out `BuiltInRegistries`' own object, which lives for the JVM.
  - **The client's integrated server (r22 second read B3):** `client/integrated-server` (`Minecraft.getSingleplayerServer()`) is the integrated server itself, so it ends with it: read between the worlds it is refused and counted, and world 2's is a new object.
  - **Transients (r22 review B1; second read B4):** every `HostKind::GameTransient` under `game/` but four: a player's connection (`game/connection/<uuid>`, `ServerPlayer.connection`) and packet sender, the stacks the façade reads out of the server's players and levels (`game/stack/<uuid>/…`), damage sources (`game/damage/…`), block hits (`game/block-hit/…`), menu slot accesses, item entities and the firings' opaque and unknown objects. Each one's key names what of the server it reads, so world 2 would answer a world-1 object's calls from world 2's state. The sweep leaves four families alone. Re-encoding a clone of a held value preserves the same Java object across a restart. This checks the lifetime of that handle only. A fresh field read can create another origin and still be refused (N2). The four families are `game/stat-type/…` (`Stats.ITEM_*`, made once per class loader in `Stats.<clinit>`), `game/stat/…` (`StatType.get` keeps each `Stat` in the type's own map), `game/bees/EMPTY` (`Bees.EMPTY`) and `game/hit-result/…` (the client's frame pick). r22 first dropped all four with the server, so a restart gave a static constant a new identity, uncounted. A `game/` family that a model adds later without a decision here ends with the server: a late use of it is a counted refusal, never a silently new object.
  - **Command objects (r22 review B1):** the server's `CommandDispatcher` and `CommandBuildContext`, keyed `server` (`host_brigadier::dispatcher`, `build_context`), and the contexts and sources of its command runs. The client's dispatcher and build context are keyed `client` and stay. Keying them by server generation is not possible: the façade's `Commands#getDispatcher` answers without the host, and one dispatcher would then carry two keys. The release is what separates two servers' dispatchers. Both stay never-canonical (a reload makes another), so a second crossing of one with another origin is still refused, as before.

  Built-in registries and their entries (`game/item/…`, `game-rule/…`), values, the brigadier arena's nodes, builders, argument types and permissions (ids are never reused), and client objects other than the integrated server stay.
- **Host state (r22 review B1).** `StdHost::end_server` forgets what the host knew of the server: the saved data its storage holds by type id (world 2's `get(type)` is `null` until world 2 sets one), the server levels the firings named, the command tree's root and its runs (`BrigadierState::end_server`), every player's menu state and menu facts, the open block use, block hits and taking slots (`reset_player_menus`), every player's NeoForge attachment values (`reset_attachment_values`), the server levels' seeded `random` and `soundSeedGenerator` copies and their unknown marks (`forget_unknown_server_sound_streams`), and the server entities' sound facts. Every row it drops is keyed by a server object, and it decides each one by the same rule the bridge releases by (`key_ends_with_the_server`, second read M3), not by its own prefixes. It keeps what is the jar's or the process's: registrations, `SavedDataType`s and each data object's dirty flag (keyed by the object), attachment types, the brigadier arena, every client state, the logs, and seeded capabilities (the embedder's adapter state). The server's and the client's dispatcher each have their own tree, as in the game (the server `Commands`' dispatcher, Fabric's `ClientCommandManager`'s): before r22's review fix they shared one root, so a server mod walking `getRoot().getChildren()` saw client-registered commands, uncounted, and the interpreter lane translated them as server commands. A server stop resets the server's tree only; the client's is its connection's.
- **Bridge state.** Each lane resets its own:
  - r22: every held player life (`player_pins`), and the list's class (unsaid again);
  - in-game: nothing more in the bridge (the server class it said stays). Its `commands::forget` and `walked()` resets stay in `embed`/`engine_hotspot`, next to the call.
- **Until the next server starts (r22 review M2).** Outside an owner dispatch window after `end_server`, ordinary server handle crossings are refused. A new failed attempt has its own STOPPED window as described below. A held level view can return a previously captured Java reference as described below. A late firing that hands out a player, the list, a level, a connection, the dispatcher or any other object the rule names is refused at the crossing (`encode_value`), and throwing the refusal counts it. A raw encode error does not itself count. An embedder receiving `None` from `java_for` must surface the failure. `set_player_list_class` is refused and counted too, so a client-side caller or a late firing's embedder cannot start a server by naming one. `start_server` clears the stop, and sweeps anything of a server's still known as a guard.
- **Afterwards.** After a completed stop, directly released handles for the server’s list, players, connections and dispatcher cross as new Java objects even under the previous world’s keys. A mod that kept a stopped world's object still has it, but handing it back is refused, where vanilla would answer from a dead server.
- **The second server is counted (r22 second read).** The release follows direct handles. It does not follow a stopped server's value stored inside another host object, the client's handles of the stopped world, or the host's caches (the list under "r23" below). So a server that starts after another stopped in the same session is counted once, under `SECOND_SERVER` ("second server in one session: per-server identity not yet verified"): `State::start_server` records it in `State::refusals` on every start but the session's first, with or without an `end_server` between (re-review MA1: an embedder that missed a `SERVER_STOPPED` reaches the count too); the interpreter records it once per jar at its next `ServerAboutToStartEvent` in the same process (`State::reset_server`, under `bridge: …`). A first explicit start adds no marker unless integrated cleanup already ended an earlier failed attempt. Call `start_server` on every start, including the first. Naming the server class alone cannot record a missed first start. The interpreter's `verdict` labels the entrypoint. Check `summary` and `counted.since_start` for later counts. The marker covers outstanding identity issues, including saved data and command callbacks that can survive a restart.
- **Client connections.** The resident interpreter calls `StdHost::note_client_join` on each jar from Sunrise's `client_player_logging_in` (SDK 814d486), once per accepted play login including single player. Logging in with the same player ID and UUID still starts a new connection. A dimension change can load the new level before unloading the old one. Level notifications and player clones never start a connection. Each login starts a fresh command tree. Each login after the first adds one `bridge: SECOND_CLIENT_JOIN` marker per host (using the constant's text) to the client report's `counted` map. This leaves B3 and B8 identity work for r23.
  - The resident owner currently dispatches no Java JOIN. An owner dispatching JOIN creates one `ClientJoin` firing per login and calls `firing.notify_client_join(host)` for every host before the first callback, including hosts with no listeners. The same firing or a clone must reach all listeners. Each host recognizes its token independently. A future resident JOIN path must replace the standalone notification with this shared one. Calling both would count twice.
  - The CLI builds a command tree on a disposable host copy with one login and one registration firing for all callbacks. The frame probe uses a separate copy and shares one JOIN across its listeners. The parity board exits before these probes.
- **Tests.**
  - `fixture_brigadier_commands` checks the CLI JSON and a shared firing across four hosts with zero, one or two command listeners and three logins. `client_logins_count_once_per_resident_jar_and_reach_the_report` checks the SDK hook, dimension change ordering and the persisted client report.
  - `bridge::player_tests::a_second_world_gets_a_new_player_list_and_new_players` drives two worlds. World 2's list, player, overworld, connection and dispatcher are new objects, even under world 1's keys. World 1's player, level, connection and dispatcher, handed back, are refused. Between the worlds a late firing's player, list, connection and dispatcher are refused, and naming a server is refused and counted. The host drops the directly classified server handles. The r23 list below records values that survive indirectly. World 1's objects become collectable while world 2's stay held.
  - `bridge::player_tests::a_list_that_crossed_unnamed_stays_a_carrier` covers M3.
  - In the two-worlds test, world 1 starts with no count, world 2's start is counted once (`SECOND_SERVER`), and so is a second start of the running server with no stop between (MA1), which retires the previous level handles and pins. Repeating only the class setter preserves identity. A stale call from Java on world 1's player throws exactly `decaf.rt.Refused` and counts one refusal per call, against world 2's live player, which counts none (second read m1).
  - `bridge::player_tests::what_is_no_servers_is_the_same_object_after_a_restart` covers re-crossing held clones of the four transients (B4), with the server's connection refused between the worlds as the control, and that a stopped server's handle that got in by another route is let go of at the next start (the re-review's END_START; `install_constructor` refuses one between servers too, mi3). The END_PIN guard in `pin_current_player` is unreachable for classified handles (both reviews) and stays as a guard.
  - `the_host_forgets_a_stopped_servers_state` also asserts the menu and attachment resets (re-review MA2). `game_object::tests::every_client_join_after_the_first_is_counted_once` and `the_host_reset_follows_the_release_rule` cover the join count and M3. `events::tests::a_stopping_servers_running_flag_is_counted` checks B7’s refusal result directly, without exercising the counter, `brigadier::tests::the_client_dispatcher_has_its_own_tree` the client census's tree (M1) and the new tree a later join starts (MA4), and the mod's `a_bridges_counted_call_reaches_the_jars_line_and_report` the interpreter's per-jar count.
  - `bridge::player_tests::two_worlds_in_one_session_keep_the_dispatch_threads_stage0_state` runs two worlds inside one threads Stage 0 session (`docs/hotspot/threads.md`). A world is not a session. Across `end_server` and `start_server` the dispatch thread stays `"main"`, the session keeps its id and its ledger, and this thread's windows carry on: world 1's counted call stays in `Counted.total()`, and its raised refusal stays first in `Boundary.refusalCount()`/`refusalAt`. The embedder refusals between and in the worlds go to `State::refusals`, so neither window moves. Starting a server admits no other thread, and closing the session restores the thread's own name.
  - `game_object::tests::only_the_servers_own_objects_end_with_it` covers the host's rule, family by family. `game_object::tests::the_host_forgets_a_stopped_servers_state`, `facade_saved_data::tests::the_next_servers_storage_starts_empty` and `brigadier::tests::the_next_servers_dispatcher_starts_a_new_tree` cover the host's reset, and `brigadier::tests::the_client_dispatcher_has_its_own_tree` the two trees.

### Server collection lifetime (r23 MA3)

**This contract must land before any production caller of `end_server`.** The model exposes the operations below. In-game owns the dispatch windows and source data. This lane adds no production caller. Keep the second-server and second-client-login markers in place.

|Owner window|HotSpot|Interpreter `StdHost` per jar|
|---|---|---|
|Each real start, before any firing|`State::start_server(dedicated)` starts the views internally|`start_server_views()`|
|Live dispatch, including STOPPING|`bridge::set_server_levels(env, proof)`|`set_server_levels(proof)`|
|Before **any** STOPPED listeners or hooks after a real start, both server kinds, even zero listeners|`bridge::begin_server_stopped(env, proof)`|`begin_server_stopped(proof)`|
|New SDK STOPPED without a real start for this attempt, before dispatch, even zero listeners|`bridge::begin_failed_server_stopped(env)`|`begin_failed_server_stopped()`|
|Integrated only, final owner window after all batches and `java_server_stopped`, including dispatch errors|`State::end_server() -> usize`|`end_server()`|

Dedicated sessions close after dispatch. For each top-level STOPPED with no observed start since the previous attempt, use the failed-attempt operation. It invalidates previous holders, seals unknown membership and allows the event server to cross in its own dispatch window without inventing a start. If a real start lacked STOPPING, use the ordinary transition with `None`. Repeating the transition or final cleanup is harmless. The next real start after integrated cleanup still adds one second-server marker. The interpreter owner routes its own markers. The three HotSpot free functions take `env: &mut JNIEnv<'_>` and return `Result<(), String>`. Call all three in the active owner window **outside** `bridge::with`. The first level in a retained empty view may require class initialization. The bridge installs membership once, releases its borrow for the initializer, then resumes the JNI refresh. A JNI refresh error invalidates membership and records a refusal. Surface any pending Java exception, abort affected dispatch and avoid a second count. A failed initializer leaves its class erroneous in this JVM. The interpreter operations return `()`.

The shared argument is `proof: Option<&events::ServerLevels>`, in `crates/horizon-native-java/src/events.rs` and the vendored `runtime::events`. At Sunrise 814d486 the owner builds `ServerLevels { epoch: u64, ordered: Vec<(String, u32)> }` from `level.epoch().get()`, `level.dimension_id()` and `level.generation()`. Sunrise 814d486 `native_lifecycle_common.rs` allocates epochs from process-wide `NEXT_EPOCH` in `fresh_epoch`. A nonempty proof must have a strictly newer epoch than any prior server in this session. Preserve visit order independently of clocks. For STOPPED, pass the complete pre-unload visit saved during `server_stopping`.

* Only `Ok(Continue(()))` with verified identities proves the map. A complete zero-row visit means `Some` with an empty vector and the current epoch or zero if unseen. This binds, validates and clears no epoch. Even a nonempty ledger cannot fill it.
* Pass `None` for a missing visit, failed initialization, `Err`, `Break` after any prefix, a reopened or ambiguous identity, or any missing proof. Discard partial rows. Reads count until a verified live update. A changed epoch or generation or duplicate dimension invalidates nonempty evidence for that server.
* Level unload can mean a runtime close and a failed save can skip it. Neither unload nor an empty post-retirement visit changes the sealed result. Only standalone live probes without an owner lifecycle retain the original firing/ledger behavior.

Minecraft 26.3's `MinecraftServer.stopServer` and Fabric's `MinecraftServerMixin` put STOPPING at entry and STOPPED at return. The level map survives `ServerLevel.close()`. Player removal runs through `handleDisconnection` and `PlayerList.remove` after `disconnect` queues the send. The channel can still be open at return. The level's player list changes through the same removal and tracking callback. Consequently both player lists and their derivatives count reads from STOPPED onward, even when the last snapshot was empty.

Each host issues typed handles for these views. The existing `scope_server_level` entry stamps new level, server and player-list arguments, including Fabric ticks and hooks. A fresh server returned by `getServer()` in a live hook, event, command or server-side block interaction shares the current attempt's identity. Client block-use levels still return null. A retained server cannot read the next attempt's map, including an empty map. A later start retires the old server, player-list and level entries and pins even if STOPPED was missed. Completed command contexts and sources remain usable within their server attempt. Rotation retires those records, so a stale `getSource()` or `getServer()` counts at that call. The same-kind class setter alone has no such effect.

A failed open has its own server identity and known side. Neither its STOPPED firing nor a late firing in the cleanup gap can prove world facts, even when the producer supplies values. Tick count, both player counts and server-wide facts count on read. Player-list presence is also unknown. A lenient direct host records that getter and supplies a scoped stand-in so a separate count query can be attributed to its own method. Java use of the unknown reference refuses.

Each active player source tracks its own ordered player identities. Replacing a player invalidates its old iterators and sublists. A transfer changes the two level lists independently of the global list. The interpreter reads live rows for ArrayList copies, `List.copyOf`, `addAll`, `containsAll`, `removeAll` and `retainAll`. Reading a retired source counts once. An empty ArrayList destination never asks the source for membership in `removeAll` or `retainAll`. An ordinary list comparing to a player list, or the reverse, counts even while live because element equality is unverified. Storing a reference alone remains clean. Both 26.3 getters return their ArrayList fields. As on JDK 25, `Collections.unmodifiableList` makes a distinct wrapper for either root or its sublist, then reuses that wrapper if wrapped again. Restart discards the wrapper token. Rewrapping an invalid token conservatively counts. The three-argument `ArrayBlockingQueue` constructor with a player list counts and refuses even while live. In Java, a counted collection copy constructor refuses immediately because a void constructor cannot return an unknown reference.

For the empty, singleton and repeated collections returned by `Collections`, the interpreter and direct host follow JDK 25's order of operations. A valid `addAll` reads the source first. An empty source returns false and an insertion throws. An empty list reads no source for `removeAll` or `retainAll`. An empty set still reads the source size for `removeAll`. Singleton and repeated destinations require membership checks before any removal can throw. A player can equal its previous life by entity id even though the objects are distinct. The direct host counts uncertain equality. The interpreter walks compressed `nCopies` rows without expanding them and preserves observable `equals` calls through the one-million-element materialization limit. Larger rows with unverified comparisons count. Empty ranges of `emptyList` and `singletonList` skip removal and retention checks. A bad insertion index throws before reading the source. `List.of`, ordinary unmodifiable list wrappers and Guava immutable lists throw on all three operations without consulting the source, including Guava's shared empty range.

Guava 33.6.0 returns the original immutable list for its full range and a shared empty list for an empty range. A proper one-element slice has its own singleton list. A longer proper slice is an `ImmutableList$SubList` that delegates further ranges to the root, so even its entire range yields a fresh slice. JDK 25 synchronized wrappers around these lists get distinct wrapper objects for each range. The backing list keeps its class and identity. Only a typed synchronized wrapper forwards calls. A string with the same text as its key remains a string.

In interpreted Java, `Collections.reverse` on these Guava lists or their synchronized wrappers does nothing for zero or one element. With two or more elements the first swap throws before writing. `Collections.sort` throws before invoking a comparator at any size. The direct host counts unsupported static utilities.

#### `ServerPlayNetworking.canSend`

In Fabric API 0.168.0 (networking 6.4.3) `canSend(listener, type)` is `getAddon(listener).getSendableChannels().contains(type.id())`: whether this connection's client announced the channel for play. A payload type or receiver registered in the server's process does not make it true. The game keeps the announcements (`PlayerRef::announced_channels`), and the bridge reads them with `PlayerRef::connection_type` at each firing that has a server host.

Sunrise's own client, the local player's on an integrated server, completes the `sunrise:payloads` negotiation and never sends `minecraft:register`. Its list is empty and the answer is false. Real Fabric's client would announce the pack's client receivers, so a false for a channel with one is counted as `bridge: ServerPlayNetworking.canSend(<id>) is false: ...`, once per ask. No payload is sent either way.

Everything else stays unknown and refuses on a live listener: no read, a client that is not Sunrise's, or a list with entries. The list carries configuration announcements into play, where Fabric keeps the phases apart, and drops entries over 64 bytes or past 128. The older `ServerPlayer` overload still answers false for a player with no entry.

Two older producer paths still need separate lifetime checks. A retained NeoForge event or a prior-session player with a reused UUID may issue a fresh server alias. A synthetic failed-open hook context containing a player can still answer `ServerPlayNetworking.canSend` from that context. The in-game STOPPED hook supplies only a server.

STOPPED hooks can request the sealed level view from the context server without an active event firing. A new server discards the previous clock ledger and any lingering firing. A dimension name by itself supplies no clock. Missing clock reads count until the owner reports the facts. A live hook reads its own server clock facts and counts missing values, including when the context holds only the server.

The level map follows ordered verified membership. Iterators keep their position across retirement when the membership is unchanged. A changed map invalidates prior cursors. Unknown membership counts fresh and held reads. On HotSpot, a view and its cursors share a private Java reference to the member array. The bridge keeps only a weak link. After cleanup, a verified iterator can return the original closed JVM object. A rewritten assignment or enhanced loop can cast it to ServerLevel or Level only while the holder proves that exact Java identity. It cannot recreate a level, hand it back as a live handle or call a method on it. The last holder's collection releases the members. Restart first invalidates the view tokens and then clears retained history, including for a new world with the same dimension names.

Coverage lives in `ma3_tests.rs`, `tests/fixture_event_levels.rs` and `bridge/player_tests.rs`. The JVM tests check a partially consumed cursor, fresh views, independent player counts, refused stale calls, GC, restart and the failed-open path.

**r23, in order (r22 second read, 2026-12-14).** Each closed item comes with the test named, which is what earns that piece of the second server back from `SECOND_SERVER`.

1. **MA3** is covered by the server collection lifetime contract above. Production integration must distinguish a failed attempt from a duplicate notification.
2. **Single-world wrong answers.**
   - **B5 closed.** The static layer in `RegistryAccess` returns the same built-in handles as `BuiltInRegistries`. The test `registry_access_looks_up_only_registries_the_game_listed` checks block and item identity and server facts.
   - **B6 closed.** A retained player reads the entity ID on its own life. In `retained_player_id_survives_relogin`, the old player keeps ID 42 when the same UUID logs in with ID 57. A missing ID counts and zero throws as in 26.3.
   - **mi5:** `mc.getSingleplayerServer()` (`client/integrated-server`) and the server events' `game/server` are two identities for one `IntegratedServer`. Test: the two compare `==` in one world.
   - **mi6:** the client's `HitResult.getEntity()` answers `game/entity/<id>`, the server entity's key, where an integrated client has two objects. Test: the client's entity is not `==` the server's.
   - **N2:** every read of `Stats.ITEM_*` after the first is a counted refusal (`GameTransient` is its own object each time, and the second read has another origin), base and head alike: honest, but a mod comparing against a cached copy is counted in world 1. The fix is a canonical key and a session pin for the stat types, their `Stat`s and `Bees.EMPTY` (which also has no shim class yet, N3). Test: `Stats.ITEM_USED == Stats.ITEM_USED` with nothing counted.
3. **What the second server still shares, behind `SECOND_SERVER`.**
   - **B1:** a value nested in another host object (`Holder.direct(playerList)`) is not swept, and maps to world 2's object. Test: `saved.value() == b` false and `== a` true, or refused.
   - **B2** now uses a distinct view per server and per level. The remaining identity work below still requires the second-server marker.
   - **B3:** `mc.level` and `mc.player` kept from world 1 answer from world 2's snapshot (the integrated server itself now ends with the server). Test: after a rejoin, the old level's `getGameTime()` is refused or counted.
   - **B8:** the client's dispatcher is keyed by side, so a second join's is the first join's Java object. Its tree is already new on the second join (`StdHost::note_client_join` starts a new client root, re-review MA4). Test: the second join's dispatcher is not `==` the first's.
   - **B9:** the loaded recipe cache hands world 1's `RecipeHolder` to world 2 (its fingerprint names no server). Test: `byKey(k).get()` across a restart is a new object.
   - **B10:** the interpreter's stop never resets the host's server state (saved data, `commands_registered` and captured command callbacks). Test: world 2's `getDataStorage().get(TYPE)` is null, and its registration callback runs again.
   - **M2:** a late firing after `end_server` writes level facts that world 2 inherits. Test: world 2's `overworld().getGameTime()` with empty facts is world 2's or counted, never world 1's 12345.
4. **The liveness refusal** "encoding an answer: Java-origin object is no longer live" that stops LibWoverSets (hotspot) and LibWoverStructure (codecs), once its root-cause note (`hj-scratch/liveness-rootcause-2026-12-14.md`) lands.

**Known limit (M4).** A server stop detaches the old command root but keeps every node and builder in the brigadier arena (ids are never reused), and the heap still treats their callback captures as roots. Successive client connections also consume this arena. All these nodes count against the 8,192-node limit. A pack that registers 100 fresh literals per server hits the limit on about the 82nd server in one process, as a metadata error at registration (counted, never a clean wrong answer). The interpreter's Mixin forget at a stop (`game_hooks::forget_world`, `StdHost::forget_all_game_objects`) drops `client/` and `game/` fields by its own prefix rule, not `ends_with_the_server`; it is interpreter code, left as is (second read M3).

**Not in r22.** The interpreter side keeps its own rules (one handle per key; `getClass()` on a player still counted there). `LocalPlayer` on the client stays a carrier: the client rebuilds it on every respawn packet, dimension changes included, so its key does not say which object it is. The fixture tests drive these calls directly; the in-game lane's join, leave and per-tick dispatch call them once both lanes have landed.

### String identity

On the JVM a `String` is an object, and `==` on two of them is identity. The interpreter has no `String` identity: it counts `String#if_acmp`. The bridge cannot count an `if_acmp` that HotSpot runs, so a `String` it hands to Java has an identity the mod can observe, and that identity must be the JVM's.

- **A stored field's `String`** is one object per receiver. `Route::stored_string` marks a route whose real answer is a `String` the receiver keeps in a field: a `String` field read (`getField`/`getStatic`), or an accessor in `routes.rs`'s `STORED_STRING_ACCESSORS`, each checked with `javap -c -p` on the 26.3 server jar to be `getfield; areturn`: `Identifier#getPath` and `Identifier#getNamespace`. `State::stored_string` keeps the `String` such a route answered last for each receiver handle (0 for a static field), and answers that object again while the text is the same, on the lane and the boxed path alike. So `id.getPath() == id.getPath()` is `true`, as on 26.3. The entries leave with the receiver's handle when the reaper releases it. The bridge fixture's `storedStrings` probe checks both paths, and that a released receiver leaves nothing behind.
- **A built `String`** is a new object on each call, which is the JVM's answer for an accessor that builds it: `Identifier#toString` and `toLanguageKey` concatenate (`invokedynamic makeConcatWithConstants`), and `Component#getString` appends to a `StringBuilder`. `storedStrings` checks that two `toString` calls are two objects.

Open problems, all of them answers where the JVM's identity differs and nothing is counted:

- **Every other `String`-returning virtual route is fresh per call.** Only the two listed accessors are known to return a field. Any other accessor that the real class implements as `getfield; areturn` (a `ModContainer`'s or metadata's id, a `Block`'s description id, a codec's name) answers `==` as `false` where the JVM says `true`. Each one needs its own `javap` check before it joins the list.
- **The kept `String` is not the one the mod passed in.** `Identifier.fromNamespaceAndPath(ns, path).getPath() == path` is `true` on 26.3, because `Identifier` stores its argument. On the bridge the argument crossed as text, so the first `getPath` makes a new `String` and the comparison is `false`. Likewise two identifiers built from the same literal answer one interned `String` on the JVM and two on the bridge.
- **A field rewritten with an equal `String`.** A field read keeps its object while the text is unchanged, so a model that stores an equal but distinct `String` between two reads still answers the first object. The bridge has no field writes from Java, so only a model can do that.

## Calls that come back while the state is borrowed

Encoding a shim enum constant or allocating a carrier runs a class initializer. If that initializer calls a native, the call arrives on the owning thread while the state is borrowed. The bridge does not re-enter its lock. A body that must run an initializer records the class, gives the state back, and runs the initializer with the state free, so the initializer's own natives borrow it like any other call. The body then runs again. No `&mut State` stays live across a call into Java.

The fixture's `EnvType` has an initializer that calls a native. Reading its constant admits that call, and the fixture asserts zero re-entrant refusals.

**A call runs once.** Only encoding an answer is ever retried. A native that answers with a reference makes its call in one step and encodes the answer in a second, so a call with side effects cannot run twice when its answer's carrier is used for the first time. Retrying the whole native did exactly that: Architectury's `AttachmentRegistry.createPersistent` registered its attachment twice. The fixture asserts one host call for a model call whose answer is a carrier in first use.

## Objects a model keeps

A host model stores Java objects across calls: event listeners, consumers, deferred work, attachment handlers and IMC suppliers. Java holds them weakly in the identity table, so the bridge must pin them.

```rust
state.retain_for_model(env, handle)?;      // a JNI global root and one StdHost::retain hold
state.release_for_model(handle);          // drops both; the object lives on as an ordinary handle
state.pinned_object(handle);              // the Java object, for model code that fires it
state.pinned_object_for(&value);          // the same, found by the value a model stored
state.adopted_value(handle);              // the value a Java object was adopted onto
```

This is the embedder half of H4's `HostContext::retain` / `release` pair. A route whose model keeps an argument pins it: NeoForge bus `addListener` and `register`, work queued on a lifecycle event (`enqueueWork`), a `DeferredRegister` entry's supplier, Fabric API `register` calls, NeoForge's attachment handlers and `InterModComms#send` suppliers. `InterModComms#sendTo` keeps its supplier only when the host accepted the message, and bus `unregister` releases its target. The report says how many objects are pinned (`model_pins`).

NeoForge's `AttachmentType` keeps the supplier or function that `builder` and `serializable` take, and its builder keeps the predicate of `serialize(codec, predicate)` and the handlers `copyHandler` and `sync` take. A builder keeps one handler of each kind, so a call that stores another releases the one it kept before. The remaining NeoForge attachment calls keep no handlers. A holder's `getData`, `hasData` and `removeData` keep nothing: their argument is the type.

Fabric's attachment declarations store a codec label. On the pinned 26.3 surface the JVM keeps the codec reference set by the direct `AttachmentRegistry.builder()` path and snapshots it with the original identifier on registration. The bridge keeps the first identifier it observes at initial registration and the latest registered type for that key. The builder can store a counted CompoundTag mapping only while the original producer and mapping identity are verified. Both calls remain counted. Reading back the codec returns the same guarded reference. Its name, class, identity and data operations still refuse. An uncertain setter invalidates the codec on that builder until the next verified setter. Building before then counts and returns a guarded result. The same builder stores an initializer supplier by reference. Each build snapshots the then-current supplier, and `initializer()` returns that reference without invoking it. Synchronized attachments stay counted and refuse at the setter. The additional syncable registry, size validation and packet limits are not modeled. A duplicate registration replaces the registered type and counts the omitted log warning.

A handle is pinned by its origin, not by its shape: the slab records whether Rust minted the handle's value for a Java object. A lambda crosses as a callback token and a listener as any Java object. Pinning by shape pinned none of Collective's 58 crossed lambdas.

`Bridge.adopt(Object)` is public for a loader that runs inside a Rust-initiated JNI call. The caller must be that call, and the returned ID is not usable until Rust has bound a value to it.

## Inherited calls

The mod loader rewrites an instruction whose symbolic owner is not the class that declares the resolved shim method into an `invokedynamic` bootstrapped by `decaf.rt.SymbolicCall`. That preserves the count key: a call is counted under the owner the mod named.

At link time the bootstrap resolves the alias route once (`Bridge.declaredRoute`, then `Bridge.alias`) and bakes it into the call site. Per call the adapter parks the alias in a thread-local slot for the few instructions between itself and the stub. The stub is unchanged: it still asks `SymbolicCall.route` for its route by its declaration's ID, so the executed shim code and its route IDs are the generated ones, and H3's count-key fixture keeps its meaning.

H3's count-key fixture (`crates/decaf-hotspot/tools/shimgen/test.py`) passes on this branch: its recording phase, its HotSpot phase and its interpreter comparison. On `hotspot` it failed in three places.

- Its recording transport, the stand-in `tools/shimgen/tests/Bridge.java`, had no `refuse`. The first refusal that rewritten code reached was a `NoSuchMethodError`. The stand-in has one now, and a refusal during a recording is the fixture's failure.
- H6's reflection rule denied reading a shim's constant field, which the fixture's own `Probe` does with `getDeclaredField("STABLE").getLong(null)`. A shim copies a `static` field's `ConstantValue` from the real class, so HotSpot answers that read exactly as the real class would. `Boundary` lets a read of such a field through, and still refuses every other reflective member of a shim.
- Its HotSpot phase expected the entrypoint to succeed. The shim refuses `new Surface.ExternalThread()`, whose superclass is a JDK class, and the loader fails a stage in which any refusal was recorded, even one the mod caught. The fixture now expects exactly that failure and exactly that refusal.

The bridge's own fixture covers the adapter's count key against the real bridge. A static inherited call and a protected inherited one are each counted once under the symbolic owner and not under the declaration's. The protected one is also made from a mod class in another package (`probe.mod.CrossPackage`, which reaches the member only as its own subclass, with its own lookup, as a mod's `Entity` subclass does): it links, takes the alias route, and is counted under the class it named.

The inheritance guard finds the method a receiver selects the way linking finds the declaration, public or not. It used to look among public methods only, so a protected method inherited from further up, such as Fabric's `Entity.setSharedFlag`, kept the declaring class's route. The call was then counted under that class instead of the one the mod named.

The parking window is exact:

- A receiver whose class overrides the method never opens it. The override runs mod code, and its own `super` call reaches the stub directly with the declaring class as its symbolic owner.
- A static call initializes the declaring class before the window opens, which is when the original instruction would have initialized it.
- A null receiver is left to the original handle, which fails where the JVM would.
- The slot is cleared on return and on a thrown exception, and a stub only takes an alias parked for its own declaration.

The declaration is looked up on the call site's receiver type, as the JVM selects the method. For an interface method inherited through a class, the resolved handle names the symbolic class instead; looking there made Collective's `ServerLevel.getGameTime()` fall back to the legacy adapter.

`SymbolicCall.legacy` scopes the owner to the whole call and inspects the stack. It serves a runtime without the route table (a recording transport) and a member whose inheritance cannot be judged.

## Upcalls

A native decodes and encodes reference values by calling back into Java. On HotSpot an upcall costs about 1.25–1.33 µs when its class and method are looked up by name on every call, and 109–122 ns through a class and method ID found once. The session caches the IDs of the hot upcalls: `Bridge.describe`, `Bridge.metadata`, `Bridge.object`, `Bridge.adopt` and the boxes' `valueOf`. They belong to the runtime's classes and the JDK's, which are never unloaded.

`Bridge.describe(Object)` answers one upcall where the bridge used to make three JNI steps and eight instance checks: a linked handle's ID, a box's class, or a request to mint a value.

Each Java thread keeps the last four identity entries it linked, most recent first. A call that crosses the same receiver and argument again and again finds both there. With one entry, as before, every second crossing took the identity table's lock and looked the object up.

The boxed stub ABI costs two upcalls per call where the lane ABI costs none. That is the difference between the two shim artifacts in the measurements below.

## Route tables and the generator contract

With the current facts format, number the `M` and `F` rows from zero in file order. Include unknown rows and preserve duplicate rows. Use matching facts and shims from the same generation. IDs are scoped to the installed table.

A generator with its own table can supply the same ordered entries through Rust:

```rust
let routes = [
    RouteSpec {
        kind: RouteKind::Virtual,
        member: MethodRef {
            owner: "net/minecraft/core/BlockPos".into(),
            name: "getX".into(),
            descriptor: "()I".into(),
        },
    },
];
let state = State::try_new(host, facts)?.with_routes(routes)?;
```

The other route kinds are `Static`, `InstanceField`, and `StaticField`. For a library method absent from the table, link once with `Bridge.linkVirtual(owner, name, descriptor)` and retain its ID in the stub. Owners use slash-separated JVM internal names. The compatibility `callNamed` also caches IDs, for the spike's older library stubs.

H3's symbolic-owner stubs use `Bridge.alias(declaration, owner)`. The alias keeps the declaration's member kind, name and descriptor, and caches the new route. An unsupported external-superclass constructor uses `Bridge.refuseConstructor(id, superclass)`. The bridge counts the constructor's member key and returns the exception for the shim to throw.

Java has these entry points:

```java
static native long invoke0(int route, long receiver);
static native long invoke1(int route, long receiver, long a);
// invoke2 and invoke3 append more long arguments.
static native Object object0(int route, long receiver);
static native Object object1(int route, long receiver, long a);
// object2 and object3 append more long arguments.
static long linkHandle(Object object);
```

Use `invokeN` for primitive or void results and `objectN` for reference results. A zero receiver denotes a static site. Encode reference arguments, including String arguments, with `linkHandle`. Zero represents Java null. Integers are sign-extended to `long` except `char`, which is zero-extended. Boolean lanes carry zero or one. Encode float and double with `Float.floatToRawIntBits` and `Double.doubleToRawLongBits`. Decode results using the declared result type. Void ignores the returned bits. The scalar lanes are JNI primitives throughout. A warm call with a cached receiver or argument handle needs no JNI metadata reads or heap argument buffer.

A generated shim may cache the handle in an instance field. Keep every Java object whose handle was passed strongly reachable until the native completes, with `Reference.reachabilityFence` in a `finally` block. When a shim has no handle field, `Bridge.invoke0(route, receiver)` links the receiver and fences it. The boxed `call`, `getStatic`, and `getField` entry points remain for wider signatures and the spike's field accessors.

### The route table at pack scale

H3's full surface has about 186,000 member rows. The table used to build a `Route` for every row at install (parameter list, result shape, model flags), keep three more copies of the member's text as a lookup key, and bind every row into H4's model table, which builds and checks each member's call site. That was about 220 MiB of malloc and 0.9–1.4 s at install, the same for any pack (H9, `scale.md` item 5), although a pack calls a few thousand of the rows.

Now (`routes.rs`):

- **A row is its member's text and nothing else.** For the installed table that is a position in H3's facts, which the session already holds. A row given as a spec (`with_routes`) or linked later (`linkVirtual`, `alias`) keeps its own copy. IDs are what they were: row `i` is the facts' `i`th `M` or `F` row, and a linked row is appended.
- **The member index holds hashes, not text.** It maps a hash of `(kind, owner, name, descriptor)` to the first row with that member, and every hit is compared with the row's own text, so a collision cannot answer another member; a colliding member goes to a short overflow list. The first row still wins for a duplicate member.
- **A `Route` is built the first time its ID is read** (`Routes::get`, a `OnceLock` per row), from the same text through the same `Route::new`.
- **A route's H4 model routes are bound the first time a call needs them** (`Route::models`), into the session's own table, through H4's `HostSession::routes_mut` (the one hook this added to `hotspot_api.rs`). `ModelRoutes::bind` reads only the member and the access, so a member binds, or fails to bind and is refused as having no model route, exactly as it did at install. Only the model indices differ: they follow the order of first calls. They name nothing a mod sees.

**A malformed table is still refused at install, with the same error.** Every fallible step of building a `Route` is one pure function of the row's kind and descriptor (`routes::shape`: the method-descriptor check, `TypeSignature` and the parameter split). `Routes::from_facts` runs it on every row before the session opens, in row order, so the first bad row is the one reported. Each distinct `(method or field, descriptor)` is checked once, which is the same answer because a failure is never remembered. A row that passed cannot fail when its route is built later, and the build says so (`expect`) rather than turning that into a refusal. The tests compare the lazy table with an eager one over the spike's facts, over H3's full facts (`DECAF_FULL_FACTS`) and with every member forced into one hash bucket: every route, every member lookup, `declared` and `link` agree. They also check that each malformed shape gives the same error from both.

**A route linked mid-session still closes and reopens the model session** at the next model call, as it did when that rebuilt the model table: a session's store is where the interpreter runs its collection check, so moving it could move a collection. The reopened session keeps the same model table, so nothing is bound again.

Measured on agentbox standard-4 in one sandbox. Before is `origin/hotspot` `2f571f301` and after is this branch rebased onto it; the two binaries were built side by side and run interleaved, three repetitions of each, medians. The pack is H9's harness pack (a 23-jar base set plus replicas), `lowmem`, no archive. A temporary probe (not committed) timed `State::try_new` and read the handle reaper's on-CPU time from `/proc/self/task/*/schedstat`:

| N, cache | RSS after entrypoints MiB | `State::try_new` ms | RSS growth in `try_new` MiB | malloc in use MiB | Total s | Reaper CPU ms |
|---|---|---|---|---|---|---|
| 10, cold | 540.1 → **313.7** | 887 → **105** | +215.9 → **+15.9** | 327 → **125** | 3.06 → **1.65** | 2.7 → 1.5 |
| 10, warm | 540.2 → **304.5** | 875 → **114** | +215.8 → **+15.9** | 327 → **124** | 3.07 → **1.36** | 3.0 → 1.1 |
| 200, cold | 921.7 → **705.6** | 921 → **131** | +199.0 → **+17.9** | 504 → **306** | 12.53 → **11.23** | 18.1 → 19.5 |
| 200, warm | 921.9 → **663.0** | 876 → **139** | +198.8 → **+17.8** | 503 → **305** | 10.76 → **8.62** | 14.9 → 13.4 |

Ranges (total s): 10 warm 3.01–3.10 → 1.34–1.37; 200 warm 10.64–10.87 → 8.46–8.68. Load average 1.3–1.7. malloc in `try_new` fell from 220.9 to 10.7 MiB. RSS after entrypoints fell by 226–259 MiB at every size, so the fixed floor at 10 mods is now about 305–314 MiB. The entrypoints got faster too (10 warm: 1.39 → 0.37 s; 200 warm: 4.58 → 3.02 s). The likely reason: a route linked during the entrypoints used to make the next model call rebind the whole model table, which is now gone. That was not profiled separately. In one of the three "cold" before-runs at each size the launch found a warm rewrite cache (201 and 3,765 hits). That is a harness artifact of the before side, not an answer, and it pulls the before cold medians down (200 cold before ranged 10.54–13.37 s). The warm rows are the clean comparison.

Every answer count the harness records was identical before and after: entrypoints, failed entrypoints, counted host calls, bridge refusals, registrations, mod classes defined, parent loads, and the verdict (200 mods: 244, 89, 308, 36, 131, 4,085, 465). The JVM's own `classes_loaded` moved by a few classes between repetitions on both sides alike. The same comparison on the previous base (`46e2d4e83`) gave the same counts and the same shape: 549 → 314 and 964 → 728 MiB.

**H8's board** (`tools/hotspot_parity.py`'s payload, run on both trees in the same sandbox):

```
$ python3 tools/hotspot_pack_bench.py parity-diff parity-before.json parity-after.json
70 / 70 jars, 0 differences; counts {"MATCH": 26, "HOTSPOT_BETTER": 0, "HOTSPOT_UNVERIFIED": 9,
"HOTSPOT_WORSE": 11, "NOT_REACHED": 4, "DIVERGENT": 19, "INTERPRETER_CENSUS_BUG": 1,
"PROCESS_FAILURE": 0, "UNSTABLE": 0}
```

The same diff on `46e2d4e83` was also 70 / 70, 0 differences.

**The handle reaper parks** instead of spinning (the session lock above). During these pack launches its CPU was the same on both sides (3 ms at 10 mods, 25–36 ms at 200): after scale's cut 1 the reaper rarely waits during a launch, so item 9's cost shows only under contention. `bridge::lock_tests` covers that case. A waiter blocked for 300 ms by a holder used under 30 ms of CPU (the test's bound); spinning or yielding, it used most of the 300 ms. Uncontended lock plus unlock (`uncontended_lock_and_unlock_cost`, release build, standard-4): **5.39 ns**, against 4.35 ns for the spin lock it replaced in the same process. That is the one relaxed load of the parked count, plus the test's own `Option` unwrap. `scripts/session_bench.sh` ran on both trees, interleaved and pinned to one CPU, three times. Lane stubs and `getX` on `BlockPos.ZERO` were within run-to-run noise every time. **Boxed `Component.literal` may be slower**: 11,662 → 12,222, 11,277 → 11,126 and 6,402 → 7,236 ns (the last two runs five rounds each, the last on `2f571f301`), with ranges that overlap except at their edges. Each answer is a new object that the reaper releases. On one CPU a parked reaper costs the owner an unpark (a futex wake) when it releases the lock, where the old reaper yielded. With more than one CPU, the pack runs above show no such cost. Boxed `fromNamespaceAndPath`, the other reference-answer case, moved both ways (9,822 → 10,103; 6,375 → 6,231).

## H4: the interpreter's model session

The state's backend holds H4's `HostSession`. It owns the host and keeps the interpreter's heap, class state and clocks alive across native calls, so a model can keep state from one call to the next: a config builder's heap, a recipe serializer's typed allocation. A native enters the session for its call. Nothing is built per call.

The contract is at the top of [host-context.md](host-context.md). What the bridge does with it:

- **Binding.** Every route binds into H4's model table when the session opens: a static member as `Static`, a constructor as `Constructor`, a method on an interface as `Interface`, any other method as `Virtual`, a field as its read. A route with an interface member (a Fabric event answers `Event#register`) binds that member too, and a receiver of that kind is called through it, as the interpreter's own dispatch does. A member H4 cannot bind keeps no model route, and the model path refuses it, counted.
- **Late routes.** An alias or a linked library method binds at the next model call. The session closes, which stores its state into the host, and one opens that binds every route.
- **Arrays.** A Java array argument is imported through the session first. An element whose Java object is already collected refuses, because the session's `array` accepts whatever it is given.
- **Constructors.** A constructor that answers with the handle it initialized has that handle installed on the shim. Later calls on the same object reach the typed value.
- **Retains.** A slab insert retains through the session and a reap releases through it, once per entry.
- **Tick boundaries.** `bridge::collection_point()` stores the session's state and lets the interpreter collect. Call it between ticks, when no native is running. Uncertainty that comes only from the identity epoch resets there, so a tick boundary is where it drops. The session stores its last state when the bridge closes.
- **Callbacks.** A Java lambda crosses as a callback token. The pinned HotSpot `fromEnum` path invokes its supplier outside the session as described above. The `call` native also runs 26.3's two `Util.make` statics itself (gamemodels r21). `make(Supplier)` is `return factory.get()`, and `make(T, Consumer)` is `consumer.accept(t); return t`. The native runs the mod's lambda in Java, with no bridge state borrowed, so the lambda's own shim calls re-enter the bridge, its exceptions propagate unchanged, and a null lambda throws the 26.3 method's own NullPointerException. Before this, the lambda went to the interpreter's callback path, which ran the mod's lambda body on the host's heap. puzzleslib's `ProxyImpl.<clinit>` failed that way for every puzzleslib mod. Only the boxed `Bridge.call` takes the trampoline; a lane-ABI release would not. The `call` native takes this fast path (and the `ListTag` and `CompoundTag` ones below) only while the session is `ACTIVE` and not poisoned, as every other call is gated: a call during close, or after a panic poisoned the session, gets the same `decaf.rt.Refused` the routed path gives. An alias that `Bridge.alias` links to either `Util.make` row is answered the same (review F6). Both tables are one `FAST_ROUTES` list, set by `install` and cleared when the installation drops.
- **Fabric reload listeners.** `ResourceManagerHelper.registerReloadListener(IdentifiableResourceReloadListener)` asks the mod's listener for its id and dependencies. The interpreter's model ran those bodies on a handle without the JVM object's fields, so `return this.id` answered null and MoogsStructureLib's entrypoint failed with Fabric's own NullPointerException. On the pinned Fabric surface the `call` native now replays the 0.168.0 bytecode (`bridge/reload_listeners.rs`): the listener's methods run in Java with the state released, and the `ResourceLoader` calls take their own routes. The listener is recorded and never run, as there is no resource reload; each such registration counts `bridge: fabric resource reload listener (not run)`. An explicit `ResourceLoader.registerReloadListener(id, listener)` is recorded without that count, as before. `ResourceReloadListenerKeys.MODELS` and `ResourceReloaderKeys$Client.MODELS` answer one static `minecraft:models` identifier, because the legacy class initializer copies the v1 field. The legacy class's other five keys are still counted.
- **`ListTag` on its own list (r21).** The `ListTag` shim keeps the real class's `private final List list` field. Its `ListTag()` prologue is `this(new ArrayList())`, but `ListTag(List)` used to hand that list to the host, which cannot read a Java list: the constructor counted, and so did every `size()`, `isEmpty()` and `toString()` after it (30 mods in the settled set construct one). Now the `call` native answers each `ListTag` member whose 26.3 body is one call on `this.list` itself, before any bridge state is borrowed (`bridge::list_tag`). The constructor stores the caller's list (`this.list = list`, through JNI), and `size`, `isEmpty`, `get`, `set`, `add`, `addTag`, `setTag`, `remove`, `clear`, `hashCode` and `equals` (and the `Object` bridges) make the real body's call on it. `toString` answers `[]` for an empty list, as `StringTagVisitor.visitList` builds it. Elements are the mod's own `Tag` objects, with their identity, and `AbstractList`'s iterator runs on the answered `size` and `get`. A member goes to its route, counted, when the shim's list was never set, when a non-`Tag` element meets a real `checkcast` (`set` and `remove` look at the old element first, so nothing changes). An out-of-range index is the real body's: `set` and `remove` first look with `get`, and when that throws `IndexOutOfBoundsException` they make the real `list.set` or `list.remove` call, whose own exception (`Index 5 out of bounds for length 1`) the mod catches, as 26.3's `ListTag` throws it (review F4; oracle against `server-game.jar` under `unshare -rn`), when `equals` meets a `ListTag` without a list, and for a non-empty `toString`. An alias that `Bridge.alias` links to one of these rows is answered the same. The other members (`getCompound`, `copy`, `write`, ...) still go to the host. `bridge/list_tag_tests.rs` runs a stand-in shim in a child JVM and checks that nothing counts.
- **A mod's own `CompoundTag` on its own map.** The same applies to a `CompoundTag` the mod's code built. The shim keeps the real `private final Map tags` field, and `decaf.rt.CompoundTags` runs `<init>`, `copy` (while it holds only such compounds), `contains`, `get`, `put`, `remove`, `size`, `isEmpty`, and the `getBooleanOr`, `getIntOr` and `getStringOr` of a key with no entry, as 26.3's bodies do. Carry On's player attachment starts as `new CarryOnData(new CompoundTag())`, and its `END_SERVER_TICK` listener copies it each tick: `copy()` used to answer an unknown value, whose first `contains` was refused. The map answers only while nothing else can have changed the tag. The first time a tag crosses to the host (`State::mint`), as the receiver of any other member (`putString`, `merge`, a getter that finds an entry) or as an argument, its map and the map of every compound in it are dropped, and every later call counts as before. A `ListTag` that crosses drops the maps of the compounds it holds then. A compound added to that list afterwards keeps its map. A tag the host made never has one. `bridge/compound_tag_tests.rs` checks both halves in a child JVM.
- **Select item model property types.** `SelectItemModelProperty.Type.create` over `MapCodec.unit` and a DFU primitive or enum codec answers a new `Type`, and `SelectItemModelProperties.ID_MAPPER` takes it (`client_registrations.rs`). Travelers Backpack and Lootr register theirs this way. Each `put` still counts, as nothing reads the registration, so its answer is a placeholder: a mod may drop it, but a chained `put` refuses. Both answers need the launch's installed Mixin selection to leave their code alone. The bootstrap pass runs before that selection, so a `bootstrap` handler such as Serene Seasons' keeps its old counts. The Java object is the final record shim, checked by `Carriers.isSelectPropertyTypeShim`, and only for a type the host made. `equals` is identity; its hash, text and `switchCodec` refuse.
- **Conditional item model properties.** During client initialization, `ConditionalItemModelProperties.ID_MAPPER` accepts a `MapCodec.unit` under an `Identifier` when the installed Mixins preserve the initializer and mapper. Farmer's Delight uses this for `skillet/is_cooking`. The registration has no client renderer yet. Each put still counts, and the returned placeholder refuses chained calls. Other codecs, invalid keys and registering a codec under a second id remain unsupported. Bootstrap reads remain counted until Mixin selection finishes.
- **Item tint sources.** `ItemTintSources.ID_MAPPER` works the same way for any codec object whose `equals` and `hashCode` are `Object`'s, such as a `RecordCodecBuilder.mapCodec`. Traveler's Backpack registers three. Nothing tints an item with them yet, so each put counts, the refused ones too.
- **`int`s in a mod's own `CompoundTag`.** `putInt` on the map of a `new CompoundTag()` keeps the number beside the key, and `CustomData.of` of a tag that holds only such numbers answers a new `CustomData` with the same ones (`bridge/own_tag_ints.rs`). The tag does not cross for it, so the mod may go on using it, and the data does not follow. Naturalist's duck bucket is made this way: before, both calls counted and `Item$Properties.component` refused the unknown value. Neither call is answered unless the launch's Mixins allow it ([mixin.md](mixin.md#ints-in-a-mods-own-compoundtag)), and once a counted call has answered a number, `putInt` is kept only when the mod's code proves it, since nothing marks what a mod computes from that made-up `0`. `decaf.rt.TagLiterals` gives that proof from the defined bytes: key and number are constants, the tag was made in the same method and given to nothing else, and no jump, switch or return comes before the call. The number may also be `DyeColor.getId()` of a constant the code names, in that method or as the argument of the recorded static, constructor or super call that ran it (one step, never two). Naturalist's snail shell passes `SnailShellBlock.colorData(DyeColor.BROWN)` this way. `CustomData.of` a tag holding such a number needs the same proof of its exact contents, as a `putInt` skipped over a counted `0` is never seen. `get`, `remove` and a getter that find the number, a `put` over it and `copy()` still take their route and drop the map. So do an empty tag and one with any other entry in `CustomData.of`. The answer's Java object is the final `CustomData` shim, checked by `Carriers.isCustomDataShim`. No other `CustomData` gets one, `EMPTY` included. Its `isEmpty` is answered; `copyTag` has no Java object to answer with and refuses. `component` accepts the data but still counts what it does not carry to the SDK.
- **A beehive item's `BlockItemStateProperties`.** `BlockItemStateProperties.EMPTY` is one pinned object, and `EMPTY.with(BeehiveBlock.HONEY_LEVEL, 0)` answers a new record that holds `honey_level=0` (`bridge/block_item_state.rs`). FriendsAndFoes passes it to `Item$Properties.component` for each of its beehive items: before, both calls counted. The receiver must be `EMPTY`'s object, the property that of `BlockStateProperties.LEVEL_HONEY`, and the value a constant 0 that the mod's code boxes right before the call, with no jump, switch or return before it in that method (`decaf.rt.StateLiterals`, from the defined bytes), since nothing marks a made-up `0` a counted call answered. The pinned Fabric surface is required, and every Mixin the launch applies to `BlockItemStateProperties`, `TooltipProvider`, `Property`, `IntegerProperty` or `Util` must be one of the files listed in `hotspot_api/block_item_state.rs`. `equals` between two such objects compares what they hold. Every other member of one, and `equals` with a record the mod made, counts and refuses. The Java object is the final shim record, checked by `Carriers.isBlockItemStatePropertiesShim`. `component` accepts the value, and the item's registration still counts that the SDK does not carry it.
- **`GsonHelper` reads of a mod's own Gson tree.** Gson is the game's library on the JVM's class path, not a shim, so the host never has the tree. `decaf.rt.GsonReads` runs `getAsString`, `getAsJsonObject` and `getAsJsonArray` (each the `(JsonObject, String)` overload) and `convertToJsonObject` as 26.3's bodies do, on the pinned Fabric surface only. Cristel Lib's bootstrap callback reads a data pack condition's `type` this way inside a DFU decode, and its config step reads structure sets. The answer is the tree's own object, and a missing key or a wrong type throws the game's `JsonSyntaxException` with its text. That text needs the pinned Commons Lang `StringUtils` and `ArrayUtils`. A null receiver, a wrong type without that Commons Lang, and every other `GsonHelper` member count as before. The entry note marks the file epoch when a Mixin may hook `GsonHelper`. `bridge/gson_read_tests.rs` and `gson_helper_reads_the_mods_own_tree` check it.

The bridge keeps two doors of its own in front of the session. A few exact operand shapes are answered by `StdHost` directly, and a receiver that is a mod object goes to the host as well, since the model would look for its class. H4's `HostSession` gained `host_mut`, which lends the host for as long as the session is borrowed. The bridge's direct paths and counting checks and H6's console hooks use the host between model calls, as `s.host()`.

One path still builds a runtime per call. To classify a jar's `@EventBusSubscriber` classes, the bridge runs the jar's own classes against the host. That runtime loads the host's stored state, so the session stores first.

What this does not yet fix: field writes have no model route, since the route table does not say which direction a field access takes. `putstatic` and `putfield` on a shim still refuse, counted, in Java. One field is the exception:

- **`SharedConstants.CHECK_DATA_FIXER_SCHEMA`.** In 26.3 it starts `true`, only `SharedConstants.<clinit>` stores it, and only `Util.fetchChoiceType` reads it, so a store does nothing until the next entity type is built. Friends & Foes 5.0.6 saves it, clears it, registers its entity types and puts it back, all in one static initializer. `bridge/schema_flag.rs` keeps the value for the session: `true`, cleared by one named initializer, or unknown. A read is answered only while it is `true`. A store is taken only from the `<clinit>` of a class that the whole-pack scan (`horizon_native_java::SchemaScan`) recognised by its bytecode, right after that class's own exact read, or as its restore. The scan reads every class on the mod class path, on the first use of the field. It fails the pack when any other class names the field or the saved value, when a Mixin targets the initializer's class, and when a class cannot be read. A pack that fails, a surface that is not the pinned one, and a selected Mixin that may change the field all keep the counted read and the refused store. A Mixin that changes another static of the class counts as one that may, except Distant Horizons 3.4.0's, whose files are pinned (`StdHost::schema_flag_kept`; mixin.md, "The version Mixin that changes no answer"). So do a second initializer that runs inside the first one's window and any later use after an initializer that threw before its restore. A refused store leaves the value unknown until the session ends.

  The model of `EntityType$Builder#build` does not read the value. The game's `build` logs `No data fixer registered for <id>` for a mod's type while the field is `true`, and Decaf does not reproduce that line. While the field is cleared the game logs nothing either.

## H5b: the NeoForge loader

`loader::neoforge::run` is the whole of `decaf-hotspot run --kind neoforge[-client]`. It opens one bridge session for the load (`bridge::scope`, then `bridge::install`) and hands the bridge the jar with `State::set_neoforge_jar`. From then on the bridge does four things for that run that it does not do for a Fabric run.

- **Listeners.** A call to `IEventBus#register`, `addListener` or `unregister` goes through the jar's own listener validator, which reads the jar's `@SubscribeEvent` annotations and callback signatures. The validator runs against the host's stored state, so the session stores first.
- **Objects allocated from a shim class.** `new ModConfigSpec$Builder()` makes a real JVM object. It has no interpreter body, but its state lives in the model session, which answers for it. In a NeoForge run a call on any such object goes to the session when the session has a route for the member; otherwise it goes to the host as before, and is counted there if the host has no model. In any run the config builders (`ModConfigSpec` and its inner classes, `ModContainer#registerConfig`) go to the session: the interpreter's own Fabric census answers a builder's calls through its model without counting one.
- **IMC reads.** `InterModComms#getMessages(key, predicate)` answers a stream of the host's queue, filtered by a predicate that is the mod's own Java code. The native counts the call, takes a snapshot of the queue and hands the rest back unfinished. The predicate then runs with the state released, since it may call into the bridge, and the messages it accepts are encoded and streamed. `getMessages(key)` reads the whole queue the same way. With a null predicate Decaf counts the call and leaves the queue in place; the mod receives an empty stream rather than the counted `null`.
- **Callbacks that outlive their call.** The loader runs a supplier when the attachment stage binds a holder (`Lifecycle.attachmentType`), a deferred task when its stage comes (`Lifecycle.runWork`), and a registered listener when its event is posted. Each is found through `pinned_object_for`, so every one of those callbacks must have been pinned when it was registered, which is what the retention rule above is for. The value a supplier answers is adopted back with `Bridge.adopt` and `adopted_value`.

Nothing in the loader holds the state while mod code runs. `bridge::with` is used only between calls.

With `--facts-json` the loader prints the census that H8's parity harness compares, in the schema the Fabric driver already prints. It records each phase as that phase ends: what failed in it, and the host's registrations and listeners at that moment. The phases are named as the interpreter's NeoForge census names them, `entrypoints`, `inject_event_subscribers` and `lifecycle.<stage>` for each lifecycle stage. The two phases this loader does not run, the mixin bootstrap and the content defaults, are listed as missing. The verdict, the counted calls and the final registrations are built by the same code as the Fabric report. Before this the loader ignored `--facts-json`, and the harness stopped on the first NeoForge jar that loaded.

The harness's self-test compared the interpreter's legacy output with a line recorded before the interpreter's probe began to report `registrations` in every outcome. The recorded line now carries that field too.

H5b's fixture (`tests/neoforge.rs`) runs the same jar on both runtimes and checks that the lifecycle steps they share record the same six registrations in the same order, and that HotSpot alone takes two steps more: the constructor sees the real `Dist.DEDICATED_SERVER`, and an attachment's supplier runs. It also checks that a sandbox refusal the mod catches still fails its stage. One assertion in it was changed for this bridge. It used to require a Fabric run to count `ModConfigSpec$Builder#comment` as an unknown call, which was the old bridge's limit. The interpreter's census does not count that call, and neither does this bridge, so the test now requires both runtimes to answer it.

## Lifetime and counting

A weak identity table holds Java wrappers. A reference-queue daemon releases the Rust slab slot when HotSpot collects a wrapper. Slot reuse increments the ID's upper 32-bit generation, so an old handle cannot name the replacement. A same-thread callback into an already active bridge call raises a counted refusal.

The slab pins each live value in the resident model heap until its Java wrapper is collected. The reverse index uses the model's canonical key for singletons and allocation origins for identifiers, paths and present optionals. Two factory calls that create equal `Identifier`s have separate wrappers. Passing either wrapper back gives Decaf the original allocation. Other handles with uncertain identity still refuse when a live wrapper could alias the new result. A reassigned or collected slot drops its old pin. Java-origin objects that were collected refuse on return. Each Java thread remembers its last few weak entries, which avoids the identity-table lock when a shim repeatedly crosses with the same live receiver.

A lambda crosses as its callback key. `Lambdas` keeps the key it gave each capturing lambda in a table with weak keys, and the bridge keeps the key of each live lambda handle. When the JVM collects a lambda and the reaper releases its handle, both drop its key. Before, both tables grew by one entry for every capturing lambda that crossed, for the life of the process. A report's `lambdas_crossed` is how many lambdas have crossed and `lambdas_live` how many of them still have a live handle.

**The reaper can fall behind.** Every reference answer that is a new object, such as a `Component.literal` or `fromNamespaceAndPath` result, gets an identity entry, and the entry leaves only when the JVM has collected the object and the reaper has released its handle. Each release takes the session lock, which the owner thread holds for most of every call. While the owner thread keeps calling, the reaper released at most about 400,000 entries a second. That figure is from the spin-then-yield lock; the parking lock's waiter spins first, and the reference-answer session bench above did not change, but the rate itself was not measured again. A loop that makes three million such answers under a 640 MB heap runs out of Java heap before the reaper catches up: the fixture probe did so with both calls. The rates a mod reaches while playing are far below that. A tight loop that allocates millions of reference answers is an open problem.

Fabric Loader's directory getters keep their `Path` values for the loader's lifetime. The bridge uses the same lexical JDK `Path` carrier as H6 and decodes a Java path back to its path text. An unpaired UTF-16 surrogate refuses because the host stores strings as Rust UTF-8.

Host-model errors and values with no exact Java representation refuse.

## Measurements

Agentbox standard-4, release, Temurin 25. The crossing benchmark is pinned to one CPU. Each process warms every crossing with two million calls before timing two million more.

### What the numbers cover

There are two stub ABIs, and they cost differently.

- **Lane stubs** (`Bridge.invokeN` and `objectN`) carry each reference as a handle in a `long`. H3's artifact `decaf-hotspot-shims/977250daa-h2` and the bridge's own fixture use them.
- **Boxed stubs** (`Bridge.call` with an `Object[]`) box every argument, and the native decodes each with one upcall. `scripts/build.sh` generates them.

The figures near 200 ns below hold for five operand shapes that `StdHost` answers directly (`routes.rs`, `Direct`): a block position's coordinates, `Registry.containsKey(Identifier)` on a receiver typed `Registry`, Forge `IEventBus.post`, `List.size` on a host singleton list and a level's clock. They were measured on lane stubs, before `main`'s #705/#717/#718/#719 merge. They do not describe any other call, and they do not describe these calls on boxed stubs, which add two upcalls. On the current base the session bench repeats two of them, `getX` on `BlockPos.ZERO` and `containsKey`: about 220 ns and 250–265 ns on lane stubs (next section), both slower than before the merge.

Every other call goes through the interpreter's model session, where the invoke instruction tries its earlier arms before it reaches the host. On that path the first measurements of generated shims were far above 200 ns, as the next section shows.

### Generated shims through the model session

`tools/session_bench` is a Fabric probe mod that times one call in a loop: one million calls, or 200,000 where each answer is a new Java object, after a warm-up of the same length. `scripts/session_bench.sh` runs each case in its own process, pinned to one CPU, on both stub ABIs, and with a second checkout it times both trees in the same rounds, interleaved. Each figure is the median of three processes, in ns per call, with the range.

Before is `1171795c5`, the commit the review measured. After is this branch on `hotspot` `1db9beee6`, which includes `main`'s merge. Load average 1.0–1.4.

| Call | Boxed, before | Boxed, after | Lane, before | Lane, after |
|---|---:|---:|---:|---:|
| `ITEM.containsKey(id)`, typed `DefaultedRegistry` | 7,398 (7,216–7,449) | 1,728 (1,682–1,744) | 125 (124–127) | 266 (260–267) |
| `ITEM.containsKey(id)`, typed `Registry` | 7,330 (7,210–7,458) | 1,786 (1,664–1,843) | 129 (122–133) | 249 (246–250) |
| `Identifier.getPath` | 7,147 (6,777–7,326) | 1,314 (1,293–1,328) | 6,180 (5,946–6,308) | 977 (932–984) |
| `Identifier.fromNamespaceAndPath` | 11,848 (11,689–11,950) | 5,945 (5,846–6,593) | 9,656 (9,652–9,886) | 4,710 (4,313–4,741) |
| `Component.literal` | 7,153 (7,090–7,538) | 6,890 (6,626–7,088) | 5,763 (5,478–5,947) | 6,016 (5,373–6,305) |
| `Component#getString` on a literal | 5,222 (5,217–5,313) | 5,163 (4,830–5,232) | 4,731 (4,641–4,745) | 4,892 (4,427–5,060) |
| FabricLoader `getGameDir` | 7,993 (7,703–8,052) | 2,080 (2,075–2,155) | 7,641 (7,470–7,732) | 1,768 (1,718–1,863) |
| `getX` on a position the mod allocated, counted | 1,239 (1,224–1,450) | 1,486 (1,295–1,490) | 1,493 (1,448–1,536) | 1,503 (1,502–1,594) |
| `getX` on the host's `BlockPos.ZERO` (a fast-path shape) | 161 (151–167) | 217 (210–219) | 170 (161–183) | 219 (211–234) |

This worker ran 1.15–1.35 times the review's figures for the same commit (the review measured boxed `containsKey` at 5.8 µs, `Component.literal` at 5.3 µs, `getPath` at 5.6 µs, `fromNamespaceAndPath` at 9.7 µs and the counted `getX` at 1.08 µs). An earlier round of this table, on a worker 2.4 times slower, is in `git log` of this file; its ratios agree with these.

Boxed `containsKey`, `getPath` and `getGameDir` are four to five times faster, and `fromNamespaceAndPath` twice as fast, on both ABIs. `Component.literal`, `getString` and the counted `getX` did not change. **The two fast-path shapes on lane stubs are slower than at `1171795c5`**: `containsKey` about 2 times, `getX` by about 50 ns. That is `main`'s merge, not this branch, as the next table shows.

#### This round alone, and what `main`'s merge cost

Before is `2723064ea`: this bridge's previous head rebased onto the same `main` merge (`3abc65f73`), without this round's changes. After is this round on `69178d610`. Load average 1.3–1.6.

| Call | Boxed, before | Boxed, after | Lane, before | Lane, after |
|---|---:|---:|---:|---:|
| `containsKey`, typed `DefaultedRegistry` | 7,983 (7,839–8,835) | 1,683 (1,645–1,730) | 412 (394–424) | 275 (258–284) |
| `containsKey`, typed `Registry` | 8,352 (8,324–8,372) | 1,680 (1,648–1,710) | 403 (364–404) | 258 (243–268) |
| `Identifier.getPath` | 7,080 (6,697–7,262) | 1,269 (1,240–1,284) | 6,357 (6,323–6,387) | 956 (943–973) |
| `Identifier.fromNamespaceAndPath` | 12,405 (12,047–14,458) | 5,939 (5,797–6,294) | 10,441 (10,157–10,790) | 4,021 (4,012–4,530) |
| `Component.literal` | 7,359 (7,314–7,454) | 6,588 (6,557–6,810) | 6,414 (6,360–6,937) | 5,849 (5,487–5,931) |
| `Component#getString` on a literal | 5,382 (5,231–5,546) | 5,270 (4,879–5,395) | 4,672 (4,505–4,837) | 4,777 (4,701–4,915) |
| FabricLoader `getGameDir` | 8,359 (8,176–8,527) | 2,043 (1,950–2,125) | 7,923 (7,797–8,046) | 1,724 (1,720–1,773) |
| `getX`, counted | 1,498 (1,429–1,583) | 1,436 (1,398–1,489) | 1,662 (1,648–1,793) | 1,574 (1,573–1,617) |
| `getX` on `BlockPos.ZERO` | 210 (183–218) | 199 (195–207) | 229 (229–234) | 224 (218–238) |

The before columns of the two tables are the same bridge on two bases, so together they show what the merge cost it: the fast-path `getX` went from about 165 to about 220 ns, lane `containsKey` from about 125 to about 405 ns, and the other calls by up to a tenth. A profile of boxed `containsKey` on the merged base, before this round's registry fix, had `host_registry_holder::instance_call` at 13.4% of samples, `vanilla_value` at 10.9%, `unknown_observation::check_host` (#705's check on each host call) at 4.3% and `vanilla_items::is_vanilla_item_id` at 2.9%. `containsKey` was building the vanilla entry's server value, a handle, only to test that it exists. It now asks the vanilla ID tables (`vanilla_block_or_item`), which took lane `containsKey` from about 405 to about 265 ns. The remaining 130 ns over `1171795c5`, and the 50 ns on `getX`, are per-call work `main` added on every direct host call (#705's unknown-value markers among it). They were not profiled further and are left to the interpreter's side.

What changed:

- **A leaf in the model session** (`hotspot_api.rs`, `HostContext::direct`). The session answers `Identifier`'s `getPath`, `getNamespace`, `toString` and `fromNamespaceAndPath`, a `Registry` or `DefaultedRegistry`'s `containsKey(Identifier)`, and Fabric Loader's `getInstance`, `getGameDir`, `getConfigDir` and `getModsDir` from the host, without the invoke instruction's earlier arms. That happens only when the session holds no jar class, no mixin and no uncertain collection (`plain_host_site`). A test there checks every leaf against the full instruction: the same answer or error, and the same counted calls, with and without a game event firing. Most of the gain is this leaf.
- **A vanilla registry's `containsKey` builds no entry** (`host_registry_holder.rs`), as above.
- **The `Identifier` key is read without allocating** (`java_identifier.rs`). Each getter used to copy the identifier's text three times and format its language key before it answered. It now borrows the key from the handle and allocates only the string it returns.
- **The bridge's reverse index clones nothing to look up a value** (`handles.rs`). A lookup cloned the `HostRef` into an owned key and hashed it with SipHash. It now hashes a borrowed view with FxHash.
- **A boxed call looks up its operands' handles only when it needs them**: for a constructor, or a route whose model keeps an argument. Every call used to look up the receiver and each argument after it answered. A model call no longer copies its operands unless it imports an array, and the route's declared result type is shared instead of copied into every reference answer.
- **Each Java thread keeps its last four linked identity entries** (`Bridge.java`), not one. A call that crosses a receiver and an argument every time used to take the identity table's lock on every second crossing.
- **A carrier's JVM class is found once per class** instead of on every reference answer.

Measured and left alone:

- **The registry's own lookup.** `StdHost::observed_registry_entry` scans every registration in reverse, so on a modpack with many registrations `containsKey` on a modded ID grows with the pack. That is an interpreter-side index and belongs in the interpreter, not this bridge. (On `1171795c5` the registry model was about 1% of a boxed `containsKey`; on the merged base it is the 13.4% above, most of it the vanilla entry the fix no longer builds.)
- **The host's call log.** `StdHost::record` and `MethodContext::note` took about 1% of samples each. A change that hashed the log only for a call that is not a repeat saved nothing measurable and was dropped; `call_log.rs` is `main`'s.

Where the rest of the time goes, from a profile of boxed `getPath` with frame pointers on `1171795c5`. `StdHost::invoke_instance` is about a third of the call, and the identifier arm inside it is under a tenth: most of the rest is the arms the host tries before it, such as brigadier, menus, random sources and the NeoForge loader. The two upcalls of the boxed ABI, decoding the receiver and encoding the `String` answer, are another fifth. Lane stubs make neither upcall, which is why they are cheaper.

Still open on this path:

- **Reference answers.** `Component.literal` and `fromNamespaceAndPath` make a new Java object per call. The time is in allocating it, its identity entry, the reaper's release of it and the GC, not in the model. `Component#getString` on a literal is not covered by any leaf.
- **The counted `getX`** on a position the mod allocated did not change. It is a counted call, with the counting bookkeeping that implies.
- **`main`'s per-call cost on direct host calls**, above.
- **Reading a static field whose host value is not canonical, twice.** The second read refuses as an unresolved identity. `BlockPos.ZERO` is one: `BlockPos.ZERO.getX()` written inline refuses on its second call with `encoding an answer: unresolved host identity for HostRef { kind: GameValue, key: "block-pos/0,0,0" }`, counted, where the real game answers. The probe's `getXHostInline` case shows it. A mod that reads the field once and keeps the object is not affected.

### Answered host calls, lane stubs

Measured on the bridge's own fixture before `main`'s merge; the section above has the current base.

| Warm operation | JNI, ns | FFM downcall, ns |
|---|---:|---:|
| Empty native | 8.1 | 10.8 |
| `BlockPos.getX` | 194.3 | 190.0 |
| `Registry.containsKey` | 214.4 | 205.8 |
| Forge `IEventBus.post` | 188.4 | 178.0 |
| `List.size` on a host singleton list | 199.6 | 193.1 |

Each figure is the median of three processes. The target is under 200 ns. `BlockPos.getX` and Forge `IEventBus.post` meet it in all three processes, with medians of 191–200 ns and 183–190 ns. `List.size` meets it in two (198–210 ns). `Registry.containsKey` does not (202–223 ns). Run to run the four move by about ±15 ns on this worker, even pinned to one CPU, and the worker is shared: its load average was between 1.3 and 3.5 during these runs.

The crossing itself is 8.1 ns. The rest splits in two. The bridge's own share is about 55 ns: the session lock (about 5 ns), the thread's admission, the route lookup and the answer's conversion. The other part is the host model: measured alone in Rust, without JNI or the bridge, the four calls take 118, 157, 147 and 118 ns. Skipping the host's recording of each call changed those by less than 5 ns, so the cost is the model's own string-keyed dispatch. `Registry.containsKey` misses the target for that reason.

FFM was measured as an alternative transport and is not faster here. JNI remains the transport. A critical FFM downcall cannot be used for a call that takes the session lock, since HotSpot requires a critical function to return almost immediately.

### Inherited calls

One answered route three ways: a call with a cached handle, a lane stub called directly (it links its receiver and asks for its route), and that stub through the inherited-call adapter. The legacy adapter is the comparison.

| Warm operation | ns |
|---|---:|
| Direct call with a cached handle | 185.7 |
| Lane stub called directly | 193.7 |
| Same stub through the linked adapter | 211.0 |
| Same stub through the legacy adapter | 3,501.1 |

### Upcalls

| One native-to-Java upcall | ns |
|---|---:|
| `Bridge.describe`, class and method looked up by name | 1,288.3 |
| `Bridge.describe`, class and method ID found once | 109.3 |

### Collective's `onWorldTick`

H3's pinned shims (`70d9b323f`), which are the boxed stub ABI. One answered `ServerLevel.getGameTime` per firing.

| Fired from | ns per firing, six processes |
|---|---:|
| Java | 784–954, median 885 |
| Rust | 963–1,023, median 986 |

The target is under 1 µs, and the tick meets it. It was 10.4–11.7 µs on these shims before the three fixes below, and 1.53 µs on the lane-stub artifacts before this branch's work.

- H3's pinned shims are the boxed stub ABI, so the one host call in the listener costs two upcalls where the lane ABI costs none. Caching the upcalls' method IDs and decoding with one upcall removed about 7 µs.
- The listener's call is an inherited call. Its site now links to the adapter that resolves the alias once; the legacy adapter cost about 3.5 µs per call.
- The host answered the level's clock in about 850 ns through its general dispatch. It now answers from the event facade in about 233 ns.

Each process made exactly one answered host call per firing, and no unknown call. The fastest round of each process took 780–843 ns. The slowest took 3.3–3.7 µs in four of the six processes.

A tick boundary after every firing, `bridge::collection_point()`, brought the Rust-fired figure to 1,875–2,532 ns, with a median of 1,966 ns. The boundary itself costs about 0.9 µs. It publishes the model session's state and lets the interpreter collect, and it is where uncertainty inherited from the identity epoch drops.

### Where the time goes

| What | ns |
|---|---:|
| The JNI crossing alone (`Bridge.nop`) | 8.1 |
| The host model, `BlockPos.getX`, measured alone in Rust | 118 |
| The host model, `Registry.containsKey`, measured alone in Rust | 157 |
| A native-to-Java upcall, class and method looked up by name | 1,288.3 |
| A native-to-Java upcall through a cached method ID | 109.3 |

Two cuts were tried on the bridge's own share and measured against the previous binary, interleaved on one pinned CPU: reading the route by borrow instead of an `Arc` clone, and a spin-then-yield session lock (since replaced by the parking lock, "Session"). Together they moved the four calls by at most 10 ns, inside run-to-run noise. They are kept because each is correct and neither is slower.

A third was tried and dropped: hashing the host's call log only when a call is not a repeat of the previous one. It saved nothing measurable.

The upcall cache and the one-upcall decode were worth far more, because the boxed stub ABI makes upcalls on every call.

## Reproduce the timings

Run the payload below in one `agentbox run --id decaf-hs-bridge --instance standard-4 --snapshot decaf-dev --timeout 90m`.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
export JAVA_HOME=/opt/jdk25 LD_LIBRARY_PATH=/opt/jdk25/lib/server
set -euo pipefail
mkdir -p scratch
export TMPDIR="$PWD/scratch"
spi=crates/decaf-hotspot
bin=$spi/target/release/decaf-hotspot
opts="-Xss8m -XX:+UseSerialGC -Xmx640m --enable-native-access=ALL-UNNAMED"
env -u RUST_MIN_STACK cargo build --locked --release --manifest-path "$spi/Cargo.toml"
mkdir -p scratch/runtime-classes scratch/bench-classes
find "$spi/java" -name '*.java' -not -path '*/fixtures/*' -print0 |
  xargs -0 javac --release 25 -d scratch/runtime-classes
find "$spi/src/bridge/fixtures" -name '*.java' -print0 |
  xargs -0 javac --release 25 -cp scratch/runtime-classes -d scratch/bench-classes
for run in 1 2 3; do
  DECAF_JVM_OPTS="$opts" taskset -c 3 unshare -rn \
    "$bin" bridge-bench --cp scratch/bench-classes:scratch/runtime-classes --n 2000000
done
```

The tick uses the corpus jar and H3's pinned shims, as `python3 tools/hotspot_parity.py --agentbox` fetches them:

```sh
libs=$(ls scratch/libs/*.jar | tr '\n' ':')
for run in 1 2 3; do
  DECAF_JVM_OPTS="$opts" taskset -c 3 unshare -rn "$bin" run \
    --facts scratch/parity-shims/fabric/facts.txt \
    --cp "scratch/runtime-classes:scratch/parity-shims/fabric/shims.jar:$libs" --kind fabric \
    scratch/parity/corpus/fabric/collective-26.3.0-8.88.jar \
    --bench-listener 'lambda$onInitialize$4'
done
```

The report's `tick_bench` also times the clock call on its own, through the adapter, through the stub and through the native with a cached handle, and says which adapter the listener's site linked to.

The model-session path is timed on both stub ABIs by `scripts/session_bench.sh`. To compare with another commit, build that commit's own tree with its `scripts/build.sh` too, and pass its directory:

```sh
. crates/decaf-hotspot/scripts/build.sh
mkdir -p /root/before
git archive 1171795c5 | tar x -C /root/before   # or any checkout of the commit to compare with
(cd /root/before && . crates/decaf-hotspot/scripts/build.sh)
bash crates/decaf-hotspot/scripts/session_bench.sh /root/before
```

It fetches H3's lane-stub artifact into `scratch/session-bench-shims/` and prints the median of `ROUNDS` processes (three by default) for each tree, ABI and call. `CASES` picks the calls.

## Corpus checks

`tests/bridge_corpus.rs` runs three real jars on HotSpot and through the interpreter and compares them. It needs `DECAF_BRIDGE_CORPUS`: H3's lane-stub artifacts `decaf-hotspot-shims/977250daa-h2/fabric.tgz` and `neoforge.tgz` extracted into `scratch/h3/fabric` and `scratch/h3/neoforge`, the three named mod jars in `scratch/jars`, and the spike's libraries with Minecraft 26.3's `com.mojang:logging:1.7.12` in `scratch/libs`. Without the variable the tests skip.

| Jar | Compared with the interpreter |
|---|---|
| Runes 1.3.2 | All 17 registrations, in order, registry, ID and typed status |
| Collective 8.88 | The Fabric entrypoint stops on both at the same counted call, `URL#openConnection` (its update check, #705). The verdict, the listeners it registered before that, and the counted calls. HotSpot also counts the three classes its Fabric loader refused to load (`<load>`), which the interpreter has no loader to count |
| Nature's Compass 3.3.1 | Verdict, listeners and counted calls after subscriber injection and the loading stages |

The shared interpreter changes this bridge relies on are in `host_ref.rs`, `host_optional.rs`, `host_registry_holder.rs`, `bootstrap_constants.rs`, `dfu_codec.rs`, `host_call_site.rs`, `hotspot_api.rs`, `java_identifier.rs` and `lib.rs` under `crates/horizon-native-java/src`, with the same changes vendored under `mod/src/runtime`. H8's harness, `tools/hotspot_parity.py`, also matches a #705 stop on a counted static field. `host_call_site.rs`'s `linked_common_rows_are_the_general_paths_answer` checks that `StdHost::invoke_linked_instance` answers a registry's `containsKey`, the Forge bus's `post` and a plain list's `size` as `invoke_instance` does, with the same recorded and counted calls. H7's Mixin code reads the host through the session (`src/mixin/mod.rs`'s `record_loads`: `state.backend.host()`). H7's `plugin_decision_from_a_counted_call_counts_the_targets` (`tests/mixin.rs`) had its config plugin compare `Integer.getInteger`'s counted `null`. Since #705 that answer is a placeholder the sandbox refuses at return, so the plugin's selection fails and the launch is refused (the interpreter stops at the same call, at the `!= null`). The test now decides from a counted primitive (`new Date().getTime()`, counted, answering 0), which still exercises a counted selection, and `plugin_decision_from_a_placeholder_refuses_the_selection` pins the reference case: the launch is refused at the Mixin config selection, naming `Integer#getInteger`, and nothing is woven. H3's `tools/shimgen/build.py` and `test.py`, and this bridge's own fixture compile, leave H7's `decaf.rt.mixin.impl` out of their runtime compile: it builds only against the Mixin jars, and none of them runs Mixin. `host_registry_holder.rs`'s vanilla `containsKey` carries a note for #723 (registry entries, on `main`): the no-handle check must stay inside its `Entry::PresentVanilla` case. H10's `src/embed.rs` is ported to the session API (`bridge::scope`, `bridge::close_with_host`, in its `in_session` and `take_host`), and its Runes engine harness (`mod/src/engine_hotspot.rs`, ignored by default) now expects `ran-partial` instead of `ran-hollow`. The HotSpot start also runs the nested bundle-api jar's entrypoint, which the interpreter's root-only start never reaches; that entrypoint reads the counted `ContainerComponentManipulators#ALL_MANIPULATORS` placeholder, and the bridge refuses it (#705). The two verdicts differ because the two starts select different entrypoints.

H2's placeholders (above) touch other workstreams' files through these hooks, each marked `H2` in the code:

- H4: `hotspot_api.rs` gains `HostContext::call_keeping_placeholder`, the old `call` without its final refusal, which `call` now wraps; `keeping_a_placeholder_answers_it_and_counts_the_same` checks the kept value is the interpreter's and counts the same. Vendored under `mod/src/runtime`.
- H6: `Boundary.counted` returns `Placeholders.forCall` for a `PLACEHOLDER` shape; `Rewrite` guards `instanceof`, `checkcast`, `monitorenter`, the null checks and reference `==` (a section of its own plus two lines in `needs` and `rewrite`); `RewriteCache` keys the guard's switch; `Refused` gains `alreadyCounted`. `sandbox.rs`'s probe table now records where HotSpot refuses each probe's placeholder (`REFUSED_AT_USE`): `http` now refuses at `HttpClient#send`, the interpreter's own call, and `reflectiveExec` and `reflectThread` run on, as on the interpreter. `parkedScheduler` refuses its `== null` on the `ScheduledFuture` placeholder. No probe's interpreter expectation changed.

`crates/horizon-native-java/tests/fixture_bootstrap_constants.rs` checks the constants this branch adds to the interpreter against a Java 25 oracle over the real jars: `MapColor.ICE` and `WATER` with their `id` and `col`, the four NeoForge `PermissionTypes` with their `typeName` and `typeToken`, `BlockPos.CODEC` being present, and Fabric Loader answering `getInstance`, `getGameDir` and `getConfigDir` with the same object on every call. The oracle file says what it does not cover.

## Parity with the interpreter

### With H2's placeholders (2026-12-04)

H8's harness payload (`tools/hotspot_parity.py --agentbox`'s, run under this branch's own sandbox ids) ran the 70 corpus jars three times per runtime on agentbox standard-4, with its defaults (90 s timeout, H3's shims `70d9b323f`). It ran once on `hotspot` `d575d19aa` as the baseline and once with this branch, on the same day and the same sandbox type.

| Grade | `d575d19aa` | With placeholders |
|---|---:|---:|
| MATCH | 24 | 27 |
| HOTSPOT_BETTER | 0 | 0 |
| HOTSPOT_UNVERIFIED | 8 | 9 |
| HOTSPOT_WORSE | 11 | 11 |
| NOT_REACHED | 3 | 3 |
| DIVERGENT | 23 | 19 |
| INTERPRETER_CENSUS_BUG | 1 | 1 |
| PROCESS_FAILURE, UNSTABLE | 0 | 0 |

Five jars changed grade, none for the worse:

| Jar | Before | Now | Why |
|---|---|---|---|
| `fabric/Jade` | DIVERGENT | MATCH | `ByteBufCodecs#idMapper`'s placeholder is stored, and both stop at the use of `ByteBufCodecs#registry`'s |
| `oracle/BiomesOPlenty` | DIVERGENT | MATCH | The `NeoForgeRegistries$Keys` field's placeholder is stored; both stop at `DeferredRegister#create`'s |
| `oracle/curios` | DIVERGENT | MATCH | The same |
| `fabric/BedrockSkins` | NOT_REACHED | UNVERIFIED | Both run hollow with the same Minecraft counted calls. The interpreter also counts `HexFormat#of`, which HotSpot's JDK answers |
| `neoforge/Bookshelf` | DIVERGENT | NOT_REACHED | HotSpot stores its codec placeholders and never uses one during startup, so it runs hollow with them counted. The interpreter stops at a use of `Codec#xmap`'s placeholder: its DFU model counts `xmap`, which on HotSpot is the real library's answer |

Of the jars this round was asked about:

- **Runes** stays WORSE. HotSpot also runs the nested bundle-api jar's entrypoint, which the interpreter's root-only start never reaches. That entrypoint now refuses at a `synchronized` on `ContainerComponentManipulators#ALL_MANIPULATORS`'s placeholder (the guard's `monitorenter`), where it used to refuse at the read; the interpreter refuses `monitorenter` on an unknown value too. Even without it, HotSpot counts five calls in Runes' own entrypoints that the interpreter answers (`ItemLore#CODEC` three times, `RecipeSerializer#streamCodec`, `RecipeSynchronization#synchronizeRecipeSerializer`), so it would read hollow, not `ran-clean`. Those are routes, not placeholders. H10's harness (`mod/src/engine_hotspot.rs`) passes 3/3 with its `ran-partial` expectation and the same 17 registrations.
- **armor-stand-poses**, **shogi** (both loaders) and **Collective** stay MATCH. Each now refuses at the first use (`Codec#optionalFieldOf`, `StreamCodec#cast`) instead of at the return, naming the same call. Collective's `URLConnection` has fields, so it still refuses at return.
- **CrashAssistant** stays WORSE. Its Mixin plugin drops `System.setProperty`'s `String`, which has no placeholder ("Known gaps").

Of the 19 still DIVERGENT, a placeholder's use is the interpreter's first stop in 18 (GlitchCore is the other). HotSpot stops first on something else in 12 of them: H5a's "no entrypoint" (bannerpoint, entity_model_features, fancymenu, lithium, sodium-extra), H6's file refusals (PatPat, sodium, both Xaero's mods), H5b's class loading (visualworkbench, TerraBlender's initializer) and GlitchCore's own exception. It stops first at an earlier placeholder use in five: lithostitched and Balm, where a codec or registry the interpreter models is counted on HotSpot; PuzzlesLib, where the guard refuses a `checkcast` of a supplier's placeholder; and e4mc on both loaders, which writes to H6's counted `Files#newOutputStream`. Jade on NeoForge stops at a `CompletableFuture` that has no shim class. jei refuses at the same `Charset#newEncoder` and differs in one subscription, as before.

#### After the H2 review (2026-12-04)

The same payload, rebased onto `hotspot` `3ba8bcdbd` (H7-2), with the review's fixes. MATCH 26, HOTSPOT_UNVERIFIED 10, HOTSPOT_WORSE 11, NOT_REACHED 3, DIVERGENT 19, INTERPRETER_CENSUS_BUG 1. One jar changed grade from the table above: `fabric/architectury` went from MATCH to UNVERIFIED. Its only difference is a HotSpot count of `dev/architectury/plugin/fabric/ArchitecturyMixinPlugin#<load>()V`. That is H7-2's rule that a config plugin's interpreted state stays counted while any of its mixins is left to H5a (`d97292a08`; mixin.md, "Plugin state"; Architectury targets a Fabric API class), not a placeholder change. Runes is unchanged: WORSE, the same `monitorenter` refusal and the same five route gaps, and the mod's Runes harness passes 3 of 3.

### Earlier boards

H8's harness, `tools/hotspot_parity.py --agentbox`'s payload, ran the 70 corpus jars three times per runtime on agentbox standard-4, with its defaults (90 s timeout, H3's shims `70d9b323f`), on this branch at `hotspot` `c34ac1dd7`, and again after the rebase onto `940334306` (H7's Mixin, H10's follow-ups) with the re-check's fixes. H8's published board ([parity.md](parity.md), base `3abc65f73`) is the comparison point.

| Grade | H8's board | This branch on `c34ac1dd7` | On `940334306` |
|---|---:|---:|---:|
| MATCH | 23 | 25 | 24 |
| HOTSPOT_BETTER | 0 | 0 | 0 |
| HOTSPOT_UNVERIFIED | 9 | 8 | 8 |
| HOTSPOT_WORSE | 9 | 10 | 11 |
| NOT_REACHED | 4 | 3 | 3 |
| DIVERGENT | 24 | 23 | 23 |
| INTERPRETER_CENSUS_BUG | 1 | 1 | 1 |
| PROCESS_FAILURE | 0 | 0 | 0 |
| UNSTABLE | 0 | 0 | 0 |

On `940334306` one jar changed grade: `fabric/CrashAssistant` went from MATCH to WORSE. H7's Mixin now runs its config plugin, which calls `System.setProperty` and drops the answer. That counted reference answer is a placeholder, H6's `Boundary.counted` refuses it at return (#705), and the Mixin config selection fails, so the launch is refused; the interpreter discards the value unused and runs hollow. It is the same cost of refusing at return as the three below. Every other jar kept its grade. The rest of this section describes the `c34ac1dd7` board.

By group: Fabric 18 MATCH, 3 UNVERIFIED, 7 WORSE, 2 NOT_REACHED, 10 DIVERGENT; NeoForge 6, 4, 2, 1, 6 and the census bug; the NeoForge libraries ("oracle") 1, 1, 1, 0, 7.

Eight jars changed grade:

| Jar | H8's board | Now | Why |
|---|---|---|---|
| `fabric/collective` 8.88 | NOT_REACHED | MATCH | Both stop at `URL#openConnection`'s placeholder: H6's `Boundary.counted` refuses it (`PLACEHOLDER`) instead of answering `null` |
| `fabric/swinginglanterns` | DIVERGENT | MATCH | Both stop at `Blocks#COPPER_LANTERN`'s placeholder. The bridge refuses it as a placeholder, not as `counted opaque result`, and the harness now matches a #705 stop on a field |
| `fabric/armor-stand-poses` | UNVERIFIED | MATCH | Both stop at `ComponentSerialization#CODEC`: a modelled codec whose read counted an inner reference call, now that call's placeholder, as in the interpreter's `finish_host_call` |
| `fabric/CustomPlayerModels` | DIVERGENT | UNVERIFIED | HotSpot now runs clean (H8's board stopped it at `Attributes#SCALE`, a registry holder with no shim class); the interpreter refuses at `Map#keySet`'s placeholder, a call the real JDK answers |
| `oracle/NaturesCompass` | NOT_REACHED | UNVERIFIED | Both run hollow through the loading stages with the same three "no game event fires" diagnostics, which the harness leaves unpaired |
| `fabric/runes` | UNVERIFIED | WORSE | HotSpot refuses `ContainerComponentManipulators#ALL_MANIPULATORS`'s placeholder at its read. The interpreter stores it, never uses it and runs clean |
| `fabric/BedrockSkins` | UNVERIFIED | NOT_REACHED | HotSpot refuses `ByteBufCodecs#byteArray`'s placeholder at its return; the interpreter stores it and runs hollow |
| `fabric/Jade` | MATCH | DIVERGENT | HotSpot refuses `ByteBufCodecs#idMapper`'s placeholder at its return; the interpreter refuses later, at the use of `ByteBufCodecs#registry`'s |

The last three are the cost of refusing a placeholder when it crosses to Java (#705, "Refusals" above), as asked until the placeholder redesign: the interpreter refuses a placeholder where it is used, the bridge where it is returned, and a mod that stores one without using it goes further on the interpreter. The base bridge handed such a value to the mod as an object of its shim class and refused only when a host call received it, which matched these three better but let Java answer null checks, identity and `instanceof` for a value the host never made.

#705 is still the largest family: in 22 of the 23 divergences the interpreter's first stop is a placeholder's use (GlitchCore, which throws the same `UnsupportedOperationException` with and without the interpreter's frame, is the other). HotSpot instead:

- refuses an earlier placeholder, at the read or return of a value the interpreter stores without using, in seven: Jade on Fabric (`ByteBufCodecs#idMapper`), Bookshelf (`UUIDUtil#CODEC`), lithostitched (`DeferredRegister#makeRegistry`), PuzzlesLib (a `ProxyImpl` supplier's answer), BiomesOPlenty and Curios (a `NeoForgeRegistries$Keys` field) and Balm (`NeoForgeRegistries#CONDITION_SERIALIZERS`);
- refuses at the same `Charset#newEncoder` in jei, which first differs in one `player_join` subscription;
- stops first on something outside this bridge in the other thirteen: "no entrypoint" from H5a's dependency resolution (bannerpoint, entity_model_features, fancymenu, lithium, sodium-extra; sodium names an entrypoint class outside the selected mod set), H6's sandbox refusing a file write (PatPat, e4mc on both loaders, Xaero's minimap and world map), a missing library class or a failing initializer on the NeoForge loader (Visual Workbench, TerraBlender), and Jade on NeoForge, whose queued work (`DeferredWork`, declared `CompletableFuture`) has no JVM class to carry it, counted.

## Earlier measurements

These were taken before the session API, on commit `a69741930` and its predecessors. Medians of three fresh processes.

### Before VM lifecycle integration

| Call | JNI RegisterNatives | FFM downcall |
|---|---:|---:|
| Empty | 5.5 | 8.0 |
| `BlockPos.getX` | 139.9 | 149.9 |
| `Registry.containsKey` | 158.4 | 162.3 |
| Forge `IEventBus.post` | 136.8 | 147.5 |
| `List.size` on a host singleton list | 152.8 | 154.0 |

JNI was fastest on these medians and is the bridge transport. FFM critical empty took 7.5 ns, and the empty FFM downcall plus upcall round trip took 39.4 ns.

### VM lifecycle comparison

| Warm operation | Original JNI | Integrated JNI | Original FFM | Integrated FFM |
|---|---:|---:|---:|---:|
| Empty | 8.5 | 12.0 | 11.1 | 13.4 |
| `BlockPos.getX` | 234.2 | 247.4 | 230.5 | 216.4 |
| `Registry.containsKey` | 262.3 | 261.3 | 240.5 | 240.2 |
| Forge `IEventBus.post` | 212.2 | 212.4 | 187.9 | 219.2 |
| `List.size` | 253.8 | 261.2 | 210.4 | 252.3 |

Collective's answered-clock tick was 1.271 µs original and 1.244 µs integrated when fired in Java, with lane stubs.

### JNI unwind guard cost

Three interleaved pairs compared the guarded JNI boundary with a control that called the body directly. The empty crossing's paired guard cost ranged from −0.92 to +3.03 ns, with a median of +0.02 ns. The runs did not resolve a repeatable unwind penalty.

### Before the work on this branch

| Warm operation | JNI, ns | FFM, ns |
|---|---:|---:|
| Empty native | 11.9 | 14.0 |
| `BlockPos.getX` | 238.3 | 224.7 |
| `Registry.containsKey` | 326.9 | 347.1 |
| Forge `IEventBus.post` | 225.5 | 226.3 |
| `List.size` | 237.1 | 234.2 |

The registered `StartLevelTick` listener from Collective took 1.533 µs from Java and 1.901 µs when fired from Rust, with lane stubs.


### Kiwi metadata and direction streams

Kiwi 26.3.2 uses the bundled SnakeYAML reader to decode jar metadata. The bridge
constructs descriptors for the three properties of `KiwiAnnotationData` only in
that exact reader and loader, with both class digests checked. The bridge never
invokes bean discovery. It counts other requests. The local comparison in
`crates/decaf-hotspot/tests/fixtures/kiwi_metadata/check.py` uses the JDK as an
independent reference and compares all entries in the Kiwi and Snow Real Magic
metadata. It requires the pinned jars and the production driver on the test machine.

`Direction.stream()` uses a fresh JDK stream over the six live direction constants,
in declaration order. The pinned game initializes its private array from `values()`.
The four reviewed direction Mixins leave the array and stream method intact. An
unreviewed Mixin, a changed digest or incomplete selection leaves the call counted.
Neither this stream nor a successful metadata comparison shows that the mod
completed initialization.
