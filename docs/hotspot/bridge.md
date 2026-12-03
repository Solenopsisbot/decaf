# HotSpot bridge

A shim embeds a signed Java `int` route ID. Rust resolves the member signature and its argument and result shapes when it installs the route table. The native receives an ID, reads the linked entry by index, and calls Decaf with the original member and decoded operands.

The bridge's rule is Decaf's: every answer is exactly what the interpreter gives, or the call is counted. A refusal is counted too. Nothing below guesses.

## Session

One bridge session serves one JVM owner thread. The CLI's driver opens it with `bridge::scope`, which registers the natives, admits the calling thread, runs the command's Java work, and then closes admission, releases the state and stops Java's reaper on the attached owner. Native methods stay registered, so a Java shutdown hook that calls one receives a counted `Refused`.

```rust
let state = State::try_new(host, facts)?.with_routes(routes)?;
bridge::scope(&mut env, state, |env| run_mods(env))?;
```

Three more entry points serve an embedder that drives Java itself, as H6's sandbox fixture does:

- `bridge::register(env)` registers the natives and admits the calling thread. The thread stays admitted.
- `bridge::install(state)` opens a session and returns an `Installation`. Dropping it closes the session on the thread that opened it, which must be attached to HotSpot.
- `bridge::with(|state| …)` borrows the state from Rust on an admitted thread.

`State::new` is for a route table known to be well formed. A table read from a file goes through `State::try_new`.

The state's backend is reached as the state's own, so the loader, the sandbox and the parity report read `s.host`, `s.host_calls` and the rest unchanged.

### Native admission and unwind handling

A native is answered on a thread the bridge admitted. A Java-managed thread without admission, or a call after the session closed, raises a counted `Refused` and counts in `outside_context_refusals`. The Java reaper can only release handles, and Rust verifies that the caller is the reaper before inspecting the slab. Every registered JNI entry goes through H1's `decaf_hotspot::native::boundary`, which turns a Rust panic into an `InternalError` unless a Java exception is already pending.

The session lock serializes calls from attached threads and drains in-flight work at shutdown. A native holds it for a fraction of a microsecond and only the shutdown drain and the reaper wait on it, so waiting spins briefly and then yields. An uncontended lock and unlock measured 16 ns with `std::Mutex` and about 5 ns with this lock.

### Refusals

`decaf.rt.Refused` logs itself when Java constructs it, through `Boundary.logRefusal` and `bridge::log_refusal`. A refusal thrown by rewritten mod code is therefore counted like one from a native. Because of that, the bridge builds every exception after it releases the state: the constructor's native must find the lock free.

A counted reference result is not counted twice. When the host counts a call and answers `null`, that one exception is marked as already counted and its constructor does not log.

## Values across the boundary

Java → host: primitives by the descriptor; `String` → `Value::Ref(Some(text))`; boxes → the interpreter's box values; any other object → the value it already stands for, or the value Decaf would make for it the first time (a `Class` handle, a lambda's callback key, a shim enum constant, or a jar object `class#n`).

Host → Java, by the declared type:

- A `FileSystem` never crosses as a value: a `Path` crosses as the JDK's own path object, so `Path#getFileSystem` is answered by the JDK. H6 owns what a mod may then do with that path.
- `Optional` crosses as the JDK's `Optional`, with its payload converted the same way.
- A shim enum value crosses as the real enum constant. The constant is the one whose host value this is: the interpreter identifies two reference texts by their text and two handles by `same_object`. NeoForge's `Dist` constants arrive as `Ref("dist/DEDICATED_SERVER")`, which is text; 16 corpus jars used to stop on `FMLEnvironment#getDist` with "none of `Dist`'s constants".
- A counted call whose interpreter answer is `null` crosses as Java `null`. The call is already counted, and `null` is observable exactly as the interpreter's `null`. A modelled placeholder (a collection, an opaque codec) still refuses: its identity on the JVM is something the interpreter answers through its models.
- A Java array argument is read and imported into the runtime before a model call, so a varargs array a mod built reaches models that read its elements. `Component#translatable(String, Object[])` used to stop JEI with "array is not owned by this invocation".
- An object the *interpreter's* model allocated from a library class has no carrier. Curios' `ModConfigSpec$Builder#configure` answers an `ImmutablePair` allocated in the interpreter's heap. Crossing it needs the model's object fields, which is H4's "no Java object field replication". It is a counted refusal, as before.

