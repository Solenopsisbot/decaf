#!/usr/bin/env bash
# Usage: crates/decaf-hotspot/scripts/local_authlib.sh SOURCE_JAR [DIR]
#
# Copies Minecraft 26.3's own com.mojang:authlib:10.0.77 from a local game or server install into
# DIR (default scratch/authlib) for the parent class path. It is Mojang code: never committed and
# never downloaded here. The pin is the SHA-256 of the jar whose SHA-1 26.3.json lists
# (add8754cda96cf0cd840441632875648836f8a71). Any other file stops the script.
#
# LibraryPolicy keeps com/mojang/authlib/ in the COUNT family: the jar lets a mod's descriptors
# link, and a mod's call into it still counts or refuses.
set -euo pipefail
source_jar=${1:?usage: local_authlib.sh SOURCE_JAR [DIR]}
dir=${2:-scratch/authlib}
sha=521672866582633a412c82171d3cfa416ecaccdf05a43baf809c16f9aec07068
mkdir -p "$dir"
part=$(mktemp "$dir/.authlib.XXXXXX")
trap 'rm -f "$part"' EXIT
cp -- "$source_jar" "$part"
echo "$sha  $part" | sha256sum -c --quiet -
chmod 644 "$part"
mv -- "$part" "$dir/authlib-10.0.77.jar"
echo "$dir/authlib-10.0.77.jar"
