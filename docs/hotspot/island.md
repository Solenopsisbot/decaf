# Game-class islands (I1)

An **island** is a small set of value-type game classes (shapes, vectors, directions, NBT) that Decaf
runs from their **original bodies**, read at launch from the player's own game jar, tweaked with the
pack's class tweakers and woven with the pack's selected Mixins. World-owning classes stay on shims.
It is the README's "component swap" note made concrete: Mojang code is never committed or shipped.
It is read from the player's jar at launch, checked against a pinned SHA-256, and anything derived
from it (woven bytes) stays on the player's machine.

I1 builds the infrastructure and decides the island's **health** for a launch. **I1 changes no answer
a mod gets**: no mod call reaches the island yet. I2 switches P9's shape gate to answer from the island
while it is OPEN ([I2 seam](#the-i2-seam), [what I2 landed](#i2-shape-answers-from-the-island)). A
launch builds an island only when it declares the player's game jar (`--fabric-game-jar`); without
one it counts what P9 counts.

Code: `java/decaf/rt/island/` (`Island`, `IslandSet`, `IslandLoader`, `EdgeScan`, `ClassShapes`,
`GameJar`, `IslandTweaks`), with island mode in `java/decaf/rt/mixin/` (`Weaving`, `impl/MixinWeaver`,
`impl/Configs`, `impl/Service`, `impl/AppliedTrail`). Data: `data/island/shapes-26.3.txt`. Tests:
`tests/island/` (the 198-jar check, Java only, on the player's machine) and `tests/island.rs`.

The measurements behind it are S1 (shapes, `hj-scratch/s1-shapes-real/REPORT.md`) and S2 (NBT,
`hj-scratch/s2-nbt-real/REPORT.md`), both EXACT against a real Fabric 0.20.1 launch of the 198-jar pack.

## The declaration

An island is data, not code: `data/island/<name>.txt`, header `# decaf island 1`. The file's own
comments document each line kind:

| Line | Meaning |
|---|---|
| `island`, `version`, `game-jar-sha256`, `bundler-entry` | the island's name, and the one jar it accepts: the inner server jar of the vanilla bundler, by SHA-256 |
| `library <path> <sha256>` | a library of the game inside the bundler: the island takes a class of it from there when the launch's class path has no such class (`ExtraCodecs`' initializer uses authlib, which Decaf's class path leaves out) |
| `class <name>` | an island class: jar bytes, then every class tweaker, then the Mixin weaver |
| `slice <class> <method>...` | a world-owning class reached only through these static helpers: their bodies are copied, every other static method is a counted stub, no initializer |
| `identity <class> <member>` | a slice member modelled as "return the first argument" |
| `edge <class>` | a **game edge** (S2's EDGE-GAME): a game class whose state is the launch's (bootstrap state, the loader, the hardware). It keeps its real signatures, but its initializer and every body abort and count |
| `singleton <class>` | an island class that must be the JVM's one copy (S2's registry rule: an interned key must be `==` to the world's). A private island loader can't give that, so the island stays CLOSED |

Names are exact (no prefixes), so nothing is defined from the jar by accident. `tests/island.rs`
checks every name against `data/server-26.3-entries.txt` and the pin against the index's jar. The
format covers both measured families: shapes (93 classes, island 1) and S2's NBT closure (249
classes, its game edges `Language`, `CrashReport`, `SharedConstants`, the `Util` slice, and the
key-layer singletons `Identifier`, `ResourceKey`, `Registries`).

## Where the classes live

**Not in the mod loader.** The shims sit on the JVM class path, and the host loads `Direction`,
`AABB`, `Vec3` and `VoxelShape` there before any mod. A second class with one of those names in the
mod loader breaks the JVM's loader constraints (JVMS §5.3.4) the first time a mod links against a
shim signature that names it. Measured on JDK 25.0.5: a mod calling `BlockShim.take(Dir)` gets
`LinkageError: loader constraint violation when resolving method`, and a mod overriding a method that
returns `Dir` gets `loader … wants to load class Dir. A different class with the same name was
previously loaded by 'app'`. S1 never hit this because its neighbours were hollow, member-less classes.

So `IslandLoader` is a sibling of the mod loader with the same parent. It defines, one class per name:

| Source | What |
|---|---|
| JAR | an island class: tweaked, woven, and with any handler edges replaced |
| SLICE | `ClassShapes.slice` |
| EDGE-GAME | a declared game edge: real signatures, aborting bodies |
| MOD | a mod class island code reaches, woven (it must link against island types) |
| EDGE | a mod class the edge scan marked: real signatures, aborting bodies |
| EDGE uncertain | an island, slice or mod class whose weave is uncertain ([below](#an-uncertain-weave)): the same stub |
| NEIGHBOUR | a game class outside the declaration: real signatures, aborting bodies |
| LIBRARY | a class of a declared game library the launch's class path lacks, from the player's bundler, as it is |
| GENERATED | a class Mixin generates |
| HOLLOW | harness only: a link-only stand-in for a game class outside the island (a launch has the shim) |

Everything else is parent-first. Mixin's own bytes, ownership answers and resources come from the
launch's weaver. Woven or mod bytes that name Decaf's runtime are refused, as `ModClassLoader` refuses them.

## Building an island

```java
Island island = Island.prepare(set, gameJar, cacheDir, resolverClassPath, tweakers);
island.bind(modBytes, parentLoader, hollow);
Weaving weaving = Weaving.open(loader, owners, side, rows, island.names(), island.tweakedBytes());
weaving.start();
island.build(weaving, auditRows, declared);
island.status(); island.reasons(); island.key(); island.loader();
```

- `prepare` locates the jar (a bundler is opened through `META-INF/versions.list` and its inner jar
  copied once into the cache dir, by hash). It also reads every class tweaker with **Fabric
  Loader's own classtweaker**, which is loaded in isolation from the pinned resolver class path
  (fabric-loader 0.20.1, SHA-256 checked), so the tweaks are exact by construction.
- `Weaving.open(…, names, bytes)` opens the launch's one Mixin weaver in island mode. `Configs`
  keeps game-target Mixins whose target is an island class, as it keeps mod targets. Mixin's
  service reads the island's tweaked bytes for those names. `readSelection` treats island
  classes as mod-owned. Without an island nothing changes: the four-argument `open` is the old path.
- `build` weaves every island class, checks the rules, runs the edge scan and decides the status.
  `declared` is what the launch declares (below). A null `declared` closes the island.

## Health

One status per launch. **OPEN** only when every rule holds:

1. The jar's SHA-256 is the pinned one.
2. Every declared class tweaker was read (the full set, in Fabric's mod order).
3. The weaver opened in island mode, and every island class wove. Any failure to weave closes the
   island, never the launch: the weaver reports a failed transformation as `Refused`, an `Error`.
4. Every selected Mixin on an island class **was applied**. This is read from
   `AppliedTrail`, a Mixin extension: the target context's mixins minus the ones it suppressed.
   Mixin's own records can't answer this. `ClassInfo#getAppliedMixins` is filled on the
   *mixin's* `ClassInfo`, the audit trail's `onApply` fires before anything is applied, and a
   non-`required` Mixin that fails is suppressed silently. Mixin drops a Mixin that fails while the
   target context is made (a missing shadow) from the context itself. One that fails in a later
   pass (an `@Inject` refused in the pre-inject pass) stays in the context's mixins, with its main-pass
   members already merged, so only the subtraction of the suppressed failures shows it. None was left out of the weave, no
   island class is in the weaver's uncertain set. A class whose selection is uncertain
   (`Weaving.selectionUncertain`: a config plugin's decision about it is not known) is left out of the
   island instead, with its subtypes: a call that runs it counts, and the island is at most PARTIAL.
   All of them uncertain closes it.
5. **The weave is Decaf's declared selection** (S2 rule 1). `Island.Declared.selection` gives, per
   island class, the Mixins Decaf's own selected-Mixin computation weaves into it
   (`HostContext::mixin_selection`: linked Mixins and the plugins' real decisions included; no
   answer before those are known). The applied set must equal it, class by
   class, in both directions. S2 found a hand-made set that missed a Mixin while every value
   still matched, so the set is never written by hand.
6. **Plugin state is declared** (S2 rule 2). If an island Mixin's config has a plugin, its
   `onLoad` may read config files that change what the Mixins do (packetfixer's quota). The
   declared config files' hashes go into the key. Undeclared inputs close the island.
7. No island class is a `singleton` (a private loader can't be the JVM's one copy).
8. No island class's own initializer reaches an edge (it could never initialize).
9. **Neighbour rule:** no selected Mixin may change a slice member, an identity member, or a
   member of a neighbour class (outside the island, not a game edge) that island code
   references. The island runs the slice's copied body, the identity model, or the
   neighbour's unwoven answer for them.

Edges don't close the island: reaching one aborts the call and counts it, which is never a wrong
answer.

## Edges

`EdgeScan` runs before anything executes:

- **Class pass** (S1 rule 4c). The roots are the mod classes that woven island classes reference
  (game code never names a mod class, so every such reference comes from a Mixin). A mod class
  is clean when its `<clinit>`, followed through its own methods and lambdas, references only
  the JDK, island classes, libraries and clean mod classes, and makes no effectful call. This is
  computed as a least fixed point over the whole initializer-reference closure, so a cycle with
  an outside reference is unclean all the way round. The reached classes that aren't clean are
  EDGE classes.
  An initializer that touches JVM state the sandbox models is unclean too
  ([below](#jvm-state-the-sandbox-models)).
- **Handler pass** (S2's extension). Every method Mixin merged into a woven island class
  (`@MixinMerged`) is walked at method level through the mod methods it calls and the lambdas it
  creates. A handler whose reach leaves the island becomes a **handler edge**, and its body
  aborts and counts. Leaving means any of:
  - an effectful JDK call (files, network, processes, threads, the environment);
  - JVM state the sandbox models, guards, counts or refuses;
  - a library call that is handed a URI, URL, File or Path;
  - the loader;
  - a game class outside the island;
  - a mod class's **mutable static**. The island defines its own copy of a mod class, so a static
    the mod sets at run time (a plugin's `onLoad`, mcwifipnp's `UUIDFixer.enabled`) only has its
    default value there.

On the 198 pack (shapes island):

- EDGE classes: `CreativeCore`, `CarpetSettings`, carpet's `BlockRotator$CactusDispenserBehaviour`,
  three creativecore classes whose initializers reach client or world classes, creativecore's
  `CreativeHackery` (`Unsafe.getUnsafe`, which H6 refuses) and mcwifipnp's
  `UUIDFixer$PolicyHolder` (`GsonBuilder.create`, which H6 models).
- Handler edges:
  - carpet's `DirectionMixin` `getYaw`/`getPitch` redirects;
  - mcwifipnp's `detour_createOfflinePlayerUUID` (files and a URL);
  - packetfixer's two `NbtAccounterMixin` handlers (the plugin-filled `Config` statics);
  - modernfix's `decoratedId` overwrite (which reaches `Identifier`).

The scan over-approximates: marking more aborts more calls, and never makes an answer wrong.

## The launch key

`Island.key()` is the SHA-256 of `keyText()`, which has one fact per line:

- the declaration digest and the jar hash;
- the tweaker set and Fabric Loader's hashes;
- the weaver's libraries;
- the selected Mixins per island class, with their compatibility levels;
- the edges and handler edges;
- the launch's own key (`Declared.launchKey`: mod jars, flags, environment);
- the plugins (with class hashes) and the declared config inputs;
- the status.

By the declared-launch principle it extends the launch's cache key. Change any part and you get
another key, and nothing cached under one key is ever served under another. Woven bytes aren't
hashed into the key: Mixin's session id makes them differ between identical launches.

## Tests

`tests/island/` (README there) runs the island on the 198-jar pack through these production
classes, on the player's machine only. Its game JVMs run under `unshare -rn` with an empty
environment, Decaf's lowmem flags and the same tmpdir. Results on the 198 pack:

- The real-Fabric reference is `ref.sh`, with the same oracle, JDK, flags and declared config
  files. Two launches gave byte-identical output.
- Island vs reference:
  - values: 3927 identical, 324 COUNTED, 0 different. The counted lines are creativecore's own
    shape factory and the joins of its results (`CreativeHackery` is an edge since the review's
    P1-4; 26 before). No host call makes such a shape;
  - structural fingerprint of all 93 island classes: identical;
  - Mixins merged per island class, read from Mixin's export on both sides: 93 of 93 identical.
- Status **CLOSED**, by the neighbour rule only. Nine Mixins on eight neighbour classes that
  island code references: ListTag, CompoundTag$1, VarInt, VarLong, ByteBufCodecs$37,
  Identifier, RegistryFriendlyByteBuf and Entity. Every other rule holds.
- `controls.sh`: I1's eleven negative controls:
  - no Mixins, no lithium shapes, no creativecore;
  - one tweaker unread, a bad jar, undeclared config inputs;
  - a Mixin suppressed while its context is made, the same Mixin failing a required config
    (the weaver throws `Refused`), a Mixin suppressed in the pre-inject pass after a partial weave;
  - a singleton, and an edge an initializer needs.

  Each closes the island for its own reason, under its own key. Each rule was revert-proved: with
  the rule's code reverted, `controls.sh` (or `IslandSelfTest`, for the rules the pack never
  exercises) fails.

`tests/island.rs` (no jar needed) checks the declaration against the jar index, compiles the
island package with the runtime, and runs `IslandSelfTest` on synthetic classes: the declaration
parser, the edge passes (the cycle case, initializer effects, the handler pass's statics, effects,
mod calls and game classes) and the edge shapes.

## The I2 seam

### Against P9's gate (`hotspot-w1220-p9` at 9d86768a1)

P9 counts every shape answer a selected Mixin may change. Its gate sits in
`horizon-native-java/src/voxel_shape_gate.rs` and is asked at five places:

| Place | Path | Asks |
|---|---|---|
| `HostSession::dispatch` (hotspot_api.rs) | every bridged host call | `is_shape_call(m) && shape_answer_blocked(m)` before the answer, then the backstop: a host `VoxelShape` handed out uncounted while `shape_geometry_blocked()` is counted |
| `HostContext::shape_answer_open` / `shape_boxes` | bridge paths that skip `dispatch` (varargs `Shapes.or`, `forAllBoxes`) | `!shape_answer_blocked(m)` |
| `Runtime::invoke_host_static`, `host_static_field`, `invoke_host_instance` (lib.rs) | host calls the runtime makes for bytecode it runs itself | `host_shape_call_blocked(r, receiver)`: `shape_answer_blocked` for a shape call, `block_shape_query_blocked` for an inherited `getShape` on a jar block |
| the older `getShape` / `getCollisionShape` answers (lib.rs) | `BlockBehaviour` / `BlockStateBase` | `block_shape_query_blocked(starts)` |

The gate's surface is the island's. `SHAPE_GEOMETRY_CLASSES` covers the 21 geometry classes of
`world/phys/shapes` plus `AABB`, and all 22 are `class` lines here, as is `Direction$Axis`. The
`Block` helpers `box`/`cube`/`column` are the `Block` slice. `Util.make` and `Util.pauseInIde`
(`UTIL_CALLEES`) are the `Util` slice and its identity. The gate and the island read the same
selection: the gate reads `selected_mixins_targeting`, whose index follows the plugins' decisions
once the launch hands them over, and `Island.Declared.selection` the same index through
`mixin_selection` (rule 5). So "blocked" means exactly "a Mixin the island weaves may change this answer", and an
OPEN island has those Mixins applied, as real Fabric would.

**The change I2 makes.** Turn the gate's yes/no into a route, decided in one place
(`voxel_shape_gate`) and taken at all five sites:

```
enum ShapeRoute { Model, Island, Count }
fn shape_route(&self, m, receiver) -> ShapeRoute
  not blocked                                   -> Model  (P9's exact port, unchanged)
  blocked, island OPEN, every class the rule
    names is an island class or slice member    -> Island
  otherwise                                     -> Count  (as today)
```

- `shape_answer_blocked` and `shape_geometry_blocked` can route to Island. Every class they ask
  about is in the island.
- `block_shape_query_blocked` can route to Island only when the geometry rule alone blocks it.
  Then the answer is the island's `Shapes.block()` / `Shapes.empty()` (lithium's
  `VoxelShapeSimpleCube`). A Mixin on the block's chain, `BlockStateBase` or `BlockState` (Kiwi's
  `BlockStateMixin`) stays Count, because those classes are world-owning and never in an island.
- The `dispatch` backstop exempts island values only. A host `VoxelShape` model handed out while
  the geometry rule is closed is still counted.

**Island values.** An Island answer is a JVM object defined by `Island.loader()`, not a host
handle. The host keeps it as a new handle kind (a global ref to the island object), and every call
with an island receiver or operand goes to the island, whatever the route says. The calls go
through JNI in decaf-hotspot's bridge, which has the env. Two kinds of value cross:

- **Plain values** (`AABB`, `Vec3`, the `Direction` enums) carry no identity and convert both
  ways: six doubles, three doubles, an ordinal. A host `AABB` passed to an island call becomes an
  island `AABB`, and the other way.
- **`VoxelShape`s** don't convert. Their class is the answer: lithium's `VoxelShapeSimpleCube`
  stands in for `Shapes.BLOCK`. While the geometry rule blocks, the backstop already counts every
  host-model shape, so the only host shapes that can reach an island call come from before the
  island reported. Such a call is Count.

`AABB`'s own members route by their own question (`AABB`, `Direction$Axis`), so with only
shape-package Mixins they stay Model. The island values they meet are converted, which is why the
plain-value conversion is part of I2 and not an option.

**Status into the host.** `Island.build` runs in the JVM after Mixin selection and before any mod
entrypoint, from the launch's weaver (`Weaving.open(…, island, islandBytes)`). It reports the
status, the key and the island's class names once, through a new `Boundary` native, into the
`Runtime`. Until that report arrives, and in the interpreter (which has no island and refuses
Mixin packs anyway), the route is never Island. The key joins the launch and rewrite-cache key
(declared-launch principle).

**Failures during an Island call are counts, never fallbacks.** These all abort the call and
record `unknown_host_call(m)`, exactly as Count does: `IslandEdge` (or `NoClassDefFoundError`
with it in the cause chain), `IslandCounted` from a slice stub, and a `LinkageError` from a
neighbour the island can't link. The model is never asked instead, because under a blocking
Mixin it is the wrong answer.

**On the 198 pack this opens nothing yet** (I1's view; superseded by the per-entry rule in
[I2](#i2-shape-answers-from-the-island), which opens all 509 entries there). lithium blocks the geometry rule there, and the island
is CLOSED by the neighbour rule (section [Tests](#tests)). The nine neighbours are referenced from
`ByteBufCodecs`, `CompoundTag`, `ExtraCodecs$TagOrElementLocation`, `LpVec3` and `Direction`. That
is the NBT and network part of S1's closure, plus `Direction`'s `Entity` helpers, not the shape
package. Whether a gated shape call can reach one is a method-level question that I1 doesn't
answer: its neighbour rule is per island. An I2 rule evaluated per entry point would answer it,
taking the method-level reach of the gated calls (walked as the handler pass walks) instead of
the whole island. That could open shape answers on this pack without growing the island. It is a
rule change and needs its own revert proof. The other route is to grow the island (below).

### Generally

- **Status and key.** `Island.status()`, `reasons()` and `key()` (reported into the host as above).
- **The island's classes are not the mods'.** Island classes live in `Island.loader()`, a private
  loader. A mod passes shim instances (`VoxelShape` from the shim surface), and island code works
  on island instances. So I2 answers *host calls* from the island: a shim native that P9's gate
  routes to the island converts its arguments into island values, calls island code, and converts
  the result back. The other way would be to define the island-name shims themselves in a
  custom shim-level loader (so that one class per name holds JVM-wide). That's also what S2's
  registry rule needs for the key layer (`singleton`). It is a shim-loading change, not an
  island one.
- **Per-call counting at the boundary.** A call that reaches an edge throws `IslandEdge` (or,
  once its class is erroneous, `NoClassDefFoundError: Could not initialize class` with the
  `IslandEdge` in the cause chain). A slice's counted stub throws `IslandCounted`. A `LinkageError`
  from island code reaching a neighbour it can't link is also an abort. Each of these must abort
  the mod's call and count it, never fall back to a guess.
- **The sandbox.** In a launch, mod classes the island defines and woven island code must go
  through the H6 rewrites as `ModClassLoader`'s classes do. I1 defines them unrewritten (no live
  call reaches them).
- **The declared selection.** In a launch, `Declared.selection` comes from the host's
  `HostContext::mixin_selection` for every island class. `plugins` comes from the
  weaver's config documents, `configInputs` from the launch's declared `--fabric-config` files,
  and `launchKey` from the launch's own key.
- **Mutable statics in handlers.** Calls that go through a handler edge abort. A finer I2 could read
  the mod's live static at call time (S2: `UUIDFixer.enabled` flips at run time).
- **The neighbour rule on the 198 pack.** Island 1 alone stays CLOSED there. Growing the island
  by S2's NBT closure absorbs ListTag, CompoundTag$1, VarInt, VarLong and ByteBufCodecs$37.
  Declaring the registry value layer (`RegistryFriendlyByteBuf`) a game edge takes care of
  that one. That leaves Identifier (a `singleton` key class, so it needs the shim-level
  placement above) and Entity (cardinal-components' `MixinEntity`, which may touch any member).
- **TOCTOU.** From a bundler, the inner jar is copied into the cache dir, and that copy is hashed and
  read. A directly given inner jar is hashed and then opened in place, so a file swapped between the
  two would be read unverified. I2 should copy it into the cache as for a bundler (I1 serves no
  answer from it).

## I2: shape answers from the island

I2 makes the seam above real, on the host and bridge side, and replaces I1's per-island neighbour
rule with a per-entry rule that opens the shape entries on the 198-jar pack. Code:
`horizon-native-java/src/voxel_shape_gate.rs` (the route, the report, value conversion),
`decaf-hotspot/src/bridge/island.rs` (the door), `java/decaf/rt/island/` (`EntryReach`,
`Confinement`, `IslandCalls`). Measurements and history:
`hj-scratch/i2-island-shapes/REPORT.md`.

### The route

`Runtime::shape_route(m, receiver, args)` is the one decision, taken at all five sites:

- a call with an island object among its operands that is not a shape call: **Count**;
- a shape call P9's gate leaves open, with no island operand: **Model** (P9's port, unchanged);
- otherwise **Island** only when the host holds a report with status OPEN or PARTIAL, the call's
  entry (`owner.name descriptor`; `Block`'s helpers through a vanilla subclass name `Block`) is one
  the per-entry rule opened, no selected Mixin touches the helpers on the chain between the
  symbolic owner and `Block`, and every operand converts (below); else **Count**.

Only the bridge can take the Island route. `HostSession::dispatch`, `shape_boxes`,
`shape_answer_open` and the runtime's three host-call sites all treat
anything but Model as Count, so an Island route that reaches them counts. The bridge handles the
varargs `Shapes.or(a, b...)` itself, because only it can read the mod's array: `State::shape_union`
asks the route with the array's elements as operands and, on Island, makes the call
(`State::island_union`, "The door" below). The older `getShape`/`getCollisionShape` answers
(`block_shape_query_blocked`) never route to the island.

### The report

`IslandCalls.publish(island)` installs the island for the door and records its status, key,
classes and open entries in the host once, through `Bridge.islandReport`
(`StdHost::set_island_report` refuses a second report). Without a report every blocked shape call
counts. A launch publishes once it declares the game jar (below).

### Launch integration

A launch declares the player's game jar with `--fabric-game-jar PATH`: the vanilla 26.3 server
bundler (`server.jar`) or its inner jar. `FabricConfig` reads and hashes it once. Its path, size
and SHA-256 go in the report (`fabric_game_jar`), and its size and SHA-256 go in the launch's
cache key (`FabricConfig::cache_key`, which keys `FabricClassLoader`'s rewrite cache). The path
is left out of the key: no answer depends on where the file lies, and `GameJar.open` hashes the
inner jar again after copying it out of the bundler, against the declaration's pin. Only a server
launch builds an island. A client launch runs the client jar, whose classes nothing has compared,
so its report says CLOSED with that reason, and its shape calls count as without an island.

The steps (`decaf-hotspot/src/loader/island.rs`, `java/decaf/rt/island/LaunchIsland.java`):

1. `loader::island::declare`, before `Entrypoints.open`, hands over the declaration
   (`data/island/shapes-26.3.txt`), the jar, the player's cache directory
   (`DECAF_CACHE_DIR/island`, else `~/.cache/decaf/hotspot/island`), the resolver class path
   (`DECAF_FABRIC_RESOLVER_CP`, Fabric's own class-tweaker reader), the declared config files
   (`config/NAME` and SHA-256) and the config key. A launch without a jar resets instead.
2. `FabricClassLoader` calls `LaunchIsland.prepare` before it opens Mixin. That runs
   `Island.prepare` with every class tweaker the launch's jars declare, in jar order (the order
   `Tweaks.read` merges them in). It binds the island to the loader: mod classes come from the
   launch's own jars, and the parent is the loader's parent. Mixin then opens in island mode, so
   the weaver keeps the selected Mixins on island classes (with the I1 review's P2-1
   bookkeeping) and reads their tweaked jar bytes.
3. `Entrypoints.open` calls `LaunchIsland.build` after the weaver's config selection (plugins
   included) and before entrypoint slot 0. `Island.build` gets the weaver's audit rows and
   `Declared`. That holds:
   - the selection: Decaf's own `HostContext::mixin_selection` per island class, through
     `Bridge.islandSelection` (after `Counted.decided` handed the plugins' decisions over), so the weaver's applied set is checked against Decaf's computation,
     not a hand list;
   - each selected Mixin's config plugin (`Weaving.plugins`, null when unknown, which closes);
   - the declared config files;
   - the launch key: config key, side, and every class-path jar by content, in order;
   - the mod files: every class and text resource of every class-path jar (`PackFiles`). Fabric
     puts each selected nested jar on the class path itself, so nested jars are not opened again.
4. `IslandCalls.publish` then records status, key, classes and open entries in the host. The
   report's `island` says what happened: status, key, classes, open entries, prepare and build
   time, reasons, and the island's own report lines.

Nothing here refuses a launch. A missing cache directory, an unreadable or wrong jar, a missing
tweaker, a build failure: each closes the island with its reason, and every shape call counts as
P9 counts it. The finished island is stored on the player's machine and nowhere else, and a later
start with the same inputs uses it instead of weaving again ("The stored island" below).

**On the 198-jar pack in a real launch the island is CLOSED** (I2 round 2, cytonic CLI launch).
The build runs (about 17 s per server start), but the weaver reports that Mixin selection ran a
counted call. Several config plugins' classes load during selection with state that only a
plugin set (`pluginExact` does not hold: nochatreports, neruina, distanthorizons, fancymenu and
others). Mod code also calls Mixin internals during selection (`MixinService.getService`,
`MixinEnvironment.getActiveTransformer`, `Mixins.registerErrorHandlerClass`), and those calls
count. `MixinWeaver.start` then marks every target of every kept Mixin uncertain, and the island
closes on that reason and on each island class in the uncertain set. The Java-only harness
(`tests/island/run.sh`) has no counting host, so it opens there. Opening the island in a real
launch needs the selection rule narrowed to the plugins whose state is uncertain (lane M1;
`docs/hotspot/mixin.md`'s plugin-state rule already attributes state by jar).

A second reason stands behind that one: `Bridge.islandSelection` leaves out 18 Mixins the weaver
applies (lithium's, c2me's, packetfixer's), because the host's index does not follow the config
plugins' decisions yet. Lane M1 also covers this. With both rules switched off in a throwaway runtime, and
the three classes M1 may leave uncertain marked so, the same launch opens: PARTIAL, 509 of 509
entries, and no counted shape call is left (220 without the island; 8 before round 5 routed the varargs
`Shapes.or`). Those 8 were one call in each of eight mods. With it answered they run on: 2429 more
registrations, none lost, and Macaw's bridges and roofs finish their entrypoints. The other six
(AdventureZ, CobbleFurnies, Waystones, Macaw's stairs, furniture and windows) stop at the next thing
Decaf does not know, mostly a block's `stateDefinition`. The launch's total count rises with the code
that now runs (3923 to 18250, chiefly block state and `Vec3` calls). "What an open island costs" below has its start-up cost.

### What a closed island costs (I2 round 3)

Round 2 measured three costs of a CLOSED island against a launch without one: about 17 s of build
per server start, about 590 fewer warm rewrite-cache hits, and 10 more counted loads. Round 3
removes them as follows.

**The shim is no island target** (`MixinWeaver.shimOfIsland`). Island mode keys the weaver's
uncertain set and its kept targets by binary name. The island's copy of a class and the launch's
parent shim share that name. Nothing in the launch's own loader ever sees the island's copy:
`FabricClassLoader` loads only the shim, which no Mixin weaves in either mode (I1 review P2-1;
without an island those Mixins are left out, and the shim is just as unwoven). So:

- `keptTargets()` leaves island game classes out. H6 reads the shim's plain bytes, so a mod class
  that names `Direction` was never weave-dependent through it, and its rewrite may be cached
  again. No real dependency is hidden: island weaves never publish woven bytes to `ClassInputs`
  (only the launch's `ModClassLoader` does), so no rewrite ever read them.
- A shim load (`loaded`), and a shim already loaded when selection marks targets uncertain, no
  longer counts for an island class. That count was about the island copy's Mixins, and the
  shim's own missing weave still has the bookkeeping it has without an island (`gameTarget`:
  `filteredGame`, `GameMixins.Missing`, `markTargeted`). The island still reads
  `uncertain(name)` for its own copy and closes on it.

**A build stops at its first closing reason.** `Island.build` runs the edge scan, the pack pass
and the per-entry rule only while no reason is recorded. Any reason other than the neighbour rule's
closes the island whatever follows, so those passes (about 15 s on the 198) only added reasons to
an island that was closed already. A closed island's report now lists only the reasons found
before the passes were skipped.

After the build nothing is woven or generated any more (`IslandLoader.seal`): a weave runs mod code
that may need the host, and an island call runs inside a host call.

**Caches** (`LaunchIsland`, "Caches"; in the player's island cache only. Only the stored island,
next section, holds class bytes):

- **The outcome cache** (`outcomes/<key>.json`). Its key is known before Mixin opens: the launch
  key (config key, side, the JVM and its options, Decaf's runtime jar and host binary by content,
  every mod jar by content, in order, and the parent key), the declaration and the resolver class path. When the
  last build with that key closed, the launch opens Mixin **without island mode**, exactly as a
  launch without an island, and builds nothing. A warm start of a closed island is then the base
  launch plus one small file read and the key's file hashes. A stale CLOSED can only keep the
  island shut, which is always honest, and any changed input is another key. An OPEN or PARTIAL
  outcome is never taken from this cache.
- **The entry cache** (`entries/<key>.txt`, `Island.entryCache`). It holds what the pack pass and
  the per-entry rule decided, by a key over everything they read (`Island.entryKey`): the launch
  key, the declaration, the game jar, tweaks, layout, the selection, every woven island class and
  every reached mod class by content, the uncertain classes, the parent key, the audit rows, the edge scan's answer, plugins and config inputs. It helps
  a build only the stored island could not serve.
- **The key's file hashes** (`Bridge.fileSha256s`, `loader::island::file_sha256s`). The key
  covers about 730 MB of jars on the 198. The host hashes them on up to four threads. Files over
  1 MiB go through its existing digest memo (`file_digest.rs`: reused only while the identity
  stamp and both 64 KiB ends match), in `<island cache>/digests`. Smaller files, and Fabric's
  per-launch copies of nested jars, are hashed every start.

Measured on the 198 (cytonic, paired and interleaved server starts, `--fabric-game-jar` against
the base without I2): a warm start of a closed island differs by -0.29 s on average (10 pairs,
standard error 0.19), with the counts, registrations and, from the second warm start, the
rewrite-cache hits of base. A cold closed start costs 0.95 s more (4 pairs, standard error 0.23).
**Not removable: the cold first start of a closed island.** Mixin's selection runs once, before
the build, and in island mode it differs from a launch without one: the island-targeting Mixins
stay selected, so plugins see more `shouldApplyMixin` calls and fewer Mixins are left to H5a.
Whether the island closes is known only after that selection. So the first start with a given
launch key still runs island mode (with the shim fixes above, and stopping at the first reason).
Every later start with the same key is the base launch, with one leftover: classes the longer
island-mode selection loads *while Mixin is still selecting* bypass the rewrite cache on that
first start, as every such load does (`ClassInputs.selecting`). On the 198 that is 53 classes,
mostly MixinSquared's. The first warm start rewrites and stores them, and every start after it
has base's hits.

### What an open island costs (I2 round 5)

Round 4 left an open island at about 16 s of extra cold start and 2 s of extra warm start.

**The stored island** (`StoredIsland`, `classes/<key>.bin` in the player's island cache, 3.8 MB on
the 198). After an OPEN or PARTIAL build the launch stores what it made: status, island key,
reasons, open and array entries, the Mixin selection it was checked against, and the exact bytes of
every class the sealed island loader would define for a name its code can resolve (516 classes),
with the names it takes from its parent. The next start with the same key:

1. finds the file by the outcome cache's key: every class-path jar by content, the game jar, the
   config files, the JVM and its options, Decaf's runtime and host, the declaration, Fabric's
   class-tweaker reader, the parent class path. When any of these is unknown (an unreadable jar, a
   runtime that is no jar, JVM options Decaf cannot name) there is no key, and nothing is stored
   or used;
2. checks the file's SHA-256 over all of it. A damaged file, another format or another key is a miss;
3. opens Mixin **without island mode**, exactly as a launch without an island;
4. after Mixin's selection, compares it with the stored one (`Selections`, below) and asks
   whether it ran a counted call. On any difference the island is CLOSED for this
   launch and the file is dropped, so the next start builds again;
5. defines the stored bytes (`StoredIsland.Loader`) and reports the same status, key and entries.

The weave checks that every selected Mixin applied. It checked that for exactly these inputs when
the island was built, so a matching key repeats nothing. A name that is neither stored, nor listed
as the parent's, nor the JDK's own aborts and counts: the loader never answers from a guess, and
the built loader treats a class that was not there when it was sealed the same way. One thing
differs from a cold start: the launch's own Mixin has not woven the island's classes, so its
internal class state is that of a launch without an island. That state is the one every closed or
undeclared launch has, and on the 198 the counts, registrations, failures and entrypoint results of
a cold and a warm start are identical. The cache keeps the newest three islands and deletes the
temporary files of writers that died.

**What the selection check compares** (`Selections`; the round-5 review's P2-1). Equal keys do not
prove an equal selection: a config plugin may decide by something no file holds, the date for
one. So the launch compares everything the build decided by Mixins with: its own classes, the slices
(`Block`, `Util`), the guard fields' classes (`SharedConstants`) and the mod classes the island
reaches. The rows hold the host's selection on each, the weaver's on the mod classes, the
Mixins left out of the weave, the uncertain marks, and one digest of every Mixin that applies on this
side with its targets (a Mixin a plugin adds anywhere decides whether the pack pass may skip its
class). The build's weaver runs in island mode and a warm start's does not, so the rows are
written to be the same in both: a Mixin that targets island classes and others is "left out" in
both, and the uncertain mark is `selectionUncertain`'s answer, which does not depend on what is
woven. All of it follows the config plugins' real decisions: Mixin asks each plugin about
every listed Mixin, woven or not. `tests/island/decision.sh` runs a real plugin that changes its mind
by the clock, about an island class and about `Block`.

**What else keeps an island out of the cache**: a file of the key whose size, time or file id changed
between its hash and the end of the build (`LaunchIsland.unchanged`; a warm start with such a file
closes the island and keeps the stored one), and a class-path directory that is not the
launch's own shim overlay, which no key covers. A failure while storing, an `OutOfMemoryError`
too, loses only the file: the island is installed and reported before that.

**The cold build.** Its two long passes now read less:

- the pack pass (writes to island state, confinement) reads the class-path jars on up to four
  threads and looks at each file's raw bytes first (`PackFilter`): only a file that contains a
  reached class's package, a guard field's name or a `putstatic` to an island or guard class is
  parsed. The filter may keep a file that does not matter, never drop one that does;
- the per-entry rule walks one node graph shared by all 509 entries instead of walking each entry
  alone (`EntryReach.Graph`). `decaf.island.checkReach=true` walks both and closes the island when
  they differ; `controls.sh` runs it.

Measured on the 198 (cytonic, interleaved server starts of the same pack, six cold rounds and ten
warm ones, against the same Decaf with the island CLOSED by today's selection rule; the open
island is the throwaway runtime with lane M1's two rules switched off):

| extra start-up, open against closed | round 4 | round 5 |
|---|---|---|
| cold, wall | +16.1 s (standard error 0.4) | +2.9 s (0.3) |
| cold, CPU | +15.9 s | +6.5 s |
| warm, wall (median of pairs) | +2.2 s | +0.06 s |
| warm, peak RSS (mean) | +21 MB | +4 MB |

The closed medians are 30.7 s cold and 19.3 s warm. The cold build takes 2.6 s (a closed one 0.35)
and storing it 0.26 s; much of the extra CPU time is the pack pass's threads and the compiler's.
On two cores only (`taskset`, three rounds each) the extra is +3.7 s cold (0.2) and +0.06 s warm. A
warm start spends about 65 ms on the key, the file and its hash.

These pairs ran on the host binary from before the varargs route, so all runs did the same mod work
and the difference is the island's own cost. With the route the eight mods above do much more, and the
same warm start takes about 24 s (three runs). A profile of it puts the island's calls at 7 of 491 CPU
samples, about 0.1 s.

### The door (`bridge/island.rs`)

Before the host dispatch, on the boxed path and both scalar lanes, a call routed Island goes to
`IslandCalls.call(owner, name, desc, kind, receiverSlot, args)` on the island's own classes:

- **Operands** (`island_arg`): primitives as boxes; `null`; an island object as its slot; an exact
  host `AABB` as six doubles (the island builds its own); a vanilla `Direction`,
  `Direction$Axis`, `Direction$AxisDirection` or `BooleanOp` constant by name. Each must fit its
  parameter's kind. A host `VoxelShape`, a string, a mod object or anything else counts the call. **`Vec3` does not convert**: the host has no exact
  general `Vec3` model (only the client's text-keyed values), so an island `Vec3` stays an island
  object (family `v3`) and a host `Vec3` operand counts the call. (`Island.CONVERTED` still lists
  `Vec3` as instantiable from outside, which only widens the per-entry rule's dispatch: the safe
  direction.)
- **An array** crosses for one call, the varargs `Shapes.or(VoxelShape, VoxelShape...)`. The bridge
  reads the mod's array and converts it element by element: an island object or null, and one
  element of any other kind counts the whole call. The island makes its own `VoxelShape[]` of
  them. That copy is exact only while the island's code does nothing with the array but read its
  elements, so the door takes an array only for a static entry whose woven body passes it straight
  to `Arrays.stream(...).reduce(...)` (`EntryReach.onlyReducesArray`, `Island.arrayEntries`); a
  Mixin that keeps, writes or hands on the array makes the call count. A null array counts (the
  real call throws), as does a null element the real join rejects.
- **Answers**: a primitive by the declared type; an exact island `AABB` as a host `AABB` with the
  same field bits; a vanilla constant (checked by identity against the island's own constants;
  a constant a Mixin added stays an island object) as the host constant; anything else as an
  **`IslandObject`** handle `family|slot`. Slots are interned by identity, so
  `Block.box(0,0,0,16,16,16) == Shapes.block()` holds. An island object's `getClass` counts,
  `instanceof` answers only for its family's declared types (`VoxelShape`, `Vec3`,
  `DiscreteVoxelShape`, `DoubleList`, `List`), `equals` only for the same handle, `toString` and
  `hashCode` count.
- **`forAllBoxes`** on an island shape: the island collects its boxes through its own
  `forAllBoxes`, and the bridge hands them to the mod's consumer as P9 does for a host shape.
- **Failures count, never fall back**: an edge, a slice stub, a link error, any throwable, an abort
  a woven handler swallowed (the per-thread `IslandHits` count moved), an entry that is not open
  (the door checks again), a refused operand. The call is recorded with
  `record_unknown_host_call`, as P9's closed varargs join is.

### The launch layout and the per-entry rule

**Layout** (I1 review P2-10): in a launch every game-jar class outside the declaration is defined
in the island loader as a NEIGHBOUR stub (real signatures, aborting bodies), so island code never
links against a parent shim. The harness's HOLLOW layout is kept for comparison
(`-Disland.layout=hollow`).

**The parent is the launch's class path**, and the rules read it: a class the parent serves is a
library, unless its class-path root also serves a shim of an island class, which makes it a game
class outside the island (the client's classes have shims but are in no server jar). The review's
P1-1 was exactly a difference here: the harness ran without `shims.jar`, and the rule took a
launch's shims for the classes island code calls, although the loader defines its own stubs of
those names. Two checks keep the two alike:

- the island closes when its parent has no shim of an island class ("the island's parent is no
  launch's class path");
- `Declared.parentKey` names the parent's jars by name, order and content. The harness refuses to
  run unless it equals `tests/island/p198/launch-parent.txt`, a launch's summary reports it
  (`parent_key`), and both compute it with `Island.parentKey`. An unknown one closes the island.
  A launch's overlay directory (its own access-widened copies of the shims) is left out: the jars
  it is written from and the tweakers are in the launch key.

The class path must also give island code every library class the game's code names. One that
neither it nor the declared jar has closes the island. So the bundler is the form to declare: with
the inner jar alone the 198 launch has no authlib. A mod jar's own copy of such a class closes it too.

**Per-entry rule** (`EntryReach`): an entry is open when nothing it can reach leaves the island or
reads state the launch may not share. The walk:

- runs to a fixed point over the instantiated classes; virtual calls dispatch by rapid type
  analysis (an override counts only in a class something instantiates; interface defaults always);
- prunes branches an `instanceof` guard proves dead for the instantiated set (never for
  interfaces);
- forbids a live handler that could hide an abort. After an edge's initializer has failed once, the
  JVM answers each later use with its own `NoClassDefFoundError`, which `IslandHits` does not see.
  A handler that catches it and may go on is forbidden. One that catches it only to throw
  something else (javac's `MatchException`) is forbidden when another handler in the same reach
  could catch that. Handlers over nothing but a record pattern's plain accessors are safe, and
  so is an enum switch map's `NoSuchFieldError`;
- forbids an instruction with an effect or on JVM state (next section), a method handle or dynamic
  constant (javac's `nullConstant` aside), and a member of a stub;
- closes an entry that answers an `AABB` when its reach reads a stored one or mod code casts to
  one: the host copies the box, so `==` could differ;
- forbids an edge, a neighbour, a handler edge, a counted slice member, a library callback into a
  mod, and a mod static unless it is **confined** (a reached mod class named only by island-only
  code, with no string, package string or text resource naming it: its statics are island state),
  or a **final primitive**. A final reference of an unconfined class never qualifies, however
  immutable its contents look. Round 1 also opened final statics of immutable types (`String`,
  boxed values, final island records) and final arrays a whole-pack scan proved read-only; the
  revert proofs showed neither opened an entry on the 198 that confinement did not already open,
  so round 2 dropped both to shrink the rule.

The values the host converts need open entries as well: making an `AABB` runs its woven
constructor, and naming a `Direction` constant runs the enum's initializer.

An abort inside an island class's initializer leaves that class broken, or built from a value an
edge never computed. It **spoils** the island: every later call counts (`IslandHits.spoiled`).

`decaf.island.explain=<entry key>` prints a path for every blocker. `decaf.island.entryRule=off`
(revert proofs only) turns the rule off.

### JVM state the sandbox models

The launch's copy of a mod class goes through H6's rewrite. The island's copy is raw woven bytes, so
a `System.getProperty` there would read this JVM's property where the launch's copy gets the model's.
The island therefore asks H6's own plan about every instruction (`IslandGate`, over
`Rewrite.gated`), so the two lists cannot drift apart:

- **mod code**, and what Mixin put into an island class: anything H6 models, guards, counts or
  refuses is barred. A call H6 decides by its receiver's class is barred when some class that mod
  code in the island can make selects a gated method;
- **the game's own code** (an instruction the method had before weaving): only a JDK member H6
  models, guards or refuses. H6 never rewrites game code, and a call it merely counts for a mod
  answers in the island as in the real game.

Barred means: an initializer makes its class an edge, a Mixin handler becomes a handler edge, and an
entry that reaches it is closed. What this does not follow: an object a permitted library call
returns, on which mod code then calls a JDK interface method. Its class is not known here.

### An uncertain weave

The weaver may be unsure of a class (a counted call ran before its weave), leave a Mixin out of it, or
not apply a selected one. For an island class the last two close the island. Otherwise, and for
every mod class the island reaches, the class and its subtypes are defined as aborting stubs
(`Island.exclude`): a call that runs one counts, and the status is PARTIAL. An uncertain class the
host converts values into (`AABB`, `Vec3`) closes the island. A Mixin on a stubbed class runs in the
real game but not here, so for confinement and the write scan it counts as code outside the island.

Those scans read every class of the pack. Only a class that carries `@Mixin` itself and that no
selected config applies is skipped. A config plugin and its helpers live in a Mixin package too,
but they run.

On the 198 the three island classes the weaver may still be unsure of (`CompoundTag`, `NbtAccounter`,
`ExtraCodecs$TagOrElementLocation`) leave all 509 entries open and the replay exact.

### Tests

- `tests/island/run.sh` (Java only, the player's machine, `unshare -rn`) now also replays the
  pinned oracle lines through the door (`RouteReplay`): the steps go in and come out exactly as
  the bridge sends and gets them. `ROUTE-REPLAY EXACT` means no line differs from real Fabric;
  steps the bridge counts (`toString`, real throws, and the steps that use their
  results) print `COUNTED`, and `ROUTE-UNANSWERED` says how many the real game answers but the door
  does not (0). The oracle's `varargs-or` section covers the join with no element, one, `EMPTY`,
  full blocks, a null element and a null array. A probe asks the door for a member that is not an open entry
  (`Mth.floor`) and must be counted. A CLOSED island (bad jar hash, missing tweaker) installs
  nothing and every line counts.
- `controls.sh` also checks round 3's rules: `shim-probe` (no island class is a kept target, a shim
  load does not count, another uncertain class's load does) and the entry cache (a first run
  fills it, a second takes 509 of 509 open entries from it with the same island key and an exact
  oracle replay, and another launch key misses), the stored island (written, read back and defined
  by its own loader: the oracle and the door must answer line for line as the built island) and the
  shared entry graph. `IslandSelfTest` checks the cache files (damage, another key, another
  selection), the raw filter and the parallel reader, and
  `loader::island::tests` the host's file hashes.
- The round-5 review's fixes (round 6): `controls.sh` also runs the launch's own steps
  (`LaunchHarness`: `LaunchIsland.declare`, `prepare` and `build` around the real weaver, with the
  host's three natives stubbed), so the parallel reader and `useStored` run on the pack too. Cold
  and warm must answer as the plain harness; one more Mixin on `Shapes`, `Block`, `Util`,
  `SharedConstants` or a reached mod class must close the warm start and drop the file; a jar that
  changed, a failed store and a foreign class-path directory must store nothing. With
  `ISLAND_CHECK_FILTER=1` it reads every file `PackFilter` skips as well (194,031 of 198,185 on the pack):
  none may matter. `decision.sh` does the changed decision in real launches of the binary.
- The I1+I2 review's fixes (round 4): `controls.sh` runs `noshims` (a parent that is no launch's),
  `innerjar` (no authlib anywhere), `pluginwrite` (a class beside a config's Mixins writes the guard
  field), `uncertainbox`, `uncertaingame` and `uncertainmod`, and checks that a second weave of each
  reached mod class gives the same bytes (`reweave`). `IslandSelfTest` holds the rules the pack
  does not exercise: the JVM-state gate, the handler rule, stored boxes, superinterface bodies, stubs,
  method-handle constants, spoiling, and libraries from a synthetic bundler.
- `voxel_shape_gate`'s tests: the route under no report, CLOSED, OPEN without the entry, OPEN and
  PARTIAL with it, host-shape and island operands, and `dispatch` counting every non-Model route;
  the value conversions.
- `bridge::bench::tests::island_report_once_and_models_keep_open_calls`: the report native, once,
  and Model answers unchanged with a report recorded.
- `fabric_config::tests::a_declared_game_jar_keys_the_launch_by_its_bytes`: the declared jar is in
  the report and keys the launch by its bytes alone.
- The 198 CLI launch with `--fabric-game-jar` runs on the player's machine only, since the jar never
  leaves it (`hj-scratch/i2-island-shapes/REPORT.md`).
