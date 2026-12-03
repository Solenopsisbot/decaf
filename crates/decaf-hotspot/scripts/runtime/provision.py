#!/usr/bin/env python3
"""Resolve a pinned linked VM under GAME_DATA/decaf/runtimes, or signal interpreter fallback."""
import argparse
import hashlib
import http.client
import os
from pathlib import Path
import platform
import subprocess
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

# Adoptium release asset digests and byte counts for Temurin 25.0.5+8.
RELEASE = "https://github.com/adoptium/temurin25-binaries/releases/download/jdk-25.0.5%2B8/"
ASSETS = {
    ("Linux", "x86_64"): ("OpenJDK25U-jdk_x64_linux_hotspot_25.0.5_8.tar.gz", 141341188,
                          "68982529869257d0ee6b824ec5aa270ff8b118bb438670da0b97ebdab178d7fb"),
    ("Windows", "AMD64"): ("OpenJDK25U-jdk_x64_windows_hotspot_25.0.5_8.zip", 141285173,
                           "636bdc13dc649ddc7d5921c5c7d23cca6e44fd19d662b45cc9c02135a6c96c42"),
    ("Darwin", "arm64"): ("OpenJDK25U-jdk_aarch64_mac_hotspot_25.0.5_8.tar.gz", 136446056,
                          "36dc14d797aaff6d89aab302cd053fdba6207dfdcf772052fa7b023a94b0e857"),
}


def verified_download(asset, archive):
    name, size, digest = asset
    h = hashlib.sha256()
    count = 0
    with urllib.request.urlopen(RELEASE + name, timeout=60) as src, archive.open("xb") as dst:
        while block := src.read(1024 * 1024):
            count += len(block)
            if count > size:
                raise ValueError("Temurin archive exceeded pinned byte count")
            h.update(block)
            dst.write(block)
    if count != size or h.hexdigest() != digest:
        raise ValueError("Temurin archive failed size/SHA-256 verification")


def provision(data, offline):
    target = platform.system(), platform.machine()
    if target not in ASSETS:
        raise ValueError(f"no Temurin pin for {target}")
    asset = ASSETS[target]
    modules = Path(__file__).with_name("modules.txt").read_text().split()
    spec = asset[2] + ":" + ",".join(modules)
    root = data.resolve() / "decaf" / "runtimes"
    image = root / ("temurin-25.0.5+8-" + hashlib.sha256(spec.encode()).hexdigest()[:16])
    vm_lib = {"Linux": "lib/server/libjvm.so", "Darwin": "lib/server/libjvm.dylib",
              "Windows": "bin/server/jvm.dll"}[target[0]]

    def installed():
        return ((image / vm_lib).is_file() and (image / "lib/modules").is_file()
                and (image / "decaf.spec").is_file() and (image / "decaf.spec").read_text() == spec)

    if installed():
        return image
    if offline:
        raise ValueError("offline and no completed pinned image is installed")
    if image.exists():
        raise ValueError(f"incomplete runtime at {image}")
    root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        work = Path(tmp)
        archive = work / asset[0]
        verified_download(asset, archive)
        if archive.suffix == ".zip":
            with zipfile.ZipFile(archive) as z:
                z.extractall(work)
        else:
            with tarfile.open(archive) as tar:
                tar.extractall(work, filter="data")
        suffix = ".exe" if target[0] == "Windows" else ""
        jlink, = work.glob("**/bin/jlink" + suffix)
        staged = work / "image"
        subprocess.run([jlink, "--add-modules", ",".join(modules), "--strip-debug",
                        "--compress=zip-9", "--no-header-files", "--no-man-pages",
                        "--output", staged], stdin=subprocess.DEVNULL, stdout=sys.stderr, check=True)
        subprocess.run([staged / "bin" / ("java" + suffix), "-version"], check=True)
        if not (staged / vm_lib).is_file():
            raise ValueError("jlink image has no server VM")
        (staged / "decaf.spec").write_text(spec)
        try:
            staged.rename(image)
        except OSError:
            if not installed():  # Another game process may have won publication.
                raise
    return image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("game_data", type=Path)
    parser.add_argument("--offline", action="store_true", help="never attempt a download")
    args = parser.parse_args()
    try:
        image = provision(args.game_data, args.offline or os.environ.get("DECAF_OFFLINE") == "1")
    except (OSError, ValueError, EOFError, http.client.HTTPException, tarfile.TarError,
            zipfile.BadZipFile, subprocess.SubprocessError) as e:
        print(f"Use Decaf interpreter: {e}", file=sys.stderr)
        return 3
    print(image)
    return 0


if __name__ == "__main__":
    sys.exit(main())
