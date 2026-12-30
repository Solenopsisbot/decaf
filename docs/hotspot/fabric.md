# Fabric on HotSpot

Ordered registrations match the interpreter for 40/40 corpus jars on `aca4eb799`, which merges H1, H3, H4, H6 and H8. Runes contributes 17 registrations, Architectury contributes one and the other 38 jars register nothing on either runtime. Verdicts agree for 22/40 jars, and verdict and counted-call histogram together for 16/40. All three measures agree for 16/40.

## Server launch arguments

Standalone `run` and `ticks` use the game provider from their Fabric selection
for `--kind fabric` and the full server sequence `--kind preLaunch,main,server`.
They pass jar paths to discovery, configuration text to the virtual filesystem,
and the load-late setting as a system property. None of those tokens enters the provider's `Arguments`.
The report records this choice as `fabric_argument_policy: "resolver"`.
Only a successful selection and open with the pinned facts, routes and
parent shim definitions sets `fabric_argument_source: "resolver"`.

The isolated resolver checks its actual empty `Arguments` against the pinned
0.20.1 `MinecraftGameProvider`. It runs the server's `processArgumentMap` and
calls `getLaunchArguments` both with and without sanitization. Only two distinct
empty arrays qualify. On the pinned combined Fabric release, a direct API or
legacy query of the launch's loader then gets a fresh `String[]` for either
flag. Each query rechecks bridge admission, the current session's loader
identity and its verified surface, and adds exactly one host call. The
rewrite cache records this capability separately. Other receivers keep
their own methods.

Stage-only probes, `--facts-json`, clients and embedded game launches have
no such argument source. Those calls stay counted, as do unverified views,
reflective calls and method handles. This rule says nothing about a separate
vanilla launch that passes `nogui` or other game arguments.

### Local server option parsing

The 26.3 server library inventory in
`crates/horizon-native-java/src/fabric_server_bootstrap_classes_26_3.txt`
pins jopt-simple 5.0.4 at SHA-256
`df26cc58f235f477db07f753ba5a3ab243ebe5789d9f89ecf68dd62ea9a66c28`.
The standalone runtime omits this jar. For a launch with a verified argument
source, a local computation can use its empty-input semantics. This adds no
library to the class path. Ordinary library policy, class lookup, reflection
and method handles keep their normal behavior.

The proof uses the woven method's original instructions. It accepts a fresh
`OptionParser()`, one or more distinct literal ASCII alphanumeric option names
of at most 64 characters, optional `withRequiredArg()`, an optional
`withValuesConvertedBy(new PathConverter())`, optional
`allowsUnrecognizedOptions()`, and one `parse(String[])`. Each parser, spec
and result has its own reference slot. Any escape, alias, overlapping slot,
jump into the setup or a query, handler covering setup or unrecognized use
leaves the original code in place. A query may read a recorded spec only via
`OptionSet.has(OptionSpec)` or `OptionSet.valueOf(OptionSpec)`. Each operand
is still evaluated. The input producer, option tests, branch targets and
remaining sandbox checks all stay in the method.

To reproduce the semantics, inspect the pinned jar's methods below.

* The `OptionParser(boolean)` constructor registers a fresh
  `NonOptionArgumentSpec` under `[arguments]`.
  `accepts` validates the singleton name and registers a fresh builder.
  `OptionSpecBuilder.withRequiredArg` replaces that builder with a fresh
  spec which requires a value if present. Only `required()` would require
  the option itself. The proof excludes it, option dependencies and defaults.
* `PathConverter.<init>` stores the zero-length properties array.
  `withValuesConvertedBy` stores the converter. Neither performs conversion.
* `OptionParser.parse` constructs an `ArgumentList`, installs the positional
  spec in the `OptionSet`, then tests `hasMore()`. On an empty array it
  runs no argument handler. The availability and required-option checks
  have no constraints to enforce. The model checks the actual array at the
  call. A null or nonempty array produces a counted refusal on the parse member.
* `OptionSet.addWithArgument` uses an identity map. `has` queries this map,
  and `valuesOf` consults defaults for an absent spec. `valueOf` returns
  null for an empty list. No path conversion or filesystem operation runs.

The model requires absence of all 59 pinned library classes. The loader
records these negative lookups as rewrite dependencies and checks again
at construction, including cache hits. Construction also checks bridge
admission and the same live session's verified argument source. Any package
load guard, relevant tweak or potential Mixin target prevents the model.
The guard decision also partitions the rewrite cache so later guard changes
retain the original load accounting. Nonmatching methods resolve through
the ordinary loader, including any bundled copy.

## Supplying a virtual config file

On the Fabric CLI, repeat `--fabric-config NAME=TEXT` to seed files in
`/horizon/game/config` before plugin selection. Both `run` and `ticks` accept the
option. The shell example uses Bash quoting for the final newline.

```bash
unshare -rn "$BIN" run --kind fabric --facts "$FACTS" --cp "$CP" \
  --fabric-config $'vmp.properties=use_async_logging=false\n' \
  --report-file configured.json "${JARS[@]}"
```

The first equals sign separates a single filename from its UTF-8 content. Use
1–255 ASCII letters, digits, dots, underscores or dashes. The names `.` and `..`,
duplicate names and path separators are invalid. No host config file is read or
written. Shell arguments can be visible to other processes, so keep secrets out
of this option. NeoForge, `--facts-json` and commands other than `run` and
`ticks` reject it. Embedded game launches keep their existing inputs.

The interpreter and the JVM each see the original bytes at the start of their
plugin pass. Changes during JVM execution follow the usual virtual filesystem
rules, including the unknown-file checks. A configured launch reports the
sorted names, byte lengths and SHA-256 digests in `fabric_config`. The rewrite
cache includes a digest of that manifest because plugins can change a target
without changing the names of the selected mixins. Omitting the option leaves
the previous cache context and report shape intact.

For the pinned 26.3 pack, the example turns off VMP's asynchronous logging
through VMP's own setting. In the settled order with C2ME and Distant Horizons
removed, this lets 196 inputs reach entrypoints. The same inputs with the
default setting or explicit `true` stop at `LogManager.getContext(false)`.
The full 198 hit Kiwi's filtered listing earlier in selection. Keep configured
measurements separate from default results.

### Experimental session files

For a partial-play experiment, use `--fabric-session-config NAME=TEXT` with
the same UTF-8 format. Sunrise accepts
`DECAF_FABRIC_SESSION_CONFIG` as a JSON array of these strings. A name must
occur only once across both options. As with ordinary configs, avoid secrets.

Only here, a name may also lead through subdirectories, as in
`serilum/collective.json`. Each part follows the rule for a flat name and the
whole name is at most 255 bytes. Empty, `.` and `..` parts are invalid, so each
file has one spelling. No file may be the parent of another. Seeding also refuses
a nested file when it or a parent is a jar resource, an existing file or unknown.
The parents become virtual directories that hold only what was declared or
written there.

This gives Decaf its own copy of that exact file for one launch. It starts
with the supplied bytes and follows writes the virtual filesystem executes.
If a skipped Fabric callback would have changed the original, that change is
absent here. The copy therefore stays usable across a global comparison
failure, even though it can differ from what Fabric would read. Direct
unknown marks on the file or a parent, stream conflicts and the usual strict
path rules still apply. The config directory, a nested file's own directories,
siblings and descendants get no exception. While only text readers hold the file,
`Files.exists` and further text readers can use the same known session bytes,
including after a global comparison failure ([sandbox.md](sandbox.md), rule 4). A counted file mutation invalidates
the affected session files.
When the destination is unknown, every session file becomes uncertain.
Merely creating their parent directory cannot replace the files inside it.
Session changes expire on exit and never update host files.

Use the ordinary option for comparisons with Fabric. The session contract
has its own cache key and records an unsupported effect even when the mod
returns. The CLI reports the opt-in under `fabric_session_config`, including
`full_play=false`. In a `run` report, `fabric_boot` also records the size and
SHA-256 of each available session file at startup and after the entrypoints.
A missing digest means the file was absent, still open or unknown. The
global unknown mark and its first cause remain visible.

Veinminer 2.14.1 writes `config/Veinminer/settings.json` in its main entrypoint when the
file is missing. After a global comparison failure that write's stream is unknown and the
entrypoint stops. This script runs the constructor from the pinned mod jar's bytecode and
prints the option's value with the text the mod would have written:

```bash
python3 crates/decaf-hotspot/scripts/veinminer_session_config.py \
  veinminer-fabric-2.14.1.jar fabric-language-kotlin-1.14.4+kotlin.2.5.0.jar
```

Declaring it describes a game folder left by an earlier launch that opened no world, so
the mod's `firstInstall` is false. If the folder already has the file, declare its bytes.

### Experimental session folders

`--fabric-session-folder NAME` does the same for one folder that does not
exist when the game starts. Kiwi, for example, asks whether `kiwipacks` holds
a pack before it registers its commands. Sunrise accepts
`DECAF_FABRIC_SESSION_FOLDERS` as a JSON array of names. A name is one part,
directly in the game folder, or `config/` and one part, as in
`config/voicechat`. Nothing deeper and no other parent is accepted.

