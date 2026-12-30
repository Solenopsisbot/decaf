# The real startup (`--fabric-real-startup`)

A prototype, off by default. Decaf's driver starts the **real** Fabric server in its own process: real Fabric Loader
(Knot), real Mixin, the user's mods and **the game's own classes from the user's own `server.jar`**. When the game is
done starting its mods, Rust takes the main thread and keeps it. The world part of the server never runs.

Without the flag nothing of this exists in a launch: no code here runs, and no Mojang code runs
([README](README.md)). With it, Mojang code does run, on the user's machine, from the user's file. Decaf ships none of it,
copies none of it, and refuses any jar but the one it knows.

```text
cd <game folder>            # with mods/, as for a real server
decaf-hotspot run --kind preLaunch,main,server --fabric-real-startup \
  --fabric-server-game-jar <your server.jar> \
  --cp <decaf-runtime.jar>:<fabric-loader and its ASM and sponge-mixin jars> \
  --report-file report.json
```

Linux with glibc, a dedicated server, Minecraft 26.3, Fabric Loader 0.20.1. The JVM options are the driver's usual ones
(`DECAF_JVM_PROFILE`, `DECAF_JVM_OPTS`, [vm.md](vm.md)). Everything else about the launch comes from the game folder, so
every option that describes files to a modelled launch is an error here and never ignored. So is a client profile, a
missing jar, and a jar whose game jar has another SHA-256.

**This mode really writes the game folder.** The mods' config files, logs, caches and `.fabric` are created exactly as a
real server would. Try it in a copy.

## What runs, in order

1. Rust checks the game jar, the loader's pinned libraries and the options, lists the game folder, and only then
   creates the JVM (`src/real/options.rs`, `game.rs`).
2. `KnotServer.main` runs on that JVM's main thread. From here everything is Fabric's and the game's own: mod
   discovery, `preLaunch`, Mixin, `net.minecraft.server.Main.main`, the game's bootstrap, `main` and `server`.
3. `main` goes on past the entrypoints to the stop, below.
4. Rust reads the state (`src/real/stop.rs`), then runs `System.exit(0)` on another thread for the JVM's shutdown
   hooks, writes the report and ends the process.

## The stop

The game's `main`, as Knot defines it with Fabric API present, does this:

| step | whose code |
|---|---|
| `Bootstrap.bootStrap`: registry contents, **not frozen** (Fabric API's `BootstrapMixin`) | game, Mixins |
| `Hooks.startServer`: the `main`, then the `server` entrypoints | Fabric Loader, mods |
| handlers at `Util.startTimerHackThread`; Fabric API's one calls `BuiltInRegistries.bootStrap`, which **freezes** | Mixins; the mods' freeze callbacks |
| `Util.startTimerHackThread` | game |
| handlers after that call and at `new DedicatedServerSettings` | Mixins |
| **the stop: right before `new DedicatedServerSettings`** | |
| `server.properties`, `eula.txt`, `Services.create`, world storage, data packs, `MinecraftServer.spin` | never |

So mod code does run between the last `server` entrypoint and the stop: Mixin handlers in `main` and whatever listens to
the registry freeze. It runs on a real server at the same point. The report names those handlers (`calls_left`) and the
ones the stop leaves out (`mixin_handlers_after_the_stop`). Without Fabric API the game freezes its registries in its own
bootstrap; the stop is the same.

### Why the rest cannot run

It is a fact about the class the JVM holds, not a filter on what it does:

* The JVM's class file hook hands Decaf the bytes of `Main` as Knot defines it, every patch and Mixin applied. Decaf puts
  `Gate.stop(); throw null` before the one `new DedicatedServerSettings` of `main(String[])` (`Patch.stopMain`).
* Nothing leads to the code after that any more. The class file writer replaces such code with `nop`, so the defined
  class **does not contain it**. Decaf then reads the result back: no instruction of `main` may name the settings, `Eula`,
  the services lookup, `Services`, the world storage or a server class (`GAME.after`). One that does refuses the launch.
* `main`'s table of local variable names, which only a debugger reads, goes with it.
* Before that, a walk over every branch, switch and exception handler of the original code checks that nothing reaches
  those classes past the stop, for example a handler a Mixin adds (`Patch.main`).
* `Gate.stop` is a native that never returns, neither normally nor by an exception. If it did, the `throw` is next, and
  `main`'s own handler only logs and returns.
* **An entrypoint that throws** makes Loader throw out of `Hooks.startServer`. `main`'s handler logs it and returns, as on
  a real server, without passing the stop. The report says `real-startup-failed`, `ended: returned`, and names the
  entrypoint.

It does not depend on a mod: the instruction is the game's own. The class names are facts of one game version, held in one
table (`GAME` in `src/real/mod.rs`) and used only for the jar with that version's SHA-256. If the shape differs in any way
(no such instruction, two of them, a Mixin that replaces it), the launch is refused.

`Gate` is public, so a mod could call `Gate.stop` itself. It is accepted only on a thread whose last entrypoint stage was
`server`, ended without a throw and with no stage open; anything else refuses the launch.

What this does **not** say: a mod can still call the game's settings, EULA or services classes itself, on any thread, as it
can on a real server. The report lists which of the classes were loaded and whether any code of them ran.

### After the stop

The main thread stays in Rust, below the game's `main`. Another thread that looks at it sees `RUNNABLE` and:

```text
decaf.rt.real.launch.Gate.stop(Native Method)
net.minecraft.server.Main.main(Main.java:117)
net.fabricmc.loader.impl.game.minecraft.MinecraftGameProvider.launch(...)
net.fabricmc.loader.impl.launch.knot.Knot.launch(...)
net.fabricmc.loader.impl.launch.knot.KnotServer.main(...)
```

Threads of mods and of the game run on until the process ends: they can write files, use the heap, call `System.exit` or
open sockets. A thread that joins or interrupts the main thread waits, or changes nothing.

`src/real/stop.rs`, `at_stop`, is **the seam for what comes next**: one Rust function called at the stop with the main
thread's JNI environment and the game's class loader. The caller never returns to Java.

## What of Decaf is in the process

No shim, no model, no rewriter, no Decaf class loader and nothing on the class path. Two methods differ from a real server:

* `FabricLoaderImpl.invokeEntrypoints` calls `Gate` at each step, which is where the outcomes come from. Its own
  instructions are kept.
* The game's `main` ends at the stop.

A mod can tell the launch from a real one by:

| what | why |
|---|---|
| `Class.forName("decaf.rt.real.launch.Gate")` succeeds, with the boot loader | Decaf's few classes are defined there; no resource of them exists |
| one more entry, `exit`, in `RuntimeMXBean.getInputArguments()` | the JNI option for the exit hook |
| the process's command and `/proc/self/cmdline`; `/proc/self/environ` still has Decaf's `DECAF_*` variables | the driver is the process. `System.getenv` does not have them |
| the main thread's stack after the stop | above |
| the thread that runs the shutdown hooks, and that they run right after the stop | a real server would go on |

Everything else the probe mod reads is equal to a real launch with the same options: every system property, the environment,
the JVM arguments, the main thread's name, group, priority, loader and stack inside an entrypoint, the loader's mods and
arguments. Not looked at: timing, the identity hash codes and the loaded JDK classes, which Decaf's own work changes.

## How a launch can end

| `ended.how` | when | `verdict` | exit code |
|---|---|---|---|
| `stopped` | the stop, every entrypoint returned | `real-startup-stopped` | 0 |
| `returned` | the game's `main` returned first, as it does when an entrypoint throws | `real-startup-failed` | 1 |
| `exited` | `System.exit` or `Runtime.halt` on any thread, whatever the code. Loader itself does this for a throw in `preLaunch` | `real-startup-failed` | 1 |
| `threw`, `refused`, `no-launch` | Knot threw; Decaf could not make its own part sure; no JVM | `real-startup-failed` | 1 |

An exit before the stop is never a clean end, not even `System.exit(0)`. Shutdown hooks run, as they would.

## The report

The fields of a modelled launch where they still mean something: `entrypoint_results` (stage, class, returned or what was
thrown), `failed`, `timing`, `verdict`. Fields that describe models are `null` and listed in `not_applicable`. New ones:

* `returned_before_first_failure`: the honest number. Real Fabric aborts at the first stage with a failure.
* `registries`: for every registry its size and the SHA-256 of its keys, in the registry's own order and sorted, read from
  the frozen registry objects. `DECAF_REAL_REGISTRY_KEYS=<file>` also writes every key.
* `files_at_stop` and `files` (after the shutdown hooks): what was created, changed, rewritten with the same content,
  deleted, or only touched (a link or a rename: same size and time of writing) in the game folder, with digests. `eula.txt` is never opened, only looked up; `eula_untouched` says it is as it was.
* `at_stop`: resident memory, heap used and committed, threads, the main thread's stack. `classes`: loaded classes by source.
* `decaf_changes`: the two changed classes, and what is left and cut of the game's `main`.

## Checked against the real server

`tools/realstart/compare.py` compares a report and the folder it left with launches of the real Fabric server, recorded by a
Java agent. It excuses nothing by name: it finds what real launches do differently **among themselves**, and Decaf's may
differ in the same way and no other. A file counts only when it differs in a date, a random id or the order of the same
words, and real launches differ in that file in that way. A registry in another order counts only when real launches vary
in it and every key they all keep in place is in that place. The report names each such file and registry.
Two things of the JDK make the order: `Set.of` and `Map.of` have a random order in every JVM, and a `HashMap` or `HashSet`
of objects without a `hashCode` of their own is ordered by identity hash. A few mods register or save in such an order.

Log files are not compared: they are full of times. `server.properties` and `eula.txt` are written by the real server after
the stop and are absent here.

The pinned pack of 198 mods, 238 entrypoints in 3 stages, JDK 25.0.4.1+1, two cores; memory and time of one pair of launches:

| | cold | warm |
|---|---|---|
| entrypoint outcomes equal | 238 of 238 | 238 of 238 |
| returned before the first failure | 238 | 238 |
| registries with the same keys (29,847 keys) | 116 of 116 | 116 of 116 |
| of those, order random on the real server | 20 | 20 |
| files equal, or different as real launches differ | 171 or 172 of 172 | 172 of 172 |
| files of `.fabric`, `libraries`, `versions`, `mods` equal | 416 of 416 | 416 of 416 |
| time to the stop, quiet machine | 59 s | 57 s |
| resident at the stop, `-Xmx512m` | 805 MiB | 806 MiB |
| heap used / committed | 445 / 452 MiB | 445 / 452 MiB |
| classes | 55,632 | 55,767 |

Four launches of each, `-Xmx448m` among them, against eleven of the real server. The one file that ever came out
different holds a port a mod asks the kernel for, capped at the mod's own maximum: 35535 in most launches, another
number in one of five. The real server does the same (5 of 30 launches with that mod alone; Decaf 8 of 30), but not in
the eleven compared here, so the tool calls it a difference.

`tools/realstart/test.sh` runs the whole check on any folder of mods: refusals, cold and warm launches against the real
server, what a probe mod can see, and each way to end early. It needs the user's `server.jar`, so no CI runs it. The unit
tests need no game jar.

## Measuring the data pack load

`DECAF_REAL_DATA_PACKS=1` is a measurement, not a part of the mode. At the stop it calls the game's own `WorldLoader.load`
for a new world's default packs and normal dimensions, collects, and reports resident memory, heap and metaspace
(`data_pack_measurement`). The game's test server makes the same call without a services object, so it reaches neither
services nor the EULA. It is out of the game's order: what mods hang on the steps between is skipped. `owners` also lists
which classes keep the heap's byte arrays.

On the pinned pack at `-Xmx768m`, twice: 90 packs, 9,312 recipes and 260 registries load in 10 s without an error. After
it and a full collection the process holds **1,000 MiB** (heap 539 used, 587 committed; metaspace 213). The load runs
mod code (reload listeners, pack discovery, command registration), which writes nine more config files.

## Not built

* **The world.** Nothing is replaced yet; after the stop Rust only reads. World-side methods, field access on world
  objects, content for Rust's world and ticks are the next steps.
* **The data pack phase and the server's lifecycle events** (`SERVER_STARTING` and later). Mods see them on a real server.
* **The network is not blocked.** Startup code of mods can open connections, as on a real server; every launch measured here
  ran without a network. What the product should do is the owner's decision.
* **Clients**, NeoForge, other game versions, Windows and macOS.
* The mod build carries this code in its vendored copy and never calls it: only the `decaf-hotspot` command does.