## Calls that come back while the state is borrowed

Encoding a shim enum constant or allocating a carrier runs a class initializer. If that initializer calls a native, the call arrives on the owning thread while the state is borrowed. The bridge does not re-enter its lock. A body that must run an initializer records the class, gives the state back, and runs the initializer with the state free, so the initializer's own natives borrow it like any other call. The body then runs again. No `&mut State` stays live across a call into Java.

The fixture's `EnvType` has an initializer that calls a native. Reading its constant admits that call, and the fixture asserts zero re-entrant refusals.

**A call runs once.** Only encoding an answer is ever retried. A native that answers with a reference makes its call in one step and encodes the answer in a second, so a call with side effects cannot run twice when its answer's carrier is used for the first time. Retrying the whole native did exactly that: Architectury's `AttachmentRegistry.createPersistent` registered its attachment twice. The fixture asserts one host call for a model call whose answer is a carrier in first use.

## Objects a model keeps

A host model stores Java objects across calls: event listeners, consumers, deferred work, attachment serializers and IMC suppliers. Java holds them weakly in the identity table, so the bridge must pin them.

```rust
state.retain_for_model(env, handle)?;      // a JNI global root and one StdHost::retain hold
state.release_for_model(handle);          // drops both; the object lives on as an ordinary handle
state.pinned_object(handle);              // the Java object, for model code that fires it
state.pinned_object_for(&value);          // the same, found by the value a model stored
state.adopted_value(handle);              // the value a Java object was adopted onto
```

This is the embedder half of H4's `HostContext::retain` / `release` pair. A route whose model keeps an argument pins it: NeoForge bus `addListener` and `register`, work queued on a lifecycle event (`enqueueWork`), a `DeferredRegister` entry's supplier, Fabric API `register` calls, attachment serializers and `InterModComms#send` suppliers. `InterModComms#sendTo` keeps its supplier only when the host accepted the message, and bus `unregister` releases its target. The report says how many objects are pinned (`model_pins`).

A handle is pinned by its origin, not by its shape: the slab records whether Rust minted the handle's value for a Java object. A lambda crosses as a callback token and a listener as any Java object. Pinning by shape pinned none of Collective's 58 crossed lambdas.

`Bridge.adopt(Object)` is public for a loader that runs inside a Rust-initiated JNI call. The caller must be that call, and the returned ID is not usable until Rust has bound a value to it.

## Inherited calls

The mod loader rewrites an instruction whose symbolic owner is not the class that declares the resolved shim method into an `invokedynamic` bootstrapped by `decaf.rt.SymbolicCall`. That preserves the count key: a call is counted under the owner the mod named.

At link time the bootstrap resolves the alias route once (`Bridge.declaredRoute`, then `Bridge.alias`) and bakes it into the call site. Per call the adapter parks the alias in a thread-local slot for the few instructions between itself and the stub. The stub is unchanged: it still asks `SymbolicCall.route` for its route by its declaration's ID, so the executed shim code and its route IDs are the generated ones, and H3's count-key fixture keeps its meaning.

