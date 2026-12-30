#!/usr/bin/env python3
"""Generate or verify crates/decaf-hotspot/data/server-26.3-classpath.txt.

Reads the 48 declared server/library jars and SHA-256 digests from
crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt, indexes exact package
directories from SHA-256-verified library jars found in --libs-dir (e.g.
scratch/libs, scratch/loader, scratch/gamelibs), references the existing
@server-26.3-entries.txt list for server-26.3.jar (never reading or copying
anything from the game jar), and keeps conservative prefixes for the two
Mojang-only library jars (authlib, jtracy).

Usage:
  python3 tools/generate_server_classpath.py --check --libs-dir scratch/libs --libs-dir scratch/loader
  python3 tools/generate_server_classpath.py --libs-dir scratch/libs --libs-dir scratch/loader
"""

from __future__ import annotations

import argparse
import hashlib
import pathlib
import sys
import zipfile

REPO_ROOT = pathlib.Path(__file__).resolve().parent.parent
PREINIT_FILE = REPO_ROOT / "crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt"
OUTPUT_FILE = REPO_ROOT / "crates/decaf-hotspot/data/server-26.3-classpath.txt"

MOJANG_LIBRARY_PREFIXES: dict[str, list[str]] = {
    "authlib-10.0.77.jar": ["com/mojang/authlib/", "com/mojang/util/"],
    "jtracy-1.14.38.jar": ["com/mojang/jtracy/"],
}

HEADER = """# Declared Minecraft 26.3 + Fabric Loader 0.20.1 server classpath package index.
# Derived directly from the 48 jar names and SHA-256 digests recorded in
# crates/decaf-hotspot/data/fabric-api-preinit-26.3.txt.
# For server-26.3.jar, exact class names live in crates/decaf-hotspot/data/server-26.3-entries.txt.
# For every non-Mojang library jar below, packages were extracted from the exact SHA-256-verified jar.
# For the two Mojang-only library jars (authlib-10.0.77.jar, jtracy-1.14.38.jar), whose jars are not
# fetched or shipped, conservative package prefixes are recorded.
# Format: `jar <name> sha256:<hex>` followed by indented `<pkg>/` lines (or `(entries: server-26.3-entries.txt)`).
"""


