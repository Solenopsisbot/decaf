# Calling the interpreter's game models

Keep one `HostSession` under H2's session lock. JNI entrypoints borrow the live
runtime through `enter()`. Construction, integer route binding and heap adoption
happen outside the per-call path. The interpreter and H2 use the same model bodies.

## Bridge contract

```rust
use horizon_native_java::{MethodRef, NativeJar, StdHost};
use horizon_native_java::hotspot_api::{Access, HostSession, Routes};
use std::sync::{Arc, Mutex};

let mut routes = Routes::default();
let java_id = routes.bind(Access::Constructor, MethodRef {
    owner: "net/neoforged/neoforge/common/ModConfigSpec$Builder".into(),
    name: "<init>".into(),
    descriptor: "()V".into(),
})?.index();
let routes = Arc::new(routes);
let session = Mutex::new(HostSession::new(NativeJar::default(), StdHost::new(), routes.clone()));

let builder = {
    let mut lock = session.lock().unwrap();
    let mut ctx = lock.enter();
    let route = routes.get(java_id).expect("linker-issued route");
    let value = ctx.call(route, None, &[])?;
    ctx.retain(&value); // insert into the JNI slab
    value
};
session.lock().unwrap().collection_point()?; // tick boundary
session.lock().unwrap().enter().release(&builder); // slab entry reaped
let host = session.into_inner().unwrap().finish()?;
```

- Cache the Java `int` from `RouteId::index()` at link time. `Routes::get(i32)` returns `None` for a negative or out-of-range index. Use the table belonging to that engine, since different tables can use the same integer. Rust route IDs also carry their issuing table's identity. Each decoded instruction has its own class name keyed by table and index so Mixin's refused pool entries stay local to the site. `bind` builds each site's bytes, so a member the site cannot express is refused at bind time, but parses them only when the general path first runs the route (H9: parsing all of H3's ~164 000 sites up front cost every Fabric launch ~270 MiB and ~1.3 s, `docs/hotspot/scale.md`).
- Retain a model handle **on slab insert** and release it **on reap**, once per retained entry. A Java reaper thread queues releases. Drain the queue while holding the session lock, then call `collection_point()` at the tick boundary. Held roots and their reachable fields survive the store. Once collected, a stale builder is refused on use. Leaked retains accumulate roots and reachable state until a live-heap limit (`MAX_RESIDENT_FIELDS`, `MAX_RESIDENT_ARRAYS` or `MAX_RESIDENT_BYTES`) refuses a store. The bounds measure heap contents, so the retain table itself can grow even for handles with little resident state.
- `collection_point()` publishes changed class, I/O and heap state in place on the open `Runtime`, runs the interpreter's ordinary collection threshold check, resets all per-execution ephemeral tables (including `identity_collections` and per-runtime shape/block-hook memos), and refreshes host-derived snapshots (`linked`, `mixin_index`) only when an input changed. Virtual `io_paths` shares its table copy-on-write (`cow_io::IoPaths`) alongside `io_files`, `io_file_bytes`, and `io_dirs`, so quiet ticks skip tearing down `Box<Runtime>`, moving `StreamTables`, and deep-cloning/dropping `io_paths`. In debug builds, `collection_point()` compares its post-state against a full `store()` + `open()` rebuild every 64 ticks by default (`set_collection_point_verify_every(1)` checks every tick). Handle a failed store as a refusal. `finish()` performs the final store and returns the seeded host for normal interpreter or loader calls. The scoped `with_host_context` API remains available for code that already borrows a jar and host.
- Direct model calls require an empty jar and linked class table. Uncertainty checks cover the receiver or array elements each direct model reads. An unrelated uncertain collection leaves eligible calls on the direct path.

| H2 route kind | H4 access at binding |
|---|---|
| `Static` | `Static` for `invokestatic` |
| `Virtual` | `Virtual` for `invokevirtual`, `Interface` for `invokeinterface`, `Special` for a non-constructor `invokespecial`, `Constructor` for `<init>` |
| `StaticField` | `GetStatic` for reads, `PutStatic` for writes |
| `InstanceField` | `GetField` for reads, `PutField` for writes |

H2's four coarse kinds need the generator's original invoke opcode and field direction to distinguish all nine accesses. Bind getters and setters separately.