H3's count-key fixture (`crates/decaf-hotspot/tools/shimgen/test.py`) fails on `hotspot` at the moment, with or without this branch. It fails in its own recording phase, before it reaches any bridge. H6's rewrite guards the fixture's own reflective calls on its generated shims (`getAnnotation`, `getDeclaredField("STABLE").getLong(null)`) and denies them, which reaches `Bridge.refuse` from a recording transport that has no such method. On untouched `origin/hotspot` the recording run fails with `NoSuchMethodError: 'decaf.rt.Refused decaf.rt.Bridge.refuse(java.lang.String)'`. The bridge's own fixture covers the adapter's count key against the real bridge: a static inherited call is counted once under its symbolic owner and not under the declaration's.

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

## H4: the interpreter's model session

The state's backend holds H4's `HostSession`. It owns the host and keeps the interpreter's heap, class state and clocks alive across native calls, so a model can keep state from one call to the next: a config builder's heap, a recipe serializer's typed allocation. A native enters the session for its call. Nothing is built per call.

The contract is at the top of [host-context.md](host-context.md). What the bridge does with it:

- **Binding.** Every route binds into H4's model table when the session opens: a static member as `Static`, a constructor as `Constructor`, a method on an interface as `Interface`, any other method as `Virtual`, a field as its read. A route with an interface member (a Fabric event answers `Event#register`) binds that member too, and a receiver of that kind is called through it, as the interpreter's own dispatch does. A member H4 cannot bind keeps no model route, and the model path refuses it, counted.
- **Late routes.** An alias or a linked library method binds at the next model call. The session closes, which stores its state into the host, and one opens that binds every route.
- **Arrays.** A Java array argument is imported through the session first. An element whose Java object is already collected refuses, because the session's `array` accepts whatever it is given.
- **Constructors.** A constructor that answers with the handle it initialized has that handle installed on the shim. Later calls on the same object reach the typed value.
- **Retains.** A slab insert retains through the session and a reap releases through it, once per entry.
- **Tick boundaries.** `bridge::collection_point()` stores the session's state and lets the interpreter collect. Call it between ticks, when no native is running. Uncertainty that comes only from the identity epoch resets there, so a tick boundary is where it drops. The session stores its last state when the bridge closes.
- **Callbacks.** A Java lambda crosses as a callback token, and H4's models do not run it: `fromEnum` does not call its supplier eagerly. A model that needs to run Java has no trampoline yet.

The bridge keeps two doors of its own in front of the session. A few exact operand shapes are answered by `StdHost` directly, and a receiver that is a mod object goes to the host as well, since the model would look for its class. H4's `HostSession` gained `host_mut`, which lends the host for as long as the session is borrowed. The bridge's direct paths and counting checks and H6's console hooks use the host between model calls, as `s.host()`.

One path still builds a runtime per call. To classify a jar's `@EventBusSubscriber` classes, the bridge runs the jar's own classes against the host. That runtime loads the host's stored state, so the session stores first.

What this does not yet fix: field writes have no model route, since the route table does not say which direction a field access takes. `putstatic` and `putfield` on a shim still refuse, counted, in Java.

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

The slab pins each live value in the resident model heap until its Java wrapper is collected. The reverse index uses the model's canonical key for singletons and allocation origins for identifiers, paths and present optionals. Two factory calls that create equal `Identifier`s have separate wrappers. Passing either wrapper back gives Decaf the original allocation. Other handles with uncertain identity still refuse when a live wrapper could alias the new result. A reassigned or collected slot drops its old pin. Java-origin objects that were collected refuse on return. Each Java thread remembers its last weak entry, which avoids the identity-table lock when a shim repeatedly crosses with the same live receiver.

Fabric Loader's directory getters keep their `Path` values for the loader's lifetime. The bridge uses the same lexical JDK `Path` carrier as H6 and decodes a Java path back to its path text. An unpaired UTF-16 surrogate refuses because the host stores strings as Rust UTF-8.

Host-model errors and values with no exact Java representation refuse.

## Measurements

Agentbox standard-4, release, Temurin 25. The crossing benchmark is pinned to one CPU. Each process warms every crossing with two million calls before timing two million more.

### Answered host calls, lane stubs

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

