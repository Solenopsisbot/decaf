#!/bin/bash
# The transform's tests, on classes made here: no game jar, no mod, no library. JAVA_HOME must be a JDK 25.
# Usage: run.sh [work directory]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); src=$here/../../../java/decaf/rt/real/swap
work=${1:-$(mktemp -d)}; made=; [[ ${1:-} ]] || made=$work
trap '[[ -z $made ]] || rm -rf "$made"' EXIT
rm -rf "${work:?}"/{boot,game,mod,rig,*.jar,*.txt}; mkdir -p "$work"
J=${JAVA_HOME:?}/bin
"$J/javac" --release 25 -d "$work/boot" "$src"/*.java
printf 'Premain-Class: decaf.rt.real.swap.SwapAgent\nBoot-Class-Path: swap.jar\nCan-Retransform-Classes: true\nCan-Redefine-Classes: true\n' > "$work/MF"
"$J/jar" cfm "$work/swap.jar" "$work/MF" -C "$work/boot" .
"$J/javac" --release 25 -d "$work/game" "$here"/game/g/*.java
"$J/jar" cf "$work/game.jar" -C "$work/game" .
"$J/javac" -nowarn -XDignore.symbol.file -cp "$work/game" -d "$work/mod" "$here"/mod/m/*.java > "$work/javac.txt" 2>&1 || { cat "$work/javac.txt"; exit 1; }
"$J/javac" --release 25 -cp "$work/boot:$work/game:$work/mod" -d "$work/rig" "$here"/rig/*.java
printf 'Premain-Class: decaf.rt.real.swap.Weave\n' > "$work/MF"; "$J/jar" cfm "$work/weave.jar" "$work/MF" -C "$work/rig" decaf
printf 'version test\ngame-jar %s\nroot g/Thing\n' "$(sha256sum < "$work/game.jar" | cut -d' ' -f1)" > "$work/version.txt"
cd "$work"; ulimit -c 0 # a JVM whose agent refuses ends with abort()
agent=-javaagent:swap.jar=version.txt,game.jar,table.txt
quiet=(-Xshare:auto -Xverify:all --sun-misc-unsafe-memory-access=allow)
# 1. Before the stop a mod sees the same with and without the transform, twice: with a new table and a cached one.
"$J/java" "${quiet[@]}" -cp game.jar:mod m.Before > plain.txt 2>&1
for i in 1 2; do
  "$J/java" "${quiet[@]}" $agent -cp game.jar:mod m.Before > swapped.txt 2>&1
  diff plain.txt swapped.txt
done
echo "before the stop: $(wc -l < plain.txt) lines the same"
# 2. After it.
"$J/java" "${quiet[@]}" -javaagent:weave.jar $agent -cp game.jar:mod:rig decaf.rt.real.swap.After
# 3. Another game jar is refused.
"$J/jar" cf other.jar -C mod .
if "$J/java" "${agent/game.jar/other.jar}" -cp game.jar:mod m.Before > refused.txt 2>&1; then echo "another jar was accepted"; exit 1; fi 2> /dev/null
grep -q 'refused: version.txt is for another game jar' refused.txt
echo "another game jar is refused"
