#!/usr/bin/env python3
"""Write data/launch-26.3-classpath.txt: what the jars of the reference launch's class path hold,
besides the mods and the server game jar (that one is data/server-26.3-entries.txt).

Decaf answers a mod's `getResource` with null only where it can show that no jar of real Fabric's
launch has the name (decaf/rt/sandbox/ClassResources.java). This file is that evidence for the
libraries, names only, never contents:

    E  libraries Fabric Loader 0.20.1 puts on Knot's class path before the mods (seen in a run of
       the pinned server: `getResources("META-INF/MANIFEST.MF")` lists them first)
    L  the server's other libraries, which Knot searches after the mods and the game jar
    C  the client's libraries for Linux (a client launch searches them as well as L)
    A  the launcher's class path: the loader, ASM and Mixin, which the application class loader
       searches after Knot
    M  Loader's own nested mod, MixinExtras. Knot adds it among the mods, at the place its mod id
       has among theirs (ModResolver sorts by id, then `fabric.debug.loadLate` moves). This group
       alone lists every entry of its jar, as `JarFile` has it, so it says "there" or "not there".

For every other jar: each directory path (with its trailing slash), and each file at the root or
below META-INF/ by its full name. A file anywhere else is "possibly present" when its directory is
listed.

The header names the launch this describes: the server bundle and the server and client game jars
(`loader/launch_classpath.rs` holds them to the pinned Fabric surface's), and the operating system
the client libraries were chosen for.

    launch_classpath.py --server server.jar --client-manifest manifest.json \
        --client-jar client.jar --client-libs DIR [DIR..] --app fabric-loader-0.20.1.jar asm*.jar sponge-mixin*.jar \
        --out ../data/launch-26.3-classpath.txt

Each server library and the server game jar are checked against the SHA-256 the server jar lists
for them, and each client library and the client jar against the SHA-1 the version manifest
lists.
"""
import argparse
import hashlib
import io
import json
import os
import re
import sys
import zipfile

# Loader 0.20.1 makes these visible before any mod's jar.
EARLY = {
    "org.apache.logging.log4j:log4j-api",
    "org.apache.logging.log4j:log4j-core",
    "com.mojang:logging",
    "org.apache.logging.log4j:log4j-slf4j2-impl",
    "org.slf4j:slf4j-api",
    "com.mojang:authlib",
    "com.google.code.gson:gson",
}


def names(data, into, group):
    with zipfile.ZipFile(io.BytesIO(data)) as jar:
        try:
            manifest = jar.read("META-INF/MANIFEST.MF").decode("utf-8", "replace")
        except KeyError:
            manifest = ""
        multi = re.search(r"(?im)^Multi-Release:\s*true", manifest) is not None
        for entry in jar.namelist():
            versions = [entry]
            versioned = re.match(r"META-INF/versions/(\d+)/(.+)", entry)
            if versioned and multi and int(versioned.group(1)) <= 25:
                versions.append(versioned.group(2))
            for name in versions:
                parts = name.split("/")
                for end in range(1, len(parts)):
                    into.add((group, "/".join(parts[:end]) + "/"))
                if not name.endswith("/") and (len(parts) == 1 or parts[0] == "META-INF"):
                    into.add((group, name))


# The one mod Loader adds itself. `ClassResources` knows the place of this id and no other.
LOADER_MOD = "mixinextras"
CLIENT_OS = "linux"