Three cuts were tried on the bridge's own share and measured against the previous binary, interleaved on one pinned CPU: reading the route by borrow instead of an `Arc` clone, a spin-then-yield session lock, and hashing the host's method log only when a call is not a repeat of the previous one. Together they moved the four calls by at most 10 ns, inside run-to-run noise. They are kept because each is correct and none is slower.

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

## Corpus checks

`tests/bridge_corpus.rs` runs three real jars on HotSpot and through the interpreter and compares them. It needs `DECAF_BRIDGE_CORPUS`: H3's lane-stub artifacts `decaf-hotspot-shims/977250daa-h2/fabric.tgz` and `neoforge.tgz` extracted into `scratch/h3/fabric` and `scratch/h3/neoforge`, the three named mod jars in `scratch/jars`, and the spike's libraries with Minecraft 26.3's `com.mojang:logging:1.7.12` in `scratch/libs`. Without the variable the tests skip.

| Jar | Compared with the interpreter |
|---|---|
| Runes 1.3.2 | All 17 registrations, in order, registry, ID and typed status |
| Collective 8.88 | The Fabric entrypoint's verdict and listener census after the Fabric stages |
| Nature's Compass 3.3.1 | Verdict, listeners and counted calls after subscriber injection and the loading stages |

The shared interpreter changes this bridge relies on are in `host_ref.rs`, `host_optional.rs`, `bootstrap_constants.rs`, `dfu_codec.rs`, `neoforge_inject.rs`, `host_call_site.rs`, `call_log.rs` and `lib.rs` under `crates/horizon-native-java/src`, with the same changes vendored under `mod/src/runtime`.

## Parity with the interpreter

H8's harness, `tools/hotspot_parity.py`, runs 70 corpus jars on both runtimes and compares them. Each figure is one run on agentbox standard-4. Since H5b merged, the 30 NeoForge jars are loaded by the NeoForge loader and compared with the interpreter's NeoForge census. Before that they were loaded as Fabric mods, which is not a like-for-like comparison, so the groups are given separately.

| Group | Jars | MATCH | UNVERIFIED | WORSE | NOT_REACHED | DIVERGENT | Census bug |
|---|---:|---:|---:|---:|---:|---:|---:|
| Fabric | 40 | 15 | 4 | 10 | 5 | 5 | 1 |
| NeoForge | 20 | 7 | 3 | 2 | 5 | 2 | 1 |
| NeoForge libraries ("oracle") | 10 | 0 | 1 | 1 | 2 | 6 | 0 |
| All | 70 | 22 | 8 | 13 | 12 | 13 | 2 |

No jar failed as a process. `HOTSPOT_UNVERIFIED` means HotSpot got further than the interpreter or records counts the interpreter does not; `HOTSPOT_WORSE` means the interpreter got further.

H8's published scoreboard ([parity.md](parity.md)) is the comparison point. It ran the same 70 jars three times per runtime on base `59adfeb24`:

| Grade | Base `59adfeb24` | This branch |
|---|---:|---:|
| MATCH | 22 | 22 |
| HOTSPOT_UNVERIFIED | 9 | 8 |
| HOTSPOT_WORSE | 10 | 13 |
| NOT_REACHED | 14 | 12 |
| DIVERGENT | 13 | 13 |
| INTERPRETER_CENSUS_BUG | 2 | 2 |
| PROCESS_FAILURE | 0 | 0 |

Against that base the same number of jars match, 22, but not the same jars. Six came to match. On Fabric they are CrashAssistant, locator-heads, servux and takeitout. On NeoForge they are ImmediatelyFast, whose subscriber phase HotSpot now reports, and fancymenu, whose object listeners now register. Six stopped matching, and five of them for reasons outside this bridge. HotSpot's Fabric loader finds no entrypoint for combat-hitbox or midnightlib (H5a). The sandbox counts a file write in sound-physics-remastered (H6). The NeoForge loader now runs the constructors of the libraries GlitchCore and Balm, so each runtime refuses them at a different point (H5b). The sixth is this bridge's rule on counted placeholders, described below: shogi on Fabric ran hollow with the base bridge and is refused now.