- Use the opcode of the declared member, including interface calls and all four field opcodes. A constructor takes either `None` or a receiver from the same allocator and **returns the initialized handle**. Install this handle on the shim. Several constructors, including recipe serializers and sound events, replace the original allocation with a typed value. Sending a builder's calls straight to `StdHost` because its receiver has kind `JarObject` loses the builder model.
- Marshal operands to their verified JVM types. `allocate` gives imported objects distinct identities in the model's own allocation space. `array` imports a Java array's descriptor and elements. `array_elements` reads a runtime-owned array. Keep one model handle per Java array. To refresh changed elements in place, import the new contents into a temporary array and call the modelled `System.arraycopy` with the existing handle as its destination. H2 owns copying model writes back to Java.
- An empty model jar runs game and loader models. Pass a jar containing callback bodies when the interpreter owns those bodies and their object state. The normal virtual dispatch rules then select the actual jar implementation. A Java-owned callback needs its engine/loader adapter to invoke it in Java. H4 supplies neither a Java callback trampoline nor Java object field replication.
- Install an `EventFiring` through `set_game_event_firing` to answer from a supplied game snapshot. For example, `GameObject::level(id).value()` reads `getGameTime()J` from the matching `FacadeLevel.game_time`. Clear the firing when it ends. Loader phases that already take a jar and host, such as subscriber injection, `run_loading_stage`, `run_deferred_work` and `run_game_listener`, can run between scopes against the same host.

## Model and state inventory

The checked-in member tables cover static references from Runes, Collective, carryon and Nature's Compass. Verified ASCII game members outside those tables can also bind to the general instruction route. [Fabric census](../../crates/decaf-hotspot/facts/fabric.txt) · [NeoForge census](../../crates/decaf-hotspot/facts/neoforge.txt)

Runes exercised `Component.withStyle` and `StreamCodec.composite`. Its counted `Shapes.or` needed Java varargs in the interpreter heap, and its component builders and recipe serializers needed identities shared across calls. Collective's two remaining counts were reads of `MapColor.ICE` and `MapColor.WATER`. Both NeoForge jars exercised config builders. Loader-side subscriber injection also determined which of their listeners actually fired. [Spike, section 4](../spikes/decaf-on-hotspot.md#4-parity-against-decafs-own-run)

| Surface | Work done on the interpreter side | State consulted or changed |
|---|---|---|
| NeoForge `ModConfigSpec`, builders, config values, Commons pairs and `ModContainer.registerConfig` | Construction, fluent calls, path stack, pending comments, validators, default suppliers, build and registration. `mod_config_spec.rs`, `mod_config_register.rs` | `Runtime.fields` under the allocation marker. Rows hold builder/value/spec links, path, definition order, constants, callbacks, tracked config names and escape/taint flags. |
| Config libraries including cloth-config, YACL and configlib | Construct a jar config class, invoke its initializer, and answer holder and supplier reads. `client_config.rs`, `host_config.rs` | Runtime object identities, instance fields and static slots for holders and defaults. |
| NeoForge buses, subscribers, loading phases, IMC and queued work | Resolve event types and callbacks against jar classes. Register and remove listeners. Loader orchestration delivers listeners and drains work. `neoforge_bus.rs`, `neoforge_subscribe.rs`, `neoforge_inject.rs`, `neoforge_lifecycle.rs`, `neoforge_imc.rs` | `StdHost.neoforge_bus` owns listeners, per-bus registrations and deferred tasks. IMC holds message/supplier state and the active container. Captured objects live in the runtime heap. |
| Fabric events, phases, entrypoint containers, creative tabs and resource listeners | Invoke entrypoint, listener and dependency methods, resolve class/array arguments, and validate reload registration order. `events.rs`, `client_reload.rs`, `lib.rs` | Fabric event/invoker handles, host registration log and phase orderings, host creative-tab output collections, initialized jar statics, and reload rows in `Runtime.static_fields`. |
| Registries, holders, deferred registers, Fabric registries and attachments | Execute registration suppliers where modelled and join builder metadata to declarations. `fabric_registry.rs`, `host_registry_holder.rs`, `declarations_content.rs`, `neoforge_attachments.rs` | Ordinary registry lookup/register and deferred register identity live in the host. `registrations`, `deferred_registers`, holder rows/binding, content-builder flags and `neoforge_attachments` retain the register, supplier and resulting handle. Runtime allocation and callback dispatch supply the missing half. |
| Entity, block, item and component property builders | Run jar constructors and overridden block-state definition methods, unpack property varargs, resolve classes for entity data IDs. `DataComponentType.builder` and Fabric attachment builders allocate through the runtime. | `StdHost.entity_registration`, item/block property-builder maps, state definition/default tables and `content_builders` own the typed state. Jar fields, enum constants, arrays and the shared allocation counter belong to the runtime. |
| Stream codecs, payloads, DFU codecs, recipes and serializers | Compose codecs, invoke mappings/getters, decode structures, preserve the constructor's initialized record, and invoke recipe synchronization hooks. `stream_codec.rs`, `dfu_codec.rs`, `attachment_codec.rs`, `recipe_serializer.rs`, `fabric_api_slice2.rs` | Stream-codec handles carry codecs and callbacks. DFU nodes carry their graph and the host tracks node limits, callback roots and refusals. The host also owns payload registrations, attachment codec state, recipe objects and synchronized serializers. Runtime arrays and callback state participate in encode/decode. |
| Chat `Component`, mutable text, styles and command feedback | Resolve component arguments and style varargs, run feedback suppliers and interpret jar text overrides. `facade_text.rs`, `client_text.rs`, `jar_text.rs` | Fresh handles carry initial content. `StdHost.component_states` holds mutations, including references to siblings. Runtime arrays, objects and the current firing supply arguments. |
| Shapes, block interaction, world/server values, sound and saved data | Unpack `Shapes.or(first, rest...)`, dispatch jar shape overrides, read jar positions and invoke saved-data factories. `voxel_shape.rs`, `block_use.rs`, `level_sound.rs`, `facade_saved_data.rs` | Runtime arrays, jar fields and statics. The host owns voxel-shape geometry, block/level facts, firing snapshots, random streams, saved-data and sound records. |
| Client UI, menus, item parts, rendering and model layers | Run jar screen/menu constructors, slot and listener callbacks, item-part overrides and reload registrations. `screen_models.rs`, `live_menu.rs`, `item_parts.rs`, `client_surface.rs`, `model_layers.rs` | Jar object fields and callback captures share the runtime heap. Host menu, client-frame, recipe/item-stack, render and layer stores own the game-facing rows. |
| Shared support for all of the above | Class initialization, virtual calls, mixin resolution, reflection, collection callbacks, enums, strings and arrays. | The scope keeps `Runtime` itself alive, including its per-execution tables. The resident heap persists fields, arrays, string builders, enum constants and allocation high-water marks. The host separately stores initialized classes, statics and virtual I/O. |

