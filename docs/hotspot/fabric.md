# Fabric on HotSpot

Ordered registrations match the interpreter for 40/40 corpus jars on `aca4eb799`, which merges H1, H3, H4, H6 and H8. Runes contributes 17 registrations, Architectury contributes one and the other 38 jars register nothing on either runtime. Verdicts agree for 22/40 jars, and verdict and counted-call histogram together for 16/40. All three measures agree for 16/40.

## Loader contract

The launcher collects Fabric candidates across all top-level roots before selecting nested libraries. It walks declared `jars` recursively on the selected side, deduplicates identical archives and passes the complete candidate set and all roots to Decaf's version resolver. The newest compatible copy wins where Decaf can prove the choice. Its bounded resolver reports ambiguous version or alias constraints. Duplicate root ids or occupied aliases refuse the launch. The selected archives supply bytes, classes, resources, metadata and services to one host and one Java mod class loader. That loader finds a class or resource through a package index (`decaf.rt.JarIndex`) that returns `URLClassLoader`'s own answer in `URLClassPath`'s order, and after resolve the host keeps the linked classes' bytes rather than their parsed form ([scale.md](scale.md), scale-2).

Bundled ids in Decaf's `dependencies::HOST_PROVIDED_MODS` contribute no URLs, mixins or entrypoints. The host supplies their API and state. Other nested mods contribute entrypoints in the same stage order as top-level mods. This intentionally differs from the interpreter's single-root probe, which links nested classes and runs their bootstrap injectors but invokes only root declarations. H8's boolean `nested_entrypoints` marks a launch whose requested stages include a selected nested declaration, including a declaration that later fails.

The context loader prefers the parent for JDK, Decaf, Minecraft, loader and Fabric API packages, including `net.fabricmc.fabric.impl`, and for game libraries such as Gson, Guava and SLF4J. A library the game does not ship, night-config among them, is child-first: a mod that bundles its own copy loads it, as Knot does, and a mod that bundles none still finds a copy on the host class path. Mod classes and their class resources share one identity throughout the selected set. Within a stage, entrypoints run in mod-id order, then declaration order: Fabric Loader 0.20.1's `ModResolver` sorts the selected mods by id and adds them in that order, with no shuffle outside a dev launch (`tests/oracle/RealpackOracle.java resolve` prints the real order). Until the real-pack loader round (2026-12-09) Decaf ran them dependency-first, which put a library's entrypoint before a dependent whose id sorts first. Each declaration owns a receiver. A typed lifecycle `FabricLoader.getEntrypoints` query and the later stage obtain the same object. Repeating a declaration creates a distinct slot. Explicit static methods need no receiver.

| Requested kind | Stages on the selected side |
|---|---|
| `fabric` (default) | `main`, then `server` |
| `fabric-client` | `main`, then `client` |
| `main`, `server`, `client` | Only that kind |
| `main-client` | Only `main`, with a client host |
| A comma-separated list | Each named kind in the supplied order. Including `client` selects the client host |
| A custom key | Decaf's explicit zero-argument, void `Class::method` contract |

Entrypoints may be strings or objects with a `value` and an adapter. Decaf resolves its default and Kotlin adapter markers. Other adapters and class-only custom declarations produce stage failures. A matching lifecycle query uses the declared initializer interface. An unsupported typed query with matching declarations counts through the bridge.

### Why a launch refuses, and in which stage

`loader::fabric::prepare_staged` returns a `Refusal { stage, reason }`, and `--facts-json` and the plain report both carry them (`stage`, `reason`/`error`). The stage names the rule that said no:

| Stage | Rule | Fabric Loader |
|---|---|---|
| `load` | A jar is unreadable, has no `fabric.mod.json`, or no root loads on this side. A mod whose `environment` is `client` is skipped on a dedicated server. A mod limited to `server` is not yet skipped on a client by either runtime (`NativeJar` has only `client_side_only`); no corpus jar declares it. | `ModEnvironment.matches` through `V1ModMetadata.loadsInEnvironment`; the skipped mod lands in `envDisabledMods` and is removed from the set (`ModResolver`) |
| `resolve` | A `depends` entry no selected mod, `provides` alias or host-provided id answers, an occupied id or alias, or an ambiguous version choice. | `ModResolver.resolve` throws `ModResolutionException` ("Some of your mods are incompatible with the game or each other!"). `FabricLoaderImpl.load` turns it into a fatal `FormattedException`, and this happens in `setup()` before any entrypoint is registered |
| `seed` | Decaf could not seed its host or evaluate the load decisions for the selected set. | none: Decaf's own limit |
| `discover` | The set resolved, and the requested stages name no entrypoint on this side. | `Hooks.startServer` invokes `main` then `server`, `Hooks.startClient` invokes `main` then `client`, and nothing else |

