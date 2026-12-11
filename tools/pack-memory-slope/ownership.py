"""Materialize a diagnostic build under scratch, keeping the normal runtime uninstrumented."""
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DRIVER = Path(__file__).resolve().parent
OUT = ROOT / "scratch/ownership-build"
CRATE = Path("crates/horizon-native-java")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / "Cargo.toml", OUT / "Cargo.toml")
    shutil.copytree(ROOT / "crates/horizon-jvm", OUT / "crates/horizon-jvm", dirs_exist_ok=True)
    shutil.copyfile(ROOT / "Cargo.lock", OUT / "Cargo.lock")
    shutil.copytree(ROOT / CRATE, OUT / CRATE, dirs_exist_ok=True)
    driver = OUT / "tools/pack-memory-slope"
    driver.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(DRIVER / "main.rs", driver / "bench.rs")
    shutil.copyfile(DRIVER / "ownership.rs", OUT / CRATE / "src/pack_ownership.rs")
    with (OUT / CRATE / "src/lib.rs").open("a") as lib:
        lib.write("\npub mod pack_ownership;\n")
    (driver / "main.rs").write_text(
        "#[allow(dead_code)]\nmod bench;\n"
        "fn main() -> Result<(), Box<dyn std::error::Error>> {\n"
        "    bench::measure(horizon_native_java::pack_ownership::finish)\n}\n"
    )


if __name__ == "__main__":
    main()