def loader_mods(data, into, sources):
    """The mods nested in Loader's own jar, which Knot searches among the mods."""
    with zipfile.ZipFile(io.BytesIO(data)) as loader:
        nested = [row["file"] for row in json.loads(loader.read("fabric.mod.json")).get("jars", [])]
        others = [n for n in loader.namelist() if n.startswith("META-INF/jars/") and n.endswith(".jar")]
        if sorted(others) != sorted(nested):
            sys.exit(f"the loader's nested jars are not the ones its metadata names: {others} {nested}")
        for file in nested:
            inner = loader.read(file)
            with zipfile.ZipFile(io.BytesIO(inner)) as jar:
                meta = json.loads(jar.read("fabric.mod.json"))
                if meta["id"] != LOADER_MOD or meta.get("jars"):
                    sys.exit(f"{file}: a nested mod of the loader that Decaf has no rule for")
                if "Multi-Release: true" in jar.read("META-INF/MANIFEST.MF").decode("utf-8", "replace"):
                    sys.exit(f"{file}: a multi-release jar, which the exact listing does not read")
                for entry in jar.namelist():
                    into.add(("M", entry))
            sources.append(f"loader mod {meta['id']} {meta['version']} sha256 {hashlib.sha256(inner).hexdigest()}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--server", required=True)
    parser.add_argument("--client-manifest", required=True)
    parser.add_argument("--client-jar", required=True)
    parser.add_argument("--client-libs", nargs="+", required=True)
    parser.add_argument("--app", nargs="+", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    found = set()
    sources = []

    server = open(args.server, "rb").read()
    with zipfile.ZipFile(io.BytesIO(server)) as bundle:
        [game] = bundle.read("META-INF/versions.list").decode().splitlines()
        game_digest, _, game_path = game.split("\t")
        if hashlib.sha256(bundle.read("META-INF/versions/" + game_path)).hexdigest() != game_digest:
            sys.exit(f"{game_path}: SHA-256 differs from the server jar's list")
        for line in bundle.read("META-INF/libraries.list").decode().splitlines():
            digest, coordinates, path = line.split("\t")
            # The natives of other platforms hold no name a Linux launch is asked about, but the
            # server bundler unpacks every one, so they are on the class path all the same.
            data = bundle.read("META-INF/libraries/" + path)
            if hashlib.sha256(data).hexdigest() != digest:
                sys.exit(f"{path}: SHA-256 differs from the server jar's list")
            group = ":".join(coordinates.split(":")[:2])
            names(data, found, "E" if group in EARLY else "L")
            sources.append(f"{coordinates} sha256 {digest}")
    with open(args.client_manifest) as file:
        manifest = json.load(file)
    client = open(args.client_jar, "rb").read()
    if hashlib.sha1(client).hexdigest() != manifest["downloads"]["client"]["sha1"]:
        sys.exit(f"{args.client_jar}: SHA-1 differs from the version manifest's")
    with zipfile.ZipFile(io.BytesIO(client)) as client_zip:
        client_services = [n for n in client_zip.namelist() if n.startswith("META-INF/services/")]
        if client_services:
            sys.exit(f"{args.client_jar}: unexpected META-INF/services/ entries: {client_services}")
    for library in manifest["libraries"]:
        rules = library.get("rules", [])
        if rules and not any(r["action"] == "allow" and r.get("os", {}).get("name") in (None, CLIENT_OS) for r in rules):
            continue
        artifact = library.get("downloads", {}).get("artifact")
        if artifact is None:
            continue
        path = artifact["path"]
        for directory in args.client_libs:
            file = os.path.join(directory, path)
            if not os.path.exists(file):
                file = os.path.join(directory, os.path.basename(path))
            if os.path.exists(file):
                break
        else:
            sys.exit(f"client library not found: {path}")
        data = open(file, "rb").read()
        if hashlib.sha1(data).hexdigest() != artifact["sha1"]:
            sys.exit(f"{file}: SHA-1 differs from the version manifest's")
        names(data, found, "C")
        sources.append(f"client {library['name']} sha1 {artifact['sha1']}")
    for file in args.app:
        data = open(file, "rb").read()
        names(data, found, "A")
        sources.append(f"app {os.path.basename(file)} sha256 {hashlib.sha256(data).hexdigest()}")
        with zipfile.ZipFile(io.BytesIO(data)) as jar:
            nested = any(n.startswith("META-INF/jars/") and n.endswith(".jar") for n in jar.namelist())
        if os.path.basename(file).startswith("fabric-loader-"):
            loader_mods(data, found, sources)
        elif nested:
            sys.exit(f"{file}: nested jars in a launcher jar that is not the loader")

    with open(args.out, "w", newline="\n") as out:
        out.write(
            "# Names only. Written by tools/launch_classpath.py, which says what the letters mean.\n"
            f"# server.jar sha256 {hashlib.sha256(server).hexdigest()}\n"
            f"# server-game.jar sha256 {game_digest}\n"
            f"# client.jar sha256 {hashlib.sha256(client).hexdigest()}\n"
            f"# client os {CLIENT_OS}\n"
        )
        for source in sorted(sources):
            out.write(f"# {source}\n")
        for group, name in sorted(found):
            out.write(f"{group} {name}\n")


if __name__ == "__main__":
    main()