The order is the point. Dependency resolution runs first, so a mod with an unmet `depends` is a `resolve` refusal even when it declares the entrypoint the launch asks for. Until 7 December the parity harness read any refusal that ran no phase as `no entrypoint` (it discarded HotSpot's `reason`), which hid why nine Fabric jars stopped: `midnightlib` (`fabric-resource-loader-v0`), `moreculling` and `combat-hitbox` (`cloth-config`), `InventoryProfilesNext` (`fabric-language-kotlin`, `libipn`), `sodium-extra` (`sodium`), `bannerpoint` (`fzzy_config`), `entity_model_features` (`entity_texture_features`), `fancymenu` (`konkrete`, `melody`) and `lithium` (`mixinextras`). `iris` (`sodium`) was hidden the same way. All ten declare the entrypoint for their side; the launcher never got that far. HotSpot was right for nine. For `lithium` it was wrong: Fabric Loader supplies `mixinextras` itself (next paragraph but one). The interpreter's single-jar probe (`horizon-native-java <jar> <kind>`) never reads `depends`, so it enters them. It is the folder-mode planner, `dependencies::plan`, that reports `missing`.

Fabric Loader's own nested mod answers a dependency too. `fabric-loader-0.20.1.jar` nests `mixinextras-fabric-0.5.5.jar` (`id` `mixinextras`, alias `com_github_llamalad7_mixinextras`), so a `depends` on either resolves when the declared range admits 0.5.5. Decaf answers it with the rule H7's weave applies to the same range (`mixin::compat::admits`, [mixin.md](mixin.md), "Only MixinExtras 0.5.5"), and a range it cannot read stays a `resolve` refusal. Until `hotspot-compat` (2026-12-08) the resolver named `mixinextras` as missing, which refused Lithium (`"mixinextras": ">=0.5.5"`) although the host's `FabricLoader` model already listed the container. Lithium now reaches its Mixin config plugin, which reads a file (`FileInputStream`, the file I/O workstream's). A nested older `mixinextras` copy (the common Jar-in-Jar bundle, `konkrete`'s 0.5.4) is dropped, as Fabric drops it for its own 0.5.5, when it is in the allow-list the real resolver was checked against ([mixin.md](mixin.md), "Nested older copies"). Any *other* provider of either id (a root or nested jar whose `id` or `provides` names one, at any version) refuses at `resolve` instead: Fabric would choose among the providers and Decaf runs only the loader's copy, so it does not model the choice (hotspot-compat review). So does a `depends` range for either id that leaves 0.5.5 out, or a `breaks` range that takes it in ([mixin.md](mixin.md), "Only MixinExtras 0.5.5").

`fabric-resource-loader-v0` is not a model gap. A pack with Fabric API installed answers it with the module Fabric API nests (`fabric-resource-loader-v0`), which is a candidate like any other nested mod, so Debugify and Moog's End Structures resolve with Fabric API in the pack, as they do on the real loader. Without Fabric API the real loader refuses them too (`RealpackOracle resolve`, real-pack loader round). Adding the id to `HOST_PROVIDED_MODS` (main's #730) would make Decaf accept Debugify alone, where the real loader refuses it.

### Real-pack resolver rules

The real-pack loader round (2026-12-09) and its review round added these resolver answers. Each was checked against `fabric-loader-0.20.1.jar` with `tests/oracle/RealpackOracle.java resolve`, under `unshare -rn`. The review round's shapes are fixtures in `loader::fabric::tests::resolve_cases`, which records the real loader's answer for each. The ignored test `resolve_cases_are_fabric_loaders_answer` asks the oracle again (it needs `DECAF_FABRIC_LOADER_JAR` and `DECAF_FABRIC_ASM_CP`).

- **A nested mod whose `depends` names an id no candidate has is left out.** Nested mods are optional to Fabric's solver, so the real loader drops one it cannot satisfy and loads the rest. Example: Cardinal Components API alone selects only its root. Decaf drops such a candidate, and then any nested candidate that needs it, until nothing changes (`nested_jars::prune_unsatisfiable_nested`). Only the loader's true builtins answer without a candidate: `java`, `minecraft`, `fabricloader`, and MixinExtras by id and alias. The ids the host serves itself (Fabric API's modules) count only through a candidate. Until the review round they counted always, which kept 4 of Cardinal Components' nested modules the real loader leaves out. The pruning decides only the case with no provider at all. A provider with the wrong version, or an id only a mod for the other side has, keeps the candidate, and the final-set check below refuses if Fabric would not take it.
- **A nested mod is selected only with a parent.** Fabric selects a nested candidate only while one of its parents is (`isAnyParentSelected`). Discovery records every parent of each candidate (`NestedCandidate::parents`, merged when the same bytes are nested twice), and the pruning drops a candidate whose parents are all gone. A second root nesting the same bytes keeps it.
- **A `depends` only a mod for the other side has is ignored.** `ModResolver.findCompatibleSet` (offsets 24–262) turns a dependency into a suggestion when no candidate that loads on this side has the id and one in `envDisabledMods` has a version the range matches. Example: Emotecraft with Fabric API on a server depends on three client-only Fabric API modules. Decaf applies the same rule (`loader::fabric::env_disabled_answers`) to the root and nested candidates that do not load on this side. It is a strict allow-list: schema version 1, the exact id, and a range `mixin::compat::admits` reads as matching. The client-only roots go into the pruning too, so a nested mod that depends on one is kept, as Fabric keeps it.
- **A host-provided nested module counts only when Decaf proves Fabric selects it.** Whole-pack discovery drops a nested `fabric-api-base` (the host answers it), but the real resolver saw it. It answers a `depends` only when it is proven: its parent is selected, each of its own dependencies has a provider whose version its range provably matches, and none of its `breaks` or `conflicts` can match (`nested_jars::proven_host_dropped`). Example: Simple Voice Chat, WorldEdit and Trade Cycling nest an older Fabric API networking module beside Fabric API's newer one, which needs `"fabric-api-base": "*"`. An unproven one answers nothing. One that names the id being forced to its newest copy refuses, because Decaf cannot say whether Fabric takes it. Before the review round, any such candidate answered: a base Fabric could not select made Decaf pick `aaa_lib` 2.0.0 where the real loader picks 1.0.0.

**The final set is checked as Fabric's solver checks it** (`loader::fabric::final_set_problem`). After selection, every root and selected nested mod must have:
- each `depends` satisfied, within its range, by a selected mod (id or `provides`), a builtin (`fabricloader` 0.20.1, `java` 25, `minecraft` 26.3, MixinExtras 0.5.5), a proven host-provided candidate, or a mod for the other side (`env_disabled_answers`);
- no `breaks` that matches any of those, or any host-provided candidate;
- a selected parent, if it is nested;
- no declared schema version other than 1.

Otherwise the launch refuses at `resolve`, naming the mod, the id and the range. Ranges are read by both of Decaf's readers (`nested_jars::fabric_range_matches` and `mixin::compat::admits`); where both answer they must agree, and a range neither reads refuses. Before the review round, ranges and `breaks` were never checked on the final set, so a pack Fabric refuses could run clean. The check may refuse sets Fabric runs (it does not model Fabric leaving out a nested mod because it breaks something), but it never passes one Fabric refuses, with one exception. A dependency on an id the host serves (`HOST_PROVIDED_MODS`, Fabric API's modules) that no candidate in the pack has at all is answered by the host's own Fabric API surface. Real Fabric refuses "requires fabric-api, which is missing". Decaf stands in for an installed Fabric API, which the single-mod board corpus relies on. Once the pack has a candidate for the id, only that candidate's version answers.

A document with no `schemaVersion` is Fabric's V0 format, which reads `requires` and `initializers` rather than `depends` and `entrypoints`. Decaf still reads it as V1 everywhere. That is a known gap, left for a later round: the fixtures of every Decaf test suite are written that way.

A Fabric API module's own entrypoints (`NetworkingImpl::init`, `CommonPacketsImpl::init` and so on) name classes the host serves as generated shims, since `net.fabricmc.fabric.` loads parent-first. Such an entrypoint is counted, as `<class>#<method>()V`: neither the module's code nor the shim runs, and the run says what it skipped (`Entrypoints.hostShim`). The allow-list has three conditions: the name is in `net.fabricmc.fabric.`, the parent defined the class, and the class has ShimGen's `(decaf.rt.Marker)` constructor. It is counted only when Fabric's `DefaultLanguageAdapter.create` would build it (`Entrypoints.shimEntrypointProblem`):
- the default adapter and a public class;
- for a class-only entry, a concrete class the stage interface is assignable from, with a public no-argument constructor;
- for `::name`, exactly one public `()V` method of that name and no field of that name, and for an instance method the same constructor rule.

Anything else fails with Fabric's reason, instead of a hollow run (an abstract shim class ran hollow before the review round). Any other entrypoint class outside the mod set still fails "outside the selected mod set". Before, all 18 Fabric API entrypoints of the real pack failed that way.

### `fabric.mod.json`

Every reader of `fabric.mod.json` goes through one function, `horizon_native_java::fabric_mod_json` (`fabric_json.rs`). It accepts exactly the leniencies of Fabric 0.20.1's reader that its module docs list, each checked against the real loader:
- raw control characters in strings;
- a BOM, only when Fabric reads the document once (its first key other than `$schema` is `schemaVersion`; otherwise `readModMetadata` rewinds and Gson fails on the BOM);
- `\'`;
- a backslash before a line feed;
- content after the root object.

It refuses:
- a key named twice outside `custom` (inside it, Fabric's last-wins map is modelled);
- invalid UTF-8;
- a non-object root;
- a `schemaVersion` that is not an integer;
- a schema-1 `custom` that is not an object ("Custom values must be in an object").

Five real-pack documents (BCLib, BetterEnd, BetterNether and two of WorldWeaver's nested mods) have raw newlines in `description`. Decaf refused those mods at load, and other sites read the documents strictly and silently got nothing (BCLib's nested jars, `provides`).

### Mixins and load counts

The launcher runs Decaf's bootstrap mixins once over the selected providers. A throwing callback prevents entrypoint stages. Until H7 runs bootstrap on HotSpot, Java can initialize a second copy of a class whose static state already exists in the interpreter. H5a permits the load and counts `Owner#<load>()V`. Runes exercises four such classes, including the owner of its registered BundleAPI component. The two heaps still hold distinct objects. The snapshot of initialized classes is taken after the entrypoint checks, because a mixin config plugin's `onLoad` runs there on the same host and sets statics the mod's entrypoint reads. Collective's two config plugins initialize three `DuskConfig` classes that way.

Decaf's certain mixin load failures count and refuse. Uncertain loads count and continue. The guard includes known vanilla descendants of failed targets and the game shim surface so parent delegation cannot bypass a failed superclass. An own-jar target needing a selected weave refuses until H7 supplies its transformed bytes. For a mixin targeting another selected jar, Decaf's provider-local weave plan reports `TargetOutsideJar`. In the generated root-to-nested regression, the interpreter calls the target, skips the throwing mixin callback and records zero host calls. HotSpot permits the call with one explicit load count for the unwoven target. The same check looks across sibling roots and nested libraries. Every other plan a selected config lists for a class of a provider counts that class's load too: a plan the bounded weaver rejects, a `@Redirect`, or a plugin that may veto it, would change the class on real Fabric, or fail its load. Only `NotInConfig` and `OtherSide` are exact, because real Mixin applies nothing for them. The report supplies H7 each config's provider, path and classpath index.

A class on no path counts as well. The JVM raises `NoClassDefFoundError` where bytecode resolves a missing class, whether a mod package or a parent-first game package names it, and a reflective `Class.forName` raises `ClassNotFoundException`. Mod code may catch either and continue, so the shared `ModClassLoader` records every lookup it fails and the launcher counts one `Missing#<load>()V` per record, for the NeoForge loader too. The absence is Decaf's, not necessarily the pack's: an optional dependency the real pack supplies would answer. The interpreter counts the unresolved call or field instead, with a different key. A missing game library was one source: Architectury needs `com.mojang:logging` on the class path. Since the real-pack loader round, the parent has Minecraft's own `logging-1.7.12.jar`, as the real server's class path does (`scripts/fetch_mojang_logging.sh`). `LogUtils` loads, and its calls count (COUNT family, [sandbox.md](sandbox.md), "Game libraries").

The H8 facts snapshot records loader counts before serializing, distinguishes the interpreted bootstrap phase from entrypoints and includes `nested_entrypoints`. With H6 present, the stage checks the trusted sandbox refusal counter around each invocation. A mod that catches a sandbox exception still leaves a failed stage. H1 owns the VM attachment, native boundary and shutdown after the archive directory drops.

### ModContainer metadata

A mod that asks its container for its metadata or origin (`ModContainer#getMetadata`, `#getOrigin`) gets the object Fabric Loader 0.20.1 builds, or the call is counted. On HotSpot every call on a container dispatches through the shim `ModContainerImpl`, so a call names that class as its owner. Before `hotspot-modmeta` (2026-12-09) no host arm matched it, and every such call was a counted placeholder (real-pack row 4 in [scale.md](scale.md)).

**Approach: a host model over the production shim classes, not the real loader's classes.** The shim surface already holds `ModContainerImpl`, `V1ModMetadata` and `ModOriginImpl` under their real names and hierarchy, so a handle the host allocates as one of them has the exact class `getClass()` reports on real Fabric. Running the real loader classes (Fabric Loader is Apache-2.0) was considered and rejected for this round:

* they would replace the shims of the same names in the production shim artifact, which is the shim workstream's;
* the closure behind `V1ModMetadata` and `ModContainerImpl` is large (`ModCandidateImpl`, the loader's gson reader, `Log`, the dependency and version classes);
* `SemanticVersionImpl` would fork `hotspot-gamemodels-r2`'s exact shim for it;
* the host's mod set and a Java-side loader would have to agree on identity.

The answers live in an allow-list, `horizon-native-java/src/fabric_exact.rs`, which is on only when the HotSpot launcher calls `StdHost::set_exact_fabric_mods`. The module's docs carry the full member table.

**The exact-shim gate.** A handle crosses into Java as a bare object of its shim class: no constructor runs, every member routes back to the host, and the JVM itself answers `getClass`, `equals`, `hashCode` and any `Object` method the class does not override. That object is exact only for a class on `LOADER_EXACT_SHIMS` (`crates/decaf-hotspot/src/loader/exact.rs`), one justification per entry:

| Class | `final` | Declares | Why the bare shim object is the real one |
|---|:---:|---|---|
| `ModContainerImpl` | no | `toString` | every container is `new ModContainerImpl(candidate)`; `toString` is the host's |
| `V1ModMetadata` | yes | — | one per schema-1 document, kept by its container; `equals`/`hashCode` are `Object`'s on real Fabric too |
| `BuiltinMetadataWrapper` | no | — | `createBuiltin`'s wrapper for `java` and `minecraft` |
| `ModOriginImpl` | yes | `toString` | one per container; `toString` is the host's |

`tests/modmeta/shapes.txt` pins each class's modifiers, superclass, interfaces and the class declaring `equals`, `hashCode` and `toString`. A unit test in `exact.rs` ties the list to that file, and `tests/fabric_modmeta.rs` (`every_loader_exact_shim_matches_the_real_loader`) checks that the real loader jar and the production shim jar both print exactly it. The launcher turns the exact surface on only when the facts hold all four as concrete, non-adapter shims (`loader_exact_shims_present`); the spike facts in `facts/fabric.txt` hold none, and a run on them keeps the base behaviour. With the gate on, a container crosses as `ModContainerImpl` on every path that returns one (`getModContainer`, `getAllMods`, `EntrypointContainer.getProvider`, whatever the declared type), never as a `ModContainer$$Impl` carrier. A metadata or origin handle whose class is not on the list, or not in the facts, is counted where it was answered and crosses as that call's placeholder. This list is the loader half of the single allow-list `hotspot-gamemodels-r2` builds for bare allocation (`is_verified_exact_shim`), and its entries carry over as they are.

**Identity.** Real Fabric keeps every container, its metadata and its origin strongly for the JVM's lifetime. The bridge pins each such Java object with a JNI global reference for the session (`State::pin_loader_singleton`), so `==`, `WeakHashMap` and `IdentityHashMap` hold after a collection. The probe checks this under allocation pressure, without `System.gc()`: a control weak reference minted alongside must clear first.

In short:

| Member | On HotSpot |
|---|---|
| `ModContainerImpl#getMetadata` (both descriptors), `#getInfo`, `#getOrigin` | exact: a `V1ModMetadata` / `ModOriginImpl` handle |
| `getMetadata` on any other container with a known class (`java`, `minecraft`: `BuiltinMetadataWrapper`; any other schema-1 document: `V1ModMetadata`) | an id-only handle: `getId` exact, every other member counted |
| `getId`, `getType`, `getSchemaVersion`, `getName`, `getDescription`, `getEnvironment`, `containsCustomValue`, `containsCustomElement` | exact (`getType` and a built-in's `getId` are the interned literal, as their `ldc` is; `getId` and `getDescription` are one object per receiver) |
| `ModContainerImpl#toString` | exact when the version text is one Fabric prints unchanged (`fabric_version_display_class`, checked against Fabric's parser by `the_version_classifier_agrees_with_fabrics_parser`); counted otherwise (`2026.01.05` prints as `2026.1.5`) |
| `getClass`, `equals`, `hashCode`, `Object.toString` on the metadata | exact (the JVM's own on the shim object) |
| `ModOriginImpl#getKind`, `#toString`; `#getParentModId`, `#getParentSubLocation` on `NESTED` | exact |
| `getVersion` | exact only once the version crosses as `SemanticVersionImpl` (`hotspot-gamemodels-r2`); counted until then |
| authors, contributors, contact, license, provides, dependencies, custom values, icon path, `getPaths` | counted (each returns a loader class Decaf does not model) |
| a member that throws on real Fabric for the origin's kind | counted |
| `ModContainerImpl#getRootPaths`, `#getRootPath`, `#getPath`, `#findPath`, `#getCodeSourcePaths` | counted (Decaf's file systems are not the loader's) |

A mod is exact only when Decaf holds the same document and the same jar real Fabric would: a jar-sourced, strict-JSON, `schemaVersion` 1 `fabric.mod.json` whose id is the provider's, met once in the run, with a non-empty `version` (Fabric throws on `""`) and no root key written twice (Fabric merges two `custom` objects, where a JSON parser keeps the last). A command-line jar has a `PATH` origin over its real path, which is what `ModDiscoverer` takes (`LoaderUtil.normalizeExistingPath`, `toRealPath()`) for a mods-folder jar and for `fabric.addMods` alike. This is a judgement call: a pack installed elsewhere prints its own path, and Decaf prints the path of the jar it opened. A Jar-in-Jar archive has a `NESTED` origin over its one parent's id and its zip entry name. An archive with two parents is left out, because real Fabric names whichever parent parallel discovery added first. The loader's own `fabricloader` mod is exact as well: its metadata is the 0.20.1 jar's own `fabric.mod.json`, verbatim (JamLib's `Platform.getModLoader` reads its id, name and version). Its origin, a `PATH` over the real loader jar, is counted. The other built-ins (`java`, `minecraft`, `mixinextras`), the Fabric API modules the host provides, an ambiguous Jar-in-Jar copy, `schemaVersion` 0 or lenient documents, and a duplicate id keep their container but are not exact. `getOrigin` on one of them is counted. `getMetadata` on one is an id-only handle when its class is certain: `BuiltinMetadataWrapper` for `java` and `minecraft` (`ModCandidateImpl.createBuiltin`), `V1ModMetadata` for a schema-1 document. Only `getId` is answered on it; anything else is counted. A mod that loops `getAllMods()` calling `getMetadata().getId()` needs no more, and Servux's `StringUtils.getModVersion` does exactly that. Without the id-only handle, the parity board showed servux stopping one call earlier, at the first built-in, instead of at its own `getVersion`.

`crates/decaf-hotspot/tests/fabric_modmeta.rs` pins the answers against the real loader. `tests/modmeta/Oracle.java` builds containers with Fabric Loader 0.20.1's own `ModMetadataParser`, `ModCandidateImpl` and `ModContainerImpl` (plain and nested). Its output must equal `tests/modmeta/expected.txt`, and a probe mod must see the same lines on HotSpot. Set `DECAF_FABRIC_LOADER_JAR`, `DECAF_MODMETA_SHIMS` (the production `fabric` shim release) and `DECAF_FABRIC_CP` to run it, and `DECAF_REQUIRE_MODMETA=1` to make a missing input fail. Run it under `unshare -rn`. One identity residual remains: real Fabric shares one `""` across every mod without a description, and the bridge does not.

## Per-jar comparison

Each row summarizes three fresh processes per runtime on x86-64 agentbox standard-4 with Temurin 25.0.5+8 and the shared H3 Fabric surface. S runs `main,server`, C runs `main,client`. The client role applies to a client-only root or a root declaring client without main. Each root runs with its declared libraries. All 120 HotSpot processes exited with status zero. The three repetitions agreed on verdict, registration sequence and call multiplicities.

I/H gives interpreter and HotSpot values. Registration comparison checks the registry, id, presence of a declaration and its exact type in order. Runes includes `custom:data_component`, block and item declarations. Architectury has one `custom:attachment`. Calls include unknown host calls and bridge refusals. Excess sites count distinct keys whose multiplicity is greater on each runtime. An equals sign means full histogram equality. Nested identifies planned non-host nested entrypoints. An execute or discovery error with no verdict is a refusal. Six interpreter execute errors omit registration rows in the stock JSON. A reporting-only probe captured the host registrations on that path and the exact declaration types for Runes and Architectury. The remaining fields matched the stock probe.

| Jar (without .jar) | Side | Interpreter | HotSpot | Registrations I/H | Calls I/H | Excess sites I/H | Nested | Difference or refusal |
|---|:---:|---|---|---:|---:|---:|:---:|---|
| `AdvancementScreenshot+26.2-1.2.0` | C | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `BedrockSkins-26.3-2.2.0` | S | ran-hollow | ran-hollow | 0/0 | 5/4 | 1/0 | — | JDK answers HexFormat.of |
| `CrashAssistant-fabric-26.2-26.3-1.11.14` | S | ran-hollow | ran-hollow | 0/0 | 4/4 | = | — | — |
| `CustomPlayerModels-Fabric-26.3-0.6.27f` | S | ran-hollow | refused | 0/0 | 4/16 | 3/0 | — | H2 FileSystem result and 16 H6 refusals outside the bridge context |
| `ImmediatelyFast-Fabric-1.17.1+26.3` | C | refused | refused | 0/0 | 0/0 | = | — | No selected entrypoint |
| `InventoryProfilesNext-fabric-26.3-2.3.8` | C | refused | refused | 0/0 | 1/0 | 1/0 | — | Requires fabric-language-kotlin and libipn |
| `Jade-mc26.3-Fabric-26.3.5` | S | ran-hollow | refused | 0/0 | 8/7 | 1/0 | — | H3 shared surface omits the pack access rule |
| `NoChatRestrictions-Fabric-MC26.3-v1.4.0` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `PatPat-1.3.2+26.3+fabric` | S | ran-partial | refused | 0/0 | 12/2 | 10/0 | — | H2 FileSystem and Optional results |
| `StringDupersReturn-1.0.0-Fabric-26.3` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `appleskin-fabric-mc26.3-3.0.10` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `architectury-fabric-22.1.7` | S | ran-hollow | ran-clean | 1/1 | 1/0 | 1/0 | — | JDK dispatches InvocationHandler.invoke |
| `armor-stand-poses-fabric-26.3-1.4.0` | S | ran-hollow | ran-hollow | 0/0 | 6/1 | 5/0 | — | H3/H4 codec builder calls |
| `baguettelib-26.3-Fabric-2.0.8` | S | ran-hollow | ran-hollow | 0/0 | 2/2 | = | — | — |
| `bannerpoint-fabric-1.2.0+26.3` | S | ran-hollow | refused | 0/0 | 1/0 | 1/0 | — | Requires fzzy_config |
| `clientsort-fabric-3.104.1+26.3` | S | ran-clean | refused | 0/0 | 0/1 | 0/1 | — | H2 FileSystem result |
| `cloth-config-fabric-26.3.161` | C | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `collective-26.3.0-8.88` | S | ran-hollow | ran-hollow | 0/0 | 6/7 | 2/3 | — | H6 URL.openConnection and three config-plugin class loads |
| `combat-hitbox-1.0.11` | S | ran-hollow | refused | 0/0 | 1/0 | 1/0 | — | Requires cloth-config |
| `e4mc-fabric-6.2.3-modern` | S | ran-hollow | refused | 0/0 | 13/1 | 2/1 | — | H2 FileSystem result |
| `entity_model_features-3.3.15-26.3-fabric` | C | ran-hollow | refused | 0/0 | 27/0 | 18/0 | — | Requires entity_texture_features |
| `entityculling-fabric-1.12.2-mc26.3` | C | ran-hollow | ran-partial | 0/0 | 5/1 | 1/0 | yes | H7 debug-screen accessor, H4 WorldVersion and an H6 thread handler count |
| `fancymenu_fabric_3.11.0_MC_26.3` | S | ran-hollow | refused | 0/0 | 6/0 | 5/0 | — | Requires konkrete and melody |
| `iris-fabric-1.11.7+mc26.3` | C | refused | refused | 0/0 | 0/0 | = | — | Requires sodium. Interpreter found no entrypoint |
| `jei-26.3-fabric-31.14.0.72` | S | refused | ran-partial | 0/0 | 1/3 | 0/2 | yes | Nested ConfigFabric completes. One charset encoder and two executor policy counts |
| `konkrete_fabric_1.11.1_MC_26.3` | S | ran-hollow | ran-clean | 0/0 | 1/0 | 1/0 | — | JDK answers String.toUpperCase |
| `lithium-fabric-0.26.4+mc26.3` | S | refused | refused | 0/0 | 4/0 | 3/0 | — | Resolver required mixinextras (fixed in `hotspot-compat`: now its config plugin's `FileInputStream`) |
| `locator-heads-2.5.0` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `mcwifipnp-2.1.4-26.3-fabric` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `midnightlib-fabric-1.10.0+26.3` | C | ran-hollow | refused | 0/0 | 4/0 | 4/0 | — | Requires fabric-resource-loader-v0 |
| `modernregsyncfix-2.0.0` | S | ran-clean | ran-clean | 0/0 | 0/0 | = | — | — |
| `moreculling-fabric-26.3-1.9.2` | C | ran-hollow | refused | 0/0 | 2/0 | 2/0 | — | Requires cloth-config |
| `naturally_trimmed-3.6.1+26.3-fabric` | S | ran-hollow | ran-clean | 0/0 | 5/0 | 4/0 | — | — |
| `runes-fabric-1.3.2+26.3` | S | ran-clean | ran-hollow | 17/17 | 0/13 | 0/10 | yes | Four bootstrap class loads and nine host calls |
| `servux-fabric-26.3-0.12.3` | S | refused | refused | 0/0 | 1/1 | = | yes | Same throwing bootstrap lookup |
| `shogi-fabric-26.3-26.3.0.3` | S | ran-hollow | ran-hollow | 0/0 | 9/9 | = | — | — |
| `sodium-extra-fabric-0.9.6+mc26.3` | C | ran-hollow | refused | 0/0 | 5/0 | 3/0 | — | Requires sodium |
| `sodium-fabric-0.9.3+mc26.3` | C | refused | refused | 0/0 | 77/76 | 2/1 | yes | Host owns lifecycle API. Renderer and root refusals below |
| `swinginglanterns-fabric-26.3-2.1.1` | S | refused | refused | 0/0 | 1/1 | = | — | Both reach Blocks.COPPER_LANTERN |
| `takeitout-1.2.1-26.3` | S | ran-clean | refused | 0/0 | 0/1 | 0/1 | — | H2 FileSystem result |

### Runes, Architectury, Sodium and JEI

- **Runes** registers both BundleAPI components during interpreted bootstrap. BundleAPI's nested main then runs before Runes' two declarations. The altar, stones and three typed pouches appear in interpreter order. HotSpot completes all stages and counts 13 calls across ten sites. Four are loads of `BundleAPI`, `CustomBundleContentsComponent`, its `Content` class and `CustomBundleContentsPredicate`. The remaining nine are one recipe synchronization, one persistent component builder, three lore codec reads, one recipe stream codec, two nested container-manipulator map reads and one shape union. H2 owns array marshalling, H3/H4 the codec and field projections, H4 the builder/recipe models and H7 the shared bootstrap identity. The interpreter reports zero calls.
- **Architectury** completes both stages and registers the typed `fabric:attachment_type` named `architectury:item_entity_lifespan` on both runtimes. The interpreter counts one reflection proxy invocation. The JDK dispatches the proxy directly and HotSpot reports ran-clean.
- **Sodium** refuses on both runtimes with zero registrations. Its bundled lifecycle module belongs to the host. Two non-host renderer entrypoints are selected, but their `net.fabricmc.fabric.impl` classes resolve to the H3 parent surface. H5a refuses these as entrypoints outside the selected mod loader. The root reaches H2's `Optional` conversion at `FabricLoader.getModContainer`. HotSpot counts 75 host calls and one bridge refusal. The interpreter counts 77, including `ModMetadata.getVersion` and `ChunkStatusTasks.lambda$full$0`.
- **JEI** runs the non-host nested ConfigFabric initializer. Its root fails at H2's conversion of `Path.getFileSystem`, so HotSpot reports ran-partial. The interpreter runs the root alone, counts `Charset.newEncoder` and refuses after a config serialization failure. Both have zero registrations. HotSpot counts three calls: the charset encoder read and two executor policy calls that H6 counts.

Ten single-root HotSpot launches refuse a missing dependency during resolution (stage `resolve`, see above). The standalone interpreter can enter those jars because its single-jar probe does not read `depends`. Lithium declares `mixinextras`, which Decaf's dependency planner does not supply. Several other differences arise from H2's modelled JDK objects, H4's host state, or direct JDK execution such as `HexFormat.of`. H6 owns side-effect accounting. H8 should preserve differences in failure stage, including the universal-jar probe's NeoForge subscriber pass on Collective.

Jade's declared class tweaker widens `GameRules.registerInteger`. The shared H3 surface retains vanilla access flags. A separate pack-specific run using H3's `--fabric-rules Jade-mc26.3-Fabric-26.3.5.jar` and matched jar/facts reproduced Jade's interpreter verdict, zero registrations and eight calls in all three processes. Pack generation must pass the selected rule declarations to H3. The table uses the same shared artifact for all 40 jars.

## Reproduction

The read-only `mixin-routing-corpus/fabric/` jars match all 40 SHA-256 digests in agentbox storage's `decaf-hotspot-spike/corpus.tgz`. Extract that archive and `decaf-hotspot-spike/libs.tgz` into `scratch/`. Extract `decaf-hotspot-shims/70d9b323f/fabric.tgz` into `scratch/h3-fabric/`. The real game library `com.mojang:logging:1.7.12` must also be on the classpath.

```bash
export PATH=/opt/jdk25/bin:/root/.cargo/bin:$PATH JAVA_HOME=/opt/jdk25
export LD_LIBRARY_PATH=/opt/jdk25/lib/server
spike=crates/decaf-hotspot
env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java
env -u RUST_MIN_STACK cargo build --locked --release --manifest-path "$spike/Cargo.toml"
out="$PWD/scratch/fabric-repro"
mkdir -p "$out/classes"
find "$spike/java" -name '*.java' -print0 | xargs -0 javac --release 25 -d "$out/classes" "$spike"/tools/shimgen/*.java
libs=$(ls "$PWD"/scratch/libs/*.jar | tr '\n' ':')
export DECAF_FABRIC_CP="$out/classes:$PWD/scratch/h3-fabric/shims.jar:${libs}$PWD/scratch/h3-input/logging-1.7.12.jar"
export DECAF_FABRIC_FACTS="$PWD/scratch/h3-fabric/facts.txt"
export DECAF_JVM_OPTS='-XX:+UseSerialGC -Xmx640m'
export RUNES_JAR="$PWD/scratch/corpus/runes-fabric-1.3.2+26.3.jar"

# Substitute the jar and stage list from the table. Repeat three times.
target/fast/horizon-native-java --json "$RUNES_JAR" main,server
unshare -rn "$spike/target/release/decaf-hotspot" run --kind main,server \
  --facts "$DECAF_FABRIC_FACTS" --cp "$DECAF_FABRIC_CP" "$RUNES_JAR"

env -u RUST_MIN_STACK cargo test --locked --manifest-path "$spike/Cargo.toml" --no-run
unshare -rn env -u RUST_MIN_STACK -u RUSTC_WRAPPER cargo test --locked --offline \
  --manifest-path "$spike/Cargo.toml" --test fabric_runes -- --ignored --nocapture
```

### Native stack

Release Runes passed **3/3 at `-Xss1m` and 3/3 at `-Xss512k`** with the shared H3 surface and H1 VM. Every run completed three entrypoints and reproduced all 17 interpreter registrations. H3's follow-up starts the VM on a Rust worker with a 32 MiB native stack. These results exercise the Java stack options on that runtime. The H1 base before this worker change separately passed 3/3 at each size with the full H3 surface. Earlier focused and spike-corpus tests also passed at both sizes and with the full lowmem profile. Diagnostic repeats on the original launcher confirmed 1,024 KiB and 512 KiB on the attached launcher thread. The observed 1 MiB segfault occurred only in the unoptimized build. H1 supplies the debug `-Xss4m` guard.

## Integration and validation

Inside `crates/decaf-hotspot/`, `src/main.rs` dispatches once through `src/loader/mod.rs` to `src/loader/run.rs`. H1 supplies VM creation, attach/detach and bounded shutdown. `java/decaf/rt/Driver.java` shares the class loader and exception formatter. `java/decaf/rt/ModClassLoader.java` exposes its per-class and per-instruction hooks to the Fabric subclass. `src/bin/parity.rs` provides the H8 facts reporter and `Cargo.toml` declares the launcher binary explicitly. The separate spike compatibility change lives in `tools/shimgen/SpikeShimGen.java` and `java/decaf/rt/MutableContainerShim.java`, with legacy field routing in `ModClassLoader.java`. H3's production generator lives under `tools/shimgen/`. `scripts/build.sh` compiles the runtime subpackages and both generator entrypoints.

Shared interpreter changes expose selected-archive bytes, host seeding without rediscovery, the selected bootstrap pass, dependency ids, vanilla hierarchy enumeration, tri-state load decisions and H8 facts. The corresponding files are `nested_jars.rs`, `lib.rs`, `bootstrap_mixins.rs`, `dependencies.rs`, `interface_mixins.rs`, `mixin_class_loading.rs` and `verdict.rs`, mirrored under `mod/src/runtime/` with `lib.rs` named `mod.rs` there. `crates/horizon-native-java/tests/fixture_interface_mixins.rs` checks the load lists against the interpreter's existing game hierarchy and plugin oracle. `tests/fabric_entrypoints.rs` and `tests/fabric_runes.rs` in the HotSpot crate exercise the JVM end to end.

All 16 HotSpot checks passed with the external Runes fixture enabled, including its 17 ordered registrations, declaration types and four bootstrap load counts. A default test invocation reports the reason for ignoring that fixture, and `--include-ignored` without it skips with a message. The generated pack test covers entrypoint caching, parent-first libraries, night-config child-first, an H6 stage refusal that the mod catches, cross-jar mixins, H8 load counts and archive cleanup. H6 answers a mod's resource lookups from its host model, so the fixture checks which loader defined a class by identity. Three further tests pin the counted loads above:

| Fixture | Interpreter | HotSpot |
|---|---|---|
| A mod package's absent class, `NoClassDefFoundError` caught | ran-hollow, `Api#call()I` ×1 | ran-hollow, `Api#<load>()V` ×1 |
| A game package's absent class, caught | ran-hollow, `NotInShims#call()I` ×1 | ran-hollow, `NotInShims#<load>()V` ×1 |
| `Class.forName` of an absent class, `ClassNotFoundException` caught | ran-clean, 0 | ran-hollow, `Other#<load>()V` ×1 |
| The first lookup again, uncaught | ran-hollow, `Api#call()I` ×1 | refused, `Api#<load>()V` ×1 |
| A config plugin's `onLoad` sets the entrypoint's static | ran-clean | refused, `Main#<load>()V` ×1 |
| An own-jar cancellable `@Inject` the weaver rejects | execute error, 0 | refused, `Target#<load>()V` ×1 |

The four lookup rows are the re-check's fixtures. For the uncaught one the interpreter skips the unresolved call and continues, where the JVM fails the entrypoint; both count. For the rejected weave the interpreter runs the target unwoven until the mod's own check throws. The native mixin fixture also passed its known game-subclass and uncertain-load cases.

H8's 70-jar parity tool, run before and after these three rules on the same base, changes no grade. Eleven rows gain one `<load>` count for the class whose `NoClassDefFoundError` already stopped the jar. InventoryProfilesNext for NeoForge goes from `ran-clean` to `hollow` on HotSpot, where the interpreter already reported `hollow`: its lookup of `org/anti_ad/mc/common/LogBase` fails and the mod continues. Collective for Fabric gains its three plugin loads. The tool gave the same comparison before and after the three rules on this base and on `c6966799c`: these are the only differences.

The interpreter library passed 764 tests with 6 ignored. Its CLI passed 11. All 424 integration binaries finished under `--no-fail-fast`, with 1,400 passed, zero failed and 12 ignored. Workspace and HotSpot formatting, mod formatting, both Clippy gates, vendor consistency and the fast interpreter/JVM build passed. The H3 Java/JNI shim fixture passed against the real interpreter. Python discovery ran 357 tests with four skipped. The dedicated real-mod suites ran 27 with one skipped.
