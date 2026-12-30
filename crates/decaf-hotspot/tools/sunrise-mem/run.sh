#!/bin/bash
# run.sh <binary> <prepared resources> <out dir> <label> <shape> <items> [chunks 0|1]
# One measurement with the probe built by build.sh, on this machine (the game data never leaves it):
# no network (`unshare -rn`), the resources mounted read only, no swap, under the launch locks that
# the lanes' pack launches take. The work folder (content cache, world) is deleted afterwards.
set -euo pipefail
umask 077
bin=$(realpath "$1"); res=$(realpath "$2"); out=$(realpath "$3"); label=$4; shape=$5; items=$6; chunks=${7:-0}
S=$HOME/decaf-ssd
min_free_mb=${MIN_FREE_MB:-4200}
# A large shape needs gigabytes while it loads: wait for that much to be available, cap the run,
# and make it the first process the kernel kills should the machine run out all the same.
min_avail_kb=${MIN_AVAIL_KB:-5000000}
memory_max=${MEMORY_MAX:-9G}
free_mb() { df -Pm "$out" | awk 'END{print $4}'; }
(( $(free_mb) >= min_free_mb )) || { echo "only $(free_mb) MiB free: not starting"; exit 9; }
# MEM_WORK: where the content cache and the world go (a tmpfs such as /dev/shm when the disk is short).
work=${MEM_WORK:-$out}/work-$label
mkdir -p "$work"/{home,tmp,cwd}
cleanup() { [[ -n ${watch:-} ]] && kill "$watch" 2>/dev/null; rm -rf "${work:?}"; }
trap cleanup EXIT
: >"$out/$label.report"
# Stop the run if the disk falls under 4 GB, and note how large the work folder grew.
( peak=0
  while sleep 2; do
    now=$(du -sm "$work" 2>/dev/null | cut -f1); (( ${now:-0} > peak )) && peak=$now && echo "$peak" >"$out/$label.disk"
    if (( $(free_mb) < 4000 )); then echo "DISK under 4 GB: killing" >>"$out/$label.report"; # The probe alone: this script's own command line names the binary too.
      pkill -KILL -f "^$bin --exact" || true; fi
  done ) &
watch=$!
inner='set -e
mount --bind "$2" "$2"; mount -o remount,bind,ro "$2"
cd "$3/cwd"
exec env -i PATH=/usr/bin LANG=C.UTF-8 HOME="$3/home" SUNRISE_HOME="$3/home" XDG_CACHE_HOME="$3/home/cache" \
  XDG_DATA_HOME="$3/home/data" XDG_CONFIG_HOME="$3/home/config" TMPDIR="$3/tmp" \
  SUNRISE_TEST_RESOURCES="$2" MEM_SHAPE="$4" MEM_ITEMS="$5" MEM_CHUNKS="$6" MEM_REPORT="$7" \
  "$1" --exact game::server_side::decaf_mem_probe::decaf_mem_probe --ignored --nocapture --test-threads=1'
launch() { # <lock file> <cores>
  flock -n -E 199 "$1" taskset -c "$2" nice -n 15 \
    systemd-run --user --scope -q -p MemoryMax="$memory_max" -p MemorySwapMax=0 \
    choom -n 1000 -- unshare -rnm bash -c "$inner" probe "$bin" "$res" "$work" "$shape" "$items" "$chunks" "$out/$label.report" \
    >"$out/$label.log" 2>&1
}
while :; do
  rc=0
  if awk -v min="$min_avail_kb" '/^MemAvailable:/{ok=$2>=min}END{exit !ok}' /proc/meminfo; then
    launch "$S/work/tmp/decaf-opt-in.lock" 4,5 || rc=$?
    if (( rc == 199 )); then rc=0; launch "$S/work/tmp/decaf-opt-in-b.lock" 6,7 || rc=$?; fi
  else
    rc=199
  fi
  (( rc == 199 )) || break
  sleep $(( 10 + RANDOM % 10 ))
done
if grep -qi 'services' "$out/$label.log"; then echo "WARNING: the word services appears in $out/$label.log"; fi
echo "exit=$rc disk_peak_mb=$(cat "$out/$label.disk" 2>/dev/null)" >>"$out/$label.report"
cat "$out/$label.report"
exit "$rc"
