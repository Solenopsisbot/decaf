#!/bin/bash
# sidecar.sh <run dir> <java pid> <mode: n|g|gh> <hprof path or none>
set -uo pipefail
R=$1; p=$2; mode=$3; hprof=${4:-none}
J=/home/solenopsisbot/jdks/jdk-25/bin

snap() {
  local prefix=$1
  grep -E '^(VmRSS|VmHWM|VmSwap|RssAnon|RssFile|RssShmem|Threads)' "/proc/$p/status" > "$prefix.status" 2>/dev/null || true
  grep -E '^(Rss|Pss|Private_Dirty|Private_Clean|Shared_Clean|Shared_Dirty|Anonymous|Swap):' "/proc/$p/smaps_rollup" > "$prefix.smaps" 2>/dev/null || true
  awk '{print $14+$15}' "/proc/$p/stat" > "$prefix.cputicks" 2>/dev/null || true
}

if [ "$mode" = "poll" ]; then
  m="$R/m.poll"
  mkdir -p "$m"
  while [ -d "/proc/$p" ]; do
    if grep -q "You need to agree to the EULA" "$R/out" 2>/dev/null; then
      sleep 0.2
      snap "$m/raw"
      "$J/jcmd" "$p" GC.heap_info > "$m/GC.heap_info" 2>&1 || true
      "$J/jcmd" "$p" VM.metaspace > "$m/VM.metaspace" 2>&1 || true
      "$J/jcmd" "$p" VM.classloader_stats > "$m/VM.classloader_stats" 2>&1 || true
      "$J/jcmd" "$p" VM.native_memory summary scale=KB > "$m/nmt" 2>&1 || true
      "$J/jcmd" "$p" GC.run > /dev/null 2>&1 || true
      sleep 0.1
      snap "$m/gc"
      "$J/jcmd" "$p" GC.heap_info > "$m/gc.heap_info" 2>&1 || true
      "$J/jcmd" "$p" VM.metaspace > "$m/gc.metaspace" 2>&1 || true
      "$J/jcmd" "$p" VM.native_memory summary scale=KB > "$m/gc.nmt" 2>&1 || true
      touch "$R/eula.stopped"
      kill -TERM "$p" 2>/dev/null || true
      rm -f "$m/last.tmp."*
      exit 0
    fi
    snap "$m/last.tmp"
    if [ -s "$m/last.tmp.status" ]; then
      mv -f "$m/last.tmp.status" "$m/raw.status"
      mv -f "$m/last.tmp.smaps" "$m/raw.smaps"
      mv -f "$m/last.tmp.cputicks" "$m/raw.cputicks"
    fi
    sleep 0.2
  done
  rm -f "$m/last.tmp."*
  exit 0
fi

while [ -d "/proc/$p" ]; do
  for a in "$R"/ask.*; do
    [ -e "$a" ] || continue
    n=${a##*/ask.}
    m="$R/m.$n"
    mkdir -p "$m"
    snap "$m/raw"
    "$J/jcmd" "$p" GC.heap_info > "$m/GC.heap_info" 2>&1 || true
    "$J/jcmd" "$p" VM.metaspace > "$m/VM.metaspace" 2>&1 || true
    "$J/jcmd" "$p" VM.classloader_stats > "$m/VM.classloader_stats" 2>&1 || true
    "$J/jcmd" "$p" VM.native_memory summary scale=KB > "$m/nmt" 2>&1 || true
    "$J/jcmd" "$p" PerfCounter.print > "$m/perf" 2>&1 || true
    grep -E 'java.cls|sun.cls.time|sun.gc.collector.*(invocations|time)|java.threads.live|sun.os.hrt.frequency|java.ci.totalTime|sun.rt.createVmEndTime|sun.gc.metaspace' "$m/perf" > "$m/perf.s" 2>/dev/null || true
    rm -f "$m/perf"
    if [[ "$mode" == *g* ]]; then
      "$J/jcmd" "$p" GC.run > /dev/null 2>&1 || true
      if [[ "$mode" == *t* ]]; then
        "$J/jcmd" "$p" System.trim_native_heap > "$m/trim.log" 2>&1 || true
      fi
      sleep 0.1
      snap "$m/gc"
      "$J/jcmd" "$p" GC.heap_info > "$m/gc.heap_info" 2>&1 || true
      "$J/jcmd" "$p" VM.metaspace > "$m/gc.metaspace" 2>&1 || true
      "$J/jcmd" "$p" VM.native_memory summary scale=KB > "$m/gc.nmt" 2>&1 || true
      if [[ "$mode" == *H* ]] || [[ "$mode" == *h* ]]; then
        "$J/jcmd" "$p" GC.class_histogram > "$m/hist" 2>&1 || true
        "$J/jcmd" "$p" Thread.print > "$m/threads" 2>&1 || true
      fi
      if [[ "$mode" == *h* ]] && [ "$n" = "post-freeze" ] && [ "$hprof" != "none" ]; then
        rm -f "$hprof"
        "$J/jcmd" "$p" GC.heap_dump -gz=1 "$hprof" > "$m/hprof.log" 2>&1 || true
        if [ -f "$hprof" ]; then
          sz=$(stat -c%s "$hprof" 2>/dev/null || echo 0)
          echo "hprof_bytes=$sz" >> "$m/hprof.log"
          if (( sz > 629145600 )); then
            echo "HPROF exceeded 600 MiB limit, deleting immediately" >> "$m/hprof.log"
            rm -f "$hprof"
          fi
        fi
      fi
      if [[ "$mode" == *D* ]] && [ "$n" = "after-datapacks-opt" ] && [ "$hprof" != "none" ]; then
        rm -f "$hprof"
        "$J/jcmd" "$p" GC.heap_dump -gz=1 "$hprof" > "$m/hprof.log" 2>&1 || true
        if [ -f "$hprof" ]; then
          sz=$(stat -c%s "$hprof" 2>/dev/null || echo 0)
          echo "hprof_bytes=$sz" >> "$m/hprof.log"
          if (( sz > 629145600 )); then
            echo "HPROF exceeded 600 MiB limit, deleting immediately" >> "$m/hprof.log"
            rm -f "$hprof"
          fi
        fi
      fi
    fi
    rm -f "$a"
    touch "$R/done.$n"
  done
  sleep 0.05
done
