"""Build an isolated, selection-only runtime for the 26.3 tag experiment.

Never edits the source tree, takes a game jar as a build input, or changes the
normal runtime. Abort if the instrumentation sites in the pinned tree change.
"""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
RUNTIME = HERE.parents[1] / "java/decaf/rt"


def instrument(dest, path, insertions):
    source = (RUNTIME / (path + ".java")).read_text()
    for marker, lines in insertions.items():
        if source.count(marker) != 1:
            raise ValueError(f"Unexpected instrumentation site in {path}: {marker!r}")
        indent = marker[:len(marker) - len(marker.lstrip())]
        addition = "".join(indent + line + "\n" for line in lines.splitlines())
        source = source.replace(marker, addition + marker)
    (dest / (Path(path).name + ".java")).write_text(source)


def overlay(dest):
    # Only change selection inputs. Never define, rewrite or cache a target.
    instrument(dest, "mixin/impl/Service", {
        "        URL url = loader.getResource(name.replace": """if (OriginalTags.target(name)) {
    System.err.println("PROBE lookup " + name);
    return OriginalTags.originals.get(name.replace('/', '.')).clone();
}""",
    })
    instrument(dest, "mixin/impl/Configs", {
        "                if (!isGameModClass(target)) return false;": """if (OriginalTags.target(target)) {
    System.err.println("PROBE candidate " + name + " " + target);
    continue;
}""",
    })
    # Keep the production countedHere comparison. Stop both arms before the
    # first target, even if a future launch happens to get a clean selection.
    instrument(dest, "mixin/impl/MixinWeaver", {
        "        long counted = countedHere();\n        try {\n            Service.transformer.transformClassBytes(PROBE":
            """long nativeBefore = Counted.total();
long loadsBefore = Service.owners.countedLoads();
long ownBefore = OWN_COUNTS.get()[0];
System.err.println("PROBE before selection");""",
        "                    int owner = Service.owners.owner(name);": """if (OriginalTags.target(name)) {
    System.err.println("PROBE selected " + mixin.getClassName() + " " + name);
    modTargets.add(name);
    continue;
}""",
        "        // A game library class a left-out mixin targets:": """if (OriginalTags.stop()) {
    failure = "selection only, counted=" + selectionCounted
            + " native=" + (Counted.total() - nativeBefore)
            + " loader=" + (Service.owners.countedLoads() - loadsBefore)
            + " weaver=" + (OWN_COUNTS.get()[0] - ownBefore);
    System.err.println("PROBE stop " + failure);
    throw new Refused(failure);
}""",
        "        OWN_COUNTS.get()[0]++;":
            'if (!started) System.err.println("PROBE counted weave " + name);',
    })
    instrument(dest, "fabric/FabricClassLoader", {
        "            COUNTED_LOADS.get()[0]++;":
            'System.err.println("PROBE counted loader " + name);',
    })


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runtime", type=Path, help="normal rt.jar from this checkout")
    parser.add_argument("libs", type=Path, help="pinned Java dependency directory")
    parser.add_argument("output", type=Path, help="new, disposable probe jar")
    args = parser.parse_args()
    if args.output.exists():
        parser.error("Choose a new output path")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        overlay(root)
        classes = root / "classes"
        classes.mkdir()
        subprocess.run([
            "javac", "--release", "25", "-cp", f"{args.runtime}:{args.libs}/*",
            "-d", classes, *sorted(root.glob("*.java")), HERE / "OriginalTags.java",
        ], check=True)
        result = root / "probe.jar"
        shutil.copyfile(args.runtime, result)
        subprocess.run(["jar", "uf", result, "-C", classes, "."], check=True)
        with result.open("rb") as source, args.output.open("xb") as target:
            shutil.copyfileobj(source, target)


if __name__ == "__main__":
    main()
