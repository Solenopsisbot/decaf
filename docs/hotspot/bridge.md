# HotSpot bridge

A shim embeds a signed Java `int` route ID. Rust resolves the member signature and its argument and result shapes when it installs the route table. The native receives an ID, reads the linked entry by index, and calls Decaf with the original member and decoded operands.

## Generator contract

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
let state = State::new(host, class_facts)?.with_routes(routes)?;
bridge::scope(&mut env, |env| {
    bridge::install(state);
    run_mods(env)
})?;
```

The other route kinds are `Static`, `InstanceField`, and `StaticField`. For a library method absent from the table, link once with `Bridge.linkVirtual(owner, name, descriptor)` and retain its ID in the stub. Owners use slash-separated JVM internal names. The compatibility `callNamed` also caches IDs. It exists for the spike's older library stubs.

H3's symbolic-owner stubs use `Bridge.alias(declaration, owner)`. The alias keeps the declaration's member kind, name and descriptor, and caches the new route. An unsupported external-superclass constructor uses `Bridge.refuseConstructor(id, superclass)`. The bridge records the constructor's member key and returns the exception for the shim to throw.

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

Use `invokeN` for primitive or void results and `objectN` for reference results. A zero receiver denotes a static site. Encode reference arguments, including String arguments, with `linkHandle`. Zero represents Java null. Integers are sign-extended to `long` except `char`, which is zero-extended. Boolean lanes carry zero or one. Encode float and double with `Float.floatToRawIntBits` and `Double.doubleToRawLongBits`. Decode results using the declared result type. Void ignores the returned bits. The scalar lanes are JNI primitives throughout. A warm call with a cached receiver or argument handle needs no JNI metadata reads or heap argument buffer. Several string arguments can still require owned text copies for Decaf’s value slice.

A generated shim may cache the handle in an instance field. Keep every Java object whose handle was passed strongly reachable until the native completes. Use `Reference.reachabilityFence` in a `finally` block. For example:

```java
int getX() {
    try {
        return (int) Bridge.invoke0(GET_X, handle);
    } finally {
        Reference.reachabilityFence(this);
    }
}
```

When a shim has no handle field, `Bridge.invoke0(route, receiver)` links the receiver and fences it. The existing generator uses this wrapper for zero-argument integral methods. JNI object results use a local reference so a newly allocated wrapper stays live until Java receives it. The boxed `call`, `getStatic`, and `getField` entry points remain available for wider signatures and the spike's field accessors.

## Lifetime and counting

A weak identity table holds Java wrappers. A reference-queue daemon releases the Rust slab slot when HotSpot collects a wrapper. Slot reuse increments the ID's upper 32-bit generation, so an old handle cannot name the replacement. The lock around the session's Rust host serializes calls from attached threads. The cleanup daemon drops the Java table lock before entering Rust. A same-thread callback into an already active bridge call raises a counted refusal.

The CLI owns the JVM through `Vm` and installs the bridge within a managed thread attachment. On command return, including errors, the bridge closes admission and waits for any stateful native call to release the session lock. It drops the Rust slab and JNI global roots while the owner is attached, then interrupts and joins the Java reaper. Native methods stay registered so Java shutdown hooks receive a `Refused` exception from the closed gate. The CLI calls `Vm::destroy` after bridge teardown and native detachment succeed. The bridge keeps no global class or method-ID cache.

### Native admission and unwind handling

The bridge scope admits its attached Rust owner. A Rust worker must enter its own bridge thread scope for host calls. A Java-managed thread without bridge admission, a reentrant native call, or a call after admission closes raises a counted `Refused`. The Java reaper can only release handles, and Rust verifies that the caller is the reaper before inspecting the slab.

Every registered JNI entry uses H1's `decaf_hotspot::native::boundary`. A Rust panic becomes a Java `InternalError` unless a Java exception is already pending. The panic cleanup and exception creation run in cold handlers. The FFM benchmark adapters share the unwind catcher and return reserved failure statuses outside their int/boolean answer range. The Java downcall wrappers turn those statuses into `Refused` or `InternalError` after returning through FFM. The benchmark's Java upcall target catches exceptions before they can escape to the foreign linker. [JDK 25 Linker](https://docs.oracle.com/en/java/javase/25/docs/api/java.base/java/lang/foreign/Linker.html)

The slab pins each live value in the resident model heap until its Java wrapper is collected. The reverse index uses the model's canonical key for singletons and allocation origins for identifiers, paths and present optionals. Two factory calls that create equal `Identifier`s have separate wrappers. Passing either wrapper back gives Decaf the original allocation. Other handles with uncertain identity still refuse when a live wrapper could alias the new result. A reassigned or collected slot drops its old pin. Java-origin objects that were collected refuse on return. Exported callbacks retain their Java objects for future firings. Each Java thread remembers its last weak entry, which avoids the identity-table lock when a shim repeatedly crosses with the same live receiver.

Fabric Loader's directory getters keep their `Path` values for the loader's lifetime. The bridge uses the same lexical JDK `Path` carrier as H6 and decodes a Java Unix path back to its path text. Filesystem operations require the loader's VFS policy. Java `Optional` uses the JDK empty singleton and builds present values with the same recursively converted payload. For shim classes, the bridge selects the model's runtime class when the class is in the generated surface. A `Component` can therefore arrive as its `MutableComponent` shim, and a known enum value arrives as the actual Java enum constant. The weak identity cache also retains decoded strings so interned and constant strings cross UTF-16 once per live entry. An unpaired UTF-16 surrogate refuses because the host stores strings as Rust UTF-8.

The base branch predates #705. That change preserves the interpreter's counted primitive placeholders and tags counted references as opaque `UnknownValue` values. The bridge preserves the counted primitive answer returned by Decaf. If a reference call increments the host's count, it reports the opaque result through `decaf.rt.Refused` without adding a second count. A reference placeholder that entered ordinary HotSpot bytecode could be observed through JVM operations such as null checks and array access. Host-model errors or values with no exact Java representation also refuse.

The bridge exposes each call synchronously, in mod order. Java callbacks and the host session are the integration points for the loader and persistent host-context workstreams.

## Published H3 corpus

The bridge imports the live `VoxelShape[]` operands for `Shapes.or` and routes recognized event bus receivers through their API models. The NeoForge registration model uses the mod's own parsed callback signatures and annotations. HotSpot initializes the subscriber class before the model records its methods. `Registry.register` can return its original registration operand when a separate operation, such as item lore export, was counted. The bridge checks that the returned allocation is exactly the object passed in and retains the original count.

The shared models now answer NeoForge's four `PermissionTypes` constants, the `BlockPos.CODEC` constant and the `MapColor.ICE` and `MapColor.WATER` objects. The two color rows come from `MapColor.<clinit>` in the 26.3 server. Encoding and decoding that lack a codec model still follow Decaf's counted paths. [NeoForge `PermissionTypes`](https://github.com/neoforged/NeoForge/blob/26.3.x/src/main/java/net/neoforged/neoforge/server/permission/nodes/PermissionTypes.java)

| Jar | Verified against the interpreter |
|---|---|
| Runes 1.3.2 | All 17 registrations match in order, registry, ID and typed status. The nested BundleAPI entrypoint registers its two rows and then stops at the counted `ContainerComponentManipulators.ALL_MANIPULATORS` read. Three lore exports also remain counted. |
| Collective 8.88 | The Fabric entrypoint completes with the same verdict, zero registrations and the same listener census. The standalone interpreter also injects the universal jar's NeoForge subscribers after Fabric initialization. The interpreter's `URL.openConnection` count still needs the H6 JDK boundary on the HotSpot path. |
| Nature's Compass 3.3.1 | The dedicated-server run is `ran-hollow` in both runtimes. Three listeners and all three remaining counted sites match. Both runs have zero registrations and zero initializer failures. |

The external tests use `decaf-hotspot-shims/977250daa-h2/fabric.tgz` and `neoforge.tgz`. Extract them into `scratch/h3/fabric` and `scratch/h3/neoforge`, and put the three named mod jars in `scratch/jars`. Place the spike's libraries and Minecraft 26.3's `com.mojang:logging:1.7.12` in `scratch/libs`. Compile only the production Java classes onto the mod runtime classpath so the synthetic benchmark's Minecraft classes cannot shadow H3's shims.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
export LD_LIBRARY_PATH=/opt/jdk25/lib/server
export DECAF_BRIDGE_CORPUS="$PWD/scratch"
export DECAF_JVM_OPTS='-Xss8m -XX:+UseSerialGC -Xmx640m'
spi=crates/decaf-hotspot
mkdir -p scratch/runtime-classes
find "$spi/java" -name '*.java' -print0 | xargs -0 javac --release 25 -d scratch/runtime-classes
unshare -rn env -u RUST_MIN_STACK -u RUSTC_WRAPPER cargo test --locked --offline \
    --manifest-path "$spi/Cargo.toml" --test bridge_corpus
```