def sha256_file(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest()


def parse_preinit_jars(path: pathlib.Path) -> list[tuple[str, str, str]]:
    """Return list of (kind, name, sha256) in declared order from fabric-api-preinit-26.3.txt."""
    jars: list[tuple[str, str, str]] = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        if raw.startswith("# input server ") or raw.startswith("# input library "):
            parts = raw.split()
            kind, name, sha_tok = parts[2], parts[3], parts[4]
            if not sha_tok.startswith("sha256:"):
                raise ValueError(f"malformed sha256 token in {path}: {raw}")
            jars.append((kind, name, sha_tok.removeprefix("sha256:")))
    return jars


def parse_classpath_file(path: pathlib.Path) -> list[tuple[str, str, list[str]]]:
    """Return list of (name, sha256, entries) from server-26.3-classpath.txt."""
    blocks: list[tuple[str, str, list[str]]] = []
    cur: tuple[str, str, list[str]] | None = None
    for raw in path.read_text(encoding="utf-8").splitlines():
        trimmed = raw.strip()
        if not trimmed or trimmed.startswith("#"):
            continue
        if raw.startswith("jar "):
            if cur is not None:
                blocks.append(cur)
            rest = raw.removeprefix("jar ")
            name, sha = rest.split(" sha256:", 1)
            cur = (name, sha, [])
        elif cur is not None:
            cur[2].append(trimmed)
        else:
            raise ValueError(f"unexpected line outside jar block: {raw}")
    if cur is not None:
        blocks.append(cur)
    return blocks


def extract_jar_packages(jar_path: pathlib.Path) -> list[str]:
    """Extract sorted unique package directories containing top-level .class files."""
    pkgs: set[str] = set()
    with zipfile.ZipFile(jar_path, "r") as zf:
        for name in zf.namelist():
            if not name.endswith(".class"):
                continue
            if name.startswith("META-INF/") or name == "module-info.class":
                continue
            slash = name.rfind("/")
            if slash > 0:
                pkgs.add(name[: slash + 1])
    return sorted(pkgs)


def index_local_jars(dirs: list[pathlib.Path]) -> dict[str, pathlib.Path]:
    """Map exact SHA-256 hex -> jar path for all .jar files under dirs."""
    by_sha: dict[str, pathlib.Path] = {}
    for d in dirs:
        if not d.is_dir():
            continue
        for p in sorted(d.rglob("*.jar")):
            if p.is_file():
                digest = sha256_file(p)
                by_sha.setdefault(digest, p)
    return by_sha


def format_blocks(blocks: list[tuple[str, str, list[str]]]) -> str:
    lines = [HEADER.rstrip("\n")]
    for name, sha, entries in blocks:
        lines.append(f"jar {name} sha256:{sha}")
        for entry in entries:
            lines.append(f"  {entry}")
    return "\n".join(lines) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--check",
        action="store_true",
        help="Verify server-26.3-classpath.txt against preinit digests and SHA-256-matched jars.",
    )
    ap.add_argument(
        "--libs-dir",
        type=pathlib.Path,
        action="append",
        default=[],
        help="Directory containing library jars (repeatable; defaults to scratch/{libs,loader,gamelibs}).",
    )
    ap.add_argument(
        "--require-all-jars",
        action="store_true",
        help="Fail if any non-game, non-Mojang-only declared library jar is absent from --libs-dir.",
    )
    ap.add_argument(
        "--preinit",
        type=pathlib.Path,
        default=PREINIT_FILE,
        help="Path to fabric-api-preinit-26.3.txt",
    )
    ap.add_argument(
        "--output",
        type=pathlib.Path,
        default=OUTPUT_FILE,
        help="Path to server-26.3-classpath.txt",
    )
    args = ap.parse_args()

    libs_dirs = args.libs_dir or [
        REPO_ROOT / "scratch/libs",
        REPO_ROOT / "scratch/loader",
        REPO_ROOT / "scratch/gamelibs",
    ]
    declared = parse_preinit_jars(args.preinit)
    existing_blocks = parse_classpath_file(args.output) if args.output.is_file() else []
    existing_by_key = {(n, s): entries for n, s, entries in existing_blocks}
    local_by_sha = index_local_jars(libs_dirs)

    errors: list[str] = []
    verified_jars = 0
    missing_jars: list[str] = []
    new_blocks: list[tuple[str, str, list[str]]] = []

    for kind, name, sha in declared:
        if kind == "server":
            expected = ["@server-26.3-entries.txt"]
            if args.check and existing_by_key.get((name, sha)) != expected:
                errors.append(f"{name}: expected {expected}, got {existing_by_key.get((name, sha))}")
            new_blocks.append((name, sha, expected))
            continue

        if name in MOJANG_LIBRARY_PREFIXES:
            expected = [f"prefix {p}" for p in MOJANG_LIBRARY_PREFIXES[name]]
            if args.check and existing_by_key.get((name, sha)) != expected:
                errors.append(f"{name}: expected {expected}, got {existing_by_key.get((name, sha))}")
            new_blocks.append((name, sha, expected))
            continue

        jar_path = local_by_sha.get(sha)
        if jar_path is not None:
            pkgs = extract_jar_packages(jar_path)
            verified_jars += 1
            if args.check:
                recorded = existing_by_key.get((name, sha))
                if recorded != pkgs:
                    missing = sorted(set(pkgs) - set(recorded or []))
                    extra = sorted(set(recorded or []) - set(pkgs))
                    errors.append(
                        f"{name} ({jar_path}): package mismatch (missing={missing[:5]}, extra={extra[:5]})"
                    )
            new_blocks.append((name, sha, pkgs))
        else:
            missing_jars.append(name)
            if (name, sha) in existing_by_key:
                new_blocks.append((name, sha, existing_by_key[(name, sha)]))
            else:
                errors.append(f"{name}: missing locally and absent from {args.output}")

    if args.check:
        declared_keys = [(n, s) for _, n, s in declared]
        existing_keys = [(n, s) for n, s, _ in existing_blocks]
        if existing_keys != declared_keys:
            errors.append(
                f"jar header list/order mismatch: {len(existing_keys)} recorded vs {len(declared_keys)} declared"
            )
        if args.require_all_jars and missing_jars:
            errors.append(f"missing {len(missing_jars)} declared library jars: {', '.join(missing_jars[:10])}")
        if errors:
            for err in errors:
                print(f"ERROR: {err}", file=sys.stderr)
            return 1
        total_pkg_lines = sum(
            1
            for _, _, entries in existing_blocks
            for e in entries
            if not e.startswith("@") and not e.startswith("prefix ")
        )
        print(
            f"OK: {len(existing_blocks)} declared jars match {args.preinit.name}; "
            f"{verified_jars} library jars SHA-256-verified against {total_pkg_lines} package lines "
            f"({len(missing_jars)} non-fetched jars preserved)"
        )
        return 0

    if args.require_all_jars and missing_jars:
        print(
            f"ERROR: missing {len(missing_jars)} declared library jars: {', '.join(missing_jars[:10])}",
            file=sys.stderr,
        )
        return 1
    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    rendered = format_blocks(new_blocks)
    args.output.write_text(rendered, encoding="utf-8")
    print(
        f"Wrote {args.output} ({len(new_blocks)} jars, {verified_jars} updated from SHA-256-verified jars, "
        f"{len(missing_jars)} preserved)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