The option needs an [install view](#install-view), and the launch is refused
unless the view shows that nothing has that name. An existing folder is refused
even when it is empty, since the view does not say what is in it. The option
never supplies contents.

For a name below `config`, the view must also have the line `dir config`, which
says that every child of `config` has a line. `opaque config`, no line for
`config`, a child listed before it or a line for the name itself is refused. So
is a folder in which this launch supplies a config file. The default list has
`opaque config`, so make one with the names:

```bash
python3 crates/decaf-hotspot/scripts/fabric_install_view.py --list-config "$GAME_DIR" > install.txt
```

Then add `--fabric-session-folder config/voicechat` once per folder. A link at
`config` is refused, and a link at the name counts as something there. `config`
itself and its other children get no exception.

From then on the folder and everything below it are Decaf's own copy. It
starts missing and follows the writes the virtual filesystem executes. If a
skipped Fabric call would have made the folder or put a file in it, that change
is absent here. Use the option only when nothing else in the launch should
write there. Calls on the folder go through the usual rules, so a listing with
an entry and a filter is still counted.

The folder becomes unknown for good when a counted file change names a path
at, above or below it, or has no known destination. Making a parent directory
does not count as a change. A counted temporary file does when it is in the
folder, or beside it while the folder is missing. The game folder and its other
children get no exception. A counted worker write still makes the folder
unknown ([threads.md](threads.md), rule E3).

The option adds one unsupported call, has its own cache key and turns
`ran-clean` into `ran-partial`. The CLI reports it under
`fabric_session_folders`. `fabric_boot` records at startup and after the
entrypoints whether each folder is known, whether it exists and how many names
it has. Without the option nothing changes.

## The declared launch (default)

A standalone Linux Fabric server launch is declared by default (w1220 P5): Decaf pins and checks
the inputs that make the [honesty reference](README.md#declared-launch) a concrete launch. Run
the configured server with `TMPDIR` unset and no extra option.

```bash
env -u TMPDIR unshare -rn "$BIN" run --kind fabric \
  --facts "$FACTS" --cp "$CP" --report-file configured.json "${JARS[@]}"
```

A launch is eligible on Linux, for `run --kind fabric` or the full server sequence
`run --kind preLaunch,main,server` with the standalone server arguments, with a
real JVM (no `DECAF_RESOLVE_ONLY`) and `TMPDIR` unset (an empty value counts as set). Both kinds are
the same server launch, and the second runs its `preLaunch` stage too, so they have one reference. Any
other list of stages is a probe. Stage probes, `ticks`, `--facts-json` and embedded launches are never declared, and a client only
[when asked](#declaring-a-client-experiment). An eligible launch:

- starts HotSpot with `-Djava.io.tmpdir=/tmp` first among its options, and with
  `-XX:ActiveProcessorCount=<n>` unless the options name one already, `n` being the processors
  this process may use (the last such option wins, as in HotSpot);
- reads the JVM's own answers right after creating it, before the real Fabric Loader selects any
  mod (`decaf/rt/sandbox/DeclaredLaunch`): the JDK build properties, `os.*`, the encodings and
  separators, `java.io.tmpdir`, `io.netty.tmpdir`, `io.netty.native.workdir`, `user.dir`,
  `user.home`, the variables `TMPDIR`, `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS` and `_JAVA_OPTIONS`,
  `Runtime.maxMemory()` and `Runtime.availableProcessors()`, with JSON null for absence;
- refuses unless `os.name` is `Linux`, `java.io.tmpdir` is `/tmp`, both Netty properties and
  `TMPDIR` are absent, the maximum heap is known and the processor count is the pinned one;
- checks again before and after plugin opening (Mixin selection): `NettyTemp.verify` (below) and a
  fresh reading equal to the first. Any difference refuses the launch.

The corresponding stock JVM starts with `env -u TMPDIR java -Djava.io.tmpdir=/tmp
-XX:ActiveProcessorCount=<n> <the same JVM options> -jar fabric-server-launch.jar` on Linux.

The report's `fabric_declared_launch` holds `declared`, the JVM options and the inputs. The rewrite
cache key holds the same minus `-Xlog:` options (diagnostics only) and minus `user.dir`, `user.home`
and `java.home`: a mod reads `user.dir` as `/horizon/game`, the rewrite cache lives under
`user.home`, and the runtime version properties name the JDK build. An ineligible configured launch
reports `{"declared": false, "reason": ...}` and runs with the old cache context and file effects.

`--fabric-undeclared` runs an eligible launch undeclared. `--fabric-tmpdir /tmp` insists on the
declared launch and is an error where it cannot be had. Only the literal `/tmp` is supported. It must
be an existing directory with that exact real path and no symlink. The virtual game directory is
`/horizon/game`. The guard also requires that the host has no `/horizon` entry. Relative paths, dot
segments, case variants and ancestors or descendants of the game directory cannot qualify. The
declaration assumes a stable filesystem namespace for the launch.

The report's `fabric_tmpdir` object records the temporary-directory inputs as before. A declared launch
also answers a mod's `Runtime.maxMemory()` with the recorded value, and three Netty platform checks with
Netty's own answers. See the [Netty rule](sandbox.md#runtime-memory-and-background-threads-c2me-fabric).

With the root known at opening, an answered `Registry.register` must account for what real Fabric
runs inside it: registry-sync's entry-added listeners. Every registration whose listener effects
are not proven file-inert marks the root, right after the call that recorded it
(`crates/horizon-native-java/src/fabric_registry.rs`, "Registration effects"). That covers every
block and fluid, every item the JVM has not shown to be something other than a `BlockItem`, every
registry whose entry-added event escaped to Java, and every registration on a launch the real
Fabric Loader did not select. The bridge supplies that proof, from the object's own class
hierarchy, for a boxed `Registry.register` and accounts for registrations it answers itself
(`crates/decaf-hotspot/src/bridge/registration_effects.rs`). What a registration's typed
declaration cannot carry (a counted omission) no longer marks the root by itself.

`--fabric-epoch-ladder` adds `fabric_epoch_ladder` to the report: every attempt to mark the file
root, by slot (`open`, the entrypoint index as in `entrypoint_results`, `end`), the first transition,
and per-slot member counts. It changes no answer and no cache key.

The same flag records class requests in `fabric_first_game_touch` from before loader open until
the end of preLaunch. The first request for a name keeps its sequence, stage, thread, route
and any enclosing class definition or plugin. A verifier, a class literal and a refused
lookup all make requests. Check `errors`, `gaps` and `window` before interpreting the trace.
It covers the Fabric class loader and selected lookups by name through the sandbox.
An empty trace cannot rule out other routes or tell us what skipped code would have done.

`fabric_game_initialization` samples the JVM's class status separately. A lookup can precede
initialization by many stages. An initializer in progress can also be absent from the JVM's
list of initialized classes. Neither diagnostic authorizes a file read or write.

Both Fabric servers and clients include `causes` when this flag is set. It lists each distinct
reason the files are unknown, including those an earlier mark hides. On a client the flag
declares nothing about the launch, so `fabric_declared_launch` stays absent without
`--fabric-tmpdir`. It needs none of the server's flags.
To keep the root known, every row with `discarded: false` and a `source` other than
`path_mark` has to go.

| Field | Meaning |
|---|---|
| `source` | The rule: `counted_call`, `bootstrap_callback`, `held_bootstrap_mark` (the first of those, set again when the hold ends), `registration_listeners`, `mixin_hooked_answer`, `direct_root_mark`, or `path_mark` (one path, not the root) |
| `stage`, `slot` | What was running: the entrypoint's stage and class, config plugin checks, selection, bootstrap |
| `site` | Up to eight Java frames, innermost first, without Decaf's own. Null for the interpreter's passes |
| `site_limit` | The member reached 64 stacks in its slot or the launch reached 4096 detailed rows |
| `paths` | Virtual paths the file model was given. Empty when the call was counted in Java, which sends none |
| `worker` | Made off the thread that runs the stages. `slot` is then only when it happened |
| `discarded` | Made by the entrypoint checks, whose file changes are put back |
| `attempts` | Marks attempted, which can exceed the number of calls |

`unnamed_fast_calls` counts the Java fast paths taken once the root is unknown. They borrow no
bridge state then, so their members are not named. `attempts_dropped` is nonzero when a new cause exceeds the
16384-row limit. After 4096 rows, native calls still record the rule, member, slot, worker and
paths, with no further Java stack collection. These calls can share a row across sites. Paths marked before the bootstrap pass, such as the presented install's
`mods` folder, are not listed.

The same flag adds `fabric_game_initialization`: which game classes the JVM had initialized, by JVMTI,
up to the end of `preLaunch` (`crates/decaf-hotspot/src/game_init_trace.rs`). A shim's `<clinit>` does not
cross the bridge, so the ladder cannot see one that an enum constant or a mod subclass starts. It is
report only. The hold below asks the JVM itself and needs no flag.

| Field | Meaning |
|---|---|
| `samples` | Before open, after selection, after the hooks settle, before each `preLaunch` slot, at its end, and before each modelled file operation is decided (256 for each phase) |
| `minecraft.state` | `initialized` (or its initializer failed), `none_reported`, or `unknown`. A status, name or list JVMTI did not give is `unknown`, never `none_reported` |
| `other_shims` | The same for the other classes in the shim facts, such as Fabric's |
| `first_minecraft` | The first sample that found one, and the last complete sample before it. The order inside a sample is not known |
| `pre_launch_output_streams` | Every scanned `Files.newOutputStream` in `preLaunch`, with the state just before it |
| `crossings` | Members Java asked the bridge for, by stage. A fast path is also in `call`; `fast_call_unnamed` is `unnamed_fast_calls` by stage, in this window |
| `bootstrap_pass_changed` | Virtual paths the interpreter's bootstrap pass changed or marked |
| `files_at_end` | Length and SHA-256 of each file in the game directory at the end of `preLaunch`, null where unknown |
| `gaps` | What was not scanned or read, and what no sample can show |

The bootstrap pass's two effects on the files (its counted handlers make the root unknown, and so may
the listeners of what it registered) wait until the game may have been used, because real Fabric runs
those handlers when their game class is initialized. The mods' own code that Mixin runs when it
applies Mixins to a game class waits with them, and makes the root unknown at the first load of one
(`docs/hotspot/mixin.md`, "Mods' code that runs as Mixins are applied"). The conditions and the proof are the module
documentation of `crates/decaf-hotspot/src/bridge/bootstrap_hold.rs`. They end at the first sign of a
use, at a failed entrypoint, or at the end of `preLaunch`. Every report has `fabric_bootstrap_hold`:

| Field | Meaning |
|---|---|
| `held` | Whether they waited past selection |
| `not_held` | Why they did not |
| `released_by` | The first use found, or the end of `preLaunch` |
| `counted_before_release` | Calls counted while the loader was open and the effects waited. Each is one whose skipped code cannot use the game, except the one that released them |
| `application_code` | The mods' code that Mixin runs when it applies Mixins to a game class, one member for each type. While there is any, a load of a game class counts as a use. Null when it is not known, which counts as some |

The embedded client path still applies both effects right after selection.

`--fabric-epoch-ladder` also adds `fabric_entity_factory_refusals`: the first 64 refused calls of
`EntityType$Builder.of` and `createNothing`, in the same slots, and the total. `check` is the first
check that failed and `owner` the class it was about (null for a check of the whole selection or
of the call's operands). `touched` lists every class the factory runs that a Mixin, a class tweak or
an uncertain selection reaches, in check order. One after `owner` was not reached by this call and
would need a proof of its own. `mixins` is null when the host cannot vouch for the class's full
list (`crates/decaf-hotspot/src/bridge/entity_refusals.rs`).

It also adds `fabric_registry_attempts`: which registry and ids the unanswered registry calls named.
It covers `addAlias`, `register` by `ResourceKey`, `registerForHolder`, `getOptional(Identifier)` and
`get(ResourceKey)` on the game's registry classes
(`crates/horizon-native-java/src/registry_attempts.rs`).

| Field | Meaning |
|---|---|
| `status` | `counted`: the host counted this member. `refused` or `threw`: the dispatch failed and counted nothing |
| `slot` | `bootstrap`, `checks`, `open`, the entrypoint's index in `entrypoint_results`, or `end` |
| `host_total` | The host's count of all unknown calls at that moment, which orders a row against other counts |
| `rewound` | The count was taken back later, so the report's counts lack it |
| `registry`, `ids` | The operands, in argument order. An alias has two ids. Both are null when the count came from inside another call, or before the dispatch |

An operand is `registry`, `id`, `key`, `placeholder` (the counted call that made it), `null`,
`unnamed` (its kind only) or `too_long`. The value being registered is never listed. An answered call
has no row, so the list is not a full log of writes. The first 512 rows are kept. `attempts`,
`counted`, `refused` and `threw` count every call.

It also adds `fabric_vec3_corners`: why a `Vec3` a mod built from three numbers, or a read of one, was
left to the host (`crates/decaf-hotspot/src/bridge/vec3_trace.rs`). It holds counts, slots and fixed
words only, no name or number of a mod's, and takes no stack.

| Field | Meaning |
|---|---|
| `rows`, `by_slot` | The first 64 unanswered calls in order, and every one counted by slot |
| `reason` | The check that left the call to the host. `closed`: a mod wrote past the bridge earlier. `gate_...`: the Mixins on `Vec3`. `not_proven`: a counted number came before, and `ShapeTurns` did not prove this corner. `numbers_not_known`: a read of an object with no numbers |
| `numbers` | For that last reason, what became of the numbers: the constructor's own `reason`, `lost_to_...`, or `constructor_not_seen` (made another way) |
| `proof` | For `not_proven`, the `check` that failed. `found` is the kind of class at an unexpected frame. `detail` is the state of a pinned file, or why the caller's call was not proved: an operand, `scan_stopped_at_...` before it, `caller_not_scanned`, or `no_turn_at_this_offset` |
| `closed` | The slot the module closed in. `by` is the kind of write when the classes defined hold only one, else `one_of_several_kinds`: the bridge is not told which instruction ran |
| `known_then_lost` | Known objects whose numbers were forgotten, by cause |
| `shape_turns` | What `decaf.rt.ShapeTurns` found: how each scanned caller's initializer ended (`caller`), its turns (`site`), the proofs asked, proved and refused, and the write instructions in the classes defined (`write`) |

### Declaring a client (experiment)

`run --kind fabric-client` is never declared by default. `--fabric-tmpdir /tmp` declares it when a
client profile (`--fabric-production-client` or `--fabric-play-client`) is given too, on Linux, with
a real JVM and `TMPDIR` unset. Anything else is an error before the JVM starts.

```bash
env -u TMPDIR -u JDK_JAVA_OPTIONS unshare -rn "$BIN" run --kind fabric-client \
  --fabric-production-client --fabric-tmpdir /tmp \
  --facts "$FACTS" --cp "$CP" --report-file client.json "${JARS[@]}"
```

The reference is a real Fabric client on this JVM with exactly the recorded options and environment.
It is not the vanilla launcher's command line, which sets its own heap and collector options. The
launch pins, records, keys and rechecks what a declared server does, and also:

- records `sun.misc.unsafe.memory.access`, `io.netty.noUnsafe`, `io.netty.tryUnsafe` and
  `org.jboss.netty.tryUnsafe`, which choose the class of Netty's queue. Any value is accepted,
  because the real member follows it. A plugin's write of the last one reaches the
  JVM's own table, so during selection it stops the launch. Writes of the others are counted, never
  reach that table, and end the exact answers;
- refuses when `JDK_JAVA_OPTIONS` is set, even to nothing: the `java` command reads it, and the JVM
  Decaf creates does not.

Only the [three Netty members](sandbox.md#runtime-memory-and-background-threads-c2me-fabric) gain
exact answers, on the whole dispatch thread. A config plugin already gets them on an undeclared
command-line client, under the conditions listed there. That launch does not record or key the four
options above, so its report does not say which ones its queue's class rests on. `Runtime.maxMemory()` stays counted, and the set of game members the selected Mixins
hook stays unknown, so every hooked-answer rule still applies. A failed check stops the launch. It
never continues undeclared.

## The server's libraries

A real server launch of the bundled jar unpacks every library its `META-INF/libraries.list` names
into `<game folder>/libraries/` and adds them to Knot, the loader that defines the mods. A mod
finds `oshi`, JNA or lz4 there. `--fabric-server-jar <server.jar>` (`run` of a Fabric server
only) gives the launch those libraries. The jar is the one on the user's machine; Decaf reads the
lists and the libraries from it, verifies each SHA-256 against the jar's own list and unpacks the
libraries under `DECAF_CACHE_DIR` (or `~/.cache/decaf/hotspot`) in `server-libraries/`. No library
is named in Decaf but the logging ones `McLibrary` lists and the Mixin jar `fetch_mixin.sh` pins.

- The jar's `versions.list` must name Minecraft 26.3. On a launch whose shim surface records the
  game jar it was made from, the listed game jar must be that one. The library digests are
  compared with the jar's own list; the whole jar's digest with `data/launch-26.3-classpath.txt`,
  which decides whether that index proves what is absent (below).
- A jar whose classes all have parent-first names goes on the JVM's class path, after `--cp`.
  Any other goes on the mod loader after the mods, in the list's order. Its code is rewritten and
  sandboxed as a mod's own: `oshi` reading `/proc` or starting a process is held to the same rules,
  and a class with native methods (JNA's `Native`) is refused. A jar of natives alone is on the mod
  loader, where its resources are found and nothing loads them. A jar with names of both kinds is
  on both.
- A jar already on `--cp` with the same digest is used as it is. Another version of one of its
  classes on `--cp` refuses the launch, also when the library itself is there too.
- The mod loader's copies are presented at `/horizon/game/libraries/<path>`. That folder and
  `/horizon/game/versions` are unknown in the file model.

The option does not give the launch every answer the real one gives. A resource of a library on
the class path, and a resource list that another jar may add to, is counted
([sandbox.md](sandbox.md#resources-a-mod-asks-its-loader-for)). The option also supplies no names:
what the launch's class path holds is read from the index, whether the option is given or not.
On the pinned 198-jar pack, launching with `--fabric-server-jar` is refused today during Mixin
selection (when `System#getProperty` and then `File#listFiles(FileFilter)` are used after being
counted).

### Classes a mod holds too

Knot has the mods before every library but the logging ones, and before the game. The JVM's class
path is asked first for parent-first names. So a launch is refused, with or without the option,
when a mod's jar (nested ones included, multi-release copies too) holds a parent-first class that a
jar or folder of the class path holds too, unless:

- that jar is the first to hold one of the entries `McLibrary` calls a logging library
  (log4j, slf4j, Gson and the launcher's logging libraries), which the real launch has before the
  mods; or
- the class is a Fabric API name of the shim surface. A `net/minecraft/` or `com/mojang/` name is
  refused even then, since the mod's copy is before the game.

The same holds for a file outside `META-INF` that is not a class, in a jar that is not Loader, ASM
or Mixin and has no `fabric.mod.json`: the library would read the mod's copy. `META-INF` is left
out because every jar has it, and so is a modular jar's `module-info.class`: a library that looked
its own descriptor up by name would read the mod's in real Fabric and is not caught.

### What the launch is known to lack

One function, `ClassResources.holders`, says which sources of the declared launch may hold a name,
and it proves a name absent only for the indexed launch: see
[sandbox.md](sandbox.md#resources-a-mod-asks-its-loader-for). A server jar whose digest is not the
index's leaves every name the mods and the JDK lack counted.

The report's `fabric_server_libraries` records the jar digests and each library's place. They are
part of the rewrite cache key.

## Game method file effects

The optional analysis uses the local 26.3 server bundle or its inner server
jar. It reads bytecode without loading game classes. Keep the output alongside
the matching Fabric facts. The command below also writes an optional list of
blockers for review.

```bash
python3 tools/game_file_effects.py --server "$SERVER" \
  --out "$SHIMS/game-effects.tsv" --explain "$SHIMS/game-effects-review.tsv"
env -u TMPDIR unshare -rn "$BIN" run --kind fabric \
  --fabric-game-file-effects "$SHIMS/game-effects.tsv" \
  --facts "$SHIMS/facts.txt" --cp "$CP" --report-file configured.json "${JARS[@]}"
```

The analysis starts cold. For each method it follows direct game calls,
class initialization on active use, superclass and interface initialization,
and virtual targets in the jar. A non-final overridable receiver also admits
an unknown mod subclass. The analysis propagates every unknown effect to
all callers, including callers in recursive cycles. The only external method
accepted is the empty Java constructor of `Object`. A method a reference names
but its class does not declare resolves as the JVM resolves it: the class, its
superclasses, then exactly one superinterface declaration. An instance method
other than a constructor does not depend on its own class's initializer, since
a receiver exists only once that class and its superclasses are initialized.
Constructors and static methods keep it. External libraries, file
APIs, reflection, native and abstract methods, unresolved or ambiguous inherited methods,
dynamic constants, method handles and all `invokedynamic` sites block a
proof. The latter includes lambdas and string concatenation. The output
contains positive proofs with every reachable method and initializer, including
synthetic empty class initializers. Absence means the call may touch files.
Regenerate the file after upgrading from the class-only v1 format.

The standalone server checks the entire artifact against the reviewed digest
and requires the pinned `fdcd7c055` Fabric facts. Both the inner game jar digest
and the artifact digest enter the rewrite key. A stale artifact refuses the
option. No artifact or game code is distributed with Decaf. Omit the option
to keep the earlier cache key and epoch rules.

`fabric_game_file_effects` lists the two hashes and classifies the counted
Minecraft methods against vanilla bytecode. `game_file_proofs_active` reports
how many proofs survived launch checks. Activation requires the verified
server surface. The loader checks each method in each proof against the
launch's own side-selected Mixin configs, including entries removed from
the documents served to the mod weaver. It includes plugin additions from
the prepared selection. The same sorted veto set enters H7's rewrite-cache
selection dependency before cache reads resume. The report records its
SHA-256 as `game_file_selection_sha256`. Without Mixin the existing tweak
digest already covers the transformation inputs.

A descriptor selector vetoes that method. A plain name vetoes every overload.
Initializers copied from a mixin constructor can affect all constructors.
Class tweakers, added interfaces, unresolved selectors, non-default reference
maps and plugin edits can affect a whole target. In particular, a plugin
cannot certify rejection of a game mixin filtered before `shouldApplyMixin`.
Keep every such target, including string names resolved by the prepared
config's reference mapper. An extension that can edit mixins before application
widens each affected target to its entire class. Unknown targets or an
unavailable selection disable all proofs. A late selection revokes the
snapshot across threads. No veto changes whether a call counts. The same
proofs cover the counts the bridge records itself on a live block or block
state (`crates/decaf-hotspot/src/bridge/effect_proofs.rs`). See the
[counting rule](sandbox.md) for the effect of a count on the file model.

## Running the settled 198 with explicit settings

The configured server launch accepts all 198 pinned input jars. Fabric selects
186 roots and skips the 12 client-only jars listed in the settlement.
This is a **partial boot**. The default launch still stops at Kiwi's filtered
directory listing during Mixin selection.

Use the release HotSpot binary, Fabric facts, runtime classpath and verified mod
directory from the [pack measurements](scale.md). The helper reads the committed
[settled order](realpack-results/vanilla/settle.json) and checks each jar's size
and SHA-512 before emitting any arguments. It works offline. Run from the
repository root in Bash with `BIN`, `CP`, `FACTS` and `JARS_DIR` set.

To compare with Fabric's default order, add `--no-load-late` to
`fabric-198-args`. This removes only the `--fabric-load-late` pair, including
the extra client override when `--client` is used. Keep results for the two
orders separate. Delaying NightConfig core can select Iceberg's older copy,
which lacks `WritingMode.REPLACE_ATOMIC`. In three reference runs on the
26.3 dedicated server with Fabric Loader 0.20.1, that setting made four main
entrypoints throw. All 238 entrypoints returned in three runs without the
override. Those runs stopped at the EULA check and did not test gameplay.

```bash
set -e
args_file=$(mktemp)
trap 'rm -f "$args_file"' EXIT
python3 crates/decaf-hotspot/scripts/realpack.py fabric-198-args \
  --dir "$JARS_DIR" > "$args_file"
mapfile -d '' -t pack < "$args_file"
unshare -rn "$BIN" run --kind fabric --cp "$CP" --facts "$FACTS" \
  --report-file boot.json "${pack[@]}"
unshare -rn "$BIN" ticks --kind fabric --cp "$CP" --facts "$FACTS" \
  --n 200 --report-file ticks.json "${pack[@]}"
```

The helper supplies three launch inputs. Each can also be passed directly.

```bash
--fabric-load-late com_electronwill_night-config_core,c2me-base,c2me-notickvd,distanthorizons \
--fabric-config $'vmp.properties=use_async_logging=false\n' \
--fabric-config $'c2me.toml=version = 3\n[vanillaWorldGenOptimizations.nativeAcceleration]\nenabled = false\n'
```

VMP uses synchronous logging and C2ME disables native acceleration. The order
puts Iceberg's bundled NightConfig first and lets Kiwi check its directory
before later plugins make file state unknown. Later listings still count and
can refuse. The original 200-jar manifest includes Krypton and Just Enough
Breeding, which were already outside the settled 198.

`--fabric-load-late` models Fabric Loader 0.20.1's `fabric.debug.loadLate`
property on the Fabric `run` and `ticks` CLI. Following resolution, each exact
comma-separated mod ID moves to the end in turn. Case and whitespace matter.
Aliases and unknown IDs have no effect on order. Nested mods move independently
of their parents. The final mention of a repeated ID determines its position.
Decaf orders provider URLs by resolved mod ID, interleaving roots and nested jars, before applying any moves.
This determines which duplicate resource wins even when the property is absent,
empty or matches no selected ID.
MixinExtras remains parent-loaded and its config follows the requested order.
The raw property is visible to plugins, participates in the rewrite cache key
and appears as `fabric_load_late` in the report.

The Sunrise HotSpot engine accepts these inputs through
`DECAF_FABRIC_LOAD_LATE` (the raw property) and `DECAF_FABRIC_CONFIG` (a JSON
array of `NAME=TEXT` strings). Use the Bash array above to export both.

```bash
export DECAF_ENGINE=hotspot
export DECAF_FABRIC_LOAD_LATE="${pack[1]}"
export DECAF_FABRIC_CONFIG="$(python3 -c 'import json,sys; print(json.dumps(sys.argv[1:]))' "${pack[3]}" "${pack[5]}")"
```

The engine validates the same flat filenames, seeds the same virtual bytes and
uses the same plugin and rewrite configuration as the CLI. Malformed inputs
decline the pack before JVM creation. Leave both variables unset for the
original embedded defaults. Sunrise has no standalone dedicated-server argument
contract, so these inputs do not enable the CLI's server argument policy.
The mod reads regular `.jar` files from `config/horizon_java/java-mods` in
filename order. To preserve settlement order, copy the 198 paths starting at
`${pack[6]}` with zero-padded numeric prefixes into an empty directory.

Check `booted`, `verdict` and `failed` together. In the tested launch,
`booted: true` means the loader reached the main and server stages. Of 229
entrypoint declarations, 119 succeeded and 110 failed on the configured
ARM64 run at `9239cf9eb`. The same slots succeeded in the fresh-cache
launch and warm replay. Three error strings differed only in loader identity.
All 113 previous successes held. The six additional successes were
`explorerscompass`, `modernfix`, `naturescompass`, `structure_layout_optimizer`,
`tslatentitystatus` and `wover-tag`. All six are main entrypoints. The server
stage still has nine failures out of 20.

The launch recorded 597 registrations, including 36 typed registrations.
A failed entrypoint can leave registrations behind. For example, Naturalist
recorded 295 untyped registrations before its food builder failed. File reads
remain uncertain after Netty platform detection during JVM setup.

To include the eight early declarations, use `--kind preLaunch,main,server`.
Fabric Loader 0.20.1's `Knot.init` invokes `PreLaunchEntrypoint.onPreLaunch()`
after Mixin setup and before the game hooks. Decaf runs those declarations
in provider and declaration order. Queries and dispatch share a receiver or
method proxy per declaration for that interface. Like Loader's
`NewEntry.getOrCreate`, construction locks each declaration separately.

Friends&Foes calls `MixinExtrasBootstrap::init`. Knot loads the class from
the loader's nested MixinExtras jar. Decaf uses the pinned 0.5.5 copy in
the parent loader and requires an active weaver. Both rely on
`MixinExtrasConfigPlugin.onLoad` calling `init()` during config selection.
The subsequent call returns immediately because `initialized` is already
set. Decaf checks the class fingerprint and weave, but does not inspect
that private flag.

The full sequence is [declared](#the-declared-launch-default) like `--kind fabric`, so run it with
`TMPDIR` unset. An undeclared server launch counts Netty's platform checks. C2ME's config plugin makes them
while Mixin selects, which leaves the file root unknown and the plugins' answers counted. The
selection is then uncertain, and every model that needs to know which Mixins apply counts, among them
`EntityType$Builder#build`.

Fabric API's registry sync delays the registry freeze in this sequence as it does in `--kind fabric`,
so `main` and `server` have the same registration windows. `preLaunch` has none: it runs before the
game's bootstrap. If an early entrypoint adds a Mixin config, the selection read at open no longer
holds, and the windows stay closed for the rest of the launch. A partial sequence such as
`preLaunch,main` is a probe without registry sync.

`--kind fabric` leaves the `preLaunch` stage out. An early entrypoint can change what later ones do,
so a `--kind fabric` result can differ from the whole launch even where every entrypoint returns.

Each early call has the same refusal checks as a game hook. Knot gathers
all early failures, then aborts before the game hooks if any failed. Decaf
continues collecting diagnostic results. The regular JSON report and
`--facts-json` list each dispatched slot in order in `entrypoint_results`,
with `stage`, `class`, `returned` and `after_failed_prelaunch`. The last
field is true for every later stage after an early failure, including
failed calls. It stays false throughout the early stage. The top-level
`after_failed_prelaunch` is true when the verdict includes any such
hypothetical results. Bootstrap failures leave the results list empty.

A failed `main` ends Fabric startup after the remaining `main` calls. Decaf
marks every subsequent `server` or `client` row with `after_failed_main: true`,
including rows from other mods. The top-level `after_failed_main` indicates
whether any such row exists. Rows after either failed stage carry
`hypothetical: true`. Their `returned` flag still records the diagnostic
call's outcome. Exclude those rows when measuring progress through startup.

A row also has `jar_left_unfinished_by` when an earlier entrypoint threw while code of this
entrypoint's jar was on the stack: the indexes of those entrypoints in the same list. That code did
not run to its end. It may have set a flag before the work that failed, or be a static initializer
that the JVM never runs again, and then this entrypoint can return without doing what it does in the
game. The driver sees only the throwable's frames. It does not say that the result depends on them,
and a row without the field can still depend on an earlier failure in another way (what the failed
entrypoint did not register, say).

`block_registry_unknown` gives the first observed gap in the block registry.
When no gap has been observed, it reports that completeness is still unproved.
Every walk and every lookup of a missing block stays counted.

The synthetic `ticks` harness also recorded 119 successful entrypoints and
110 failures. In three runs of 200 ticks each, 3,799 of 3,800 callbacks
succeeded each time. The first server tick had one failed callback and five
counted calls. Later ticks had none. Each run retained 6,515 host values
after collection, up from 5,721. Tick medians ranged from 230 to 237 µs.
These timings cover synthetic listener dispatch and collection only. They
cannot establish live game MSPT.

### Offline client recipe

Use the same verified 198 jars, facts and base classpath. Append the Java
libraries `org.lwjgl:lwjgl:3.4.3` and `org.lwjgl:lwjgl-sdl:3.4.3` to `CP`.
FancyMenu requires the actual `org.lwjgl.sdl.SDLMouse` class during Mixin
preparation. No native binaries or game jar are needed.

```bash
set -e
args_file=$(mktemp)
trap 'rm -f "$args_file"' EXIT
python3 crates/decaf-hotspot/scripts/realpack.py fabric-198-args \
  --client --dir "$JARS_DIR" > "$args_file"
mapfile -d '' -t pack < "$args_file"
unshare -rn "$BIN" run --kind fabric-client --cp "$CP" --facts "$FACTS" \
  --report-file client.json "${pack[@]}"
```

The client keeps both virtual files and appends `c2me-client-uncapvd` to
`fabric.debug.loadLate`. This moves its heap-dependent initializer after
Kiwi's listing. The heap query stays counted. The helper also supplies
`--fabric-production-client`, an explicit statement that neither
`fabric.development` nor `fabric.client.gametest` was set. Omit this option
if the launch does not satisfy that condition. Unspecified clients retain
counted reads. The option participates in the rewrite cache key.

For a normal client with no data generation or game test properties,
replace `--fabric-production-client` with `--fabric-play-client`. In Sunrise
set `DECAF_FABRIC_PRODUCTION_CLIENT=play`. This also declares
`fabric-api.datagen`, `fabric-api.datagen.output-dir`,
`fabric.client.gametest.testModResourcesPath` and
`fabric.client.gametest.disableJoinAsyncStackTraces` absent. A conflicting VM
property, even an empty string, stops startup. The report lists all six
inputs in `fabric_client_unset`. The profile has a distinct cache key,
counts unspecified launcher settings such as `user.dir` by default, and
keeps writes to each declared key counted. Use the narrower production
profile when only the original two inputs are known.

If the reference launcher starts the client in its game directory, add
`--fabric-client-game-cwd` once to `run --kind fabric-client` with either client profile.
For Sunrise, set `DECAF_FABRIC_CLIENT_GAME_CWD=1` with
`DECAF_FABRIC_PRODUCTION_CLIENT=1` or `play`. Leave the variable unset or set it to
`0` if the working directory differs or is unknown. The caller supplies this fact.
This option uses only the virtual game path. A separate declared launch with
`--fabric-tmpdir` still records the JVM's real `user.dir` in the launch report.
Treat that report as local data when sharing test results.

With this declaration, a direct `System.getProperty("user.dir")` with or without a
default returns the virtual `/horizon/game` that `getGameDir` names. The report includes
`"fabric_client_game_cwd": true` and the cache key changes. Reads through
`System.getProperties()` or parent libraries and writes to the property stay counted.
A counted write makes subsequent direct reads count too. The declaration does not
change file paths or permissions.

Loader 0.20.1 selects all 198 roots on this side. Its `Hooks.startClient`
requests `main` followed by `client`. A declaration in the plan alone
does not establish dispatch. Check `fabric_boot.selection_failure`, `booted`,
`failed` and `unknown_host_calls` together. Fabric API entries served by
parent shims can complete a slot by counting the omitted body.

The release shims omit vanilla's key registries and client constructor state.
For the pinned client, a host marker for `KeyMapping.Category`, `InputConstants.Key`
or `Minecraft` cannot supply those Java objects. Both bridge transports count
the producing member and refuse the result before allocating a carrier, except
for the [client instance](#client-instance) in its own entrypoints. The
two [static accessor proxies](mixin.md#target-classes) also keep their private
map reads counted. The optional
[local input overlay](shims.md#optional-local-263-client-input-registries)
supplies the key registries, with categories only under a settled Mixin
selection. A successful Mixin selection can still have plugin errors.
Loader 0.20.1's Mixin `PluginHandle` logs a linkage error during plugin
initialization, drops the plugin and continues with the config's listed mixins.

### Client instance

Loader 0.20.1's `EntrypointPatch` inserts `Hooks.startClient(gameDirectory, this)`
into 26.3's `Minecraft.<init>` before its `Thread.currentThread()` call (bci 555).
The constructor's only store to `instance` is at bci 138, so `getInstance()` is
non-null in every `main` and `client` entrypoint of a client. It is null in
`preLaunch`, which runs before the class is constructed.

The launcher states that phase to the host (`StdHost::begin_client_entrypoints`,
then `finish_client_entrypoints`). From the first of these entrypoints on,
`getInstance()` answers one guarded carrier, kept for the session. It answers only
when the selection proves that no Mixin replaces or injects into the method, or
names the private field (`StdHost::client_instance_exact`). Anywhere else, and for
any other producer of a `Minecraft`, the call is counted and refused as before.

The carrier gives identity, not a running client. Outside a firing:

| Read or call | In the entrypoints | After them |
|---|---|---|
| `options`, `gui`, `font`, `gameRenderer` and the other public fields stored after bci 555 | `null`, unless a Mixin may store it | as before |
| `level`, `player`, `gameMode`, `hitResult`, `crosshairPickEntity` | `null`, unless a Mixin may store it | counted and refused: a world may be open |
| `gameDirectory` | the virtual game folder, unless a Mixin may change it | the same |
| `user` and the other fields stored earlier | counted | counted |
| A getter that only returns a field stored after bci 555 (`getWindow`, `getEntityRenderDispatcher`; `client_surface::NULL_GETTERS`) | `null`, unless a Mixin may edit it or store the field | counted and refused |
| A getter that only returns an object stored before bci 555 (`getUser`, `getResourcePackRepository`; `client_surface::SET_GETTERS`) | counted; its unknown value refuses on use. Counted and refused if a Mixin may edit it | counted and refused |
| Any other method without its own rule (`isPaused`) | counted and refused | counted and refused |

`gameDirectory` is one `java.io.File` naming `/horizon/game`, the folder
`FabricLoader.getGameDir()` answers. In a real launch they are the same folder:
Loader takes its own from the `--gameDir` it hands the game, or adds the absolute
one it chose, and `Minecraft.<init>` stores the `File` made from it (bci 156). The
answer needs the instance proof above, and that no Mixin may change the field, edits
`GameConfig` or its `FolderData`, or does more to the client's `Main` than a plain
injection whose handler never loads `main`'s argument
(`StdHost::client_directory_exact`). It reads no file and never names
the launcher's real folder. Every use of the `File` keeps the sandbox's rules, so a
question about a file that a skipped write left unknown is still counted.

A carrier for `Minecraft` needs the names of its methods. Reflection resolves
every signature at once, including private ones that name authlib and jtracy,
which the shim class path does not carry. `Carriers` then reads the names, flags
and descriptors from the shim's own class file.

### Boolean options built in an entrypoint

Crawl builds `new OptionInstance(caption, noTooltip(), text, BOOLEAN_VALUES, false,
listener)` in its client entrypoint. `noTooltip()` and `BOOLEAN_VALUES` stay counted and
their results stay unknown. 26.3's constructor stores both and reads only
`values.codec()`, a record getter, so this one constructor may take these two unknown
values (`StdHost::captures_option_arguments`). Every other unknown argument is refused, as
is every later use of the two. The rule needs a client entrypoint, a boxed `Boolean` as the
initial value, and a Mixin selection that leaves the constructor, `noTooltip()`,
`BOOLEAN_VALUES` and the `value` field alone (`StdHost::option_model_exact`).

`get()` answers the initial value until the entrypoints end. `Options` is built after them
and may load a saved value, so later reads are counted, as is `get()` after a `set`. The
tooltip, the text function and the listener are never called.

A `ToggleKeyMapping` constructor is still counted. If every Mixin on the class is in
`KEY_MIXINS`, the host also keeps the name, key and category it passes to `KeyMapping`,
so `registerKeyMapping` can list it. Its pressed and toggled state is not modelled.

### IMBlocker 7.3.4 protocol input

For a standalone `run --kind fabric-client --fabric-production-client` with the
pinned 26.3 Fabric facts and shims, add `--fabric-client-version-jar "$CLIENT_JAR"`.
The CLI checks the installed client against the `client.jar` digest in
`facts/26.3-fabric-sources.json` and verifies the 422-byte root `version.json`.
Only those bytes travel to the selected JVM loader. Keep the jar off the
classpath. The report's `fabric_client_version_input` identifies the supplied
input. An earlier mod can still supply the stream. Omitting the option leaves
the ordinary shim path in place. Embedded launches take the same input through
[their own variables](#client-version-and-install-view).

This models the standard Knot ordering where the client is unlocked after
the selected mod URLs. At the first use of the verified `MinecraftClientUtil`,
the loader looks up the effective entry again, including nested providers,
loadLate and multi-release entries. Before accepting a hit or falling back
to the client, it checks that each manifest `Class-Path` link resolves to
the same selected jar from the private and presented locations. Fabric's
`processedMods` and the private numbered copies can have different neighbours.
A link that is not to a selected jar leaves the lookup unverified, unless an
[install view](#install-view) shows that it leads nowhere. A file missing from
the private directory proves nothing.

A selected mod stream wins even if its JSON is invalid. Ambiguous parent
resources, an unopenable winner or conflicting class providers are outside
the model. Only a present, nonnumeric protocol member needs Commons Lang's
`StringUtils.abbreviateMiddle`. That path checks both `StringUtils` and
`ArrayUtils` against 3.20.0 and refuses a shadow of either class.
Neither the client resource nor a computed integer enters the global resource
table or the rewrite cache.

Only three calls in the pinned initializer change. The reader, closes,
warning, recursive initialization of `IMBlockerCore` and cached result stay
in the mod. The pinned Gson 2.14.0 adapter reads one strict object. The
numeric primitive supplies its signed int. The lookup and helper calls
remain counted because the shims and snapshot cannot establish all effects
of the game classes and stream. Interpreter planning retains its own counts.
The plugin reaches JNA before this read. Without the pinned JNA the
[global selection guard](mixin.md) still applies. With it, the plugin's decisions can become
known (mixin.md, "IMBlocker's exact initializer"). The `client_imblocker_protocol` test in `fabric_api_audit`
exercises the dependency independently with the original mod.

### Install view

Many mods ship a manifest that names optional jars nobody installs. Fabric
resolves those names in the real game folder, where one could exist, so Decaf
must be told what the folder holds. List it while the game is not running:

```bash
python3 crates/decaf-hotspot/scripts/fabric_install_view.py "$GAME_DIR" > install.txt
```

Add `--fabric-install-view install.txt` beside `--fabric-client-version-jar`,
which it requires. `mods` must hold the jars given to this launch and no
others. Make a new list whenever the folder changes.

The list is UTF-8 text. Every line ends in a newline, and a folder's line
comes before the lines of its children:

```text
decaf-fabric-install 1
dir PATH            every child of this folder has a line of its own
file SHA256 PATH    a file
opaque PATH         something is here, nothing at or below it is known
```

Paths are relative to the game folder, `.`. The first line after the header is
`dir .`, and `mods` must be a `dir`. List the names as Linux sees them, on a
file system that keeps case apart. The script lists the game folder, `mods`,
`.fabric` and `.fabric/processedMods`. Everything else is `opaque`. With
`--list-config` it also lists the names in `config`, each as `opaque`, for a
[session folder](#experimental-session-folders) there.

Before any mod code, `FabricInstall` checks the list against the launch. The
launch fails if:

- a line is malformed, repeated or outside a listed folder, or the last has no end;
- `mods` has a jar that is not in the launch, or lacks one that is;
- a listed launch jar, or a listed copy that Fabric will reuse from
  `processedMods`, has other bytes than this launch's;
- a selected root is not the launch's own file of that name.

The list never selects a jar and no path in it is opened. It answers one
question at the first use of the client version (`FabricSources.classPathGap`):
does this link lead nowhere? The lookup is still refused, with the reason, for:

- a target that is listed, below an `opaque` path, placed by the launch itself,
  outside the game folder, escaped, or a folder;
- a link to a selected jar in one layout only;
- a jar that links both to a selected jar and to nothing;
- a jar at the private target, or a loader without its fixed index;
- a link that could still be open when mod code first runs.

The last rule covers a file created during the launch. Loader 0.20.1's class
path drops a link for good when it finds nothing there. The first mod code is
a language adapter. Before it runs, Knot looks for `LanguageAdapter` in every
mod jar, which tries every link, so no selected jar may contain that class.
With no adapter it is a Mixin config plugin, after Mixin has looked up every
config. So each jar with links to nothing must come before a jar that supplies
a selected config.

A proof changes no count and no `selection_global`. The report's
`fabric_install_view` has the list's digest. The list is a declaration: a wrong
one gives a wrong answer. `fabric_install_view` runs the cases, each beside a
stock `URLClassLoader` over the same folder.

### Embedded client recipe

Use the client array above and the matching runtime, Fabric release shims,
facts and resolver classpath from the embedded server setup. Set `CP` to
the full client classpath including both Java libraries in the order above.
In an integrated client process, export these inputs before starting Sunrise.

```bash
test "${pack[6]}" = --fabric-production-client || exit 1
export DECAF_ENGINE=hotspot DECAF_HOTSPOT_CP="$CP"
export DECAF_FABRIC_PRODUCTION_CLIENT=1
export DECAF_FABRIC_LOAD_LATE="${pack[1]}"
export DECAF_FABRIC_CONFIG="$(python3 -c 'import json,sys; print(json.dumps(sys.argv[1:]))' "${pack[3]}" "${pack[5]}")"
```

Copy the 198 roots starting at `${pack[7]}` with the same numbered prefixes
as on the server. The owner checks that all properties declared absent by the profile are absent
in the running JVM before asking Fabric to select the pack. Even a value of
`false` fails the check. An unset flag or `0` retains server selection.
Other flag values decline the pack.

#### Client version and install view

The embedded owner takes the two inputs of [IMBlocker's protocol lookup](#imblocker-734-protocol-input)
and reads them with the CLI's code. Both are optional. Use absolute paths:

```bash
export DECAF_FABRIC_CLIENT_VERSION_JAR="$CLIENT_JAR"   # --fabric-client-version-jar
export DECAF_FABRIC_INSTALL_VIEW="$PWD/install.txt"    # --fabric-install-view
```

The first needs `DECAF_FABRIC_PRODUCTION_CLIENT` set to `1` or `play`, the
second needs the first. The list describes the Fabric game folder this launch
stands for, not Sunrise's. Its `mods` must hold the jars of
`config/horizon_java/java-mods` and no others, under the same file names. If
you copied the pack with numbered prefixes, list a folder with those names.
With a list, the owner's private copies keep the pack's file names, and mods
see those names under `/horizon/game/mods`. Without one the copies keep their
index prefix as before.

These decline the pack, so `auto` can still interpret it:

- before the JVM starts: a missing or unreadable file, another client jar, a list
  over the size limit, an input without the one it needs, or, with a list, a jar
  without a plain file name of its own;
- after Fabric's selection and before any entrypoint: facts that are not the pinned
  ones, or a list that `FabricInstall` refuses for this launch.

The loader then checks the list again when it opens, so the launch jars are
hashed twice. The owner log has the digests of both inputs and says whether
the pack reads the client version. The owner does not add JNA: put it in
`DECAF_HOTSPOT_CP` yourself, as in the CLI's `--cp`.

For the settled pack, check the owner log for 198 selected roots, 213 main
declarations followed by 170 client declarations, the config digest and the
five late IDs. Check the dispatch results separately. The interpreter skips
its own client pass for this pack. Client callbacks outside the embedded
dispatcher remain counted.

## Loader contract

The real Fabric Loader 0.20.1 selects every Fabric launch's mods ("The real resolver", below). Decaf does not choose among candidates, versions or aliases itself: it reads the jars Fabric selected, roots and nested, and refuses when its own reading of one differs from Fabric's (another id or version). The selected archives supply bytes, classes, resources, metadata and services to one host and one Java mod class loader. That loader finds a class or resource through a package index (`decaf.rt.JarIndex`) that returns `URLClassLoader`'s own answer in `URLClassPath`'s order, and after resolve the host keeps the linked classes' bytes rather than their parsed form ([scale.md](scale.md), scale-2).

Nothing stands in for a mod Fabric did not select. The host answers `isModLoaded`, the mod list and the containers for the selected mods and the loader's builtins only (`java`, `minecraft`, `fabricloader`, its MixinExtras 0.5.5; `StdHost::with_real_fabric_selection`). Fabric API is a jar like any other: a mod that depends on it, or on one of its modules, needs the real jar in the launch, as on real Fabric. Selected nested mods contribute entrypoints in the same stage order as top-level mods. This intentionally differs from the interpreter's single-root probe, which links nested classes and runs their bootstrap injectors but invokes only root declarations. H8's boolean `nested_entrypoints` marks a launch whose requested stages include a selected nested declaration, including a declaration that later fails.

The context loader prefers the parent for JDK, Decaf, Minecraft, loader and Fabric API packages, including `net.fabricmc.fabric.impl`, and for game libraries such as Gson, Guava and SLF4J. SLF4J is bound to the game's Log4j with Mojang's server configuration, or the launcher's client configuration on the client side, before the loader opens ([sandbox.md](sandbox.md), "Game logging"). A library the game does not ship, night-config among them, is child-first: a mod that bundles its own copy loads it, as Knot does, and a mod that bundles none still finds a copy on the host class path. Mod classes and their class resources share one identity throughout the selected set. By default, entrypoints within a stage run in mod-id order, then declaration order. Fabric Loader 0.20.1's `ModResolver` sorts the selected mods by id and adds them in that order, with no shuffle outside a dev launch (`tests/oracle/RealpackOracle.java resolve` prints the real order). Until the real-pack loader round (2026-12-09) Decaf ran them dependency-first, which put a library's entrypoint before a dependent whose id sorts first. Each declaration owns a receiver. A typed lifecycle `FabricLoader.getEntrypoints` query and the later stage obtain the same object. Repeating a declaration creates a distinct slot. Explicit static methods need no receiver.

| Requested kind | Stages on the selected side |
|---|---|
| `fabric` (default) | `main`, then `server` |
| `fabric-client` | `main`, then `client` |
| `preLaunch`, `main`, `server`, `client` | Only that kind |
| `main-client` | Only `main`, with a client host |
| A comma-separated list | Each named kind in the supplied order. Including `client` selects the client host |
| A custom key | Decaf's explicit zero-argument, void `Class::method` contract |

Entrypoints may be strings or objects with a `value` and an adapter. Decaf resolves its default and Kotlin adapter markers. Other adapters and class-only custom declarations produce stage failures. A matching lifecycle query uses the declared initializer interface. An unsupported typed query with matching declarations counts through the bridge.

**`getEntrypointContainers(key, type)` (realpack-r5, r5b).** The mod class loader rewrites a mod's call to `decaf.rt.fabric.Entrypoints.getEntrypointContainers`. Fabric Loader 0.20.1's `EntrypointStorage` returns `Collections.emptyList()` itself for a key without entries, a null key included until a mod puts some there, since `entryMap` is a `HashMap`. Decaf returns the same object. For a declared key the host answers the list as `EntrypointStorage` does: the key's declarations in mod-id order, then declaration order, a new list per call. Each host container is paired with its declaration row (the row carries the declaring mod's id, and a container whose provider differs refuses). It then crosses as a new bare object of the production shim `EntrypointContainerImpl`, the class 0.20.1 builds. That class is `public final`, extends `Object`, implements only `EntrypointContainer` and declares none of `equals`, `hashCode` and `toString`, and `Entrypoints` checks that shape before it uses the class. So `getClass()`, `instanceof`, a cast, identity `equals` and `hashCode`, and `Object.toString` are the JVM's own answers on it. Without such a shim, as with the spike facts, the query stays the host's and `getEntrypoint()` is counted. The mod class loader also rewrites calls to the container's three methods (`INVOKEINTERFACE EntrypointContainer` and `INVOKEVIRTUAL EntrypointContainerImpl`) into `Entrypoints`. That class answers the containers it built and dispatches any other receiver to its own method. `getEntrypoint()` runs in the JVM the way `EntrypointContainerImpl.getEntrypoint()` does: `EntrypointStorage$NewEntry.getOrCreate(type)` keeps one instance per entry and requested type, built by `DefaultLanguageAdapter.create`'s steps, `Class.forName(name, true, mod loader)`, `type.isAssignableFrom`, and `getDeclaredConstructor().newInstance()`. That last call is made reflectively from another package and loader, so the JVM applies 0.20.1's access checks. A lifecycle key's stage interface shares the instance the stage runs. `getProvider()` and `getDefinition()` are the host container's answers. `FabricLoader.getEntrypoints(key, type)` goes through the same `getOrCreate` steps, and returns `Collections.emptyList()` for a key no mod declares. Refused: every failure Fabric would wrap in an `EntrypointException` (a class or constructor that is not public, a constructor that throws, a null requested type), any adapter other than Fabric's own and fabric-language-kotlin's (below; the row carries `default` for a declaration without one, and `name=class` for any other, the class being what a selected mod's `languageAdapters` maps the name to), and a method value outside the typed preLaunch path. A method reference to one of the three methods links to the same answer, whether it is unbound (`EntrypointContainer::getEntrypoint`) or bound to a container (`c::getEntrypoint`). A call that skips the rewritten sites, through reflection or a serializable method reference, reaches the shim's own method, which the host counts.

**Kotlin entrypoints.** ModMenu asks for fzzy_config's `ConfigModMenuCompat`, a Kotlin `object` declared with the `kotlin` adapter. A class-only value answers what fabric-language-kotlin's `KotlinAdapter.create` returns: for an `object` its `INSTANCE`, for a companion the enclosing class's field, both read without `setAccessible`, and otherwise a new instance through the class's no-argument constructor. `KotlinEntrypoints` reads the class kind from `kotlin.Metadata`, as kotlin-reflect does, so a class that only has an `INSTANCE` field is not taken for an `object`. It does not load the adapter or run kotlin-reflect. This applies only when exactly one selected mod maps `kotlin` to `net.fabricmc.language.kotlin.KotlinAdapter` and that class has the bytes of version 1.14.4. Fabric Loader makes its adapters before Mixin starts, so the jar's bytes are the class it runs. A lifecycle stage of an `object` runs on the same instance; Decaf used to construct a second one. Refused: a `Class::member` value asked through a query, a class with several constructors (default arguments), a class or object instance that is not public, a metadata version after 2.5, and any other adapter, a mod's own named `kotlin` included.

Since realpack-r6 both queries are rewritten in both spellings a mod can compile: `INVOKEINTERFACE net/fabricmc/loader/api/FabricLoader` and `INVOKEVIRTUAL` on the deprecated `net.fabricmc.loader.FabricLoader` class, whose `INSTANCE` is the same loader. `Entrypoints` answers only this launch's loader (`FabricLoader.getInstance()`, a pinned host object, compared by identity). Any other receiver, such as a mod's own `FabricLoader` implementation or proxy, runs its own method, and never shares the host lists `getEntrypointContainers` caches. A counted call's placeholder as the receiver is refused as the boundary refuses any use of one.

**Adapters at setup (realpack-r6).** Fabric Loader 0.20.1's `setupMods` stores every entrypoint of every selected mod before Mixin starts, and `EntrypointStorage.add` throws `Could not find adapter '<name>' (mod <id>!)` for a name that is neither its own `default` nor a key of a selected mod's `languageAdapters`. A declaration without `adapter` is `default`; an explicit `"adapter": ""` is the name `""`, which no mod can declare usefully. `loader::fabric` makes the same check after resolution and refuses the launch at the `setup` stage with that message. Decaf still never instantiates the adapter classes themselves (`setupLanguageAdapters`), so a declared adapter whose class would fail to load is not caught here. MixinSquared's adjuster and canceller loop (Do a Barrel Roll) is the use this was built for.

**The legacy `FabricLoader.INSTANCE` (realpack-r5).** `net.fabricmc.loader.FabricLoader.INSTANCE` is the loader `FabricLoader.getInstance()` returns: on 0.20.1 its static initializer stores `FabricLoaderImpl.InitHelper.get()`, as `FabricLoaderImpl`'s does, and `getInstance()` reads `FabricLoaderImpl.INSTANCE`. The host answers the legacy field with the one loader handle, so a call through it (SuperMartijn642's Core Lib config plugin calls `isDevelopmentEnvironment()` on it) gets the API's answer. On the exact loader surface (["ModContainer metadata"](#modcontainer-metadata)) the loader crosses as a bare `FabricLoaderImpl`, and `FabricLoaderImpl.INSTANCE` is answered with it too. A call on that class of a method the interface declares is the interface's call (`bridge/routes.rs`), and its other methods count. Without that surface the loader is a carrier that subclasses the abstract legacy class and cannot inhabit the final `FabricLoaderImpl` class. There, in Fabric classes with class file version 52 or newer, when `GETSTATIC FabricLoaderImpl.INSTANCE` immediately feeds `INVOKEVIRTUAL isDevelopmentEnvironment()` or `getEnvironmentType()` on that class, the rewriter emits the same query through `FabricLoader.getInstance()`. A label, store or any other intervening element leaves the implementation field read counted there.

**WorldVersion pack formats.** On the pinned Fabric 26.3 surface, a `WorldVersion.packVersion(type)` call followed immediately by `PackFormat.major()` or `minor()` can return the requested integer. The Sunrise 26.3 SDK's generated `sunrise-core/src/version.rs` gives `CLIENT_RESOURCES` as 97.1 and `SERVER_DATA` as 121.0. This requires a current or freshly detected host version matching the 26.3 seed and the exact enum constant. A mod implementation still runs its own method. A label, store, duplication or other intervening element keeps the ordinary call path. The host counts unmodelled pack references, including comparisons, because these values do not establish the record's identity.

### Why a launch refuses, and in which stage

`loader::fabric::prepare_staged` returns a `Refusal { stage, reason }`, and `--facts-json` and the plain report both carry them (`stage`, `reason`/`error`). The stage names the rule that said no:

| Stage | Rule | Fabric Loader |
|---|---|---|
| `load` | A jar is unreadable, has no `fabric.mod.json`, or no root loads on this side. A mod whose `environment` is `client` is skipped on a dedicated server. On HotSpot the real resolver also skips a mod limited to `server` on a client. The interpreter does not yet (`NativeJar` has only `client_side_only`); no corpus jar declares it. | `ModEnvironment.matches` through `V1ModMetadata.loadsInEnvironment`; the skipped mod lands in `envDisabledMods` and is removed from the set (`ModResolver`) |
| `resolve` | Fabric Loader 0.20.1 refused the set (the reason is Fabric's own message: a missing or incompatible `depends`, a `breaks`, a duplicate id, an unreadable `fabric.mod.json`), or selected a set Decaf cannot run (another `fabricloader`, a `mixinextras` other than the loader's), or the pinned loader is missing. | `ModDiscoverer.discoverMods` or `ModResolver.resolve` throws `ModResolutionException`. `FabricLoaderImpl.load` turns it into a fatal `FormattedException`, and this happens in `setup()` before any entrypoint is registered |
| `seed` | Decaf could not seed its host or evaluate the load decisions for the selected set. | none: Decaf's own limit |
| `discover` | The set resolved, and the requested stages name no entrypoint on this side. | `Hooks.startServer` invokes `main` then `server`, `Hooks.startClient` invokes `main` then `client`, and nothing else |

The order is the point. Dependency resolution runs first, so a mod with an unmet `depends` is a `resolve` refusal even when it declares the entrypoint the launch asks for. Until 7 December the parity harness read any refusal that ran no phase as `no entrypoint` (it discarded HotSpot's `reason`), which hid why nine Fabric jars stopped: `midnightlib` (`fabric-resource-loader-v0`), `moreculling` and `combat-hitbox` (`cloth-config`), `InventoryProfilesNext` (`fabric-language-kotlin`, `libipn`), `sodium-extra` (`sodium`), `bannerpoint` (`fzzy_config`), `entity_model_features` (`entity_texture_features`), `fancymenu` (`konkrete`, `melody`) and `lithium` (`mixinextras`). `iris` (`sodium`) was hidden the same way. All ten declare the entrypoint for their side; the launcher never got that far. HotSpot was right for nine. For `lithium` it was wrong: Fabric Loader supplies `mixinextras` itself (next paragraph but one). The interpreter's single-jar probe (`horizon-native-java <jar> <kind>`) never reads `depends`, so it enters them. It is the folder-mode planner, `dependencies::plan`, that reports `missing`.

### The real resolver

Real-pack review round 3 (2026-12-09) made the real loader the authority. Two hand-built models of its resolver had each been reviewed and found wrong in new places (round 2 found holes in the proven-host-candidate rule, a depth-zero priority bug, three predicate bugs and unvalidated ranges). The answer is now Fabric's own:

- **Where it runs.** `loader::run` creates the launch's JVM first, then `loader::real::select_in_vm` calls `decaf.rt.fabric.RealResolver.resolve` over JNI. The embedder (`embed::select_fabric`, the mod's HotSpot engine) does the same on its owner thread. `RealResolver` runs Fabric's own `ModDiscoverer` (its classpath finder, plus one finder over the launch's jars in launch order) and `ModResolver.resolve`, with the dedicated server or client environment of the launch and a game provider that answers `minecraft` 26.3 the way `MinecraftGameProvider.getBuiltinMods` does (name "Minecraft", `depends java >=25` from the server jar's class-file major 69). A launch whose game reports another Minecraft version refuses before the resolver runs (`embed::select_fabric`); the `run` launches have no game and select for 26.3.
- **Isolation.** The loader and the five ASM 9.10.1 jars its constructor links run in a `URLClassLoader` of their own ("decaf-fabric-resolver") whose parent is the platform class loader. None of the real `net.fabricmc.loader.impl.*` classes is defined by the application loader or by the mods' `ModClassLoader`, so they never meet Decaf's shims of the same names, and no mod can reach them. `RealResolver` touches Fabric only by reflection. The thread's context class loader is swapped for the call and restored, every system property is snapshotted, every `fabric.*` one is cleared for the call (a `fabric.debug.disableModIds` or `fabric.debug.replaceVersion` on the launch's JVM would otherwise change the selection), and all of them are restored, Fabric's log goes to a silent handler, and any call on the launcher or game-provider proxies the run does not expect throws. The loader is dropped after the call. The jars are on `DECAF_FABRIC_RESOLVER_CP` (`scripts/fetch_loader.sh`; never `scratch/libs`, never committed), and `real::verified` refuses any entry whose SHA-256 is not the pinned one (loader `d0c5a082…`, the ASM jars `fetch_mixin.sh` pins). The bytes that were hashed are the bytes the resolver opens: each entry is read once, checked, and written to a private copy in the launch's own temporary folder, and that copy is what the class loader names. On unix the modes are given at creation, so no umask widens them: the folder and its `resolver-cp/` are `0700`, each copy `0600`, created new (review round 4; under umask 0 they were world-writable before).
- **Without a JVM.** `DECAF_RESOLVE_ONLY` and the unit tests run the same class as a `java` process (`real::select_in_process`): the compiled class for the first, the source launcher (`java RealResolver.java`) for the tests. That process is the launch's JVM: `DECAF_JAVA_HOME` first, then `JAVA_HOME`, then `java` on the path, with `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS` and `_JAVA_OPTIONS` removed from its environment. The answer must report `java` 25; a JVM below 25 cannot be tested here, so the `minecraft` builtin's own `depends java >=25` line is checked instead.
- **The answer.** `ok` lists the selected roots (by launch index), the selected nested mods (Fabric's extracted copy, its origin, its selected parents, its entry name and whether that name is certain, below) and the builtins (since wave-1220 P2 also `builtin-file mixinextras <file>`, Fabric's own `copyToDir` copy of the loader's MixinExtras, kept for its root). Every field is escaped (`\\`, `\t`, `\n`, `\r`) and lines split on `\n` only, so a jar name, version or entry name with a tab or carriage return reads back whole. `error` is Fabric's refusal (`ModResolutionException` or `FormattedException`), with its message and cause chain: the launch refuses at `resolve` with it. `fail` is anything else thrown inside discovery or resolution (a proxy call `RealResolver` did not expect, an `IOException`, an `Error`): Decaf's own failure, never reported as Fabric's. `decaf` is a set Fabric would run and Decaf cannot: a `fabricloader` other than the pinned jar won, or a builtin other than `minecraft` 26.3, `fabricloader` 0.20.1, `java` or the loader's own MixinExtras 0.5.5 was selected (a mod that provides `mixinextras` 0.9.0 wins over the loader's copy). Decaf runs only the loader's MixinExtras, so that refuses too.
- **What Decaf still decides.** It reads each selected jar again (`loader::fabric::resolve`) and refuses at `load` if its own reading names another id or version than Fabric's (`same_mod`). Fabric reports a semantic version's friendly string (`2026.04.01` reads back as `2026.4.1`); `same_mod` accepts the jar's text or exactly that normalization (`fabric_semantic_friendly`, checked against `VersionParser`), nothing looser. The seeded host answers only the selected set: a run's `required_mods` are not added as present under the real selection, and its `fabricloader` container reports 0.20.1. The interpreter's model keeps 0.19.5, the loader its models were ported from. The bootstrap-mixin and entrypoint plan, Mixin config rows and the mixinextras-provider refusal run over the selected set only. Nothing about selection, version ranges or `breaks` is Decaf's any more.

The real loader's answers the hand models got wrong or never modelled, each now covered by a `loader::fabric::tests` case that asks `RealResolver`:
- A nested `libx` 2.0 one level deeper wins over `libx` 1.0 directly inside the root; only a jar from the mods folder has root priority.
- A Fabric mod that depends on `neoforge` (or `forge`) is missing it: "requires any version of neoforge, which is missing".
- A mod whose `id` or `provides` is `java` or `minecraft` refuses ("Mods share ID with builtin mod"); one that takes `fabricloader` at a higher version is selected over the loader's own jar (a `decaf` refusal).
- Every dependency range is parsed, present mod or not: `"breaks": {"absent": ">banana"}` or `{"absent": 123}` refuses the whole discovery.
- A mod id must be at least two characters long.
- The same path given twice is one candidate.

The Fabric API stand-in is gone on HotSpot. Until this round the host answered Fabric API and four of its module ids as installed (`HOST_PROVIDED_MODS`), and `neoforge`, `forge` and `fabric` as loaded, for every launch; the single-mod parity board relied on it. Now a mod that depends on Fabric API needs the real jar. The parity board, and the real-pack verdict and greedy phases, add the pinned `fabric-api-0.168.0+26.3.jar` (the real pack's own copy, sha512-pinned in `scripts/realpack.manifest.json`, fetched from Modrinth's CDN by `tools/fabric_api.py`) to any launch whose jars, root or nested, depend on one of the 47 ids that jar brings and do not provide it themselves. The board marks those rows `with_fabric_api`, and their HotSpot facts include Fabric API's own entrypoints. The mod's HotSpot engine runs one jar, so it refuses a jar that depends on Fabric API until it runs packs.

The interpreter (`horizon-native-java`, and the mod's interpreter engine) has no JVM to run Fabric in and keeps its own model, with round 2's fixes: `neoforge` and `forge` are not Fabric ids it answers; a builtin `id` or `provides` refuses; every dependency range of every kind is checked as readable, absent mod or not; a prerelease part with a leading zero is text, not a number; an x-range's upper bound excludes the next version's prereleases (`<next>-`); an x-range whose last number would overflow Fabric's `int` refuses; and only a jar from the mods folder has root priority. It still stands in for an installed Fabric API (`HOST_PROVIDED_MODS`), so it runs single mods the real loader refuses alone.

A document with no `schemaVersion` is Fabric's V0 format, which reads `requires` and `initializers` rather than `depends` and `entrypoints`. Decaf refuses it on both runtimes, and any schema version but 1, rather than read it as V1. The real pack and the board corpus have none. Every synthetic test fixture now declares `"schemaVersion": 1`.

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
- a key named twice outside `custom` (inside it, Fabric's last-wins map is modelled). This is a fail-closed departure: Fabric Loader 0.20.1 loads such a document. Checked with `RealResolver` on a dedicated server, each jar alone: `{"custom":{"a":1},"custom":{"modmenu":2}}` is selected, and its metadata answers both `a` and `modmenu` (the two objects merge; `tests/modmeta`'s oracle pins it); two `name` keys are selected; two `version` keys are selected at the last one (`1.0.0` then `2.0.0` reports `2.0.0`); two `depends` objects are both read (each missing id is reported). Decaf refuses every one of them at `load`, so a mod Fabric runs does not run. It hits 0 of the 646 `fabric.mod.json` documents in the real pack's 200 jars and the 70 corpus jars, nested ones included (review round 4's count);
- invalid UTF-8;
- a non-object root;
- a missing `schemaVersion` (Fabric's V0 format), or one that is not the integer 1;
- a `custom` that is not an object ("Custom values must be in an object").

Five real-pack documents (BCLib, BetterEnd, BetterNether and two of WorldWeaver's nested mods) have raw newlines in `description`. Decaf refused those mods at load, and other sites read the documents strictly and silently got nothing (BCLib's nested jars, `provides`).

### Mixins and load counts

The launcher runs Decaf's bootstrap mixins once over the selected providers. A throwing callback prevents entrypoint stages. Until H7 runs bootstrap on HotSpot, Java can initialize a second copy of a class whose static state already exists in the interpreter. H5a permits the load and counts `Owner#<load>()V`. Runes exercises four such classes, including the owner of its registered BundleAPI component. The two heaps still hold distinct objects. The snapshot of initialized classes is taken after the entrypoint checks, because a mixin config plugin's `onLoad` runs there on the same host and sets statics the mod's entrypoint reads. Collective's two config plugins initialize three `DuskConfig` classes that way.

Decaf's certain mixin load failures count and refuse. Uncertain loads count and continue. The guard includes known vanilla descendants of failed targets and the game shim surface so parent delegation cannot bypass a failed superclass. An own-jar target needing a selected weave refuses until H7 supplies its transformed bytes. For a mixin targeting another selected jar, Decaf's provider-local weave plan reports `TargetOutsideJar`. In the generated root-to-nested regression, the interpreter calls the target, skips the throwing mixin callback and records zero host calls. HotSpot permits the call with one explicit load count for the unwoven target. The same check looks across sibling roots and nested libraries. Every other plan a selected config lists for a class of a provider counts that class's load too: a plan the bounded weaver rejects, a `@Redirect`, or a plugin that may veto it, would change the class on real Fabric, or fail its load. Only `NotInConfig` and `OtherSide` are exact, because real Mixin applies nothing for them. The report supplies H7 each config's provider, path and classpath index.

A class on no path counts as well. The JVM raises `NoClassDefFoundError` where bytecode resolves a missing class, whether a mod package or a parent-first game package names it, and a reflective `Class.forName` raises `ClassNotFoundException`. Mod code may catch either and continue, so the shared `ModClassLoader` records every lookup it fails and the launcher counts one `Missing#<load>()V` per record, for the NeoForge loader too. The absence is Decaf's, not necessarily the pack's: an optional dependency the real pack supplies would answer. The interpreter counts the unresolved call or field instead, with a different key. A missing game library was one source: Architectury needs `com.mojang:logging` on the class path. Since the real-pack loader round, the parent has Minecraft's own `logging-1.7.12.jar`, as the real server's class path does (`scripts/fetch_mojang_logging.sh`). `LogUtils` loads, and its calls count (COUNT family, [sandbox.md](sandbox.md), "Game libraries"), except `LogUtils.getLogger()`, which answers the caller's logger from the game's Log4j ([sandbox.md](sandbox.md), "Game logging").

The H8 facts snapshot records loader counts before serializing, distinguishes the interpreted bootstrap phase from entrypoints and includes `nested_entrypoints`. With H6 present, the stage checks the trusted sandbox refusal counter around each invocation. A mod that catches a sandbox exception still leaves a failed stage. H1 owns the VM attachment, native boundary and shutdown after the archive directory drops.

### Events a mod makes

`EventFactory.createArrayBacked(type, factory)` with a callback type the mod's own loader defines keeps the mod's real objects on HotSpot (`decaf/rt/fabric/ModEvents`). The host still allocates the event and records each registration. After that, with the bridge state released, the JVM runs the mod's factory on a typed listener array. It runs once with an empty array before the event is returned, and once per `register`, as `ArrayBackedEvent` of fabric-api-base 2.1.0 does. `invoker()` answers the factory's last result, by identity. A listener or factory exception reaches the mod unchanged. A factory that throws during `register` leaves the listener in place and the old invoker current, as on Fabric.

`createArrayBacked(type, empty, factory)` follows `EventFactory`'s own wrapper around the factory. Without listeners `invoker()` answers `empty` itself, with one it answers that listener itself, and the mod's factory first runs for the second. So `empty` may be null, and a null factory throws at the second `register`, not at creation.

This needs the pinned transfer module set, whose first module is fabric-api-base, and the five event classes' own digests. No mixin may target those classes, except C2ME's pinned `IArrayBackedEvent`, which only reads the listener array. `invoker()` still refuses these cases with "no shim class".

* an event that accepted `addPhaseOrdering` or a phase other than `Event.DEFAULT_PHASE`, because the bridge lacks Fabric's phase sort
* `createWithPhases`
* a callback type from the game, a library or the JDK
* a factory from `EventFactory.invoker`, and Fabric API's own events.

Puzzles Lib 26.3.19 builds its invokers with `Proxy.newProxyInstance(EventFactory.class.getClassLoader(), ...)`. On Fabric that loader is Knot. Here it is the parent shims' loader, which cannot see the mod's callback, so the first factory call would throw. `ModEvents.adapt` replaces that class constant with Puzzles Lib's own class, whose loader is the mod loader, in the one class with the pinned bytes.

### GlitchCore listeners

GlitchCore 26.3.0.0.5's `EventManager.addListener` files a listener under its event class, which it asks typetools 0.6.3 for. Typetools finds a lambda's type through JDK internals. The sandbox refuses its `Field#setAccessible`, so it answers `Unknown` and GlitchCore throws `IllegalStateException`. Biomes O' Plenty and Serene Seasons register 14 listeners this way, 6 of them on a server.

The type is also in the call site's public `LambdaMetafactory` arguments, which `Lambdas` already receives. `decaf.rt.GlitchEvents` answers from those, after typetools has run and only in place of its `Unknown`. The refusal, its record and the failed stage stay as they were. No reflection is added and no sandbox rule changes.

The answer needs all of the following. Otherwise GlitchCore throws as before.

* The listener's class is a hidden class of the mod loader that a recorded call site made. A mod's own `Consumer`, or a wrapper around a recorded listener, is not one.
* The site is a plain `metafactory` one for `Consumer.accept`, captures nothing and was not relinked to a Decaf forwarder.
* Its target is a static, non-synthetic method of a mod class, returns `void`, and is public or in the calling class.
* The target's parameter type equals the site's instantiated type. Typetools reads the target. With a supertype there it would file the listener under the supertype, so the two must agree.
* That type is defined by the same loader and extends GlitchCore's own `Event`.
* `EventManager`, `Event`, `TypeResolver` and `TypeResolver$Unknown` have the pinned bytes, unchanged by any Mixin. This is asked at the call, on a warm rewrite cache too.

Lambda expressions stay refused, because only method references were compared with typetools on the pinned JDK. The rewrite touches one instruction of `EventManager.getEventClass`, so typetools' other callers see no change.

`glitchcore_registers_static_method_references_under_their_event` (`tests/fabric_entrypoints.rs`) needs `DECAF_GLITCHCORE_JAR`, and fails without it under `DECAF_REQUIRE_GLITCHCORE=1`. It takes its expected classes from the plain JDK. It uses its own events and listeners, so it doesn't show that Biomes O' Plenty or Serene Seasons reach their registrations.

### The loader's entrypoint storage

A mod can add an entrypoint by reflection while `preLaunch` runs. SuperMartijn642's Core Lib does it so
that its registrations run after every other mod's `main`. It reads `FabricLoaderImpl.entrypointStorage`
and that object's `entryMap`, builds a `EntrypointStorage$NewEntry(mod, DefaultLanguageAdapter.INSTANCE,
class)`, and appends it to the lists of `main` and `client`. `LoaderStorage.java` answers those three
reflective members, `setAccessible` on them, and the adapter's `INSTANCE`:

- The map is a real `HashMap` of real `ArrayList`s, filled as `FabricLoaderImpl.setupMods` fills it: per
  mod in loader order, one entry per declaration. Its iteration order is the `HashMap`'s. Two keys of one
  mod in one bucket would follow the order of that mod's own metadata map, which the rows do not keep, so
  they refuse.
- The storage, the entries and the adapter are bare shim objects. Any other member of them counts or
  refuses.
- From then on every query (`getEntrypoints`, `getEntrypointContainers`, `invokeEntrypoints`) reads the
  map. A null or an empty key is a key like any other: before a mod holds the map a null key has no
  entries, and afterwards it has what the mod put there. A query the class loader does not rewrite, such as a bound method reference, asks the host, which
  counts it because it no longer knows the rows.
- The driver reads a stage's list when the stage starts, as `invokeEntrypoints` copies it, and runs what
  was added after the declared entries through `DefaultLanguageAdapter`'s steps. `entrypoint_results`
  lists such a slot with `"added": true`.
- Only entries built this way and appended are followed. A list that lost, reordered or gained anything
  else fails its stage, and the launch stops there. An entry added to a stage no mod declares is
  reported as not run.

Only `run` dispatches added entries, so only `run` answers these members. An embedded server refuses them.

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
| `FabricLoaderImpl` | yes | — | the one `INSTANCE`, which `getInstance()` gives; `equals`/`hashCode`/`toString` are `Object`'s, and the interface has no default method |
| `ModContainerImpl` | no | `toString` | every container is `new ModContainerImpl(candidate)`; `toString` is the host's |
| `V1ModMetadata` | yes | — | one per schema-1 document, kept by its container; `equals`/`hashCode` are `Object`'s on real Fabric too |
| `BuiltinMetadataWrapper` | no | — | `createBuiltin`'s wrapper for `java` and `minecraft` |
| `ModOriginImpl` | yes | `toString` | one per container; `toString` is the host's |
| `SimplePerson` | no | — | one per string in `authors`, kept by the metadata's final `authors` collection |
| `ContactInfoBackedPerson` | yes | — | the same for an object in `authors` |
| `CustomValueImpl$ObjectImpl`, `ArrayImpl`, `StringImpl`, `NumberImpl`, `BooleanImpl`, `NullImpl` | yes | `equals`, `hashCode` (`StringImpl`/`NumberImpl`), `toString` (`ObjectImpl`/`ArrayImpl`) | all six final concrete `CustomValue` types; global singletons `BOOLEAN_TRUE`, `BOOLEAN_FALSE`, `NULL`; host answers every member and exact `ClassCastException` / `IndexOutOfBoundsException` |

`tests/modmeta/shapes.txt` pins each class's modifiers, superclass, interfaces and the class declaring `equals`, `hashCode` and `toString`. A unit test in `exact.rs` ties the list to that file, and `tests/fabric_modmeta.rs` (`every_loader_exact_shim_matches_the_real_loader`) checks that the real loader jar and the production shim jar both print exactly it. The launcher turns the exact surface on only when the facts hold all four as concrete, non-adapter shims (`loader_exact_shims_present`); the spike facts in `facts/fabric.txt` hold none, and a run on them keeps the base behaviour. With the gate on, a container crosses as `ModContainerImpl` on every path that returns one (`getModContainer`, `getAllMods`, `EntrypointContainer.getProvider`, whatever the declared type), never as a `ModContainer$$Impl` carrier. A metadata or origin handle whose class is not on the list, or not in the facts, is counted where it was answered and crosses as that call's placeholder. This list is the loader half of the single allow-list `hotspot-gamemodels-r2` builds for bare allocation (`is_verified_exact_shim`), and its entries carry over as they are.

**Identity.** Real Fabric keeps every container, its metadata and its origin strongly for the JVM's lifetime. The bridge pins each such Java object with a JNI global reference for the session (`State::pin_loader_singleton`), so `==`, `WeakHashMap` and `IdentityHashMap` hold after a collection. The probe checks this under allocation pressure, without `System.gc()`: a control weak reference minted alongside must clear first.

In short:

| Member | On HotSpot |
|---|---|
| `FabricLoader#getAllMods` | A fresh JDK unmodifiable list view of the selected containers in loader order, including builtins and configured late moves. |
| `ModContainerImpl#getContainedMods` | A shared `Collections.emptyList()` for no candidate IDs. Otherwise a fresh mutable `ArrayList` resolves those IDs in encounter order and skips missing entries. An absent resolver row stays counted. |
| `ModContainerImpl#getContainingMod` | `Optional.empty()` for a mod nested in none. Otherwise the container `getModContainer` answers for the resolver's `parentModId`. An absent resolver row stays counted. |
| `ModContainerImpl#getMetadata` (both descriptors), `#getInfo`, `#getOrigin` | exact: a `V1ModMetadata` / `ModOriginImpl` handle |
| `getMetadata` on any other container with a known class (`java`, `minecraft`: `BuiltinMetadataWrapper`; any other schema-1 document: `V1ModMetadata`) | an id-only handle: `getId` exact, every other member counted |
| `getId`, `getType`, `getSchemaVersion`, `getName`, `getDescription`, `getEnvironment`, `containsCustomValue`, `containsCustomElement` | exact (`getType` and a built-in's `getId` are the interned literal, as their `ldc` is; `getId` and `getDescription` are one object per receiver) |
| `getCustomValue`, `getCustomElement` | exact for both absent and present keys (`CustomValueImpl$ObjectImpl`, `ArrayImpl`, `StringImpl`, `NumberImpl`, `BooleanImpl`, `NullImpl`), with 0.20.1 global singletons (`BOOLEAN_TRUE`, `BOOLEAN_FALSE`, `NULL`), exact `ClassCastException` / `IndexOutOfBoundsException`, and real JDK unmodifiable iterators (`CvObject`, `CvArray`) |
| `getProvides` | exact (realpack-r6): the JDK's `Collections.unmodifiableCollection` of an `ArrayList` holding the document's `provides` strings in order, built once per metadata as `V1ModMetadata`'s final field is, so every call answers the same object; `getClass()`, `toString`, iteration and every other member are the JDK's. A built-in's is the JDK's own `Collections.emptyList()` (`BuiltinModMetadata`) |
| `getCustomValues` | exact: materialized as a real JDK `Collections.unmodifiableMap(HashMap)` (`CustomValues.java`) populated in document insertion order and pinned per metadata, holding exact `CustomValueImpl$*` values |
| built-in metadata (`java` and `minecraft`, `BuiltinMetadataWrapper`) | exact for `getId`, `getVersion` (`SemanticVersionImpl`), `getType` (`"builtin"`), `getDescription` (`""`), `getEnvironment` (`UNIVERSAL`), `getSchemaVersion` (`Integer.MAX_VALUE`), `containsCustomValue`/`getCustomValue`/`getCustomValues` (`false`, `null`, `Collections.emptyMap()`), `getProvides` (`Collections.emptyList()`), and `getName`: `"Minecraft"` for `minecraft`, and for `java` the `String` object this JVM's `System.getProperty("java.vm.name")` answers, which `ModDiscoverer.createJavaMod` stores before any mod runs (an intrinsic key, [sandbox.md](sandbox.md), "System properties", (a); not interned, and a mod's later write does not change it) |
| `FabricLoader#getRawGameVersion`, `#invokeEntrypoints`, `EntrypointContainer#getDefinition`, static-field entrypoints (`Class::FIELD`) | exact: `getRawGameVersion()` answers `"26.3"` on API, legacy, and impl owners; `invokeEntrypoints` rewrites API and legacy calls to `Entrypoints.invokeEntrypoints` matching 0.20.1 `FabricLoaderImpl.invokeEntrypoints` (early return if absent, `ExceptionUtil.gatherExceptions` wrapping, never swallowing `decaf.rt.Refused`); `getDefinition()` returns the raw `fabric.mod.json` entrypoint string; `DefaultLanguageAdapter` resolves accessible `static` fields matching 0.20.1 rules |
| `ModContainerImpl#toString` | exact when the version text is one Fabric prints unchanged (`fabric_version_display_class`, checked against Fabric's parser by `the_version_classifier_agrees_with_fabrics_parser`); counted otherwise (`2026.01.05` prints as `2026.1.5`) |
| `getClass`, `equals`, `hashCode`, `Object.toString` on the metadata | exact (the JVM's own on the shim object) |
| `ModOriginImpl#getKind`, `#toString`; `#getParentModId`, `#getParentSubLocation` on `NESTED` | exact |
| `getVersion` | exact (`SemanticVersionImpl`); since wave-1220 P2 also a `StringVersion` where `new SemanticVersionImpl(text, false)` surely throws (`fabric_version::string_version_certain`: a component `Integer.parseInt` refuses, such as `4.2.2a` or `release-3.4.14-7`, a prerelease outside `DOT_SEPARATED_ID`, a leading or trailing `.`, an empty component). It crosses as a guarded carrier of `Version` (the pinned shim release has no `StringVersion` class): `getFriendlyString` and `toString` are the text, `instanceof` is exact, `getClass`, `equals`, `hashCode` and `compareTo` are counted. A text with a non-ASCII character in a component (which `parseInt` may read as a digit) and the semantic texts Fabric re-spells (`2026.01.05`) stay counted |
| `VersionPredicate.parse(String)` | `*` and empty texts give the loader's one `AnyVersionPredicate`. Since the full-pack work, one term of an operator (or none) and a version in the `SemanticVersionImpl` subset gives a new `SingleVersionPredicate`, and `test` answers for a mod's version (`fabric_version::parse_single`; 64 terms against 28 versions are pinned to the real loader's answers). Several terms, wildcards, a null or `StringVersion` argument, and every other member of the predicate stay counted. |
| `V1ModMetadata.getAuthors` | Each string gives a `SimplePerson` and each object gives a `ContactInfoBackedPerson`. Each person keeps one name string. `getContact` is counted. |
| `V1ModMetadata.getLicense` | A single string gives one entry. Lists retain order and duplicates. A missing field gives an empty collection. |
| `getAuthors` and `getLicense` on verified Java and Minecraft metadata | Both are empty. Each metadata object keeps two separate unmodifiable collections, just as V1 metadata does. |
| Unverified built-in authors and licenses, contributors, contact, dependencies, icon path, `getPaths` of an origin that is not a placed root jar's | Counted. |
| a member that throws on real Fabric for the origin's kind | counted |
| `getRootPaths`, `getRootPath`, `findPath`, `getPath` of an exact jar mod | exact since realpack-r7 (root jars) and realpack-r8 (Jar-in-Jar mods): real JDK zip file system paths over the same jar, printing its path in the presented install; see "Mod roots" below |
| those four on the built-ins (`fabricloader`, `mixinextras`, `java`, server `minecraft`) | exact since wave-1220 P2 with the parts that do not depend on where the launcher keeps a jar: see "Mod roots", "The built-ins" |
| those four on a client `minecraft` without its verified jar, on `java` other than `findPath` of a plain relative name, on a container that is not exact, and with a `null` name; `#getCodeSourcePaths` everywhere | counted (the code source paths are default-file-system paths) |

The resolver records child IDs from the selected graph before sorting the separate parent report. Loader 0.20.1's `ModCandidateImpl` appends parents to an `ArrayList` during breadth-first discovery. If two launch roots share a nested candidate, the first surviving root in discovery order gets that child, regardless of their ID order. Within a root, `ModDiscoverer` iterates a `HashSet` of nested jar entries. Within a nested jar it scans the ZIP stream. The returned lists follow this resolution's actual encounter order, which can differ across launches. They preserve container identity and let the JDK evaluate streams under the existing sandbox rules. `getContainingMod` reads the same graph: the resolver reports each candidate's first parent, as `ModContainerImpl`'s constructor stores it, so a shared nested mod names the one parent that lists it. A jar in the mods folder never has a parent, because `ModCandidateImpl.addParent` refuses one for a candidate that has its own path.

A mod is exact only when Decaf holds the same document and the same jar real Fabric would: a jar-sourced `fabric.mod.json` that Decaf's one reader (`fabric_json`, "Reading fabric.mod.json") takes, whose id is the provider's, met once in the run, with a `version` that is a non-empty string (Fabric throws on a missing, non-string or `""` one). That reader refuses a V0 or later schema and a key written twice outside the root's `custom` (Fabric merges two `custom` objects, where a JSON parser keeps the last), and reads the leniencies it models (a raw control character, a BOM before a document read once, `\'`) as the value Fabric's reader builds. A command-line jar has a `PATH` origin whose text is the jar's path in the install Decaf presents, `/horizon/game/mods/<file>` (realpack-r8; it was the host's real path before, and `/horizon/mods/<file>` until realpack-r12): `ModDiscoverer` takes a mods-folder jar's real path (`LoaderUtil.normalizeExistingPath`, `toRealPath()`), and in that install that is where the jar lies. See "Mod roots". A Jar-in-Jar archive has a `NESTED` origin over its one parent's id and its zip entry name, both from the real resolver's answer ("The real resolver"): the parents that survived selection and the candidate's `getLocalPath()`. `ModResolver.resolve` takes every candidate it left out of its children's `getParentMods()` (bytecode offsets 1006-1143), which is the set `ModContainerImpl` names the first of, so a nested jar whose other parent Fabric dropped is exact. For an archive with multiple surviving parents, the origin report sorts the parent IDs and loses Fabric's discovery order. Its `getOrigin` stays counted. Even with a single surviving parent, the entry name can be uncertain (review round 4). `ModDiscoverer` scans jars on a `ForkJoinPool` and keeps one candidate per nested jar's bytes (`computeNestedMods`' `nestedCache`, keyed by `ModCandidateImpl.hash`, the entry's CRC-32 and size), so `getLocalPath()` is the entry name of whichever parent a thread scanned first, a parent that resolution later drops included, and nothing updates it. The reviewer's case: `pa` nests `leaf` at `from-pa.jar`, a dropped `pb 1.0.0` nests the same bytes at `from-pb.jar`, and Fabric answered `from-pb.jar` in 4 of 6 runs. `RealResolver` snapshots every candidate's parents before `ModResolver.resolve`, reads each one's declared `jars` entries, and calls the name certain only when every parent nests those bytes under exactly that one name. Otherwise `getParentSubLocation` and the origin's `toString` are counted, while `getParentModId` and `getKind` are still answered (the surviving parent does not depend on the race). `fabric_modmeta`'s `a_nested_entry_fabric_picks_by_a_race_is_counted` launches both shapes. The loader's own `fabricloader` mod is exact as well: its metadata is the 0.20.1 jar's own `fabric.mod.json`, verbatim (JamLib's `Platform.getModLoader` reads its id, name and version). Its origin, a `PATH` over the real loader jar, is counted. Since realpack-r5 so is the loader's nested `mixinextras`: its metadata is the document of the `mixinextras-fabric-0.5.5.jar` the loader nests, verbatim. In every launch that runs, Fabric's `mixinextras` is that copy, because `real::parse` refuses a selection whose MixinExtras is not the loader's own 0.5.5 ([mixin.md](mixin.md)). Its `NESTED` origin is counted. The test reads the document out of the real jar and compares every line with the real loader's. A provider whose origin Decaf cannot place keeps exact metadata since realpack-r5, and only its `getOrigin` is counted. That covers a Jar-in-Jar copy with two surviving parents, one whose parent is no provider of the run, and a root whose path does not resolve. Its jar is the one Fabric selected: a root as given, a nested jar from Fabric's own extracted copy. So its document is certain even where its origin is not. Mods that loop `getAllMods()` reading one custom key from every mod (FerriteCore's `ferritecore:disabled_options`, VMP's `vmp:incompatibleConfig`) need every container's metadata. The other built-ins (`java`, `minecraft`), the Fabric API modules the host provides and a duplicate id keep their container but are not exact. A selected jar whose document `fabric_json` refuses never gets that far: `loader::fabric::resolve` reads every selected jar through it and refuses the launch at `load` (the modmeta test's `dup.json`, two root `custom` objects that Fabric merges, is one). `getOrigin` on one of them is counted. `getMetadata` on one is an id-only handle when its class is certain: `BuiltinMetadataWrapper` for `java` and `minecraft` (`ModCandidateImpl.createBuiltin`), `V1ModMetadata` for a schema-1 document. Only `getId` is answered on it; anything else is counted. A mod that loops `getAllMods()` calling `getMetadata().getId()` needs no more, and Servux's `StringUtils.getModVersion` does exactly that. Without the id-only handle, the parity board showed servux stopping one call earlier, at the first built-in, instead of at its own `getVersion`.

`crates/decaf-hotspot/tests/fabric_modmeta.rs` pins the answers against the real loader. `tests/modmeta/Oracle.java` builds containers with Fabric Loader 0.20.1's own `ModMetadataParser`, `ModCandidateImpl` and `ModContainerImpl` (plain and nested). Its output must equal `tests/modmeta/expected.txt`, and a probe mod must see the same lines on HotSpot. Set `DECAF_FABRIC_LOADER_JAR`, `DECAF_MODMETA_SHIMS` (the production `fabric` shim release) and `DECAF_FABRIC_CP` to run it, and `DECAF_REQUIRE_MODMETA=1` to make a missing input fail. Run it under `unshare -rn`. One identity residual remains: real Fabric shares one `""` across every mod without a description, and the bridge does not.

### Mod roots

realpack-r7. Fabric API's `ModProtocolInit` (through `LocalizedComponents`, in every jar that nests Fabric API) and libjf's
config comments read a resource the same way: `getModContainer(id).findPath(name)` and then `Files.readString` on the answer.
Fabric Loader 0.20.1 answers from the container's roots. `ModContainerImpl.getRootPaths` keeps
`Collections.singletonList(root)` in its `roots` field. `root` is the first root directory of a JDK zip file system over the
container's one code source path, opened by `FileSystemUtil.getJarFileSystem(path, READ_ONLY)`: `jar:` plus the path's URI, with
env `accessMode=readOnly`, or the file system already open for that URI.

- `getRootPath` is that list's element.
- `findPath` is `ModContainer`'s default: resolve the name, with `/` swapped for the separator, under each root, and answer the
  first path `Files.exists` finds.
- `getPath` is `findPath`, or else the name resolved under the first root.

A Jar-in-Jar mod is no different. 0.20.1 has no in-memory file system: `FabricLoaderImpl.setup` extracts every nested candidate
with `ModCandidateImpl.copyToDir` to `<game>/.fabric/processedMods/<id>-<version>-<hash>.jar` and opens that file the same way.
The built-ins differ:
- `java`'s root is the `java.home` directory itself, a default-file-system `UnixPath`;
- `minecraft`'s roots are the game jars;
- `fabricloader`'s root is the loader jar.

An oracle over the real loader shows, for a jar mod (`tests/roots/expected.txt`):
- the list is a `java.util.Collections$SingletonList` and the same object on every call, and its root is a
  `jdk.nio.zipfs.ZipPath` printing `/` (`getRoot` `/`, absolute, no file name);
- the file system is a `jdk.nio.zipfs.ZipFileSystem` with separator `/`, `isReadOnly()` true and one root directory;
- `findPath` answers a new `Optional` of a new `ZipPath` on every call (equal, not the same), and `Optional.empty()` for a
  missing name;
- every `Files` change on the archive throws `ReadOnlyFileSystemException`;
- a missing entry reads as `NoSuchFileException: /absent.txt`, and `toFile` throws `UnsupportedOperationException`;
- nothing resolves outside the archive: `../../../etc/hostname` normalizes to `/etc/hostname` inside it, which does not
  exist;
- only `Path#toUri` (`jar:file:///<archive path>!/...`) and the file system's `toString` (the archive path) show where the
  jar lies.

**Loader object lifetime.** Fabric Loader 0.20.1 holds strong references to its game and config paths.
The bridge pins those Java objects on first return from `getGameDir` and `getConfigDir` for the session.
API and legacy calls share each object. The cached mapping resolver also stays pinned once materialized.
A fresh legacy File from `getGameDirectory` or `getConfigDirectory` and an independent Path with equal text
remain collectible.

**The presented install (realpack-r8).** Decaf tells mods the game is installed at `/horizon/game` (`getGameDir`, `user.dir`,
the VFS), with mods in `/horizon/game/mods`. In that install the real loader would open a root jar at
`/horizon/game/mods/<file>.jar` and a Jar-in-Jar mod at `/horizon/game/.fabric/processedMods/<id>-<version>-<hash>.jar`, and
those are the texts the jar's paths print on HotSpot. The host path of the file Decaf actually reads never reaches mod code.
Since realpack-r12 the mods folder is `<gameDir>/mods`, which both real loaders give with no property: 0.20.1's
`FabricLoaderImpl.getModsDirectory0` is `fabric.modsFolder` if set, else `gameDir.resolve("mods")`, and FML's `MODSDIR` is
always `<gameDir>/mods` (below). `fabric_roots`' oracle clears the property, asks the real loader for the folder, puts the
root jar there, and pins `loader modsDir = /horizon/game/mods`; the HotSpot probe prints the folder its own origin sits in,
which must be the same. Root-jar paths, `ModOrigin#toString`, the unknown marks below, the interpreter's `getModsDir` and its
virtual mod roots (`/horizon/game/mods/<id>`) and NeoForge's `MODSDIR` all moved together. It was `/horizon/mods` before,
which 0.20.1 prints only with `-Dfabric.modsFolder=/horizon/mods` and no NeoForge launch prints. (0.20.1's public
`FabricLoader` has no `getModsDir`; the interpreter answers one, and HotSpot's shims, generated from 0.20.1, do not.)
Moving the folder also closed a silent wrong answer: `Path.of("mods", <a launch jar>)`, relative to the game folder,
named a file the model answered absent; it now names the marked root jar and is counted. Since realpack-r10 `getConfigDir`
is `/horizon/game/config`. 0.20.1's `FabricLoaderImpl.setGameDir` makes it `gameDir.resolve("config")`, and
`fabric_roots`' oracle runs that real code with the game at `/horizon/game` and pins the text. It was `/horizon/config`
before, a folder 0.20.1 cannot produce, and different from the one a mod's relative `config/` path names
(`/horizon/game/config`, which the file model already held). A config a mod writes through either is now one file, and
the Mixin config plugins read the same answer (they ask the same `FabricLoader`). Since realpack-r11 NeoForge's
`FMLPaths.CONFIGDIR` is `/horizon/game/config` too, read from FML's bytecode (fancymodloader `loader` 12.0.8 and 12.0.12):
the enum's static initializer gives `CONFIGDIR` the relative path `config`, and `FMLLoader` calls
`FMLPaths.loadAbsolutePaths(gameDirectory)`, which resolves it against the game folder and normalizes it
(`neoforge_loader.rs`, pinned by its unit test). `/horizon/config` and `/horizon/defaultconfigs` are no longer modelled
folders: nothing hands either out, so a mod naming one gets what `/horizon/x` gets (counted). FML's `MODSDIR` is
`<gameDir>/mods` by the same rule, and since realpack-r12 Decaf answers it so; `/horizon/mods` went the same way as
`/horizon/config`.

**Those files on the default file system (realpack-r9).** The real install holds `/horizon/game/mods/<file>.jar` and the
`/horizon/game/.fabric` tree; Decaf's file model holds neither. Before r9 a mod that turned a printed path back into a
default-file-system path (`Path.of(origin.toString())`, `Path.of(String.valueOf(fs))`) was told it was absent
(`Files.exists` false, `File#exists` false) and `Files.createFile` there succeeded, all `ran-clean`. `loader/fabric.rs` now
marks every launch jar's `/horizon/game/mods/<file>` and the whole `/horizon/game/.fabric` folder unknown
(`StdHost::mark_presented_paths_unknown`, the model's `?unknown-path:` marks), for every launch, exact or not. So every read,
attribute probe, listing and change of those paths is counted, never answered absent and never silently written; and
because the marks sit under `/horizon/game/mods` and `/horizon/game`, a listing of either folder (`Files.list`, `walk`,
`newDirectoryStream`, `File#list`, `#listFiles`) is counted too. Part of that listing lie predates r8: `getModsDir` has
handed mods a mods folder (`/horizon/mods` until realpack-r12) since before the presented install. `Files.list` (lazy, always counted) and
`newDirectoryStream` (outside the model) were already counted, but `File#list` and `#listFiles` were answered from the
model, which holds none of the launch's jars (read from the code; not run with the marks reverted).

**What the presented mods folder holds (realpack-r10).** By definition, the presented mods folder (`/horizon/game/mods` since realpack-r12) holds exactly the
launch's jars: every jar handed to the launch, including those Fabric then leaves out (a client-only mod in a server
launch), and nothing else. The definition is enforced by construction. Decaf never reads a host folder for this:
`decaf-hotspot` takes its launch list from its caller, and the per-name marks (`presented_unknown_paths`) and the
listing rule (counted, because the marks lie below the folder) both come from that one list. Under it:
- a launch jar's name is counted, because the file exists in the real install and the model does not hold it;
- any other name is absent, answered (`Files.exists("/horizon/game/mods/other.jar")` is `false`), and a mod's own write
  there is modelled like any other file in the game folder.

A caller that builds the launch from a real folder must hand every file of that folder in the launch (or present a
different folder). Leaving out a `.jar.disabled`, a non-Fabric jar or any other file would make the "absent" answer
wrong without counting it. The bench (`hotspot_realpack_bench.py`) launches each
measured set as its own install. The mod's engine launches the `.jar` files of `config/horizon_java/java-mods/` as one
pack; that folder is Horizon's, not the presented install, so its other files are in no folder a mod is shown.
`fabric_roots` pins both halves: a dropped client-only jar in the launch is counted, another name is answered absent.
Counting every name instead would start the file model's epoch on a mod's `exists(getModsDir())`, and every later file
call in the launch would be counted with it, for no wrong answer found. The mods folder itself is
not marked: its own existence and type are answered as before. Nothing is made exact: the files' sizes and bytes would have to be
served from Decaf's copies, which this round does not oracle-check.

Two nested jars whose `getDefaultFileName()` agree would share one `processedMods` file in 0.20.1: `copyToDir` reuses an
existing file when its size equals the candidate's, else deletes and copies over it, so one mod reads the other's bytes,
depending on order. Decaf does not reproduce that: both mods' roots are counted (`drop_colliding_nested`).

`JarRoots`' open file systems and per-mod lists are JVM-global. `Entrypoints.resetLaunchState`, which every launch's
`Entrypoints.open` runs first, closes them and clears them with the rest of the per-launch state, so a later launch in the
same JVM (the embed path) reads its own jars. They are not closed earlier: mods keep their paths past their entrypoints and
Fabric never closes them.

`fabric_exact.rs` (horizon-native-java) answers the four members as a `FabricExactRoot` handle for every exact jar mod, root
or nested, carrying two paths (`FabricExactJar`): `file`, the jar Decaf reads (a root jar's real path, a nested jar's private
copy of Fabric's own extraction), and `shown`, its path in the install. A root jar is `/horizon/game/mods/` plus its launch file
name (two root jars with one file name, or a path that does not resolve, leave the mod's roots counted). A nested jar is
`/horizon/game/.fabric/processedMods/` plus the name Fabric's own `copyToDir` gave the copy `RealResolver` made, which is
`ModCandidateImpl.getDefaultFileName()`: id, sanitized version and the mixed CRC-32/size hash. A root jar's `PATH` origin
prints `shown` too (`ModOrigin#toString`), as the modmeta test now checks.

The bridge answers the handle with `decaf/rt/sandbox/JarRoots.java`, which does what the loader does, inside the sandbox JVM:
it opens the JDK's own read-only zip file system (`accessMode=readOnly`), keeps one list per mod, and runs `findPath` and
`getPath` as 0.20.1 does, so a mod gets real `ZipPath`s. The zip file system is opened not over a host path but over a
`JarFiles` path: a one-file read-only file system (`decaf/rt/sandbox/JarFiles.java`) whose only path prints `shown`,
answers `file://` plus `shown` as its URI (built by `JarFiles.fileUri` without touching the host, percent-encoding as the JDK's
`UnixUriUtils` does: UTF-8 bytes, with every byte other than ASCII letters, digits and `-_.!~*'():@&=+$,;/` as upper-case
`%XX`; the JDK would add a trailing slash if a host directory sat at that path, which this does not ask), and is its own absolute and real path. Its provider opens the host file for
reading and refuses every change (`ReadOnlyFileSystemException`, `AccessDeniedException` for write access); its attributes are
the host file's. The JDK's zipfs keeps that path as its archive path, so everything zipfs prints from it prints the install's
path. The oracle compares the text, byte for byte, with what the real loader prints over a real file at that path; since r9
the probe's file name holds a space, a non-ASCII letter and a `%` (`roots probe café 100%.jar`), and the oracle checks both
`toUri` and `toASCIIString`.

Every channel that could hand a mod a host path for a mod jar:

| Channel | On HotSpot |
|---|---|
| zip file system `toString` (also through `String.valueOf`, concatenation, loggers) | fixed: the install's path |
| `Path#toUri` of a root or entry, and its `toASCIIString` | fixed: `jar:file:///horizon/...!/...`, exact; answered by the JDK since r8 (was counted) |
| `ZipPath#toAbsolutePath`, `#toRealPath` | exact as before: paths inside the archive (`/fabric.mod.json`) |
| exception messages (`NoSuchFileException`, `ReadOnlyFileSystemException`, ...) from the archive | exact: entry paths inside the archive, or nothing |
| `FileSystem#provider` | counted: the zipfs provider's open file systems are keyed by archive real paths |
| `Files.getFileStore` over a jar path, `FileSystem#getFileStores` | counted: zipfs's store asks the default file system for the archive's volume |
| times and attributes of a jar path (`getLastModifiedTime`, `readAttributes`, `getAttribute`, `getPosixFilePermissions`, `walkFileTree`, `find`) | counted since r9: zipfs answers the root's and synthetic folders' times from the JVM's clock at open, converts entry DOS times in the host's time zone, and `Entry#toString` formats with the host's locale |
| `ModOrigin#toString` of a root jar | fixed: `/horizon/game/mods/<file>` |
| `ModOrigin#getPaths` of a placed root jar | The origin keeps one mutable `ArrayList` containing the presented jar path `/horizon/game/mods/<file>`. A file call on that path stays counted. While the list differs, the origin's `toString` and a first opening of its roots refuse. Roots already opened stay cached. Fabric can open roots earlier for an access widener or class tweaker, so Decaf can refuse a root Fabric has cached. |
| `ModOrigin#getPaths` of any other origin, `ModContainer#getCodeSourcePaths` | counted |
| `Class#getProtectionDomain`, `CodeSource#getLocation` | For a selected Fabric mod, the loader shares a domain and a `file:` location per archive. Nested locations name the extracted file under `.fabric/processedMods`. Unmapped domains are counted or refused. |
| `Class#getResource`, `ClassLoader#getResource` URLs | Selected Fabric archive hits use fresh `jar:file:...!/name` URLs, including package-relative class lookups. No union URL occurs in Loader 0.20.1. Unrepresentable mod sources refuse. Non-mod resources retain the prior resource model. |
| `new URL(String)` and `URL#openStream` on an archive manifest | Only the exact presented `jar:file:...!/META-INF/MANIFEST.MF` of a selected jar is admitted. The stream is the JDK's own stream on that archive. Other constructor inputs refuse. Other streams stay counted. |
| `URL#openConnection()` on a `jar:` URL of a selected archive | The JDK's own unconnected connection to the presented URL, for any entry or the root. `JarURLConnection#getManifest` reads the selected archive through the JDK and answers a fresh copy per call. An entry the archive lacks counts, since the exception would name the path. Every other member and every other URL counts, and nothing connects to the network. |
| `URLClassLoader#getURLs`, `#findResource` | counted (the `java/net` default) |
| class loader `toString`, stack trace frames | no host path (the loader class and an identity hash; frames name classes and source files). What differs from Knot's: "What a mod can see of its class loader", below |
| the dispatch thread: `getName`, `threadId`/`getId`, `getStackTrace`, `toString` and concatenation, the context class loader | `getName` exact (`"main"`) on a server-role launch, counted on a client (`"Render thread"` in MC 26.3) and wherever the side is unknown. `threadId`, `getId`, `Thread#getStackTrace` and `toString` (directly or through a concatenation or `String.valueOf`) are counted on every kind: an attached thread's id and Decaf's frames under the entrypoint differ from real Java. The context class loader is exact: the loader that defines mod classes, as Knot's is. `Throwable#getStackTrace` and `StackWalker` stay residue, like the frames above |
| `getGameDir`, `getConfigDir`, legacy `getModsDirectory` | the `/horizon` texts above. The legacy method returns a File. |

The thread string guards inspect at most 64 arguments in a guarded formatter array.
Larger arrays count and refuse before formatting. This limit also applies when the
format string would only have used a few arguments.
For a mutable `MessageFormat` destination and a nonempty argument array,
the guard also counts and refuses subclasses, explicit subformats and patterns
with more than 64 format elements. Default conversions read each argument when
the JDK appends it, so earlier callbacks see the current destination and can
change a later argument.

The built-ins (wave-1220 P2, `loader/builtin_roots.rs`). A probe mod on the real 26.3 server (pinned JDK 25.0.5, no network)
printed every built-in's roots: each is a `Collections$SingletonList`, as a jar mod's, and Moog's Structure Lib and Balm
call `findPath` on every container of `getAllMods()` (or every primary mod id), so a counted built-in failed both. Each
root now carries a kind (`FabricJarKind`, written last on the root handle) that `JarRoots` reads:
- `mixinextras` (`placed`): Fabric's own `copyToDir` copy, which `RealResolver` keeps (`builtin-file`), shown at
  `<game>/.fabric/processedMods/mixinextras-0.5.5-<hash>.jar` as Fabric names it. Everything above holds.
- `fabricloader` (`unplaced`): a zip file system over the resolver's verified copy of the pinned loader jar, so every name,
  kind and byte is the real jar's. Where the jar lies is the launcher's layout (`libraries/...` for the installer's
  `fabric-server-launch.jar`, elsewhere for others), so the two members that print the archive path, `Path#toUri` and
  `Path#getFileSystem` (whose `toString` the sandbox cannot intercept), are counted on its paths (`JarRoots.permits`).
- `minecraft` on a server launch (`names-only`): the bundler's extracted game jar, `versions/26.3/server-26.3.jar`. Its
  18,557 entry names, directory entries included and in its central directory's order, are committed
  (`crates/decaf-hotspot/data/server-26.3-entries.txt`; the jar itself never is). The launcher writes a zip holding exactly
  those entries, each empty, and `JarRoots` opens a JDK zip file system over it. zipfs then answers every name question
  from the names alone: existence, `..` and `//` normalisation, implicit folders, each path's kind, listing order.
  `tests/roots/NameWalk.java` walks it and prints a digest of every path and kind in walk order; `builtin_roots.rs` pins
  the digest the same program printed over the real jar. Bytes and sizes are not the game's, so the `Files` members that
  read them (`readAllBytes`, `readString`, `readAllLines`, `lines`, `newInputStream`, `newBufferedReader`, `size`, `copy`,
  `move`) are counted on its paths, as are `toUri` and `getFileSystem`. A client launch has another game jar, which the
  committed index never answers for. With `--fabric-client-version-jar` (the pinned 26.3 client by SHA-256) the names
  zip holds that verified jar's own 34,227 entry names, under the same rules but one: its 21
  `data/minecraft/worldgen/structure_set/*.json` entries hold the jar's real bytes (7,882, digest-pinned in
  `ClientVersion`), and `Files.readString` and `Files.newInputStream` of them are the JDK's own (`JarRoots.WHOLE`). Moog's
  Structure Lib and Cristel Lib read the game's structure sets so. Every other entry is empty and its reads, like every other content or size member, stay counted
  (`JarRoots.filled`). Without the flag, or off the pinned Fabric
  surface, a client's `minecraft` roots stay counted.
  The index answers for its own jar only (integration 1220a). Its header names the jar's SHA-256 (`a362163e…`,
  `builtin_roots::INDEX_GAME_JAR_SHA256`). A launch's game jar is known only through its shim surface:
  `builtin_roots::server_game_jar` gives the `server-game.jar` row of `facts/26.3-fabric-sources.json` for the pinned
  Fabric surface (`Facts::pinned_fabric_surface`) and nothing for any other. The names root is attached only when that
  hash is the index's. `Plan::open` withdraws it again before any mod code runs unless the bridge's full pinned-server
  proof also holds (route table plus `FabricClassLoader.pinnedServerShims`). On any other game jar `minecraft` has no
  root, and every root member on it is counted.
- `java` (`java-home`): the root is `Paths.get(System.getProperty("java.home"))` (`ModDiscoverer.createJavaMod`), a
  default-file-system folder. Since the HotSpot launch answers `java.home` from the embedded JVM's own snapshot
  (`SystemProperties`, intrinsic: a mod's write stays in its overlay), this is the folder Fabric read. Only `findPath` of a
  relative name with no `.` or `..` segment comes to `JarRoots`: an absent name answers `Optional.empty()`, as Fabric's
  does; a name the JDK install holds refuses, because the path would be one the file model cannot answer. `getRootPaths`,
  `getRootPath`, `getPath` and any other name are counted.

The sandbox lets the JDK's own code run on these paths and on nothing else:
- every `Files` member is modelled (`Policy`). Since r9 an allow-list (`Models.JAR_FILES`, exact `java/nio/file/Files` plus
  member name) decides which run on jar paths: content reads (`readAllBytes`, `readString`, `readAllLines`, `lines`,
  `newInputStream`, `newBufferedReader`), `exists`, `notExists`, `isDirectory`, `isRegularFile`, `isSymbolicLink`,
  `isReadable`, `size`, the name listings (`list`, `walk`, `newDirectoryStream`), and the changes, which throw. None of
  their answers depends on the host's clock, time zone or locale. One of those whose path operands are all paths of a file
  system `JarRoots` opened (`JarRoots.onlyOurs`; `ZipPath` is a final JDK class, so asking runs no mod code) is called as
  the JDK's own. Any other `Files` member with a jar path among its operands is counted (`JarRoots.anyOurs`). Reads answer
  the jar's bytes. Changes throw `ReadOnlyFileSystemException`. Exceptions reach the mod unchanged.
- such a call never touches the file model or its epoch, and the jar's contents cannot change;
- `Path#toAbsolutePath`, `#toRealPath`, `#toUri` and `#getFileSystem` on such a path are the JDK's too (`Models.JAR_PATH`);
- the file system's lexical members (`getSeparator`, `getRootDirectories`, `getPath`, `isOpen`, `isReadOnly`) run on it, and so
  do the members of a `DirectoryStream` that `Files.newDirectoryStream` opened over it (`iterator`, `close`, `forEach`,
  `spliterator`).

Everything else stays counted:
- `provider`, `close`, `getFileStores`, `newWatchService`, `Files.getFileStore` and `getCodeSourcePaths`, as above;
- every time and attribute call on a jar path, as above;
- `Files.probeContentType`, even over a jar path: the JDK asks the host's installed type detectors (`/etc/mime.types`);
- a `Files` call that also names a default-file-system path (a copy out of the jar), which keeps the file model's rule. A
  `Files` member outside the model's list (`walk`, `size`, `newDirectoryStream`, …) over any other path is counted as before;
- a client launch's `minecraft` roots without its verified jar, `java`'s other than `findPath` (above), and the roots of a mod that is not exact;
- `toUri` and `getFileSystem` on the `fabricloader` and `minecraft` roots, and content and size reads on the latter, except `readString` and
  `newInputStream` of a client's structure sets (above);
- `getClass()` called through a `Path`-typed receiver (`invokeinterface Path.getClass`), as on any path before realpack-r7:
  the `Path` policy passes only its lexical members. Called through `Object` it is the JVM's own and answers
  `jdk.nio.zipfs.ZipPath`;
- a `null` name, or one holding a NUL or U+FFFD: Fabric throws for those, and a lone surrogate cannot cross the bridge intact.

`tests/fabric_roots.rs` writes the probe's document, assets and nested jar to a copy of the install under a host folder
(`<install>/horizon/game/mods/roots-probe.jar`, the folder the real loader names). `RootsOracle.java` builds the real loader's containers for it and for its
Jar-in-Jar mod, extracted under `<install>/horizon/game/.fabric/processedMods/` with Fabric's own name, and renders
`tests/roots/RootLines.java` with the host folder cut out. On HotSpot the probe renders the same lines for both mods, and they
must be equal. It then gathers the text of every uncounted channel in the table and fails if any holds the test's folder, the
temp folder or Decaf's private copies (`decaf-fabric-`). The launch must be `ran-clean` with nothing counted. A second
entrypoint makes each counted call above once and checks the counts. Since r9 the same test also launches the probe with a
one-operation marker mod per presented-path call (`exists`, `isRegularFile`, `size`, `newInputStream`, `createFile` on the
root jar's path, the nested jar's path and `processedMods`, `File#exists`, and the three listings of `/horizon/game/mods`): each
must be counted, alone, since the first counted call makes later file calls counted anyway. Under `TZ=UTC` and
`TZ=America/New_York`, one launch renders every uncounted jar-path answer (the texts must be equal) and another makes the
time and attribute calls (the counts must be equal, with three `getLastModifiedTime` among them). They are two launches
because a counted `FileTime` cannot be a placeholder: it is a refusal, and the report keeps the entrypoint's first one. `a_second_launch_in_the_jvm_reads_its_own_jar` plays two launches' resets in one JVM
around a jar replaced in between, and expects the new bytes and the old file system closed.

### Pack folders

Some mods make a pack of a folder in their own jar with `ModNioPackResources.create`. CristelLib does so in its
bootstrap hook. `PackFiles.java` lets Fabric Resource Loader 3.1.2's own class do this in the mod loader, over the roots
above. It runs only when the class, its visitor, `ModPackResourcesUtil` and the shims it links against have their pinned
bytes. Otherwise the call is counted as before.

- Namespaces, files, listings, overlays, the pack id and the thrown exceptions are the mod jar's and Fabric's own.
- `PackType.getDirectory`, `IoSupplier.create(Path)`, `FileUtil.validatePath` and `ModPackResourcesUtil.containsDefault`
  are folded from their pinned bodies. `Files.walkFileTree` runs only for the pinned visitor, which ignores the file times.
  Its `super()` call to `SimpleFileVisitor` is the only one the sandbox lets through. A mod's own is still refused.
- A Mixin or class tweaker that may change the pack classes or a folded type refuses the class, and counts. The refusal
  names the mixins known to be on it. One on `FileUtil` refuses only `getRootResource`.
- Two mixins on `ModNioPackResources` are followed, only with their pinned bytes and a certain selection: Fusion 1.3.17's
  `ModNioPackResourcesMixin` and CreativeCore 2.14.25's `ModNioResourcePackAccessor`. The class keeps the interface and
  the methods Mixin made. Fusion's handler runs where Mixin calls it, on the mod's root paths. Any other difference between
  the woven and the pinned class refuses it.
- Fusion's handler reads each root's `pack.mcmeta` with `ResourceMetadata.fromJsonStream` and asks for Fusion's section.
  `PackMetadataGson` runs the two 26.3 bodies for these two calls alone: one strict JSON value, read with the game's own
  Gson, and the stream closed after it. The exceptions are the game's, and Fusion catches them or not. Without a `fusion`
  key the answer is `Optional.empty()`, as the game never asks for the codec then, and the roots stay unchanged.
- A `fusion` key counts and refuses at `getSection`, also when its value is null: the game would run Fusion's codec. So
  does, at `fromJsonStream` and before the read, a Mixin on `ResourceMetadata`, `MetadataSectionType`, `GsonHelper` or
  Fusion's section class, other bytes of that class, another Gson, or a stream that is not from a mod's root.
- Fusion's section class is initialized as on Fabric. Its `new MetadataSectionType` still counts, once.
- **Nothing delivers the pack.** The game's pack repository never sees it, so `create` still counts once for each pack it
  answers. A `null` answer has nothing to deliver and does not count.
- `location()` counts and refuses: the `PackLocationInfo` is not built. `getMetadataSection` and the default icon and
  metadata still reach counted Fabric or game calls.

### Built-in packs on a sub-path

PuzzlesLib 26.3.19 registers a mod's data pack with `ResourceLoader.registerBuiltinPack(id, subPath, container, name,
activation)`. Resource Loader 3.1.2 has this method and 3.0.4, which the pinned shims come from, does not. The call would
be a `NoSuchMethodError`. `BuiltinPacks.java` replaces such a direct call when the module's three classes and the shim
of `ResourceLoader` have their pinned bytes. Any other call to it, and the overload without a name, stay as they were.

- The answer is whether Fabric's own `ModNioPackResources.create` makes a client or a server pack ("Pack folders" above),
  asked in Fabric's order. What it throws or refuses reaches the mod. Finding a namespace in the folder first would not be enough.
- With Fusion, a mod whose root has a `pack.mcmeta` is answered when that file has no `fusion` key ("Pack folders" above).
  Enchanting Infuser is one. What the handler throws comes before Fabric's answer, and reaches the mod.
- **Nothing delivers the pack.** The call counts once for each pack made, besides `create`'s own count. `false` has nothing to
  deliver.
- It counts and refuses for a null, a mod's own container, roots which are not a jar's, and any name but an unstyled
  literal: Fabric's set takes the name's hash, which can run a mod's code.
- So does a Mixin or class tweaker on `ResourceLoader`, its entry record or the literal's classes. On `ResourceLoaderImpl`
  only CristelLib 3.1.13's mixin passes, with its pinned bytes: it hooks the end of `registerBuiltinResourcePacks`.

### Voice Chat's pack source

Simple Voice Chat 2.6.27 makes three `PackLocationInfo`s with `PackSource.BUILT_IN` in its client entrypoint. It then
adds a `RepositorySource` to the game's pack repository through `IPackRepository`, an interface its own Mixin puts on
`PackRepository`.

- `PackSource.BUILT_IN` is answered as one object with its own identity. It counts under a Mixin which may change
  `PackSource`'s statics, and before the selection is known. Its methods and hash, and the other `PackSource` constants,
  stay counted.
- The `PackLocationInfo` and `AbstractPackMetadataResources` constructors stay counted.
- The shim of `PackRepository` has no `IPackRepository`. `VoicePacks.java` replaces the one cast and call in
  `FabricClientCompatibilityManager.addResourcePackSource`, only on the client, with the pinned bytes of the config, the
  Mixin, the interface and that class, and with the Mixin among the selected ones. The repository must be the unknown
  value of `Minecraft.getResourcePackRepository`. Every other cast is refused as before.
- **Nothing delivers the source.** `PackRepository#voicechat$addSource` counts once for each call, and Decaf never runs
  the source. The game does not see the packs.

### BCLib's potion remainder

BCLib 26.302.2 gives the potion a glass bottle as its crafting remainder in `BCLib.onInitialize`. It reads and writes
the private `Item.craftingRemainingItem` through `ItemAccessor`, an interface its own Mixin puts on `Item`.

- The shim of `Item` has no `ItemAccessor`. `ItemRemainders.java` replaces the two casts, the getter and the setter in
  that method, on both sides, with the pinned bytes of the config, the Mixin and `BCLib`. The Mixin must be among the
  selected ones, no other Mixin may have changed `BCLib`, and no class tweaker may open the field.
- Every other cast, `instanceof` or reflective question about `ItemAccessor` is refused as before.
- `Bridge.craftingRemainder` answers the getter and `Bridge.recordCraftingRemainder` keeps the setter's template. Each
  refuses an item, a template or a Mixin selection the bridge does not know. After a refused write the value is
  unknown, not the one from before.
- The first read answers `null` because 26.3 never gives the potion a remainder, no selected Mixin comes between its
  builder and the field, and no class of the pack that was not read can store the field or replace `Items.POTION`
  (`potion_remainder.rs`, `PackScan`). A counted or refused access that may have stored either one ends the answer
  (`derived_answers.rs`).
- On a client `BCLib.onInitialize` also reads the system property `fabric-api.datagen` after the setter. Only a launch
  declared with `--fabric-play-client` answers that read. Without it the entrypoint still fails there.
- **Nothing delivers the write.** `Item#bcl_setCraftingRemainingItem` counts once for each call. Later reads in the same
  session see the template. The game's recipes do not.

### Flammable blocks (wave-1220 P2)

Read from the bytecode of `fabric-content-registries-v0` 15.0.9+74ed1ea55d in Fabric API 0.168.0+26.3:

- `FlammableBlockRegistry.getDefaultInstance()` is `FlammableBlockRegistryImpl.getInstance(Blocks.FIRE)`.
  The module's required `FireBlockMixin` makes every `FireBlock` a `FireBlockHooks`, so the call does not throw.
  It answers the same impl object every time, from `REGISTRIES.computeIfAbsent`.
- `add(Block, int, int)` puts a new `Entry` in a `HashMap`. `remove(Block)` puts `Entry(0, 0)` there.
  `clear(Block)` removes the key. Each one then drops the computed cache.

The host answers these calls as that code would, in `fabric_flammable.rs`. Three conditions must hold:

- The launch places its mods exactly.
- The selected module is that version.
- The block is a mod's jar object. Its handle is its Java identity. `Block` overrides neither `equals` nor `hashCode`.

The registry is a `FabricFlammableRegistry` handle whose class is the impl. The host keeps every entry in write order,
rooted. After a counted number has been answered in the session, the stored odds are unknown. Everything else is
counted:

- a vanilla block, a tag, `null` or a placeholder as the key;
- the `Entry` overloads;
- `getInstance(Block)`;
- the reads (`get` and `getFabric`), which expand tags and fall back to the vanilla `FireBlock` odds, neither held
  by the host.

The entries matter only when fire spreads. Sunrise runs fire, and Fabric's `FireBlockMixin` hooks are not bound
there. The in-game start (`engine_hotspot::withhold`) therefore counts each entry as `flammable block entry not
applied to fire spread`, together with the other bindings it does not make. On real Fabric, `FireBlockMixin` has
every `FireBlock` consult the registry each time fire ticks, spreads or burns a block, for the whole game, so each
held entry is fire behaviour this game lacks even though the write itself was answered exactly.

Since P0+P7 the embedded session outlives the start, and listener windows run on the same host for the game's
lifetime. A write made after `withhold` (by a listener, or by a `<clinit>` first reached in one) would go uncounted.
Integration 1220a (review P2-1) closes that gap: `withhold` calls `StdHost::seal_fabric_flammable`. That counts the
entries held at that point once each, as before. After it, every answered `add`, `remove` or `clear` is still applied
as the impl would apply it, and is also counted under the same key.

The impl's constructor also registers a cache-clearing `TAGS_LOADED` listener. No mod can observe that listener
without reflection into a shim.

FarmersDelight's straw bale, rice bale and wild crop constructors write their own odds this way, and chefsdelight
reaches them through FarmersDelight's `ModBlocks`. Other users in the 198 are beautify (a stream over
`BuiltInRegistries.BLOCK`, still counted), Friends&Foes, Kiwi and Puzzles Lib. No pack jar mixes into these Fabric
classes. The pins are in `fabric_flammable::tests`.

### Class tweakers

Knot applies every selected mod's access widener or class tweaker (`fabric.mod.json` `accessWidener`, either header) to the game classes as it loads them: `FabricLoaderImpl.loadClassTweakers` reads the files, and `ClassTweakerImpl` chains the access-widener, interface-injection and enum-extension visitors. Decaf's game classes are the shim surface. Its builder applies Fabric API's own tweakers ([shims.md](shims.md)), and a pack mod's only when it is passed with `--fabric-pack`. The shared surface therefore keeps vanilla access for every other mod's rows. Jade widens the private `GameRules.registerInteger`. On the shared surface the call raises `IllegalAccessError`. Real Fabric never hits that error, and a mod that catches it would run clean on a wrong answer.

Since realpack-r22, `decaf.rt.sandbox.Tweaks` reads the selected jars' tweakers in the `official` namespace. Fabric Loader 0.20.1 accepts four formats, each adding to the previous one.

| Header | Added syntax |
|---|---|
| `accessWidener v1` | Access rows for classes, fields and methods |
| `accessWidener v2` | Optional `transitive-` prefix, with no change in runtime behavior |
| `classTweaker v1` | `inject-interface <class> <interface>` |
| `classTweaker v2` | `extend-enum <class> <constant>` |

Access kinds are case insensitive. Access rows use slash-separated class names. The reader strips `#` comments and rejects leading whitespace. Only `accessWidener v1` trims a line containing a comment and splits on general whitespace. Later formats split on spaces and tabs. A malformed file stops startup with the mod, path and line in the diagnostic. Each Fabric loader owns its table and includes its digest in the rewrite cache context. Plain loaders always have an empty table, even after a Fabric launch in the same JVM.

After Mixin weaves a class, the planner drops its old shape and rebuilds the injection index on demand. The persistent rewrite cache identifies the selected mixins independently of class load order. A tweaker lookup that reads a selected target can see different declarations before and after its weave, so the loader keeps that rewrite out of the persistent cache. Other rewrites remain eligible.

Fabric `run`, `ticks` and the Sunrise single-pack owner can apply a subset of the selected access rows before HotSpot defines the game classes. Each reserves a private resource directory at the front of its application class path before creating the VM. The existing reader supplies the original row tokens to `LaunchAccess` while building the table. Installation begins only after every file parses. Neither mod jars nor the shared surface are modified. The directory lives through VM shutdown. A VM allowed to load another pack and application archive modes keep the shared surface.

The Sunrise JVM lives through callbacks and world changes but selects one pack only. Its owner reserves the directory through the same JNI call as the CLI after successful Fabric selection. Before dispatch, `LaunchAccess.install` checks the chosen resource, bytes, defining loader and code source for every altered class. A class already defined from the original jar stops installation. There is no redefinition. If shutdown times out or the owner has to abandon a running VM, its private directory stays available to that VM.

A candidate must be a `net/minecraft/` shim in the active facts, served by the same local jar as the matching index marker. A top-level owner must be public, unsealed and have generated marker constructors through its entire superclass chain to `Object`. Allocation targets in the exact carrier tables are excluded. Eligible changes comprise the following.

- An explicit `extendable class` removes the class's final flag.
- An `extendable method` can remove the final flag from a public or protected instance method and its owner. A non-final method can still open its final owner when its declaration and route match. A separate `accessible` grant can make the method public.
- An explicit `accessible class` can open a named member interface containing one abstract callback with no fields or superinterfaces. The interface and both inner-class entries are updated. An explicitly `accessible` static method on its enclosing class can become public if it accepts that newly opened callback.

An explicitly `accessible` constructor can open on a direct subclass of `Object` if it takes such a callback of its own class, including an already public one. A protected `(Z)V` constructor can also open on a concrete shim such as `SimpleParticleType` when its direct, public abstract base extends `Object` and declares a protected, routed constructor with the same descriptor. The base must have no interfaces. Each interface of the concrete class must be a public game shim with a single abstract method, no fields and no superinterfaces. The base constructor stays protected. In both cases the generated prologue must delegate to the verified synthetic marker constructor with a null marker.

A member class whose instances are only identities can open together with its private no-argument constructor, as Puzzles Lib does with `SessionSearchTrees$Key`. The class and the constructor each need an exact `accessible` row. The shim must be a package-private static member of an eligible top-level class, extend `Object`, and declare nothing but that routed constructor and the marker constructor. The class, its constructor and both inner-class entries become public. The constructor keeps its route, so a construction that no model answers still counts, and each object keeps its own identity. A static method that takes such a class does not open with it: `SessionSearchTrees.register` and `getTooltipLines` stay with `TweakSites`.

A package-private, non-final static member class that extends a game class also opens by its exact `accessible class` row, as Better Nether does with `DripParticle$DripHangParticle` for particles of its own. ShimGen must have made it, its enclosing class and every superclass of both. The class and both inner-class entries become public, which is all the row changes on Fabric, so the JVM defines the mod's subclass. A constructor with its own exact row becomes public and keeps its route, so a construction still counts. On Fabric that row alone would open the class too (`AccessWidenerImpl` calls `makeClassAccessible` for every accessible member row). Decaf opens these classes only by their own row, so a mod with the constructor's row alone is refused, which is a gap and not Fabric's answer. Every other member stays with `TweakSites`.

One private static method without such a callback can also become public: `PoiTypes.getBlockStates(Block)`, by an exact `accessible` row, as VillagersPlus has. The bridge models it ([bridge.md](bridge.md)), but a site that `TweakSites` counts never enters the bridge's route. Every call the model declines is still counted there. Its overloads and other methods, and the field `TYPE_BY_STATE`, stay with `TweakSites`. That field's counted read hands out a placeholder that keeps some puts ([bridge.md](bridge.md)).

Method grants match the declaration's name and descriptor. The generated route ID must match the active bridge route for the same declaration. Method bodies, fields and constructors keep their existing dispatch and accounting. The parent must select each emitted file and define its class from that directory without initialization, or startup fails. The rewrite cache includes a digest of the emitted files in addition to the selected table. The JVM, Mixin and the bytecode planner all use the same parent resources.

`TweakSites` plans each site of a mod class that the JVM would fail on the surface but that runs on Fabric because some row changes the game class. It works from the shim's real flags, so a row the surface already carries plans nothing:
- **Widened member.** A call or field access that the mod's class may not make under the member's vanilla access, and that an `accessible` or `extendable` row widens, is counted: `owner#name desc`, answered as any counted call is. A constructor is refused. For a protected field, a subclass can still use `super.field` on itself. A foreign receiver requires widened access (JVMS 4.10.1.8). A null instance receiver throws before counting.
- **Entity builder size.** A widened write to `EntityType$Builder.dimensions` counts once. After a non-null write, newly built products count size reads until the builder receives a known size through `sized`. A null write makes `eyeHeight` and `build` throw before loot interning. A placeholder value leaves nullness unknown and blocks construction. If the receiver is itself a placeholder, any live builder in the session could have been changed, so each needs a fresh size before construction. Earlier products keep their own dimensions.
- **Entity builder loot table.** A widened write to `EntityType$Builder.lootTable` counts once and never runs the written `DependantName`, which could choose any loot table or none. After a non-null or placeholder write, `build` counts and stops before it creates a product or a loot key, until `noLootTable` sets a known value. That call restores the loot table alone: a replaced size stays unknown, and a builder that received an unknown setter still cannot build. A null write makes `build` throw after its key and size checks, as Java does. If the receiver is itself a placeholder, each live builder needs its own `noLootTable`. Earlier products keep their own loot table.
- **Mutable field.** A write to a final field that a `mutable` row opens is counted.
- **Opened class.** An `accessible` method or field also opens its owner. An `extendable` method makes its owner extendable. A `mutable` field alone leaves the owner unchanged. Calls and field accesses through an opened class count only when the widened member is usable. A reference to the class itself refuses on `new`, a cast, a class constant or the result type of a lambda metafactory site.
- **Opened definition.** A mod class Java cannot define is refused before it is defined: it extends a final or non-public game class, or overrides a final game method, and a row opens that class or method.
- **Injected interface.** A call that resolves only through an injected interface's method is counted. For a call through a class, Decaf compares the most specific interface declarations before and after injection. An injected default can implement an abstract JDK method or replace an inherited default. An unchanged default or class implementation runs normally. When the original class-owned call resolves and the owner is accessible, the receiver can still provide an override of that exact descriptor. If a tweaker must open the owner, a null receiver still throws before counting. A non-null call counts even with a receiver override. If reflection cannot establish that override because a type is unavailable, the call counts conservatively. Calls, casts and `instanceof` through that interface or its parents, including JDK ancestors, refuse a game object missing the interface. `Class.isInstance`, `Class.cast` and `Class.isAssignableFrom` use the calling loader's index at execution time. Arrays are checked by their actual component type at matching dimensions. Nulls, real implementations and unrelated inputs continue through the ordinary sandbox, placeholder and carrier checks.
- **Extended enum.** Loader 0.20.1's visitor adds a public static final enum field. On the A/B fixture that field defaults to null, `values()` still returns A and B and `valueOf("C")` throws. The visitor alone does not initialize C. When the surface lacks the declared field, Decaf counts direct access and refuses reflective lookup of that field or enumeration of the affected fields. It conservatively counts generated `values()` and `valueOf(String)` and refuses `Class.getEnumConstants()` and `Enum.valueOf(Class, String)` on that enum. On a constant-specific subclass, public field lookup includes inherited fields. A public declaration on the subclass hides the same name for `getField`, while `getFields` includes both fields. Declared-field queries stay local. Other names, overloads and already extended enums keep their ordinary behavior.
- **Recipe book stubs.** On the pinned one-shot server, the original `RecipeBookType` shim can receive one new field from a Loader-only extension. The field follows `SMOKER` and has the empty `org.spongepowered.asm.mixin.StubEnumConstant` attribute. All four original ordinals and the array used by Java switch maps stay unchanged. If any selected jar could declare a Mixin, the launch retains the unresolved-extension guards. In particular Farmer's Delight also supplies `RecipeBookTypeMixin`, which needs the separate Sponge enum applicator to initialize its field. The Loader visitor alone cannot establish its final value.
- **Dedicated server recipe category.** The 26.3 server archive lacks `net.minecraft.client.gui.screens.recipebook.SearchRecipeBookCategory`. Knot transforms a class only when it loads. Even with an `extend-enum` row for this category, the pinned server loader hides the combined archive's matching client class and resource unless a selected jar supplies one. A direct field reference must resolve that absent owner first. A failed load remains counted.
- **Bound enum suppliers.** Creating a `Class::getEnumConstants` supplier only captures the class. The ordinary Java 25 lambda calls a guarded forwarder when invoked. This preserves the JDK array copy and element identity for unaffected classes even when another mod extends an unrelated enum. An unresolved extended enum still refuses at the read.
- **Method handle.** A method-handle constant that would need any of the above is refused, since a handle cannot be counted in place.

A site that no row changes is left alone. Real Fabric fails it the same way.

For a field read, the diagnostic key uses `owner#name:descriptor`. The leading colon in the descriptor passed to the host prevents it from identifying a reference return. `Tweaks` therefore uses the call site's return type to request a placeholder after counting the read. If the type cannot carry a placeholder, as with a string, enum or array, the call refuses at return. The placeholder uses the ordinary call policy, which can also refuse a concrete game type that only the shim policy could carry. A write has a void result even for a reference field.

`tests/class_tweakers.rs` generates the facts and shim jar together with `ShimGen --full`. It keeps the small fixture bodies for `Entity` and `Item` so constructor and method stubs cannot mask a spurious count. The main scenarios run with and without the tweaker. A separate probe uses the pinned Loader reader to accept the v2 fixture, reject its v1 counterpart and check implicit owner changes. It defines the visitor's output for the original Item and Mode classes in a child loader. The separate compiled API fixture initializes all three enum constants for the already-open control. The tests check the counted members, the total number of calls and the specific failure, if any. In particular:

- The plain final-field write fails with `IllegalAccessError`. The tweaked write counts once. A separate readback goes through the generated getter and adds its own count.
- The invalid protected receiver lives in a different subclass from the legal `this` and `super` calls. Both legal calls must increment the fixture counter on both runs.
- The plain enum has exactly `A` and `B`, and reading `C` fails with `NoSuchFieldError`. With the extension, `A` and `B` remain usable. Reading `C` or calling `values()` counts and refuses the unsupported result.

Over the settled 198, 84 mods ship a tweaker, 10,459 rows in all, every one in `official`. By kind:

| Kind | Rows |
|---|---:|
| `mutable field` | 4,231 |
| `transitive-accessible method` | 2,861 |
| `accessible field` | 1,122 |
| `transitive-accessible field` | 642 |
| `accessible method` | 510 |
| `inject-interface`, both forms | 453 |
| `accessible class` | 390 |
| `transitive-accessible class` | 87 |
| `extendable method` | 78 |
| `transitive-extendable method` | 47 |
| `extendable class` | 29 |
| `transitive-mutable field` | 7 |
| `extend-enum` (farmers-delight-refabricated) | 2 |

The largest files by row count:

| Mod | Rows |
|---|---:|
| supermartijn642s-core-lib | 4,136 |
| distanthorizons | 2,029 |
| fabric-api, nested modules included | 1,001 |
| puzzles-lib | 821 |
| sodium | 466 |
| architectury-api | 235 |
| advanced-loot-info | 177 |
| c2me-fabric | 101 |
| fusion-connected-textures | 99 |
| jade | 89 |

The launch-specific tests use synthetic game shims and a separate grant provider. They cover cold and warm rewrites, an untweaked launch, descriptor and class-path mismatches, a missing grant on either the callback or the static method, carrier exclusions and retained loaders in a reusable VM. A successfully opened method still reaches its generated bridge exactly once. Wider access changes, injected interfaces and enum extensions continue through the site checks above.

### What a mod can see of its class loader

Mods run in `net.fabricmc.loader.impl.launch.knot.KnotClassLoader`, which is a class of Decaf's under Fabric Loader's
name, and so is its superclass `net.fabricmc.loader.impl.mrj.AbstractSecureClassLoader`. A mod's question about its
loader gets Knot's answer or is counted. [mixin.md](mixin.md), "The mod loader's class", lists the reads of the
loader's class.

**Knot's answers, not counted:** the class's name and modifiers, `getName()` `"knot"`, `toString`, the JVM's messages
about mod classes, the superclass chain a mod subclass of ASM's `ClassWriter` finds by name
(`ClassWriter#getCommonSuperClass`), the `NullPointerException` of `loadClass(null)`, and `Class#getClassLoader`,
`getModule` and `getPackage` of the game's and the libraries' classes.

**Counted:**
- every call into code that is not a mod's that is given the loader, its class, a `MethodType` naming it, a
  `java.lang.reflect.Type` (including `ParameterizedType`, `GenericArrayType`, `WildcardType`, `TypeVariable`, and
  `TypeDescriptor$OfMethod`) naming it or using a mod/unknown implementation, or an array exceeding the walk limit
  (`java/decaf/rt/sandbox/LoaderWatch.java`). No list of members says what is counted; `LoaderWatch.exact` lists only
  provably pure members that cannot hand the loader onward (no callbacks, comparators, `equals`, container storage, or
  library interface dispatch), and `PrintStream`/`PrintWriter`/SLF4J/Log4j formatting checks the exact runtime receiver
  class (`java.util.logging.Logger` is no longer exempted because `LogRecord` captures parameters). Every
  `LambdaMetafactory` and `altMetafactory` method reference (including serializable, marker, bridge, and mod-declared
  interfaces) is wrapped in a watched forwarder and re-checked in `Lambdas.metafactory`; every non-exact /
  `readsFields` / polymorphic `MethodHandle` returned by `MethodHandles.Lookup` is wrapped at lookup time so
  `invokeExact`, `invoke`, `bindTo`, `insertArguments`, and combinators run the check; `Method#invoke` and
  `Constructor#newInstance` inspect the runtime declaring class; mod-declared interfaces and abstract virtual calls
  stay watched so inherited JDK or library implementations cannot bypass `LoaderWatch`; `ObjectMethods.bootstrap` for
  record `equals` is guarded by `Placeholders.recordEquals`; unrecognized `invokedynamic` bootstraps are refused;
  inserted `RealLoads` helpers catch `LinkageError | RuntimeException` and fail closed (count) without ever throwing
  into mod `try/catch` blocks;
- for Gson (including `Gson`, `GsonBuilder`, `TypeAdapter`, `TypeAdapterFactory`, `TypeToken`, and internal binders),
  the reflecting builders and helpers of commons-lang3, Guava `Invokable`, night-config's converters,
  `ObjectOutputStream`, and reflective `Method#invoke`/`Constructor#newInstance` targeting reflection, the loader
  anywhere in the instance or static fields of an argument counts too, failing closed on depth/object limits,
  inaccessible fields, mod enums/subclasses, and any JDK object type `holdsLoader` does not know how to walk (`Gson`
  and `GsonBuilder` are never exempted, and `GameGson.Filter` refuses reflection into Decaf's loader classes inside
  Gson itself; Gson AST containers walk nested values). Mod-defined structural containers (`Iterable`, `Map`,
  `Map.Entry`, `Iterator`, `Spliterator`) passed to non-mod, non-exact code are also walked via `holdsLoader`, and
  `runsModCode` resolves inherited interface default methods via `findSpecial` so a mod subclass inheriting a JDK or
  library default method never bypasses `LoaderWatch`;
- ASM `SimpleVerifier` (every hierarchy/analysis operation reached through `SimpleVerifier`, `BasicVerifier`,
  `BasicInterpreter`, `Interpreter`, `Frame#execute`/`merge`, `Analyzer#analyze*`, or a mod interface via `SELECT`),
  `CheckClassAdapter#verify`, and `ClassWriter(COMPUTE_FRAMES)` / `setFlags(COMPUTE_FRAMES)` (including mod subclasses
  that do not override `getCommonSuperClass`) or `getCommonSuperClass` lookups on `AppClassLoader`;
- a virtual or interface call that a mod's class or lambda answers is not a hand-off, since that code is checked in
  the same way. A JDK or library object behind the same interface counts (including `readsFields` subclasses);
- `getModule` and `getPackage` of a proxy that Knot would define (an annotation of a library's type): Decaf's parent
  loader defines it here;
- `StackWalker.walk` / `forEach` whenever a consumed frame's class (including hidden lambdas and `jdk.proxy*` classes)
  is one real Knot would have defined (a parent-loaded library or game shim class, whose frame reports loader `app`
  instead of `knot`), and `Throwable#getStackTrace`, `Throwable#printStackTrace`, `ExceptionUtils#*`, and
  `Throwables#getStackTraceAsString` whenever any frame names loader `app` for a class outside real Fabric's
  `AppClassLoader` packages (including on mod-started `Thread`s);
- mod-visible reads (`getMessage`, `getLocalizedMessage`, `toString`, string concatenation/formatting) of JVM-generated
  `ClassCastException` messages naming a parent-loaded Knot class as `of loader 'app'`;
- what reads the stack and hands the mod a class or a name: Log4j's `StackLocator` and `StackLocatorUtil`, slf4j's
  `getCallingClass`, `SecurityManager#getClassContext`, a JUL record's source when it is one of Decaf's classes.

**A mod that reaches into the loader.** Real Knot can be changed from inside: a mod that reads its `delegate` field can
put a class transformer in front of every later load. Decaf does not run one. The report then carries
`fabric_loader_reached` (`by`, `entrypoints_from`, `launch_main`, `bootstrap_tail`), each entrypoint and callback
from there on carries `possibly_untransformed`, and `exact_returns` is capped at `entrypoints_from` (0 when reached
during Mixin selection) with `ended_by` naming the reach (including post-loop `launch_main` / `bootstrap_tail` /
background-thread reaches). The same holds after any call that was given the loader or its class, a counted or refused
one included.

**Not covered.** These are answers that differ from Knot's and are not counted:
- **Library-internal inspection of JVM `ClassCastException` messages about a parent-loaded library or shim class
  naming `'app'`** (when a library catches and inspects the message without returning it to mod code; mod-visible
  reads of the message are counted by `ModThreads.checkString`). Every Knot launch report carries this explicitly in
  `fabric_loader_notices` (`kind: "library_class_cast_message"`, `counted: false`, `can_end_ran_clean: true`).
- **The loader handed to a library without a call that gives it:** returned by a mod's override, interface
  implementation or lambda that a library calls; stored by a mod into a library object's field; or held in an object
  whose fields are read by a library not named in `LoaderWatch.readsFields`.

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

The test is `#[ignore]`d because its inputs are external, so neither `cargo test` nor CI runs it. `crates/decaf-hotspot/scripts/gate_runes.sh` is the committed gate that does. Every review gate of a decaf-hotspot change runs it in agentbox from the checkout root, with `RUNES_JAR` naming the Runes 1.3.2 jar. The script builds the tree unless `DECAF_FABRIC_CP` is already set. It downloads the pinned Fabric shim release (`SHIM_ARCHIVES`, SHA-256 checked) and the pinned Fabric API jar, then runs `--test fabric_runes -- --ignored` under `unshare -rn`. It fails rather than skips in each of these cases:

- `RUNES_JAR` is unset;
- a jar on the resolver's class path (`DECAF_FABRIC_RESOLVER_CP`) is missing, for example the ASM jars when `DECAF_FABRIC_CP` was set without a build in this tree;
- an input does not match its pin;
- the test fails;
- the output says `skipped:`.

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

### Counted file reads in the Fabric diagnostic

With `--fabric-epoch-ladder`, `causes.counted_reads` lists the first 1,024 counted
`Files.readString`, `newBufferedReader` and `newInputStream` calls seen by the two
HotSpot file models. Each row names the current slot and stage, the call, the worker
flag and the canonical virtual path if available under the game root. The path can be
null. No file contents are included. `reads_dropped` gives the number over the limit.
These observations do not add a file mark. A failed class initialization can make
other mods fail without another read. A worker runs during the named slot and can
belong to a different mod.