The CLI hooks are in `src/main.rs`, `src/loader/fabric.rs` and `java/decaf/rt/Driver.java`. The shared interpreter changes are in `host_ref.rs`, `host_optional.rs`, `bootstrap_constants.rs`, `dfu_codec.rs`, `neoforge_inject.rs` and `lib.rs` under `crates/horizon-native-java/src`. Their vendored copies use the same changes. The integration also includes H1's VM owner, H3's facts and shim loader, and H5a's Fabric entrypoint plan.

## Original H2 measurements

Before VM lifecycle integration, median nanoseconds per call in three fresh agentbox standard-4 processes running Temurin 25. The four answered calls exercised the same Decaf routes with both crossings. All recorded zero unknown calls.

| Call | JNI RegisterNatives | FFM downcall |
|---|---:|---:|
| Empty | 5.5 | 8.0 |
| `BlockPos.getX` | 139.9 | 149.9 |
| `Registry.containsKey` | 158.4 | 162.3 |
| Forge `IEventBus.post` | 136.8 | 147.5 |
| `List.size` on a host singleton list | 152.8 | 154.0 |

JNI was fastest on these medians and is the bridge transport. FFM critical empty took 7.5 ns, and the empty FFM downcall plus upcall round trip took 39.4 ns. With the same scalar JNI boundary and ordinary host dispatch, the initial three-process comparison measured 141.4, 273.2, 341.7 and 267.9 ns for the four answered calls. The current bridge links the exact receiver shapes to the existing narrow StdHost models. Other receiver shapes and host contexts fall back to the normal dispatcher.

