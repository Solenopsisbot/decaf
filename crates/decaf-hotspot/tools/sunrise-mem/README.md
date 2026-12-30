# sunrise-mem: Sunrise's resident memory with many declared block states and items

A measurement harness, not product code. It answers: how much memory does Sunrise's server
(pin `814d486a73389a36d02a4e5b1e04e43edd13a439`, game 26.3) hold after a native mod declares
many blocks, states and items through the mod API?

- `probe.rs`: one extra test module for a throwaway copy of `sunrise-gameplay`. It declares
  blocks as `mod/src/content.rs` does (`BlocksEvent::register`, template `minecraft:stone`,
  `item = false`, boolean and enum properties) and items as copies of `minecraft:stick`,
  builds a `ServerGame` in the dedicated-server role, loads a new world, ticks it at 20 TPS for
  60 s and reads `/proc/self/smaps_rollup` three times 10 s apart.
- `build.sh`: in an agentbox sandbox (no game data needed). Fetches Sunrise at the pin, adds the
  module, builds the test binary into `<worktree>/artifacts/sunrise-mem`.
- `run.sh`: on the workstation, one measurement:

      run.sh <binary> <prepared resources> <out dir> <label> <shape> <items> [chunks 0|1]

  `shape` is `blocks:states,blocks:states,...` (each state count must be a product of 2, 3 and 5,
  or 1); empty declares no block. `chunks 1` force-loads 81 chunks after the idle readings.
  `MEM_WORK`, `MEMORY_MAX`, `MIN_AVAIL_KB` and `MIN_FREE_MB` are described in the script.

No server is started and nothing listens: `sunrise-server` refuses to run a dedicated server
without an accepted EULA, so its command line is not used.

## Memory the probe needs

The load peaks far above the idle figure (4.8 GiB for 300,000 states; about 8 GiB expected at
497,000). `run.sh` caps the run with `MEMORY_MAX` and no swap.

## Limits met

- At most 65,536 blocks in all: `StateTable::new` uses a `u16` block id
  (`crates/sunrise-world/src/level/states.rs`, "too many blocks").
- At most 65,536 states per block (`u16` state ordinal), 1,048,576 states in the world
  (`MAX_STATES`, `crates/sunrise-sim/src/mod_content.rs`).
