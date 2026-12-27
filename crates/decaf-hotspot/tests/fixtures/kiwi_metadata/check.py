"""Compare Kiwi's metadata parser with the same parser under the Decaf bridge.

Run with the pinned jars, classpaths and DECAF_DRIVER set. The parser inputs
stay in a temporary directory. No installed files or saves are changed.
"""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent


def pinned(var, digest):
    path = Path(os.environ[var]).resolve()
    if sha256(path.read_bytes()).hexdigest() != digest:
        raise ValueError(f"Expected pinned input for {var}")
    return path


def run(check):
    kiwi = pinned("DECAF_KIWI_JAR", "b42095806992835b9d2295773abab2eca3a53bfddbb76276c6f0085c4a42ed21")
    snow = pinned("DECAF_SNOW_REAL_MAGIC_JAR", "81168ce3d2f48de2ec78ab862f6ec0118aaeb5ef18cee349444791875a74c177")
    facts = Path(os.environ["DECAF_MODMETA_SHIMS"]).resolve() / "facts.txt"
    cp = os.pathsep.join([os.environ["DECAF_FABRIC_CP"].split(os.pathsep)[0],
                          str(facts.with_name("shims.jar")), os.environ["DECAF_SCAN_LIBS_CP"]])
    libs = os.environ["DECAF_SCAN_LIBS_CP"]

    def invoke(*args):
        return subprocess.run(args, cwd=check, check=True, stdout=subprocess.PIPE,
                              encoding="utf8").stdout

    invoke("javac", "-d", ".", "-cp", cp, HERE / "MetadataProbe.java")
    print(invoke("java", "-Ddecaf.rewrite.cache=off", "-cp", "."+os.pathsep+cp,
                 "decaf.rt.sandbox.MetadataProbe", kiwi, facts), end="")
    invoke("javac", "-d", ".", "-cp", kiwi, HERE / "Mod.java")
    yaml = "snowrealmagic.kiwi.yaml"
    with zipfile.ZipFile(snow) as jar:
        (check / yaml).write_bytes(jar.read(yaml))
    oracle = invoke("java", "-cp", os.pathsep.join([".", str(kiwi), libs]), "fixture.Mod")
    if len(oracle.splitlines()) != 30:
        raise ValueError("Unexpected metadata record count")
    code = (HERE / "Mod.java").read_text()
    (check / "Mod.java").write_text(code.replace('"BEFORE_ORACLE"', json.dumps(oracle)))
    invoke("javac", "-d", ".", "-cp", kiwi, "Mod.java")
    with zipfile.ZipFile(kiwi) as src, zipfile.ZipFile(check / "probe.jar", "w", 8) as dest:
        for name in src.namelist():
            if name == "kiwi.kiwi.yaml" or (name.startswith("snownee/kiwi/") and name.endswith(".class")):
                dest.writestr(name, src.read(name))
        for name in [yaml, "fixture/Mod.class"]:
            dest.write(check / name, name)
        dest.writestr("fabric.mod.json", json.dumps({
            "schemaVersion": 1, "id": "parse-probe", "version": "1",
            "entrypoints": {"main": ["fixture.Mod"]},
        }))
    out = invoke(os.environ["DECAF_DRIVER"], "run", "--kind", "main", "--facts", facts,
                 "--cp", cp, "probe.jar")
    result = json.loads(out.strip().splitlines()[-1])
    if (result["failed"] or result["unknown_host_call_count"] or
            not result["entrypoint_results"][0]["returned"]):
        raise RuntimeError((result["failed"], result["unknown_host_calls"][:8]))
    print("All 30 entries from both jars matched the plain Java run")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        run(Path(folder))