Collective’s normal entrypoint refused before it registered the listener. Decaf’s model of Fabric Loader’s `getGameDir()` returned equal `Path` handles that did not establish Java identity. The tick command below binds Collective’s original lambda implementation directly. This exercises the real mod bytecode, server-level shim and Rust host, with loader parity reported separately. The answered setup supplies a level clock of 1 to Decaf’s event façade. The spike comparison uses its counted level receiver.

| Collective `onWorldTick`, warm | Fired in Java | Fired from Rust | Counted host calls per firing |
|---|---:|---:|---:|
| Answered clock | 809.4 ns | 956.0 ns | 0 |
| Spike’s counted clock | 1,407.1 ns | 1,590.6 ns | 1 |

Each mode used three fresh processes. Each process took its median over seven rounds of 100,000 firings after warm-up. The answered and counted variants both made exactly one host call per firing. The earlier spike measured 9.75 µs for the counted Java-side firing. The two-string Identifier sub-benchmark is unmeasured.

## VM lifecycle comparison

A second standard-4 worker ran the release binary from `5df241ba8` and the H1-integrated binary with identical Java classes, shims and flags. The order was integrated then original, original then integrated, and integrated then original. The table reports medians of three processes per binary, in nanoseconds. The answered cases counted zero unknown calls.

| Warm operation | Original JNI | Integrated JNI | Original FFM | Integrated FFM |
|---|---:|---:|---:|---:|
| Empty | 8.5 | 12.0 | 11.1 | 13.4 |
| `BlockPos.getX` | 234.2 | 247.4 | 230.5 | 216.4 |
| `Registry.containsKey` | 262.3 | 261.3 | 240.5 | 240.2 |
| Forge `IEventBus.post` | 212.2 | 212.4 | 187.9 | 219.2 |
| `List.size` | 253.8 | 261.2 | 210.4 | 252.3 |

The empty critical FFM crossing was 11.1 ns original and 11.8 ns integrated. The empty FFM downcall/upcall round trip was 52.2 ns original and 54.9 ns integrated. Both binaries exceeded the absolute answered JNI target on this worker.

Collective's answered-clock tick was 1.271 µs original and 1.244 µs integrated when fired in Java. The Rust-driven firing was 1.602 µs original and 1.578 µs integrated. The callback made one answered host call per firing in every run. The comparison used the two binaries with the commands below and selected the answered clock for each tick run.

## JNI unwind guard cost

On agentbox standard-4, three interleaved pairs ran the release `bridge-bench --cp scratch/bridge-guard-classes --n 2000000` command with the flags below. A scratch control build called the body directly inside the JNI boundary, with the same thread admission and unchanged FFM callbacks. The control ran only the synthetic benchmark.

