# Calling the interpreter's game models

Bind the shim's members once, then run its Java entrypoints and callbacks inside one
`with_host_context` scope. The scope borrows the seeded `StdHost` and keeps the
interpreter's allocator, heap, class tables and model state live across native calls.
The original interpreter and the external engine execute the same Rust model bodies.

## Bridge contract

```rust
use horizon_native_java::{MethodRef, NativeJar, StdHost, Value};
use horizon_native_java::hotspot_api::{Access, Routes, with_host_context};

let mut routes = Routes::default();
let constructor = routes.bind(Access::Constructor, MethodRef {
    owner: "net/neoforged/neoforge/common/ModConfigSpec$Builder".into(),
    name: "<init>".into(),
    descriptor: "()V".into(),
})?;
let models = NativeJar::default();
let mut host = StdHost::new();
let builder = with_host_context(&models, &mut host, &routes, |ctx| {
    ctx.call(constructor, None, &[])
})?;
```

- Keep the returned `RouteId` in H2's native member table. IDs select a vector entry and belong to the table that issued them. A table can serve several contexts. Direct model calls require an empty jar, an empty linked class table, known operand kinds and no uncertain collection. Every other call executes its prepared instruction. Each general route holds a private decoded class containing one call or field instruction. The routes impose no load on the process-wide cache of JDK call sites.
- Open the scope **once per batch of Java work**. A scoped native backend can borrow the context across successive JNI entries. The closure returns a `Result<Value, NativeError>`. The host owns the resident state again on normal return and on a returned error, including mutations completed before a throw. A result is a root of that heap store. Pair `retain` and `release` for other handles Java keeps beyond a store. Heap collection takes place at a scope boundary. A long-running bridge must provide such boundaries and retain live Java handles across them.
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

At the branch point (`736812bdb`) and on the checked main (`bbc331683`), `HostKind::UnknownValue` from PR #705 is absent. Both currently use `StdHost::unknown_host_call` and `neutral_unmodelled_result`, including declared-type collection, array, builder and codec placeholders. H4 returns those values unmodified. A missing array-returning method is tested against the interpreter in both permissive and strict mode. Once #705 lands, its new observation rules also need to cover Java uses of a returned placeholder in H2/H6.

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

For a control, the same executable also calls `Identifier.fromNamespaceAndPath("spike", "probe")`, the spike's exact method and operands, through the general instruction route. Its median was **3,723.4 ns/call**. The spike measured **29,800 ns/call** through Java, JNI and a newly built runtime. This benchmark starts with Rust `Value` operands and includes dispatch and model execution.

The five direct model calls took 0.29% to 1.24% of the spike time. The empty shape union and enum factory came closest to the roughly 100 ns target. The general instruction route still costs microseconds. End-to-end JNI latency and total memory per live session were not measured here.
