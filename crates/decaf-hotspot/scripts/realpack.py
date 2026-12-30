#!/usr/bin/env python3
"""Real ~200-mod Fabric pack for the H9 scale measurements (docs/hotspot/scale.md, "Real pack").

Modes:

  realpack.py resolve [--target 200] [--game 26.3] [--out realpack.manifest.json]
      Ask Modrinth's public API (api.modrinth.com) for the most-downloaded Fabric mods that have
      a version for the given Minecraft version and that run on a dedicated server, add every
      required dependency (recursively), and write a manifest: slug, project/version ids,
      filename, size, the API's sha512, the CDN url, and which mods pulled each dependency in.
      Only run by a person who wants to refresh the pack; the committed manifest is what the
      measurements use.

  realpack.py fetch --dir DIR [--manifest realpack.manifest.json]
      Download every manifest entry from cdn.modrinth.com (and nowhere else) into DIR and verify
      its sha512 and size. Reproducible: the manifest pins version ids and hashes. A file that is
      already present with the right hash is not downloaded again.

  realpack.py fabric-198-args --dir DIR [--client] [--no-load-late]
      Verify the settled pack inputs offline. Emit NUL-separated arguments for
      Decaf's configured Fabric run or ticks command, in the recorded root order.
      --no-load-late omits the debug ordering override without changing the jar list.

Nothing here talks to any Minecraft service; mod jars are never committed (the manifest is).
The User-Agent is generic on purpose.
"""
import argparse
import hashlib
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

API = "https://api.modrinth.com/v2"
CDN_HOST = "cdn.modrinth.com"
UA = "modpack-fetch/1.0"
HERE = Path(__file__).resolve().parent
DEFAULT_MANIFEST = HERE / "realpack.manifest.json"


def get(url):
    for attempt in range(6):
        req = urllib.request.Request(url, headers={"User-Agent": UA})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            if e.code == 429 or e.code >= 500:
                time.sleep(5 * (attempt + 1))
                continue
            raise
    raise RuntimeError(f"giving up on {url}")


def search_page(game, offset):
    facets = json.dumps([["project_type:mod"], [f"versions:{game}"], ["categories:fabric"]])
    qs = urllib.parse.urlencode({"facets": facets, "index": "downloads", "limit": 100, "offset": offset})
    return get(f"{API}/search?{qs}")["hits"]


def best_version(project, game):
    """Newest release (else newest of any type) for this Minecraft version on Fabric."""
    qs = urllib.parse.urlencode({"loaders": json.dumps(["fabric"]), "game_versions": json.dumps([game])})
    versions = get(f"{API}/project/{project}/version?{qs}")
    if not versions:
        return None
    releases = [v for v in versions if v["version_type"] == "release"]
    return (releases or versions)[0]  # the API lists newest first


def entry(project_meta, version, pulled_by, rank):
    files = version["files"]
    f = next((x for x in files if x.get("primary")), files[0])
    return {
        "slug": project_meta["slug"], "project_id": version["project_id"], "version_id": version["id"],
        "version_number": version["version_number"], "filename": f["filename"], "sha512": f["hashes"]["sha512"],
        "size": f["size"], "url": f["url"], "download_rank": rank, "pulled_by": pulled_by,
        "server_side": project_meta.get("server_side"), "client_side": project_meta.get("client_side"),
    }


def resolve(args):
    packs = {}  # project_id -> entry
    unresolved = []
    skipped_client_only = 0
    meta_cache = {}

    def meta(pid):
        if pid not in meta_cache:
            time.sleep(0.25)
            meta_cache[pid] = get(f"{API}/project/{pid}")
        return meta_cache[pid]

    def add(pid, pulled_by, rank, hit=None):
        """Add a project and, recursively, its required dependencies."""
        if pid in packs:
            if pulled_by and pulled_by not in packs[pid]["pulled_by"] and pulled_by != "top":
                packs[pid]["pulled_by"].append(pulled_by)
            return
        m = hit or meta(pid)
        time.sleep(0.25)
        v = best_version(pid, args.game)
        if v is None:
            unresolved.append({"project": m.get("slug", pid), "wanted_by": pulled_by, "why": f"no Fabric {args.game} version"})
            return
        packs[pid] = entry(m, v, [] if pulled_by == "top" else [pulled_by], rank)
        for dep in v.get("dependencies", []):
            if dep["dependency_type"] == "required" and dep.get("project_id"):
                add(dep["project_id"], m["slug"], None)

    offset = 0
    rank = 0
    while len(packs) < args.target:
        hits = search_page(args.game, offset)
        if not hits:
            break
        offset += len(hits)
        for h in hits:
            rank += 1
            if len(packs) >= args.target:
                break
            # The measurements are dedicated-server side: a client-only mod is refused there by design.
            if h["server_side"] == "unsupported":
                skipped_client_only += 1
                continue
            add(h["project_id"], "top", rank, {"slug": h["slug"], "server_side": h["server_side"],
                                               "client_side": h["client_side"]})
    entries = sorted(packs.values(), key=lambda e: (e["download_rank"] is None, e["download_rank"] or 0, e["slug"]))
    manifest = {
        "game_version": args.game, "loader": "fabric", "source": "api.modrinth.com / cdn.modrinth.com",
        "generated": time.strftime("%Y-%m-%d", time.gmtime()), "target": args.target,
        "selection": "most-downloaded Fabric mods with a {} version and server_side != unsupported, "
                     "plus required dependencies".format(args.game),
        "skipped_client_only_in_ranking": skipped_client_only,
        "unresolved_dependencies": unresolved, "mods": entries,
    }
    Path(args.out).write_text(json.dumps(manifest, indent=1) + "\n")
    top = sum(1 for e in entries if not e["pulled_by"])
    print(f"{len(entries)} mods ({top} chosen by downloads, {len(entries) - top} pulled in as dependencies), "
          f"{sum(e['size'] for e in entries) / 2**20:.1f} MiB, {len(unresolved)} unresolved deps", file=sys.stderr)


