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

For every jar: each directory path (with its trailing slash), and each file at the root or below
META-INF/ by its full name. A file anywhere else is "possibly present" when its directory is listed.

    launch_classpath.py --server server.jar --client-manifest manifest.json \
        --client-libs DIR [DIR..] --app fabric-loader-0.20.1.jar asm*.jar sponge-mixin*.jar \
        --out ../data/launch-26.3-classpath.txt

Each server library is checked against the SHA-256 the server jar lists for it, and each client
library against the SHA-1 the version manifest lists.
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


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--server", required=True)
    parser.add_argument("--client-manifest", required=True)
    parser.add_argument("--client-libs", nargs="+", required=True)
    parser.add_argument("--app", nargs="+", required=True)
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    found = set()
    sources = []

    server = open(args.server, "rb").read()
    with zipfile.ZipFile(io.BytesIO(server)) as bundle:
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
        # Fabric Loader's own nested MixinExtras is a mod of the launch.
    with open(args.client_manifest) as file:
        manifest = json.load(file)
    for library in manifest["libraries"]:
        rules = library.get("rules", [])
        if rules and not any(r["action"] == "allow" and r.get("os", {}).get("name") in (None, "linux") for r in rules):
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
            for nested in jar.namelist():
                if nested.startswith("META-INF/jars/") and nested.endswith(".jar"):
                    names(jar.read(nested), found, "L")
                    sources.append(f"nested {os.path.basename(nested)}")

    with open(args.out, "w", newline="\n") as out:
        out.write(
            "# Names only. Written by tools/launch_classpath.py, which says what the letters mean.\n"
            f"# server.jar sha256 {hashlib.sha256(server).hexdigest()}\n"
        )
        for source in sorted(sources):
            out.write(f"# {source}\n")
        for group, name in sorted(found):
            out.write(f"{group} {name}\n")


if __name__ == "__main__":
    main()
