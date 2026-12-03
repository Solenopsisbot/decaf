"""A classpath application can enumerate even unresolved system modules and service providers."""
from pathlib import Path
import subprocess
import sys
import os


def link(jdk, output, extra=(), module_path=None):
    java = Path(jdk) / "bin/java"
    modules = subprocess.check_output([java, "--list-modules"], text=True)
    roots = {line.partition("@")[0] for line in modules.splitlines()}
    module_path = Path(module_path or os.environ.get("DECAF_JMOD_PATH", Path(jdk) / "jmods"))
    if not (module_path / "java.base.jmod").is_file():
        raise ValueError("set DECAF_JMOD_PATH to the matching Temurin jmods directory")
    subprocess.run([java.with_name("jlink"), "--module-path", module_path, "--add-modules", ",".join(sorted(roots | set(extra))),
                    "--compress=zip-9", "--no-header-files", "--no-man-pages",
                    "--output", output], check=True, stdout=sys.stderr)
