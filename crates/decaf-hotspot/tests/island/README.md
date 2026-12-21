# The game-class island's pack check (I1)

docs/hotspot/island.md says what the island is. This directory holds the check that runs it on
the real 198-jar pack and compares its answers with a real Fabric launch. `tests/island.rs`
covers what needs no game jar (the declaration, what may be committed here, `IslandSelfTest`) and
runs everywhere cargo runs.

## The rule about the game jar

The island reads the original method bodies from **the player's own game jar**. That jar is
Mojang's code, so:

- it never leaves the machine it is on. Never upload it to a CI runner, arcbox or arcweld;
- nothing in this directory is game, mod or JDK code. There are no class or jar files, and the
  woven-class fingerprint is committed only as its SHA-256 (`tests/island.rs` enforces both);
- every script exits 0 with "island check skipped" when the jar or pack is absent, so a runner
  without them passes by skipping;
- every JVM runs under `unshare -rn` (no network) with an empty environment. Grep the logs for
  "services": the only hit should be the mod name `org_redlance_common-utils_services`.

Extracted game classes and woven exports are deleted as soon as they are read: `ref.sh` deletes
Mixin's export, Fabric's remap cache and the libraries it unpacks when it exits. Two kinds of lasting
copy stay in the work dir, and deleting it removes both: the inner jar that run.sh copies out of the
bundler (`<work>/cache/server-<sha>.jar`, and one in `<work>/launch-cache`), and the stored islands
(`<work>/stored/classes/*.bin`, `<work>/launch-cache/classes/*.bin`), which are **woven game
classes**. So every script refuses a work dir inside a git worktree, whatever that ignores: a commit,
or an upload of the tree, would take them. `.gitignore` covers `classes/*.bin` as well.

## Inputs

| Variable | Default | What |
|---|---|---|
| `DECAF_ISLAND_GAME_JAR` | `~/.cache/server-26.3.jar` | the vanilla 26.3 server bundler (its inner jar alone lacks authlib; SHA-256s pinned by `data/island/shapes-26.3.txt`) |
| `DECAF_ISLAND_PACK` | `~/scratch-realpack/jars` | the 198-jar pack (`p198/mods.txt` lists them) |
| `DECAF_ISLAND_LIBS` | `~/scratch-realpack/lib` | ASM 9.10.1, sponge-mixin 0.17.5, MixinExtras, Gson, `fabric-loader-0.20.1.jar` |
| `DECAF_ISLAND_LAUNCH` | `~/scratch-realpack/launch` | the class path of a real Decaf launch, the island's parent: `shims.jar` and `libs/*.jar`, exactly the files `p198/launch-parent.txt` lists |
| `DECAF_ISLAND_GAMELIBS` | `~/scratch-realpack/run/srv-common/libraries` | the server's libraries, to compile the oracle against (and `ref.sh`'s class path) |
| `DECAF_ISLAND_JDK` | `~/coding/hj-scratch/jdk25/jdk-25.0.5+8/bin` | JDK 25.0.5 (never the system JDK 27) |

## Scripts

```
tests/island/run.sh <work> [control]   # Decaf's island on the pack (harness, no Rust host)
tests/island/ref.sh <work> <name>      # the same oracle inside a real Fabric Loader launch
tests/island/controls.sh <work>        # run.sh none + every control, with the pinned answers
tests/island/decision.sh <work>        # a plugin changes its mind between real launches of the binary
```

- **run.sh** compiles Decaf's runtime, rewrites its natives (`harness/tools/Denative.java`:
  four of them answer 0 or null, the refusal logs and the console print to stderr, every other
  one throws), and builds the island through
  `Island.build`, the same entry a launch uses. It runs the oracle (`oracle/islandoracle`, the S1
  port) inside the island's loader and writes `<work>/run-<control>/island.{report,key,values,fingerprint,applied}`.
  The parent class path is the launch's (Decaf's runtime, the shims, the launch's libraries), and the
  harness refuses any other: its key must be that of `p198/launch-parent.txt`. A launch reports the
  same key as `parent_key`. When the shims or the launch's libraries change, replace the files
  and the list together, from a real launch's class path.
- **ref.sh** runs a real `KnotServer` launch of the same 198 jars on the same JDK, flags,
  environment and tmpdir, with Decaf's declared config files (`p198/config/`). This follows the
  declared-launch principle. The oracle runs from the `main` entrypoint, so it comes after every
  preLaunch and Mixin's selection, and then halts the JVM before the server's own main: no
  world, no network. Mixin's debug export is read once, into `applied.tsv` (the Mixins merged
  into each island class), and then deleted.