def fetch(args):
    manifest = json.loads(Path(args.manifest).read_text())
    out = Path(args.dir)
    out.mkdir(parents=True, exist_ok=True)
    bad = 0
    for e in manifest["mods"]:
        dest = out / e["filename"]
        if urllib.parse.urlparse(e["url"]).hostname != CDN_HOST:
            print(f"REFUSED non-CDN url for {e['slug']}: {e['url']}", file=sys.stderr)
            bad += 1
            continue
        if dest.exists() and hashlib.sha512(dest.read_bytes()).hexdigest() == e["sha512"]:
            continue
        for attempt in range(4):
            try:
                req = urllib.request.Request(e["url"], headers={"User-Agent": UA})
                with urllib.request.urlopen(req, timeout=120) as r:
                    data = r.read()
                break
            except (urllib.error.URLError, TimeoutError) as err:
                if attempt == 3:
                    raise
                time.sleep(3 * (attempt + 1))
        if hashlib.sha512(data).hexdigest() != e["sha512"] or len(data) != e["size"]:
            print(f"HASH MISMATCH {e['slug']} ({e['filename']})", file=sys.stderr)
            bad += 1
            continue
        dest.write_bytes(data)
    n = len(manifest["mods"])
    print(f"{n - bad}/{n} jars verified in {out}", file=sys.stderr)
    sys.exit(1 if bad else 0)


def build_launch_flags(client: bool, load_late: bool) -> list[str]:
    late = ["--fabric-load-late", "com_electronwill_night-config_core,c2me-base,c2me-notickvd,distanthorizons"]
    if client:
        # This nested client module initializes its heap-dependent view-distance
        # defaults twice. Keep Kiwi's directory listing ahead of that query.
        late[1] += ",c2me-client-uncapvd"
    argv = (late if load_late else []) + [
        "--fabric-config", "vmp.properties=use_async_logging=false\n",
        "--fabric-config", "c2me.toml=version = 3\n[vanillaWorldGenOptimizations.nativeAcceleration]\nenabled = false\n",
    ]
    if client:
        argv.append("--fabric-production-client")
    return argv


def fabric_198_args(args):
    order = HERE.parents[2] / "docs/hotspot/realpack-results/vanilla/settle.json"
    slugs = json.loads(order.read_bytes())["accepted"]
    mods = {m["slug"]: m for m in json.loads(DEFAULT_MANIFEST.read_bytes())["mods"]}
    excluded = {"krypton", "justenoughbreeding"}
    if len(slugs) != 198 or len(set(slugs)) != 198 or set(slugs) != set(mods) - excluded:
        raise SystemExit("unexpected 26.3 settled pack membership")
    argv = build_launch_flags(args.client, args.load_late)
    directory = Path(args.dir).absolute()
    for slug in slugs:
        mod = mods[slug]
        path = directory / mod["filename"]
        if (not path.is_file() or path.stat().st_size != mod["size"]
                or hashlib.sha512(path.read_bytes()).hexdigest() != mod["sha512"]):
            raise SystemExit(f"missing or changed input for {slug}: {path}")
        argv.append(str(path))
    # Emit nothing on a failed pin check, even for the last root.
    sys.stdout.buffer.write(("\0".join(argv) + "\0").encode())


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="mode", required=True)
    r = sub.add_parser("resolve")
    r.add_argument("--target", type=int, default=200)
    r.add_argument("--game", default="26.3")
    r.add_argument("--out", default=str(DEFAULT_MANIFEST))
    f = sub.add_parser("fetch")
    f.add_argument("--dir", required=True)
    f.add_argument("--manifest", default=str(DEFAULT_MANIFEST))
    a = sub.add_parser("fabric-198-args")
    a.add_argument("--dir", required=True)
    a.add_argument("--client", action="store_true", help="use the production fabric-client recipe")
    a.add_argument("--no-load-late", dest="load_late", action="store_false",
                   help="use Fabric's default order instead of the debug loadLate setting")
    args = p.parse_args()
    {"resolve": resolve, "fetch": fetch, "fabric-198-args": fabric_198_args}[args.mode](args)


if __name__ == "__main__":
    main()
