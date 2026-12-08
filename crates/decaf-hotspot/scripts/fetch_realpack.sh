#!/usr/bin/env bash
# Download the real-pack jars listed in realpack.manifest.json from cdn.modrinth.com into DIR,
# verifying every sha512 (docs/hotspot/scale.md, "Real pack"). Jars are never committed.
#   fetch_realpack.sh DIR
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
dir=${1:?usage: fetch_realpack.sh DIR}
exec python3 "$here/realpack.py" fetch --dir "$dir" --manifest "$here/realpack.manifest.json"
