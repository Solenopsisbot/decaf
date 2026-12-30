#!/bin/bash
# build.sh <out directory>: the rig's jar, with the swap itself, for the boot path. JAVA_HOME must be a JDK 25.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); out=${1:?out directory}; J=${JAVA_HOME:?}/bin
mkdir -p "$out"; rm -rf "${out:?}/classes"
"$J/javac" --release 25 -Xlint:all,-serial -d "$out/classes" "$here"/../../java/decaf/rt/real/swap/*.java "$here"/*.java
printf 'Premain-Class: decaf.rt.real.swap.Rig\nBoot-Class-Path: rig.jar\nCan-Retransform-Classes: true\nCan-Redefine-Classes: true\n' > "$out/MF"
"$J/jar" cfm "$out/rig.jar" "$out/MF" -C "$out/classes" .
rm -rf "${out:?}/classes" "$out/MF"
