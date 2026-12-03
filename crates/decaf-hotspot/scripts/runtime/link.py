#!/usr/bin/env python3
"""Build a JDK 25 classpath runtime from the selected mod, shim, runtime and library jars."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from zipfile import ZipFile


def classpath_views(inputs, directory):
    """jdeps must see nested archives and the unnamed-module view used by the mod loader."""
    pending = list(inputs)
    seen = set()
    views = []
    while pending:
        path = pending.pop()
        with path.open("rb") as src:
            digest = hashlib.file_digest(src, "sha256").hexdigest()
        if digest in seen:
            continue
        seen.add(digest)
        view = directory / f"view{len(seen)}.jar"
        has_classes = False
        with ZipFile(path) as src, ZipFile(view, "w") as dst:
            for i, member in enumerate(src.infolist()):
                name = member.filename
                if name.endswith(".jar"):
                    nested = directory / f"nested{len(seen)}-{i}.jar"
                    with nested.open("wb") as out, src.open(member) as data:
                        shutil.copyfileobj(data, out)
                    pending.append(nested)
                elif name.endswith(".class") and name.rsplit("/", 1)[-1] != "module-info.class":
                    dst.writestr(name, src.read(member))
                    has_classes = True
                elif name.upper() == "META-INF/MANIFEST.MF":
                    dst.writestr(name, src.read(member))
        if has_classes:
            views.append(view)
    return views, len(seen)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for the image")
    parser.add_argument("jars", nargs="+", type=Path)
    parser.add_argument("--add-module", action="append", default=[],
                        help="additional module reached reflectively or by service lookup")
    args = parser.parse_args()
    bin_dir = Path(os.environ["JAVA_HOME"]) / "bin"
    modules = subprocess.check_output([bin_dir / "java", "--list-modules"], text=True)
    system = {row.split("@")[0] for row in modules.splitlines()}
    args.output.parent.mkdir(parents=True, exist_ok=True)
    if args.output.exists():
        parser.error(f"image destination already exists: {args.output}")
    with tempfile.TemporaryDirectory(dir=args.output.parent) as work:
        views, unique = classpath_views(args.jars, Path(work))
        if not views:
            parser.error("no class files in the supplied archives")
        summary = subprocess.check_output(
            [bin_dir / "jdeps", "--multi-release", "25", "-s", *views], text=True)
        targets = {row.split(" -> ", 1)[1].strip() for row in summary.splitlines() if " -> " in row}
        # jar: FileSystemProvider is service-loaded, so jdeps cannot see the implementation.
        roots = sorted((targets & system) | {"java.base", "jdk.zipfs"} | set(args.add_module))
        print(f"{len(args.jars)} input jars, {unique} unique jars including nested archives", flush=True)
        print("jdeps system modules:", ", ".join(sorted(targets & system)), flush=True)
        print("Unresolved external references:", "yes" if "not found" in targets else "no", flush=True)
        staged = Path(work) / "image"
        subprocess.run([bin_dir / "jlink", "--add-modules", ",".join(roots), "--strip-debug",
                        "--compress=zip-9", "--no-header-files", "--no-man-pages",
                        "--output", staged], check=True)
        staged.rename(args.output)
    subprocess.run([args.output.resolve() / "bin/java", "--list-modules"], check=True)
    size = sum(p.stat().st_size for p in args.output.rglob("*") if p.is_file() and not p.is_symlink())
    print(f"Image: {size} regular-file bytes ({size / 2**20:.2f} MiB)")


if __name__ == "__main__":
    main()
