#!/bin/bash
# go.sh <launch.sh args...>: acquire shared launch lock (Slot B if free + >=6.5G mem, else blocking FIFO on Slot A).
set -euo pipefail
D=$(dirname "$(realpath "$0")")
S=/home/solenopsisbot/decaf-ssd

check_disk() {
  local avail_mb
  avail_mb=$(df -Pm / | awk 'END{print $4}')
  if (( avail_mb < 4096 )); then
    echo "ABORT: only ${avail_mb} MiB free on / (< 4096 MiB)" >&2
    exit 99
  fi
}

check_mem() {
  awk -v min="$1" '/^MemAvailable:/{ok=($2>=min)}END{exit !ok}' /proc/meminfo
}

while :; do
  check_disk
  if check_mem 6500000; then
    r=0
    flock -n -E 199 "$S/work/tmp/decaf-opt-in-b.lock" env PIN=6,7 nice -n 5 taskset -c 6,7 "$D/launch.sh" "$@" || r=$?
    (( r == 199 )) || exit "$r"
  fi
  until check_mem 4500000; do sleep 5; done
  check_disk
  r=0
  flock "$S/work/tmp/decaf-opt-in.lock" bash -c '
    avail=$(df -Pm / | awk "END{print \$4}")
    (( avail >= 4096 )) || exit 99
    awk "/^MemAvailable:/{ok=(\$2>=4500000)}END{exit !ok}" /proc/meminfo || exit 198
    exec env PIN=4,5 nice -n 5 taskset -c 4,5 "$@"
  ' x "$D/launch.sh" "$@" || r=$?
  (( r == 198 )) || exit "$r"
  sleep 5
done