- **controls.sh** compares the real inputs' run with `p198/expected/<first 16 hex of the launch key>/`:
  the values (`compare.py`: exact, or counted where the island counts), the fingerprint hash, and
  the per-class Mixin table (`p198/applied-real.tsv`). It also checks the edge scan's answer
  (`edges.txt`) and the closing reasons (`reasons.txt`), and (I2) that the oracle replayed
  through the routing door (`harness/islandharness/RouteReplay.java`) is EXACT, that it answers
  every line the real game answers, and that the door counts a member that is no open entry and an
  array for an entry that may keep it. (I2 round 5) `-Disland.stored=DIR` runs the oracle and the
  door on the island's stored classes, read back as a warm start does, and
  `-Ddecaf.island.checkReach=true` judges every entry alone as well as on the shared graph. Then it runs each control. Under I1 the real 198 run was
  itself CLOSED, by the neighbour rule; since I2's per-entry rule it is OPEN with no reason, but
  a control must still close for a reason of its own, and every line of its routing replay must
  count. (I2 round 6) `run.sh <work> launch` goes through the launch's own steps and caches instead
  (`harness/islandharness/LaunchHarness.java`, with `HostStub` for the host); controls.sh runs it cold,
  warm, and with a changed selection, a changed jar, a failed store and a foreign class-path
  directory. `ISLAND_CHECK_FILTER=1` adds the pack filter's check against every file it skips. The
  harness's launch key covers the pack's jars and every entry it serves in their place (the
  filtered config documents, a control's patched class), as a changed jar changes a launch's key. Each
  control must instead close the island for **its own** reason, one the real inputs do not
  give, and must give a different key:

| Control | What it changes | Must close by |
|---|---|---|
| nomixin | drops every declared Mixin | a declared Mixin not applied |
| nolithium | leaves out lithium | lithium's shapes Mixin not applied |
| nocreativecore | leaves out CreativeCore | CreativeCore's ShapesMixin not applied |
| notweaker | one class tweaker unread | a tweaker not read |
| badjar | a jar with the wrong SHA-256 | the jar pin |
| noconfig | a plugin's config inputs undeclared | that plugin's inputs not declared |
| brokenmixin | a shadow field renamed in lithium's CubePointRangeMixin (config made non-required: Mixin drops it while making the target context) | the weaver did not apply a selected Mixin |
| failedweave | the same, config left required | the class did not weave: the weaver's `Refused` closes the island, not the launch |
| badinject | the `method` element dropped from CubeVoxelShapeMixin's `@Inject` (config non-required) | the weaver did not apply it: refused in the pre-inject pass after its overwrite and field merged, it is still in Mixin's context, and only `AppliedTrail`'s subtraction of the suppressed failures shows it |
| singleton | Direction declared a singleton | a singleton must be the JVM's one copy |
| edgeinit | `Direction$Axis` declared a game edge | an island class whose initializer reaches an edge |
| noshims | the parent class path without `shims.jar` | the parent is no launch's |
| innerjar | the inner jar in place of the bundler | library classes the game names are nowhere (authlib) |
| pluginwrite | one more class in lithium's Mixin package, no Mixin, writing `SharedConstants.IS_RUNNING_IN_IDE` | a mod class writes the guard field |
| uncertainbox | `AABB`'s weave uncertain | the host converts values into it |
| unsureall | every class's selection uncertain (a count no plugin answers for) | nothing is left to open |

Three more leave the island PARTIAL, and no answer may be wrong: `uncertaingame` (`CompoundTag`,
`NbtAccounter`, `ExtraCodecs$TagOrElementLocation` uncertain: the replay is as exact as without) and
`uncertainmod` (lithium's `VoxelShapeSimpleCube` uncertain: `Shapes`' initializer makes one, so
every call counts), and `unsuregame` (`CompoundTag`'s and `TagOrElementLocation`'s selections uncertain and
one Mixin of each not woven: as exact as without, and no "not applied" reason).

**decision.sh** needs a linked `decaf-hotspot` and its runtime jar. It builds a mod whose config
plugin decides by the clock, starts the binary before and after the moment, and expects the island to
close, count the calls and lose its stored file when the decision changed.

## What is committed, and where it came from

- `p198/mods.txt`: the pack's jar names. `p198/configs.tsv`: the Mixin config of each jar that
  holds a declared Mixin. `p198/tweakers.tsv`: all 139 access wideners and class tweakers.
  `p198/selected-superset.tsv`: every Mixin a common or server list declares, a superset used
  only by the neighbour rule. `p198/config/`: the declared config files.
- `p198/applied-real.tsv` is **written by ref.sh, never by hand**. The harness takes its declared
  selection from it, and the island must weave exactly that set into each class.
- `p198/expected/<key16>/`: the real launch's outputs for that launch key. `values.txt` holds
  oracle answers (numbers and shape dumps), `fingerprint.sha256` holds a hash plus a line count,
  and `edges.txt`, `reasons.txt` and `key.txt` hold the island's answers. If the key changes (any
  input, the island, the weaver, a config file), new expected outputs come from a new ref.sh
  run, never from editing. When only the island's own rules or stubs changed, the real launch did
  not: `values.txt` and `fingerprint.sha256` stay byte for byte, and the directory is renamed with
  the island's new `key.txt`, `edges.txt` and `reasons.txt`.

### Edges on this pack

The static scan marks more than S1 saw reached at run time. S1 measured only
`team.creative.creativecore.CreativeCore` as reached. The scan also marks `carpet.CarpetSettings`
(reached from Direction), CreativeCore's `VertexFormatUtils`, `Axis$4` and `Rotation$7`,
`CreativeHackery` and mcwifipnp's `UUIDFixer$PolicyHolder` (both by H6's rules), and six merged handlers:

- carpet `DirectionMixin` getYaw/getPitch;
- mcwifipnp `detour_createOfflinePlayerUUID`, which reads `UUIDFixer.enabled` and then does file
  and URI I/O (in classes that are edges);
- packetfixer `NbtAccounterMixin` (two handlers), which reads `Config`'s mutable statics;
- modernfix `TagOrElementLocationMixin.decoratedId`, which names `Identifier`, a neighbour.

Marking more is the safe direction: an edge aborts and counts, and it never answers.
`p198/expected/*/edges.txt` has the full reasons and paths.
