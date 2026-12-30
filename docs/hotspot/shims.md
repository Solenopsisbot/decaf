# Minecraft 26.3 HotSpot shims

The generator builds a complete Fabric or NeoForge class surface from the version's distributor jars. A mod does not need to be in a training corpus. `shims.jar` contains generated code and declaration metadata. The companion `facts.txt` assigns numeric routes. Keep these two build artifacts together. The mod loader checks the route-table fingerprint against an index in the jar.

## Rebuild

Use JDK 25 and Python 3.11 or newer. Supply the installed game's library jars, the loader's dependencies, and their transitive libraries on the library classpath. A directory of real libraries works with the Java launcher wildcard. Source API jars belong among the positional inputs. Use the resulting shims and the real **library** jars on the runtime classpath.

```sh
t=crates/decaf-hotspot/tools/shimgen
python3 "$t/build.py" scratch/full/fabric \
  scratch/input/{client,server-game,fabric-loader,fabric-api}.jar \
  --classpath 'scratch/deps/*'
python3 "$t/build.py" scratch/full/neoforge \
  scratch/input/{client-patched,minecraft-server-patched-*,neoforge-*-universal,loader-*,earlydisplay-*,bus-*,mergetool-*,JarJar*,at-parser*,accesstransformers*,srgutils*}.jar \
  --classpath 'scratch/deps/*'
```

Stubs use H2's lane ABI (`Bridge.invokeN`/`objectN`) whenever the runtime `Bridge` the build compiles has the lanes. `--abi boxed` keeps every stub on the boxed `Bridge.call` ABI instead. That is the ABI of the pinned Fabric releases (`70d9b323f` and its successor), so regenerating one changes only what the generator itself changed, not the call path of all 169,174 routes. The source manifest in each output directory records SHA-256 for every source jar and expanded API module. The Fabric build used 0.161.0+26.3 with Loader 0.19.3. NeoForge used 26.3.0.101, FML 12.0.12, bus 8.0.5 and the mergetool 2.0.7 API. The NeoForge installer supplies the client patch in `data/client.lzma`. Apply it with its own installertools 4.0.17 `PROCESS_MINECRAFT_JAR --no-mod-manifest --input CLIENT --output PATCHED --apply-patches PATCH`. The installed patched server jar supplies dedicated-server classes. The shims then apply both access-transformer files declared in NeoForge's mod metadata with its own access-transformer engine. This changes 82 member access flags beyond those already changed by the binary patch. A pack can supply additional FML rules with one `--neoforge-rules MOD.jar` per owner. Run the patching step offline.

After Fabric module selection, the first remaining jar defining a class wins. The published builds include the client declaration and dedicated-server additions. Comparing every field and method in overlapping classes found zero server-only members or modifier differences for shared members in either game distribution. To generate a dedicated-server-only surface, supply its game jar alone with the loader jars. The vanilla server bundler can also be supplied directly. The builder extracts the versioned game jar. It expands Fabric modules and NeoForge coremods, selects the Java 25 multi-release views and keeps MixinExtras on the library classpath.

Fabric API declares class tweakers in its module metadata. The builder applies them with the reader and ASM visitor from the specified Loader before projecting declarations. These include interface injection and making `Ingredient` extendable. Pass one `--fabric-pack MOD.jar` per pack mod (`--fabric-rules` is an alias). The builder follows the nested jars declared in Fabric metadata and compares versions of competing Fabric API modules with the supplied Loader's `Version.compareTo`. The winner supplies the entire module and its class tweaker. An explicitly installed top-level module takes precedence over nested copies. Pack mods also contribute their own class tweakers. The source manifest records every winning module ID, version and digest under `selected:`. This resolves the API surface; dependency solving and mod entrypoints run in the pack loader. The two-argument Java generator command and the small text facts under the crate's `facts/` remain available to reproduce the historical spike.

**Spike facts need an explicit opt-in (realpack-r13).** A release `facts.txt` starts with `# decaf-shims 1 <digest>`, and `ModClassLoader` then rewrites only the fields the release lists. A facts file without that header is the spike format: the loader rewrites every static field of a shim class to a `$g$` getter, listed or not, and a shim jar that is not the one generated from that file has no getter for the unlisted fields. Every such access stops on `NoSuchMethodError`, far from the cause (`fabric_runes` did this for two rounds). So a headerless facts file now loads only with `DECAF_SPIKE_FACTS=1` in the environment (or the system property `decaf.spike.facts=1`, for a caller that embeds the JVM in its own process). Without it the loader fails at load with an `IOException` that names the file and the opt-in. The spike's scripts (`smoke.sh`, `measure.sh`, `measure2.sh`, `runtime/measure.sh`, `mixin_scale.py`, `session_bench.sh`'s boxed ABI), the tests that launch over synthetic or spike facts, and the Java probe fixtures set it. Everything that measures or ships (the parity board, the pack benches, the mod engine, `fabric_modmeta`, `fabric_roots`, `fabric_runes`) uses a pinned release and does not. `fabric_entrypoints::headerless_facts_load_only_with_the_spike_opt_in` pins the refusal.

### Optional local 26.3 client input registries

Use this only on the client, with the boxed Fabric release at `fdcd7c055`.
The release ABI stays fixed. Its no-op initializers cannot supply the built-in
key categories, names or code maps by themselves. Without the local overlay
the corresponding unresolved host values remain counted.