| Warm call | Guarded JNI, ns | Control JNI, ns | Guarded FFM, ns |
|---|---:|---:|---:|
| Empty | 10.3 | 9.4 | 14.9 |
| `BlockPos.getX` | 229.4 | 242.3 | 241.4 |
| `Registry.containsKey` | 264.2 | 268.9 | 247.1 |
| Forge `IEventBus.post` | 205.4 | 225.6 | 214.7 |
| `List.size` | 246.5 | 252.3 | 241.1 |

The empty JNI crossing's paired guard cost ranged from −0.92 to +3.03 ns, with a median of +0.02 ns. The answered JNI cases ran faster in the guarded samples, and the unchanged FFM control times also shifted. The runs did not resolve a repeatable unwind penalty. The guarded critical FFM status leaf measured 13.9 ns, and the guarded FFM round trip measured 58.9 ns.

## Current release measurements

Three fresh release processes ran each command on agentbox standard-4 with Temurin 25. The measured JVM was pinned to CPU 3 while the interpreter test jobs used CPUs 0–2. Both transports made zero counted calls.

| Warm operation | JNI, ns | FFM, ns |
|---|---:|---:|
| Empty native | 11.9 | 14.0 |
| `BlockPos.getX` | 238.3 | 224.7 |
| `Registry.containsKey` | 326.9 | 347.1 |
| Forge `IEventBus.post` | 225.5 | 226.3 |
| `List.size` | 237.1 | 234.2 |

The critical FFM empty downcall took 11.9 ns and the empty downcall plus upcall took 53.6 ns. JNI remains the common transport. The current answered shims exceed the 200 ns target on this worker.

The registered `StartLevelTick` listener from Collective's successful Fabric initialization took 1.533 µs from Java and 1.901 µs when fired from Rust. Each firing used one answered `LevelAccessor.getGameTime` call and no counted calls. This exceeds the 1 µs tick target. The two-string Identifier diagnostic measured 32.7 µs with a fresh result wrapper each time.

## Reproduce the timings

Run the payload below in one `agentbox run --id decaf-hs-bridge --instance standard-4 --snapshot decaf-dev --timeout 90m`. The Java probe asserts the results and accumulates them through each timed loop. Each process warms every crossing with two million calls before timing two million more. The Forge bus post returns its cancellation flag and records the post in StdHost. The list is a host-created singleton list.

```sh
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH
export JAVA_HOME=/opt/jdk25 LD_LIBRARY_PATH=/opt/jdk25/lib/server
set -euo pipefail
mkdir -p scratch
export TMPDIR="$PWD/scratch"
spi=crates/decaf-hotspot
bin=$spi/target/release/decaf-hotspot
opts="-Xss8m -XX:+UseSerialGC -Xmx640m --enable-native-access=ALL-UNNAMED"
env -u RUST_MIN_STACK -u RUSTC_WRAPPER cargo build --locked --release --manifest-path "$spi/Cargo.toml"
mkdir -p scratch/bench-classes
find "$spi/src/bridge/fixtures" -name '*.java' -print0 | xargs -0 javac --release 25 \
  -cp scratch/runtime-classes -d scratch/bench-classes
for run in 1 2 3; do
  DECAF_JVM_OPTS="$opts" unshare -rn \
    "$bin" bridge-bench --cp scratch/bench-classes:scratch/runtime-classes --n 2000000
done

libs=$(find scratch/libs -name '*.jar' -printf '%p:')
for clock in facade counted; do
  if test "$clock" = counted; then export DECAF_COUNTED_TICK=1; else unset DECAF_COUNTED_TICK; fi
  for run in 1 2 3; do
    DECAF_JVM_OPTS="$opts" unshare -rn "$bin" run --facts scratch/h3/fabric/facts.txt \
      --cp "scratch/runtime-classes:scratch/h3/fabric/shims.jar:$libs" --kind fabric \
      scratch/jars/collective-26.3.0-8.88.jar --bench-listener 'lambda$onInitialize$4'
  done
done
```

The critical FFM experiment uses `Linker.Option.critical(false)` on a C ABI leaf that checks admission and returns a status. HotSpot requires critical functions to complete in an extremely short time in every case, so the mutex-protected host calls use regular downcalls. The upcall row measures the whole Java → Rust → Java trip with an empty Java target created by `Linker.upcallStub`. [JDK 25 Linker.Option](https://docs.oracle.com/en/java/javase/25/docs/api/java.base/java/lang/foreign/Linker.Option.html)
