#!/bin/bash
# Runs inside an agentbox sandbox (never on the workstation). Fetches Sunrise at the pinned
# commit from its public repository, adds probe.rs as one test module of sunrise-gameplay in that
# throwaway copy, and builds the test binary with release-like code generation.
# Output: <worktree>/artifacts/sunrise-mem. No game data is needed to build.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
pin=814d486a73389a36d02a4e5b1e04e43edd13a439
src=${SUNRISE_MEM_SRC:-/root/sr}
. "$HOME/.cargo/env"
if [[ ! -f $src/Cargo.toml ]]; then
  mkdir -p "$src"
  curl -fsSL "https://github.com/sunrise-org/sunrise/archive/$pin.tar.gz" | tar -xz --strip-components=1 -C "$src"
fi
cp "$here/probe.rs" "$src/crates/sunrise-gameplay/src/game/modding/decaf_mem_probe.rs"
mod_list=$src/crates/sunrise-gameplay/src/game/server_side.rs
grep -q decaf_mem_probe "$mod_list" ||
  printf '\n#[cfg(test)]\n#[path = "modding/decaf_mem_probe.rs"]\nmod decaf_mem_probe;\n' >>"$mod_list"
cd "$src"
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=256 CARGO_PROFILE_RELEASE_OPT_LEVEL=2
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols CARGO_PROFILE_RELEASE_INCREMENTAL=false
cargo test --release --locked -p sunrise-gameplay --lib --no-run --message-format=short 2>&1 | tee /root/build.log | grep -E "^(error|warning: unused)|decaf_mem|Executable|Finished" || true
bin=$(sed -n 's/.*Executable unittests src\/lib.rs (\(.*sunrise_gameplay-[0-9a-f]*\)).*/\1/p' /root/build.log | tail -n1)
[[ -n $bin ]] || { tail -n 40 /root/build.log; exit 1; }
mkdir -p "$here/../../../../artifacts"
cp "$bin" "$here/../../../../artifacts/sunrise-mem"
ls -l "$here/../../../../artifacts/sunrise-mem"
sha256sum "$here/../../../../artifacts/sunrise-mem"
df -h / | tail -n1
