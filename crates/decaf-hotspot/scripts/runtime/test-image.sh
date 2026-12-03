#!/usr/bin/env bash
# JAVA_HOME is the full reference JDK. Argument is a linked image; run from checkout root.
set -euo pipefail
mkdir -p scratch
work=$(mktemp -d scratch/image-test.XXXXXXXX)
trap 'find "$work" -depth -delete' EXIT
"$JAVA_HOME/bin/javac" -d "$work" "$(dirname "$0")/ImageProbe.java"
for side in full linked; do
  home_dir=$JAVA_HOME
  if [[ $side = linked ]]; then home_dir=$1; fi
  "$home_dir/bin/java" -cp "$work" ImageProbe >"$work/$side"
done
diff -u "$work/full" "$work/linked"
