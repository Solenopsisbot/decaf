"""Build the LastInit probe mod: build_probe.py OUT.jar LOADER.jar MOD_ID... (ids the probe depends on, so Fabric
orders it after all of them)."""
import sys, json, zipfile, subprocess, shutil, tempfile
from pathlib import Path
out, loader, ids = Path(sys.argv[1]), sys.argv[2], sys.argv[3:]
src = Path(__file__).parent / "LastInit.java"
with tempfile.TemporaryDirectory() as t:
    subprocess.run(["javac", "--release", "25", "-cp", loader, "-d", t, str(src)], check=True)
    meta = {"schemaVersion": 1, "id": "zz_lastinit", "version": "1.0.0", "name": "lastinit probe",
            "environment": "server", "entrypoints": {"server": ["probe.LastInit"]}, "depends": {i: "*" for i in ids}}
    with zipfile.ZipFile(out, "w") as z:
        z.writestr("fabric.mod.json", json.dumps(meta))
        z.write(Path(t) / "probe/LastInit.class", "probe/LastInit.class")
