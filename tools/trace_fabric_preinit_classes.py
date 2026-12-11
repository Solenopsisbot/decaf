#!/usr/bin/env python3
"""Realpack-r20: record which classes a real Fabric 26.3 server with Fabric API 0.168.0 has
*initialized* (run `<clinit>` for) on its main thread before Fabric invokes the `main`
entrypoints.

Writes `crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt`, which
`tools/fabric_api_audit.py --preinit` reads: a class on the list has already been
initialized when a Fabric API `onInitialize` runs, so that call never runs its static
initializer, and the audit leaves the initializer out of the call's closure.

Why it is measured, not derived
-------------------------------
Fabric Loader 0.20.1 patches `net.minecraft.server.Main#main` to start mods just before
`Util.startTimerHackThread()`, which is after `Bootstrap.bootStrap()` and
`Bootstrap.validate()` (`EntrypointPatch`: the static call before the `server.properties`
constant). Bootstrap initializes the built-in registries and everything in them. A static
analysis of Bootstrap over-approximates what it initializes; using that to *remove*
initializers from an audited closure would be unsound. The measured list is exact for this
boot, and a mod can only add initializations before the entrypoints, which leaves the list
an under-approximation (the safe direction).

How it is measured
------------------
The server runs under `-Xlog:class+init=info` with fabric-loader on the class path
(`KnotServer`), the vanilla libraries, sponge-mixin and Fabric API as the only mod. The
boundary is the first initialization of a Fabric API `main` entrypoint class: Fabric's
`EntrypointStorage` builds every `main` entrypoint instance before calling any. Only the
`main` thread's initializations count; another thread's would be timing-dependent. The
server then runs to `Done` and is stopped. It runs in a fresh directory, with networking
unshared by the caller (`unshare -rn`).

    unshare -rn python3 tools/trace_fabric_preinit_classes.py \\
        --server-jar <unbundled 26.3 server jar> --fabric-api <fabric-api-0.168.0+26.3.jar> \\
        --libs <dir with fabric-loader 0.20.1, sponge-mixin, ASM and the 26.3 libraries> \\
        --output crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt
"""

from __future__ import annotations

import argparse
import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

INIT = re.compile(r"\[class,init\] \d+ Initializing '([^']+)'.*by thread \"([^\"]*)\"")

# The `main` entrypoint classes Fabric API 0.168.0+26.3 declares (fabric.mod.json of each module).
ENTRYPOINT_CLASSES = {
    "net/fabricmc/fabric/impl/attachment/AttachmentEntrypoint",
    "net/fabricmc/fabric/impl/attachment/sync/AttachmentSync",
    "net/fabricmc/fabric/impl/dimension/DimensionModificationImpl",
    "net/fabricmc/fabric/impl/event/interaction/InteractionEventsRouter",
    "net/fabricmc/fabric/impl/event/lifecycle/LifecycleEventsImpl",
    "net/fabricmc/fabric/impl/lookup/ApiLookupImpl",
    "net/fabricmc/fabric/impl/menu/Networking",
    "net/fabricmc/fabric/impl/networking/CommonPacketsImpl",
    "net/fabricmc/fabric/impl/networking/NetworkingImpl",
    "net/fabricmc/fabric/impl/particle/ExtendedBlockParticleOptionSync",
    "net/fabricmc/fabric/impl/recipe/ingredient/CustomIngredientInit",
    "net/fabricmc/fabric/impl/recipe/ingredient/CustomIngredientSync",
    "net/fabricmc/fabric/impl/recipe/sync/RecipeSyncImpl",
    "net/fabricmc/fabric/impl/registry/sync/FabricRegistryInit",
    "net/fabricmc/fabric/impl/resource/conditions/ResourceConditionsImpl",
    "net/fabricmc/fabric/impl/tag/TagInit",
    "net/fabricmc/fabric/impl/tag/convention/v2/TranslationConventionLogWarnings",
}

SERVER_PROPERTIES = "online-mode=false\nserver-port=25999\nview-distance=2\nsimulation-distance=2\n"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--server-jar", type=Path, required=True)
    ap.add_argument("--fabric-api", type=Path, required=True)
    ap.add_argument("--libs", type=Path, required=True)
    ap.add_argument("--java", default="java")
    ap.add_argument("--output", type=Path, required=True)
    ap.add_argument("--timeout", type=int, default=900)
    a = ap.parse_args()
    libs = sorted(p.resolve() for p in a.libs.rglob("*.jar"))
    runtime = subprocess.run([a.java, "-XshowSettings:properties", "-version"], capture_output=True, text=True)
    jdk = next((l.split(" = ")[1] for l in runtime.stderr.splitlines() if "java.runtime.version" in l), "?")
    with tempfile.TemporaryDirectory(prefix="fabric-preinit-") as scratch:
        run = Path(scratch)
        (run / "mods").mkdir()
        shutil.copy(a.fabric_api, run / "mods" / a.fabric_api.name)
        (run / "eula.txt").write_text("eula=true\n")
        (run / "server.properties").write_text(SERVER_PROPERTIES)
        cmd = [a.java, "-Xmx2G", "-Xlog:class+init=info:stdout:uptime,tags",
               f"-Dfabric.gameJarPath={a.server_jar.resolve()}",
               "-cp", ":".join(map(str, libs)), "net.fabricmc.loader.impl.launch.knot.KnotServer", "nogui"]
        p = subprocess.Popen(cmd, cwd=run, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, errors="replace")
        lines, start, stopping = [], time.monotonic(), False
        for line in p.stdout:
            lines.append(line.rstrip("\n"))
            if not stopping and "Done (" in line:
                p.stdin.write("stop\n")
                p.stdin.flush()
                stopping = True
            if time.monotonic() - start > a.timeout:
                p.kill()
                raise SystemExit(f"server did not finish within {a.timeout}s")
        p.wait()
        if not stopping:
            sys.stderr.write("\n".join(lines[-40:]) + "\n")
            raise SystemExit("server stopped before reaching Done")
    pre, boundary = set(), None
    for line in lines:
        m = INIT.search(line)
        if not m:
            continue
        name, thread = m.groups()
        if name in ENTRYPOINT_CLASSES:
            boundary = name
            break
        # Hidden classes (lambda forms, `$$Lambda/0x...`) have no static initializer of their own.
        if "$$" in name or "/0x" in name:
            continue
        if thread == "main" and (name.startswith("net/minecraft/") or name.startswith("com/mojang/")
                                 or name.startswith("net/fabricmc/fabric/")):
            pre.add(name)
    if boundary is None:
        raise SystemExit("no Fabric API main entrypoint class was initialized")
    header = [
        "# Classes (Minecraft, Mojang, Fabric API) the main thread of a real Fabric 26.3 server has",
        "# initialized before the first Fabric API `main` entrypoint class. Generated by",
        "# tools/trace_fabric_preinit_classes.py (-Xlog:class+init); do not edit by hand.",
        f"# boundary {boundary}",
        f"# input jdk {jdk}",
        f"# input server {a.server_jar.name} sha256:{sha256(a.server_jar)}",
        f"# input fabric-api {a.fabric_api.name} sha256:{sha256(a.fabric_api)}",
    ] + [f"# input library {l.name} sha256:{sha256(l)}" for l in libs]
    a.output.parent.mkdir(parents=True, exist_ok=True)
    a.output.write_text("\n".join(header) + "\n" + "".join(f"{n}\n" for n in sorted(pre)))
    print(f"{len(pre)} classes before {boundary} -> {a.output}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