## Counted results and refusals

The general route runs the interpreter's actual instruction. A missing method uses the seeded host's own counter and return policy. Strict hosts raise `NativeError::UnknownHostCall`. Java exceptions carry their Java class and message. The API rejects a foreign route ID, a mismatched operand count or an unsupported descriptor with a metadata error. Binding currently accepts ASCII class and member names. H2 must refuse operands it cannot translate to the verified JVM type.

**#705 (`HostKind::UnknownValue`), done in the `main` merge (2026-12-04).** A persistent runtime, and so every H4 session, now runs with `StdHost`'s unknown-value markers on, like any other interpreter scope. A counted call that returns a reference answers an `UnknownValue` that names the call and refuses every use. H4 handles it in three places:

- `ctx.call` refuses an `Ok(UnknownValue)` result with `NativeError::UnknownValueUsed { call }`. The call is already counted, and H2 never sees the placeholder as a Java object. A counted primitive keeps the interpreter's counted neutral answer.
- `hotspot_api::classify` splits an error into `Failure::Throw` (only `UncaughtException`, which the mod may catch) and `Failure::Refuse`. `UnknownValueUsed` is always a refusal, which H2 raises as `decaf.rt.Refused`. H2's `native_fail` already does the same; it should call `classify` so the rule lives in one place.
- A receiver that is an unknown value is refused before either route runs, as `invoke*`, `getfield` and `putfield` refuse it. An unknown argument reaches a model only on the general route, which refuses it at the host boundary. Jar code that dereferences one refuses it too. Tests: `unknown_value_operands_are_refused_on_direct_and_general_routes` (unit) and `counted_placeholders_reach_routes_only_to_be_refused` (`fixture_hotspot_routes`, where jar code stores the placeholder in its own array and the test passes the element back as a receiver and an argument).

The interpreter half of `unknown_results_and_strict_error_use_the_hosts_policy` was re-measured on `main`: the missing `()[I` method now answers an `UnknownValue` (counted once) where it used to answer the counted neutral array, and the route refuses it.

**#718 (reachable taint) on the direct routes.** A direct model now answers through the instruction's own post-dispatch steps (`finish_invoke_dispatch`, and `taint_thrown_call` on a throw). `Shapes.or` over a shape with no geometry counts, so it taints what the counted call could reach, including collections held in statics, and its result is refused as an unknown value, exactly as on the general route (`counted_direct_model_taints_what_the_general_route_taints`). The per-method count baseline is taken only for `Shapes.or`, the one direct model that can count.

A control on the original H4 commit (`11c742ef8`) collected a builder and then called `comment` on the stale handle. It counted once and returned null. Replaying its constructor recreated the fields on that allocation, after which `comment` succeeded without another count. On the revised API both stale calls fail before dispatch. The regression also retains the builder across an earlier collection and verifies that it still works.