With JDK 25, set `RELEASE` to the directory containing the released
`shims.jar` and `facts.txt`. Use a Decaf runtime built with the shim generator
classes, including `decaf.rt.Abi` and `decaf.rt.ShimGen`. `LIBS` is the trusted
library classpath for the launch, including fastutil, Guava, Mojang logging
and SLF4J. Keep the game jar and mods off this classpath.

```sh
t=crates/decaf-hotspot/tools/shimgen
mkdir -p scratch/input
python3 "$t/client_input.py" extract "$CLIENT_JAR" scratch/input/keys.json
python3 "$t/client_input.py" build scratch/input/keys.json "$RELEASE" \
  "$RT:$LIBS" scratch/input/keys.jar --fabric-api "$FABRIC_API"
CP="$RT:$PWD/scratch/input/keys.jar:$RELEASE/shims.jar:$LIBS"
```

Pass `--cp "$CP" --facts "$RELEASE/facts.txt"` to the configured client launch.
Keep the JSON and overlay local. Rebuild them when the inputs change. Extraction
only reads the pinned client with `javap`. The build verifies the extracted
table, release and module digests before compiling Decaf's templates. It checks
the declarations of each replacement against the release with `Abi.verify`.
Both ordinary field reads and rewritten mod getters see the same instances.