The Fabric group is the same, jar for jar, as on the board taken before H5b merged, so the NeoForge port changed none of its grades.

The three jars this work was aimed at:

| Jar | Before | Now |
|---|---|---|
| Runes 1.3.2 | Stopped on an "ambiguous" `Identifier` after 3 of 17 registrations | All 17 registrations, in the interpreter's order. Its BundleAPI entrypoint still stops at a counted placeholder (below) |
| Collective 8.88 | Stopped on an "ambiguous" `Path` | `ran-hollow` on both. The same eight event kinds the interpreter has after the Fabric stages. The interpreter census also injects the jar's NeoForge subscribers, which HotSpot's driver does not run, and the harness grades that a census bug |
| Nature's Compass 3.3.1 | Stopped on the opaque `PermissionTypes.BOOLEAN` | `ran-hollow` on both, as a NeoForge load. The same three listeners. Every count HotSpot makes is the interpreter's |

The named blockers are gone. `Path#getFileSystem` no longer crosses, since a `Path` is the JDK's own object: 11 jars stopped there. `FabricLoader#getModContainer` crosses as `Optional`: two jars. `FMLEnvironment#getDist` crosses as the enum constant: 16 jars. `IEventBus#register(Object)` recognises a mod object: fancymenu's NeoForge jar registers its subscriptions and matches. `Component#translatable(String, Object[])` imports its array.

What still stops a jar on the bridge's side, and why:

- **A counted answer that is a modelled placeholder** is refused, not handed to the mod, where the interpreter goes on with it. Nine jars: Runes (`ContainerComponentManipulators#ALL_MANIPULATORS`, an empty map), armor-stand-poses, lithostitched and Bookshelf (a `Codec` constant), and BedrockSkins, Jade and shogi, each as a Fabric and as a NeoForge load (`ByteBufCodecs` factories). Each is an opaque codec or an empty collection. The interpreter answers null checks and identity for such a value through its models; on HotSpot a real object would answer them itself.

  The base bridge handed such a value to the mod as an object of its shim class, with no state of its own, and the mod went on. Refusing it costs grades against the base board. On Fabric, BedrockSkins, armor-stand-poses and shogi ran hollow on HotSpot and matched the interpreter's verdict; Runes and Jade also went further than they do now. All five are refused earlier on this bridge. The alternative is to cross a placeholder as that object and let its methods answer as an object the host never made. This bridge does not.
- **An object the interpreter's model made has no class on the JVM to carry it.** Two shapes, two jars. Curios' `ModConfigSpec$Builder#configure` answers an `ImmutablePair`, which the config model allocates from a library class. Jade's `enqueueWork` answers a handle for the queued work, which the mod is to receive as a `CompletableFuture`. Both refuse, counted.

The rest of the board belongs to other workstreams, and is listed here so nobody has to rediscover it:

- Nine Fabric jars stop with "no entrypoint": H5a's dependency resolution, where the interpreter census runs the jar on its own.
- Five NeoForge loads stop first on a library class that is missing: moreculling, Biomes O' Plenty, Visual Workbench and Waystones name one, and Collective 8.8.2 names a Forge class, which the harness grades a census bug.
- Seven jars record H6's sandbox refusing a file write or open, on HotSpot only, since the interpreter has no sandbox: clientsort, PatPat, e4mc, sound-physics-remastered and Xaero's two.
- The NeoForge libraries fail in their own constructors or in a dependency's: Balm and PuzzlesLib on a null `Registry`, GlitchCore, TerraBlender and e4mc in an initializer. This is the loader surface H5b is building.
- The rest are the subscriber injection HotSpot does not run, and counts that differ because the real JDK answers calls the interpreter counts.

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