A built config spec starts unloaded. Reading its declared default succeeds. Reading the configured value before loading throws NeoForge's exception. A spec that escaped to an unknown loader keeps the interpreter's counted read. The config test covers the `comment → define → build` sequence that failed in Nature's Compass. The bus test uses compiled Java consumers with different instance fields, registers them in separate H4 calls, and fires the later game tick through the interpreter. Both values and registration order are observed in the callbacks with zero unknowns. A separate JDK 25 probe covers inherited instance and static fields, including a wide `long`, and a virtual override. The public clock test supplies two successive world times to the same level handle. Whole-jar Nature's Compass parity depends on H2/H5/H8 running the real entrypoint.

## Microbenchmark

On agentbox standard-4, build once with the fast profile and launch the example three times. Each process opens the model context once, warms each route with 1,000 calls, and measures 100,000 calls with arguments and results passed through `black_box`. Strict unknown handling is enabled and the measured runs assert zero counted calls.

```sh
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java --example bench_host_context
for sample in 1 2 3; do target/fast/examples/bench_host_context; done
```

| Call | Median ns/call |
|---|---:|
| `DataComponentType.builder()` | 237.4 |
| `ByteBufCodecs.stringUtf8(64)` | 369.6 |
| `ModConfigSpec.isLoaded()` | 167.7 |
| `StringRepresentable.fromEnum(supplier)` | 117.2 |
| `Shapes.or(empty, new VoxelShape[0])` | 86.9 |

`ModConfigSpec.isLoaded()` was measured again on base `c6966799c`, three samples each, the way the bridge calls it. Through the session guard, each call locks the `Mutex<HostSession>`, resolves its route int with `Routes::get` and calls through `enter()`, with no scope opened per call. The control opens a `with_host_context` scope on every call.

| `ModConfigSpec.isLoaded()` | Sample 1 | Sample 2 | Sample 3 | Median ns/call |
|---|---:|---:|---:|---:|
| Owned `HostSession` guard | 106.9 | 118.1 | 103.4 | **106.9** |
| Scope reopened per call | 658.9 | 631.7 | 667.9 | **658.9** |
| Inside one open scope (table above, rerun) | 81.6 | 89.6 | 83.4 | **83.4** |

The guard costs about 23 ns over a call inside an already open scope, and about 550 ns less than reopening the scope. The review's measurements for the same contrast were 807 ns and 168 ns.

For a control, the same executable also calls `Identifier.fromNamespaceAndPath("spike", "probe")`, the spike's exact method and operands, through the general instruction route. Its median was **3,723.4 ns/call**. The spike measured **29,800 ns/call** through Java, JNI and a newly built runtime. This benchmark starts with Rust `Value` operands and includes dispatch and model execution.

The five direct model calls took 0.29% to 1.24% of the spike time. The empty shape union and enum factory came closest to the roughly 100 ns target. The general instruction route still costs microseconds. End-to-end JNI latency and total memory per live session were not measured here.

### `HostSession::collection_point()` (in-place update + `cow_io::IoPaths`)

Previously `HostSession::collection_point()` tore down and rebuilt `Box<Runtime>` on every tick (`store()` + `open()`), which deep-cloned and dropped `io_paths` (`BTreeMap<String, String>`) on every collection point (~59 ns per live `io_paths` entry, 38–60 µs headless and ~80 µs in game on a 188-jar pack). Converting `io_paths` to `cow_io::IoPaths` (`Arc`-backed copy-on-write) and running `collection_point()` in place cuts quiet-tick cost to O(1) while preserving every persistence, GC-threshold, rollback, ephemeral-reset, and memo-discard invariant (verified on every tick in debug builds via `set_collection_point_verify_every(1)`).

Measured on agentbox `standard-4` (OpenJDK `25.0.5.1+2-1-deb13u1-Debian`, `--release`, median of 3 runs, 3,400–4,400 retained host objects):

| Benchmark | Before (median µs/tick) | After (median µs/tick) | Speedup |
|---|---:|---:|---:|
| `bench_collection_point` (500 live `io_paths`, quiet) | 29.42 | 0.05 | 588× |
| `bench_collection_point` (500 live `io_paths`, busy) | 35.51 | 1.85 | 19.2× |
| `bench_collection_point` (1,000 live `io_paths`, quiet) | 60.09 | 0.07 | 858× |
| `bench_collection_point` (1,000 live `io_paths`, busy) | 62.94 | 3.00 | 21.0× |
| `collection_point_leak` (`lowmem` JVM, 500 live `io_paths`, quiet) | 27.79 | 0.11 | 253× |
| `collection_point_leak` (`lowmem` JVM, 500 live `io_paths`, busy) | 36.10 | 3.57 | 10.1× |