Use `--fabric-api` when the selected key mapping module is the one in Fabric API
0.168.0+26.3. It sorts after successful registration. Default-namespace entries
keep insertion order, followed by namespace and path order for other entries.
Omit the option for vanilla insertion order. Display text remains counted. This
overlay does not initialize Minecraft or a window. `Minecraft.getInstance()` does
not depend on it ([client instance](fabric.md#client-instance)).

The categories answer only under the selection the overlay was built for
(`StdHost::key_categories_exact`). A build with `--fabric-api` needs a settled and
certain selection with just the module's sort Mixin on `KeyMapping.Category`.
Decaf verifies both the Mixin and its comparator against the original class bytes
from the selected mod jars. The parent shims contain rewritten versions of these
classes. They cannot establish the original sort order. Any Mixin on the comparator
also prevents this answer. A vanilla overlay needs no Mixin on the category.
Otherwise each read of
a category field, `register` call and `new Category` counts its own member and refuses.
That includes a selection still pending in an early callback, and one left globally
uncertain by a failed plugin that may name unseen Mixins. The class initializer never
refuses, so a later use can answer once the selection is settled. The key registry
(`InputConstants`) has no such check yet.

The overlay replaces five shim classes. In addition to the category and input
registries, it initializes all three public `KeyMapping` constructor overloads.
The default and current keys initially refer to the same canonical key. Rebinding
changes the current reference. The CLI counts the unavailable live mapping
tables and injected constructor state. The public three-argument constructor
also works through IMBlocker's reflective fallback. This permission requires a
parent-loaded shim with the synthetic marker constructor.

For Kuma API 26.3.0.4 the loader checks the client config, plugin, mixins and
binding class before lowering the adjacent accessor cast and call to a read
of the current key.

Kuma's `KeyMappingMixin` also adds the `KumaKeyMapping` interface and four private
fields to each mapping. The parent shim cannot implement a child interface, so the
loader keeps the four fields beside the shim, by the mapping's identity, with the
values the mixin's initializer gives them. It lowers the casts and interface calls of
five Kuma classes to that state, each only when its woven bytes have the pinned
SHA-256. A use from any other class counts `KeyMapping#<injectedInterface>` and refuses.

The state stands only while `Bridge.keyMixinsReviewed` holds: the selection on
`KeyMapping` is settled and certain, includes Kuma's mixin, and every mixin in it is in
`KEY_MIXINS` (`client_surface.rs`) with the listed file. Each listed file was read: none
but Kuma's names Kuma's members, and no selector is a pattern that could match them. The
mapping must also be a `KeyMapping` itself that the overlay's constructor finished.
Otherwise the use counts and refuses as before. Kuma's injectors do not run: `same`,
`isDown`, `matches`, `isDefault` and `consumeClick` keep their own rules, and every
construction still counts `KeyMapping#<mappingTables>`.

The verified `InputBinding.key(int, KeyModifiers)` makes a `KeyEvent` only for
`InputConstants.getKey(KeyEvent)`, which is `KEYBOARD.getOrCreate(event.key())` in 26.3.
The loader asks the overlay for that key directly, under the same rule for
`InputConstants`, `Type`, `Key` and `KeyEvent`.

For the configured Fabric test, set `DECAF_INPUT_TABLE` and `DECAF_INPUT_OVERLAY`
to the absolute paths of the JSON and overlay, respectively. Run the ignored
`local_input_registry` test in `fabric_api_audit` with its normal Fabric
inputs and the original runtime classpath. The fixture adds the overlay itself.
Set `DECAF_INPUT_VANILLA` to a second build without `--fabric-api` as well for
`local_categories_count_under_an_unresolved_selection`. It checks that a failed plugin
or an overlay of the wrong order leaves every category use counted.

### Dedicated server lookup of the client application

The combined Fabric surface `fdcd7c055` includes `net/minecraft/client/Minecraft.class`.
The complete 26.3 class inventories for the two source SHA-256 values in
`facts/26.3-fabric-sources.json` list this entry once among the 11,383 client classes
and zero times among the 7,762 dedicated-server classes. To reproduce the check on
those inputs, count all ZIP names ending in `.class` and the exact entry above in
each versioned source jar. A startup trace alone cannot prove absence.

For this exact shim surface, Fabric's server loader excludes that parent shim when
no selected mod supplies the name. The bridge verifies the entire facts file and
its route table. The loader also checks the SHA-256 of the parent application
shim and the API and legacy FabricLoader shims before enabling this rule. Resource lookup, Mixin ownership, call and field
routing and frame computation agree on its absence. A direct reference therefore
raises the JVM's linkage error where the mod resolves it. The ordinary missing-load
counter still records each unsuccessful lookup. This rule covers the application
class alone. Other client declarations remain on the combined surface.

## Declarations, fields and routes

The JDK class-file writer uses a new constant pool. It retains declaration flags and descriptors, generic signatures, record components, exceptions, annotation defaults, parameter, declaration and type-use annotations, nest and inner-class relationships and permitted subclasses. Each class is checked by independently re-encoding these declarations from its input and output with method bodies removed. Additional synthetic accessors and constructors are excluded from the comparison. Sources compiled for older Java versions receive version 69 headers so interface static accessors verify on the target VM. The generator stops on an original native that needs an explicit registration. The pinned inputs have no such methods.

Route IDs are zero-based positions among **all** `M` and `F` rows, including abstract members and enum fields. The final `known` token records where the declaration came from. A mod instruction can name an inherited method on a different owner. The mod loader binds that instruction's original JVM method handle and scopes the symbolic owner to the invocation. The original handle performs access checks, special invocation and virtual dispatch. A shim reached directly from the handle asks `Bridge.alias(declaration, owner)` for a session-local route with the same kind, name and descriptor. A mod override making its own call uses that call's owner. The original numeric table stays stable and aliases are allocated on demand. The selected host implementation decides if it can answer a particular receiver, argument list and host state.

* With H2's lane ABI, stubs for zero through three arguments call the registered `Bridge.invoke0..3` or `Bridge.object0..3` native for their result type. The receiver of a static call has handle zero. Reference arguments use `linkHandle` and a reachability fence, integral arguments occupy a long, and float and double arguments retain their raw bits.
* The spike bridge and wider signatures use the registered `Bridge.call(id, receiver, args)` native. Both paths send the actual route to Decaf, including calls it cannot model. `StdHost::unknown_host_call` owns counting, builder continuations, neutral values, empty collection and array placeholders, and strict-mode errors. Unsupported translations go through the bridge's refusal path.
* ConstantValue attributes survive as Java constant fields. Enum constant names, declaration order, ordinals and constant-specific subclasses survive. The generated class initializer creates the enum objects. `values()` returns an independent array and `valueOf` uses the JDK enum implementation.
* The JVM field exists with its real name, declaring class, type and modifiers. Mod bytecode reading dynamic fields calls a synthetic accessor that routes to `Bridge.getStatic` or `Bridge.getField`. Block and item fields therefore use Decaf's vanilla tables on demand. The loader resolves a field through its declaration, superinterfaces and superclass. A declaration on the mod subclass takes precedence. Final writes retain JVM enforcement. Writable fields without a write model use the counted bridge refusal.
* Every static reference field is one of three kinds. A `ConstantValue` field keeps the jar's exact constant. A declared enum constant is the real field the generated `<clinit>` creates. Everything else is routed: `getstatic` on it becomes `$decaf$get$<name>`, which asks the host. When the host has no exact answer it counts the read and returns the neutral `null`, and the shim refuses that answer with `decaf.rt.Refused: counted static field <owner>#<name><descriptor>` instead of handing the mod a null. A null is indistinguishable from the game's own value: a mod can branch on it or dereference it, so a counted unknown would read as a silent null (the interpreter hands a value that refuses on use). A modelled field, including a modelled empty collection or opaque codec, passes through unchanged. The 70d9b323f Fabric surface has 25,895 static reference fields: 896 constants, 2,597 enum constants, 22,402 routed, none without an accessor; NeoForge has 26,119: 866, 2,583 and 22,670. Note the field's JVM slot is still the default value, so a reflection path into a shim (H6) sees that default, not the host's answer.
* The two list constructors from `mutable_container.rs` preserve the identity of the live Java list in `SimpleMutableContainer.items`. This lets BundleAPI use the protected final field through its subclass. Marker constructors implement the generated superclass chain. For external superclasses, the generator copies a constructor's prologue and its super(...) or this(...) call when the shim can run them itself (see [Constructor prologues](#constructor-prologues)). The resulting object then goes through its original host constructor route. Every other argument computation, and every library constructor with side effects, uses `refuseConstructor`. A refusal increments the exact `owner#<init>descriptor` histogram entry once and records the external superclass in the refusal details. The `X` rows in the facts file enumerate those constructors.
* The bridge allocates a concrete carrier when a host value has an abstract declared type. Sealed types and inaccessible abstract methods can preclude a legal carrier. Such a value requires a modeled concrete subtype or a counted refusal. For a library interface outside the route table, carrier methods use `Bridge.callNamed`.

The full mod loader shares the compact class index by parent loader and builds field-resolution metadata on demand. The Rust bridge reads the complete route table when installing a host. The metaspace measurements cover JVM class loading and exclude that Rust allocation. Reflective reads and field handles need the H6 hooks. Applications need the Decaf loader and bridge to obtain lazy host fields and unknown-call semantics.

## Constructor prologues

A shim whose superclasses end at a library class (`AbstractList`, `RuntimeException`, netty's `ByteBuf`) must run a real library constructor, because the JVM object needs its library state (`modCount`, a throwable's message). `ShimGen.prologue` decides from the original bytecode whether the shim may run the original constructor's prologue and its super(...) or this(...) call itself. It re-emits them symbolically in the shim's own constant pool and discards the rest of the body. Every instruction before the call must be one of:

* a load of a parameter, or a literal (`null`, a number or a string);
* `dup`;
* a call to a static method on `ShimGen.PURE_STATICS`, an exact owner, name and descriptor list. Each entry is pure: it reads only its arguments and constants and returns a value, with no state of its own to change. Its bytecode justifies it here, and an entry needs that proof to be added:
  * `org/apache/commons/lang3/StringEscapeUtils.escapeJava(String)String` (commons-lang3 3.20.0) is `getstatic ESCAPE_JAVA; aload_0; invokevirtual CharSequenceTranslator.translate(CharSequence)String; areturn`. `ESCAPE_JAVA` is a static final translator that `<clinit>` builds once. `translate` answers null for null and otherwise writes into a fresh `StringWriter` and returns its text. `IdentifierException`'s two constructors pass their message through it;
* a constant string concatenation (`invokedynamic StringConcatFactory.makeConcatWithConstants`) whose operands are primitives or strings, so no operand's own `toString()` runs (`MissingPaletteEntryException(int)`);
* `new` plus the constructor of a class on `ShimGen.PURE_NEW` that also passes the library rule below. Today that is only `java/util/ArrayList()` (JDK 25: `super(); this.elementData = DEFAULTCAPACITY_EMPTY_ELEMENTDATA;`), which `ListTag()`'s `this(new ArrayList())` allocates.

The call itself must reach one of:

* a safe library constructor of the direct superclass. That is any constructor of a JDK throwable. Otherwise it is a constructor whose bytecode passes only its parameters and literals to a safe constructor of its own direct superclass (ending at `Object()`), then only stores parameters, literals or its own class's static final fields into its own fields. Examples are `AbstractList()`, `ArrayList()`, netty's `ByteBuf()` and `DecoderException(String)`, which forwards to `CodecException(String)` and then `RuntimeException(String)`;
* a constructor of the shim superclass that is itself constructible by these rules (`RegistryFriendlyByteBuf` runs `FriendlyByteBuf(ByteBuf)`, its route included; `SerializableChunkData$ChunkReadException` runs `NbtException(String)`);
* another constructible constructor of the same class (this(...)).

After a super(...) call, the constructor takes its own host route as before. After a this(...) call that ends the body, the shim returns, because the constructor it delegated to already took its route (`ListTag()` routes only `ListTag(List)`, as the game runs `ListTag(List)`'s body and nothing after it). A branch, an exception handler, any other call, or an operand whose own code could run still refuses, counted, with `refuseConstructor`.

The generator fixture (`tools/shimgen/test.py`) covers each rule, plus the ones that must still refuse: an `Object` operand in a concatenation, a virtual call, and `ArrayList(int)`, which branches. The fixture's recording transport checks each copied constructor's route runs once, and the delegating one's not at all. With `--hotspot`, the real `StdHost` counts the same routes. The fixture's own `StringEscapeUtils` stands in for commons-lang3's, because the rule admits a static by exact name and never by body.

On the 26.3 Fabric inputs of release `70d9b323f`, the rule takes the constructor refusals (`X` rows) from 546 to 451. The 95 constructors it adds include:

* `ListTag()` and `ListTag(List)`;
* `RegistryFriendlyByteBuf(ByteBuf, RegistryAccess)`;
* `MerchantOffers()`;
* both `IdentifierException` constructors;
* `MissingPaletteEntryException(int)` and `SerializableChunkData$ChunkReadException(String)`;
* both constructors each of `SkipPacketDecoderException` and `SkipPacketEncoderException`;
* `NonNullList(List, Object)` and `CubePointRange(int)`;
* 32 data fixers.

`MerchantOffers(int)` and `MerchantOffers(Collection)` still refuse: `ArrayList(int)` branches, and `ArrayList(Collection)` calls `toArray`. The rest of the route table is unchanged, so no route renumbers.

### Deferred: `RegistryFriendlyByteBuf`

`new RegistryFriendlyByteBuf(buf, access)` now constructs: its prologue runs `FriendlyByteBuf(ByteBuf)`. But it is still counted twice. `FriendlyByteBuf(ByteBuf)`'s route hands the netty buffer to a host that cannot read it, and the usual `access`, `RegistryAccess.EMPTY`, is a counted static field. It stays counted for now.

An exact model is the `ListTag` approach at a much larger scale ([bridge.md](bridge.md), "`ListTag` on its own list"). `FriendlyByteBuf` keeps its real `private final ByteBuf source` field. Of its roughly 350 public members, most are a single call on `source` (the `ByteBuf` API). The rest (`readVarInt`, `writeUtf`, the codec and NBT helpers) compose those calls with game code. So it would take three things:

* a delegation table generated from the server jar's bytecode, not written by hand;
* the composed members, either run as the real bytecode on the JVM or modelled one by one;
* a real `RegistryAccess.EMPTY`: a frozen `ImmutableRegistryAccess(Map.of())` with its identity, and `registryAccess()` answered from the field the constructor stores.

The settled set's 200 realpack jars were scanned for `new RegistryFriendlyByteBuf` (r21):
* 12 jars construct one.
* 6 read or write the new buffer in the same method: AdvancedLootInfo, Jade, REI, Architectury, BadPackets and VillagerTradingPlus.
* 5 only hand it on, to a subclass (CreativeCore's `CreativeByteBuf`), a codec or a packet method: CreativeCore, ResourcefulLib, Immersive Armors, Jamlib and Tom's Storage.
* Cardinal Components' 4 constructing classes did not split into methods in the scan.

Every use is packet encoding or decoding. No jar builds one and discards it, so making only the constructor exact would not save a count.

## Pinned releases

The parity board (`tools/hotspot_parity.py`'s `SHIM_ARCHIVES`), the pack benches and the scale bench (`tools/hotspot_pack_bench.py`) download one release per surface from agentbox storage (`decaf-hotspot-shims/<release>/<group>.tgz`) and check its SHA-256:

| Surface | Release | Archive SHA-256 |
|---|---|---|
| Fabric | `fdcd7c055` | `9d4b106220620a2bf896afec2eebad1421c60d98af1880ea284e2ff849a28835` |
| Servux (Fabric + Servux) | `fdcd7c055` | `df3183509962084345e37f72f2773cd68a9c7d12a85e3b402885df05e810772f` |
| NeoForge | `70d9b323f` | `580d9cd00b1f43c6c117185656a01aed0069539afb5a7efe560f891c80515bc1` |

**Why the Fabric surfaces moved (gamemodels r21).** `70d9b323f` links against a `Bridge` that no longer exists. Since `4cb0b2114` (3 December 2026) the runtime's `Bridge.refuse(String)` and `Bridge.refuseConstructor(int, String)` return `decaf.rt.Refused`, but the release's stubs call them as returning `RuntimeException`. Every refusal in the release therefore throws `NoSuchMethodError`: 513 refused-method sites and 546 refused constructors. Being an `Error`, it was never counted as a refusal. The regenerated release links against today's `Bridge`. It also carries the constructor prologues above: 546 refused constructors become 451, and every refusal that remains is now counted.

**Reproducing it.** The inputs are the ones `facts/26.3-fabric-sources.json` records: client `4508d006…`, server game `a362163e…`, Fabric Loader 0.19.3 and Fabric API 0.161.0+26.3, with the same expanded modules. The new `sources.json` is byte-identical to `70d9b323f`'s. Servux supplies `servux-fabric-26.3-0.12.3.jar` (`192fbd8d…`, the parity board's `SERVUX`) as a pack mod with `--fabric-rules`, as `70d9b323f/servux` did. Build with the generator at `fdcd7c055` and the boxed ABI:

```sh
t=crates/decaf-hotspot/tools/shimgen
python3 "$t/build.py" out/fabric --abi boxed \
  in/{client,server-game,fabric-loader,fabric-api}.jar --classpath 'deps/*'
python3 "$t/build.py" out/servux --abi boxed \
  in/{client,server-game,fabric-loader,fabric-api}.jar \
  --fabric-rules in/servux-fabric-26.3-0.12.3.jar --classpath 'deps/*'
```

`deps/` holds the game's libraries plus ASM 9.10.1, Sponge Mixin 0.17.3 and launchwrapper 1.12 (one shim's superclass needs `ITweaker`). As a control, the same command with the `70d9b323f` generator reproduces both stored `70d9b323f` releases. `facts.txt` is identical and every jar entry is byte-identical, so the inputs are the same.

**What changed against `70d9b323f`.** In both surfaces `facts.txt` differs only in its header digest and the 95 `X` (refused constructor) rows the prologues remove; no route renumbers. The Fabric `shims.jar` files (old and new) share the same 5,654 shim classes. They were compared with `javap -c -p`, ignoring constant-pool indices, column widths and `ldc` versus `ldc_w`. Every difference falls in one of three kinds:

* **4,999 classes:** a counted static field's getter now refuses a null itself, with `dup; ifnonnull; ldc "counted static field …"; Bridge.refuse; athrow`, as SpikeShimGen's `refuseCountedNull` does. That is 23,504 getters. At run time, `ShimFields` already adds the same refusal where a mod reads the field, so a mod sees the same refusal either way.
* **513 classes:** a refused method's `Bridge.refuse` call now has the `Refused` return type.
* **522 classes:** constructors changed. The 95 prologues now run, and the 451 that still refuse call `refuseConstructor` with the `Refused` return type.

The jar's 2,677 `$$Impl` adapters also differ, with the same three kinds. The runtime never loads them: `Carriers` makes carriers.

**Why the boxed ABI.** Today's generator emits the lane ABI (`Bridge.invokeN`/`objectN`) whenever the `Bridge` it compiles against has lanes. A default build would therefore move all 169,174 routes to a new call path at once, along with the fixes above. `--abi boxed` keeps the call path of every route as `70d9b323f` had it. The board and the packs can then measure the refusal and constructor fixes by themselves. Moving the releases to lanes is a separate, deliberate change, with its own board and pack runs, and requires first porting the boxed-only bridge paths to `lanes.rs` (all `FAST_ROUTES` families, admitted worker answers, Brigadier builders, literal-proof checks, and the ~30 boxed-only handlers in `boxed_route_answer`) as well as updating the `pinnedClass` SHA-256 digests in `Carriers.java` and `Bridge.java`. Shim classes also carry no synthetic handle field: adding one is uncounted-visible to `Class.getDeclaredFields()`, `FieldUtils.getAllFields()`, `Record` reflection, and Mixin's ASM reader, and invalidates the pinned digests.

> **Known issue: NeoForge launches on HotSpot cannot be trusted to count refusals.** The pinned NeoForge release, `70d9b323f`, was not regenerated: NeoForge is deprioritized and the current work is Fabric-only. Every refuse site in its stubs, refused methods and refused constructors alike, throws `NoSuchMethodError` instead of a counted `Refused`.
>
> That error never reaches the native `Bridge.refuse`, so nothing records it: not the verdict's refusals, and not the `raised` list that `Boundary.stageGuard` reads.
>
> * If a mod lets the error escape, it fails its stage as a JVM error, not as a refusal.
> * If a mod catches it (`catch (Throwable)`, `Error` or `LinkageError`), the refusal disappears, and the launch can still end `ran-clean`.
>
> Regenerate the release with `--abi boxed` before relying on any NeoForge-on-HotSpot verdict.
>
> **So HotSpot refuses it (gamemodels r21).** `decaf-hotspot run --kind neoforge[-client]` reads the facts first. If their surface digest is `70d9b323f`'s (`b8440b04…`, in `facts::STALE_SURFACES`), the run stops before the jar is opened, the host seeded or a VM created. Without `--facts-json` it exits with `refused: stale NeoForge shim release 70d9b323f: …`; with it, it publishes a `refused` census with that reason and the stage `shims`. The stage matters: `hotspot_parity.py`'s `normalize` makes a refusal's stage and reason the stop, and refuses a HotSpot refusal that names no stage. Without one, the refusal once read as `no entrypoint` on all 30 NeoForge rows, and a jar HotSpot never opened could grade MATCH against the interpreter's discovery refusal (r21 review F2). A regenerated release has a new digest and runs. The test is `loader::neoforge::stale_surface_tests`.
>
> **The stale Fabric and Servux releases are refused the same way (r21 review F5).** Nothing pinned reads `70d9b323f/fabric` (`a38186c5…`) or `70d9b323f/servux` (`8ac2c32d…`) any more, but a run handed one would throw where it should count. `facts::STALE_SURFACES` lists all three digests, and every launch path checks them before it runs anything: `decaf-hotspot run` for Fabric and Servux before the real loader selects or a VM is created (`loader::run::stale_surface_tests`), the embedded launch (`embed::prepare_fabric`) before it seeds the pack, and the `copies` bench.

## Verification

```sh
t=crates/decaf-hotspot/tools/shimgen
python3 "$t/test.py" scratch/fixture --hotspot crates/decaf-hotspot/target/debug/decaf-hotspot \
  --interpreter target/fast/horizon-native-java
python3 "$t/test_static_fields.py" scratch/surface \
  --shims scratch/h3-fabric/shims.jar --facts scratch/h3-fabric/facts.txt \
  --hotspot crates/decaf-hotspot/target/release/decaf-hotspot \
  --classes scratch/fixture/classes --libs scratch/libs
python3 "$t/test_fabric_modules.py" scratch/input/fabric-loader.jar scratch/fixture
javac --release 25 -d scratch/verify-classes crates/decaf-hotspot/java/decaf/rt/*.java "$t"/*.java
CP='scratch/verify-classes:scratch/deps/*'
java -Xverify:all -Xmx1400m -cp "$CP" decaf.rt.Verify eager scratch/full/fabric
java -Xverify:all -Xmx1400m -cp "$CP" decaf.rt.Verify lazy scratch/full/fabric net.minecraft.resources.Identifier
java -Xverify:all -Xmx1400m -cp "$CP" decaf.rt.Verify enums scratch/full/fabric
python3 "$t/corpus.py" "$CP" scratch/full/fabric scratch/corpus/*.jar
```

The fixture compiles its mod against a separate source API. It exercises an inherited instance field, a shadowing declaration, an inherited static field, a null receiver, a generic annotated method, an interface default, record metadata, enum order and a constant-specific subclass. It also reads three unmodelled static reference fields and checks the bridge counted each read and refused each null answer, while a modelled static field still answers its value. It checks the raw H2 lanes with a recording transport. The optional Rust executable checks that an unknown integer method returns the interpreter's value and appears exactly once in the real host histogram. `test_static_fields.py` runs the same contract on a real generated surface: it compiles a probe against `shims.jar`, reads `Blocks.COPPER_LANTERN`, `Blocks.COPPER_BARS`, `Blocks.COPPER_CHAIN` and `Items.COPPER_LANTERN` (all `WeatheringCopperCollection`, none modelled) and requires one counted read and one `counted static field` refusal each, while `Blocks.LANTERN` and `Blocks.SOUL_LANTERN` answer their modelled handles.

The eager probe links every class without initialization and resolves its declared fields, constructors and methods. The separate enum probe initializes every generated enum and checks every constant against the source fields. Each corpus row loads one mod with its nested jars, verifies its classes and resolves their declared signatures. A second pass looks up every constant-pool member reference naming a shim, including bytecode that never runs. That pass checks member existence. Access checks on dormant bytecode and entrypoint behavior require separate tests.

## Follow-up verification on H1

The CLI creates, attaches and destroys H1's `Vm` on a joined Rust worker with an explicit 32 MiB native stack. The launcher returns the worker’s status after shutdown. H1’s emergency shutdown-timeout path still exits with code 124. On H1 `0f8e33584`, the debug executable completed three fresh Runes runs with 15 registrations, seven counted calls, zero failed entrypoints and zero bridge refusals each. These runs used the stock H1 driver. The 17-registration H5a result below uses nested BundleAPI initialization.

The inherited-call fixture compiled the mod against a separate API jar. HotSpot and Decaf both counted `Surface$Middle#inheritedNumber()I` once and answered the owner-matched `Identifier.isValidNamespace("runes")` model. The Java fixture also exercised a shim subclass override, a mod override making another call, exact throwable message forwarding and a library constructor storing its two inputs. A refused `Thread` superclass constructor appeared in the HotSpot histogram under its exact signature. The interpreter can continue with a marker in that fixture.

| Check | Result |
|---|---:|
| Fabric baseline, verified classes including carriers | 16,816 / 16,816 |
| Fabric with Servux's pack modules, verified classes | 16,819 / 16,819 |
| NeoForge, verified classes | 15,855 / 15,855 |
| Servux with the original networking 6.3.8 module | 500 / 502 classes linked |
| Servux with resolved networking 6.4.1 module | 502 / 502 classes linked, zero missing members |
| Fabric constructor signatures requiring external-superclass refusal | 546, previously 832 |
| NeoForge constructor signatures requiring external-superclass refusal | 461, previously 716 |

All 70 baseline corpus jars reproduced their previous per-jar link and missing-member counts. With Servux’s pack modules, both previously failing nested classes verified and the networking merger type was an interface.

Of the 286 Fabric constructor signatures recovered, 180 extend DataFix, 38 extend Exception and 33 extend RuntimeException. Schema callbacks, Thread construction, computed super arguments and indirect chains account for many remaining refusals. Run `limits.py OUTPUT_DIRECTORY` against a new artifact for its exact member list. Source declaration comparisons and all enum sweeps passed. The follow-up artifacts use the H1 compatibility bridge and are in agentbox storage under `decaf-hotspot-shims/70d9b323f/{fabric,servux,neoforge}.tgz`. The H1 build passed formatting, Clippy with warnings denied, all five Cargo tests including the compile-fail doctest, and the Java/JNI fixture against the real interpreter. Full Python discovery ran 357 tests with four skips and zero failures. The real-mod suites ran 27 with one skip and zero failures.

Two fresh generations of the Servux pack produced byte-identical shim jars, route tables and source manifests. Library adapter generation sorts reflected methods by name, descriptor and declaring class before assigning constant-pool entries.

The H2 route-table implementation needs to register the alias and constructor-refusal natives when the branches are integrated.

## Initial corpus results

The base-surface test used the 40 Fabric jars, 20 NeoForge jars and 10 NeoForge oracle jars in isolated mod loaders. It includes optional integration classes and both sides of dual-loader mods. The same member named by two jars contributes one unresolved reference to each jar.

| Corpus | Mod and nested classes | Linked | Failed to link | Unresolved member references to shim owners |
|---|---:|---:|---:|---:|
| Fabric | 19,816 | 19,095 | 721 | 31 |
| NeoForge | 9,911 | 9,324 | 587 | 14 |
| NeoForge oracle | 2,901 | 2,740 | 161 | 0 |
| **Total** | **32,628** | **31,159** | **1,469** | **45** |

Nineteen jars passed both checks for every class. The 1,469 failures include 1,311 missing dependency classes, 154 incompatible class changes, three access errors and one verification error. Runes linked 41 of 47 classes with zero missing shim members. The six remaining classes implement absent JEI or REI APIs. Some mods reference alternate loader APIs, mixin additions such as `Fluid.arch$registryName`, or an earlier game API. With its own access widener, CustomPlayerModels reduced its 19 failing classes to four optional integrations. Applying Puzzles Lib's own access transformer raised it from 709 to 712 linked classes out of 712, including its recipe provider, with zero unresolved member references. The H2 and compatibility bridge builds produced identical per-jar link counts and missing member references for all 70 jars.

The per-jar scoreboard and grouped errors give the exact names, including each missing member descriptor and a representative class for each JVM error. [Per-jar counts](../../crates/decaf-hotspot/facts/26.3-link.tsv) · [Errors and unresolved members](../../crates/decaf-hotspot/facts/26.3-link-errors.tsv)

## Initial size and metaspace

Fabric produced 14,139 API classes, 56,674 declared fields, 112,500 declared methods and 2,597 constants across 580 enums. NeoForge produced 13,677 API classes, 57,764 fields, 114,972 methods and 2,583 constants across 594 enums. Full declaration parity, eager verification and complete enum initialization passed for both loaders on the H2 and compatibility bridges.

| Surface | Jar bytes | API plus carriers | Lazy incremental metaspace | Eager incremental metaspace |
|---|---:|---:|---:|---:|
| Fabric, H2 | 21,909,002 | 16,816 | 1.59 MiB | 86.47 MiB |
| NeoForge, H2 | 20,991,820 | 15,855 | 1.57 MiB | 86.16 MiB |
| Fabric, compatibility bridge | 19,690,059 | 16,816 | 1.59 MiB | 80.27 MiB |
| NeoForge, compatibility bridge | 18,779,305 | 15,855 | 1.57 MiB | 79.89 MiB |

Agentbox standard-4, Temurin 25.0.5+8, three fresh processes per mode. The table reports the median increase in the JVM Metaspace pool's used bytes over the pre-probe sample. Each lazy process requested only `Identifier` and resolved its declarations, defining five shim classes. Each eager process defined every class in its artifact. The index was enumerated before both samples. [All 24 measurements](../../crates/decaf-hotspot/facts/26.3-metaspace.tsv)

## Initial runtime results and remaining members

The H2 release probe used bridge commit `5df241ba8` and the spike entrypoint driver. H2 counts opaque results and throws `decaf.rt.Refused` when the reference cannot be represented exactly. These failures occur after successful JVM linkage.

| Mod | H2 release result |
|---|---|
| Runes | Three registrations and two unknown calls. `Identifier.fromNamespaceAndPath` refused ambiguous host identity for the live value `runes:crafting`. |
| Collective | `FabricLoader.getGameDir` refused ambiguous host identity for the path `/horizon/game` before registration. |
| Nature’s Compass | `PermissionTypes.BOOLEAN` produced a counted opaque result before registration. |
| Carry On | One attachment registration. The mod caught counted opaque results from `ModConfigSpec.Builder.push` and `comment`. |

The two H2 identity cases need a host allocation identity that survives conversion to Java and back. For other unknown calls, the result depends on the receiver, arguments and active Decaf context. The complete per-artifact facts table lists the signatures and route IDs. The runtime reports below list the specific members exercised without an exact host model. [H2 histogram and refusals](../../crates/decaf-hotspot/facts/26.3-counted-h2.tsv)

To list operations that always refuse on these bridge revisions, run `python3 crates/decaf-hotspot/tools/shimgen/limits.py OUTPUT_DIRECTORY`. This prints each route ID, owner, member, descriptor, operation and reason. Fabric has 6,450 instance writes, 180 static writes and 832 constructors with an external superclass. NeoForge has 6,206 instance writes, 239 static writes and 716 such constructors. Complete lists are in agentbox storage under `decaf-hotspot-shims/977250daa-h2/fabric-limits.tsv.gz` and `decaf-hotspot-shims/977250daa-h2/neoforge-limits.tsv.gz`.

The four release entrypoint probes used the spike's original driver. Runes finished with 15 registrations including all three rune pouches, with seven counted calls and no bridge refusals. H5a then ran the same full artifact with nested BundleAPI initialization in three fresh release processes. All three matched the interpreter's ordered 17 registrations, including the typed pouches, with nine counted calls, zero bridge refusals and zero initializer failures. Collective counted the two unmapped `MapColor` fields. Carry On registered its attachment and counted six config calls. Nature's Compass counted 14 calls and stopped at a null config builder. An initial debug-build Runes run terminated with SIGSEGV without a JVM error report. The release reproduction completed. The cause of the debug process failure is unverified.

Jade's own Fabric class tweaker widens `GameRules.registerInteger`. The shared Fabric artifact stopped at that access check after seven counts. With `--fabric-rules Jade-mc26.3-Fabric-26.3.5.jar`, H5a reproduced the interpreter's `ran-hollow`, zero registrations and eight identical member counts across three fresh processes, with zero refusals and zero failed entrypoints. Two optional JEI and ModMenu classes remained absent during standalone class linking. The pack-specific archive is `decaf-hotspot-shims/977250daa-compatibility/jade-fabric.tgz`.

The histogram records every observed counted member, including its exact descriptor when supplied by the host. Runes' `ItemLore#CODEC` counts identify lore the host could not encode, and its shape and serializer calls cross state or arrays the spike bridge cannot represent exactly. The old bridge reaches config builder calls without a persistent runtime heap. H4 supplies that heap and handle binding for H2. Write-through for host fields depends on the bridge implementing H4's put opcodes. [Compatibility bridge histogram](../../crates/decaf-hotspot/facts/26.3-counted.tsv)

## Initial build artifacts and integration

Each archive contains `shims.jar`, `facts.txt` and `sources.json`. The H2 builds compiled the generator with the H2 Java bridge and ran against its native implementation. Use the matching artifact for the bridge on the runtime classpath. [Fabric inputs](../../crates/decaf-hotspot/facts/26.3-fabric-sources.json) · [NeoForge inputs](../../crates/decaf-hotspot/facts/26.3-neoforge-sources.json)

| Bridge | Agentbox storage key | Archive SHA-256 |
|---|---|---|
| H2 | `decaf-hotspot-shims/977250daa-h2/fabric.tgz` | `f941fe299f14bd2a790540980c1e668f736f9516b3b662739c531af8a03fa652` |
| H2 | `decaf-hotspot-shims/977250daa-h2/neoforge.tgz` | `e94fcb81e473f5b5a6c0751d4c73d1c8e1a6501fbd658c522f8cabe862053f0f` |
| Compatibility | `decaf-hotspot-shims/57c40b4f3/fabric.tgz` | `5b481d33d8e80c65c63444c6ade7582ae4a5fed70eee448e7f2bb91767dcf547` |
| Compatibility | `decaf-hotspot-shims/977250daa-compatibility/neoforge.tgz` | `fbff01f039543bd9050b5fcaf489a0e52a1cc05aa7b65d76495d56c90096209f` |

The H3 hooks in the shared crate are `java/decaf/rt/ModClassLoader.java` and `ShimFields.java` for inherited-field resolution, `src/facts.rs` and `src/bridge.rs` for abstract carriers, and `scripts/build.sh` for the generator's new location. H2 merges cleanly. Combining H3 with the independent H6 branch requires resolving edits to `ModClassLoader.java` and `scripts/build.sh`. Apply the H6 sandbox transformation before the H3 field rewrite and compile both source sets.

Crate formatting and the Java/JNI fixtures passed on H3 and on the H2 integration. The H3 crate's Rust test passed. Its Clippy run reported the nine inherited diagnostics in the spike's bridge and main files. The H2 integration passed Clippy with warnings denied and all three native tests. Both main-workspace fast binaries built. The Python real-mod suites ran 27 tests with one skip and zero failures.

Full Python discovery ran 357 tests and found five failures in the vendor-copy tests, with four skips. The base branch's `mod/src/runtime/mod.rs` lacks the existing interpreter method `invoke_static_site_with_args`. It differs from `tools/vendor.py`'s expected copy by that method alone. A rerun limited formatting of large assertion diffs to collect all five failures. Regenerating the vendor copy in a disposable checkout and running the standard full command there produced 353 passes, four skips and zero failures. H3 does not change either interpreter file.
