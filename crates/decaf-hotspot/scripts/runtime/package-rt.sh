#!/usr/bin/env bash
# Package compiled decaf.rt classes and the archive trainer into the first application jar.
set -euo pipefail
if (( $# != 2 )); then echo "usage: $0 CLASSES OUTPUT.jar" >&2; exit 2; fi
test -f "$1/decaf/rt/Driver.class"
work=$(mktemp -d "$(dirname "$2")/.decaf-rt.XXXXXXXX")
trap 'find "$work" -depth -delete' EXIT
"$JAVA_HOME/bin/javac" --release 25 -d "$work" "$(dirname "$0")/CacheTrainer.java"
"$JAVA_HOME/bin/jar" cf "$work/rt.jar" -C "$1" . -C "$work" decaf/tools
mv -fT -- "$work/rt.jar" "$2"
