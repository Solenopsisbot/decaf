#!/usr/bin/env python3
"""Resolve a pinned linked VM under GAME_DATA/decaf/runtimes, or signal interpreter fallback."""
from contextlib import contextmanager
import argparse
import hashlib
import http.client
import json
import stat
from image import link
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


JMODS = {
    ("Linux", "x86_64"): ("OpenJDK25U-jmods_x64_linux_hotspot_25.0.5_8.tar.gz", 86836880,
                          "7f29246c5da4e4b0b0737f22001c6369dfb6913630bea2c3f49127ce53c98a0c"),
    ("Windows", "AMD64"): ("OpenJDK25U-jmods_x64_windows_hotspot_25.0.5_8.zip", 83521563,
                           "09a8df20d57da0f4807e219798f0e76c0a24c70dc23595115f8cf26c53fd2727"),
    ("Darwin", "arm64"): ("OpenJDK25U-jmods_aarch64_mac_hotspot_25.0.5_8.tar.gz", 81344251,
                          "7a6f29625e7df123f33ad8b0d2253fc2d786bad74fe34c1f36346ee676abed53"),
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


def unpack(asset, work):
    archive = work / asset[0]
    verified_download(asset, archive)
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as z:
            z.extractall(work)
    else:
        with tarfile.open(archive) as tar:
            tar.extractall(work, filter="data")


MARKER = "decaf.spec"
BUILD = "25.0.5+8"


def image_digest(image):
    digest = hashlib.sha256()
    for path in sorted(image.rglob("*")):
        rel = path.relative_to(image).as_posix()
        if rel == MARKER:
            continue
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            path.resolve(strict=True).relative_to(image.resolve())
            value = os.readlink(path)
        elif stat.S_ISDIR(mode):
            value = ""
        elif stat.S_ISREG(mode):
            with path.open("rb") as file:
                value = hashlib.file_digest(file, "sha256").hexdigest()
        else:
            raise ValueError(f"unexpected file type in image: {rel}")
        digest.update(json.dumps([rel, mode, value]).encode() + b"\n")
    return digest.hexdigest()


def installation_marker(image, spec):
    return json.dumps([spec, BUILD, image_digest(image)])


def pinned_release(image):
    fields = (image / "release").read_text().splitlines()
    return ('JAVA_VERSION="25.0.5"' in fields and 'JAVA_RUNTIME_VERSION="25.0.5+8-LTS"' in fields)


def validate(image, spec, vm_lib):
    try:
        marker = image / MARKER
        return (not image.is_symlink() and not marker.is_symlink() and
                (image / vm_lib).is_file() and (image / "lib/modules").is_file() and
                pinned_release(image) and
                marker.read_text() == installation_marker(image, spec))
    except (OSError, ValueError, RuntimeError):
        return False


@contextmanager
def publication_lock(root):
    # A permanent lock file serializes publishers through the two renames used for repair.
    # The OS releases the lock when a publisher dies.
    with (root / ".publish.lock").open("a+b") as lock:
        if os.name == "nt":
            import msvcrt
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_LOCK, 1)
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def provision(data, offline):
    target = platform.system(), platform.machine()
    if target not in ASSETS:
        raise ValueError(f"no Temurin pin for {target}")
    asset = ASSETS[target]
    spec = asset[2] + JMODS[target][2] + ":all-system-modules-v1"
    root = data.resolve() / "decaf" / "runtimes"
    image = root / ("temurin-25.0.5+8-" + hashlib.sha256(spec.encode()).hexdigest()[:16])
    vm_lib = {"Linux": "lib/server/libjvm.so", "Darwin": "lib/server/libjvm.dylib",
              "Windows": "bin/server/jvm.dll"}[target[0]]

    if image.exists() and validate(image, spec, vm_lib):
        return image
    if offline:
        raise ValueError("offline and no completed pinned image is installed")
    root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        work = Path(tmp)
        unpack(asset, work)
        unpack(JMODS[target], work)
        suffix = ".exe" if target[0] == "Windows" else ""
        jlink, = work.glob("**/bin/jlink" + suffix)
        staged = work / "image"
        base, = work.rglob("java.base.jmod")
        link(jlink.parent.parent, staged, module_path=base.parent)
        version = subprocess.check_output([staged / "bin" / ("java" + suffix), "-version"],
                                          stderr=subprocess.STDOUT, text=True)
        if "(build 25.0.5+8-LTS)" not in version:
            raise ValueError(f"unexpected runtime build: {version}")
        # jlink only emits JAVA_VERSION and MODULES. Record the build verified above.
        with (staged / "release").open("a") as release:
            release.write('\nJAVA_RUNTIME_VERSION="25.0.5+8-LTS"\n')
        (staged / MARKER).write_text(installation_marker(staged, spec))
        if not validate(staged, spec, vm_lib):
            raise ValueError("invalid linked image")
        with publication_lock(root):
            if validate(image, spec, vm_lib):
                return image
            old = work / "invalid-image"
            replaced = os.path.lexists(image)
            if replaced:
                image.rename(old)
            try:
                staged.rename(image)
            except OSError:
                if replaced:
                    old.rename(image)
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
