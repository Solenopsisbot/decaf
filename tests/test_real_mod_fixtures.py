"""Build and exercise the committed source-only real-mod corpus fixtures."""

from __future__ import annotations

import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from tools import real_mod_corpus


ROOT = Path(__file__).resolve().parents[1]
BUILDER = ROOT / "tools" / "real_mod_fixtures" / "build.py"

# Real sponge-mixin's `@Mixin` is CLASS-retention; keep this separately compiled fixture
# focused on proving discovery through the annotation's class bytes.
CLASS_RETENTION_SOURCES = {
    "org/spongepowered/asm/mixin/Mixin.java": (
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; "
        "@Retention(RetentionPolicy.CLASS) @Target(ElementType.TYPE) "
        "public @interface Mixin { Class<?>[] value() default {}; }"
    ),
    "org/spongepowered/asm/mixin/injection/At.java": (
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; "
        "@Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) "
        "public @interface At { String value(); }"
    ),
    "org/spongepowered/asm/mixin/injection/Inject.java": (
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; "
        "@Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) "
        "public @interface Inject { String method(); At at(); }"
    ),
    "demo/cr/Target.java": "package demo.cr; public class Target { public void tick() {} }",
    # The mixin has a package of its own: real Fabric refuses to load any other class
    # (here the target) in a Mixin config's package.
    "demo/cr/mixin/ClassRetentionMixin.java": (
        "package demo.cr.mixin; import demo.cr.Target; import org.spongepowered.asm.mixin.Mixin; "
        "import org.spongepowered.asm.mixin.injection.*; "
        "@Mixin(Target.class) public class ClassRetentionMixin { "
        "@Inject(method=\"tick\", at=@At(\"HEAD\")) private void head() {} }"
    ),
}


# The interpreter's refusal of a pack with Mixin (`MixinRefusal`'s message), up to the jar.
MIXIN_REFUSAL = "the interpreter cannot apply Mixin, so it runs no pack with any: "


class RealModFixtureTest(unittest.TestCase):
    def setUp(self) -> None:
        if shutil.which("javac") is None:
            self.skipTest("javac is unavailable")
        if shutil.which("jar") is None:
            self.skipTest("jar is unavailable")
        self.temp = tempfile.TemporaryDirectory(prefix="horizon-real-fixtures-test-")
        self.addCleanup(self.temp.cleanup)
        self.output = Path(self.temp.name) / "jars"
        result = subprocess.run(
            ["python3", str(BUILDER), "--output", str(self.output)],
            cwd=ROOT,
            text=True,
            capture_output=True,
            check=True,
        )
        self.assertTrue((self.output / "manifest.json").is_file(), result.stdout + result.stderr)
        self.manifest = json.loads((self.output / "manifest.json").read_text())
        self.fabric_root = Path(self.temp.name) / "fabric"
        self.neo_root = Path(self.temp.name) / "neo"
        self.fabric_root.mkdir()
        self.neo_root.mkdir()
        for name in ("fabric-fixture.jar", "fabric-plain-fixture.jar"):
            shutil.copy2(self.output / name, self.fabric_root / name)
        for name in ("neoforge-fixture.jar", "forge-fixture.jar"):
            shutil.copy2(self.output / name, self.neo_root / name)

    def corpus(self, *roots: str, server: Path | None = None) -> dict:
        argv = ["--bin-dir", str(self.bin_dir), "--timeout", "30", "--json"]
        for flag in roots:
            argv.extend([flag, str(self.fabric_root if flag == "--fabric-jars" else self.neo_root)])
        if server is not None:
            argv.extend(["--server", str(server)])
        args = real_mod_corpus.parse_args(argv)
        args.fabric_jars = [self.fabric_root] if "--fabric-jars" in roots else []
        args.neoforge_jars = [self.neo_root] if "--neoforge-jars" in roots else []
        args.bin_dir = self.bin_dir
        args.server = server
        return real_mod_corpus.build_report(args)

    @property
    def bin_dir(self) -> Path:
        for name in ("fast", "debug"):
            path = ROOT / "target" / name
            if (path / "horizon-native-java").is_file():
                return path
        return ROOT / "target" / "debug"

    def require_probes(self) -> None:
        """The corpus builds both probes up front; without them a Fabric jar is only metadata-only."""
        missing = [tool for tool in ("horizon-native-java", "horizon-jvm")
                   if not (self.bin_dir / tool).is_file()]
        if missing:
            self.skipTest(f"not built in {self.bin_dir.relative_to(ROOT)}: {', '.join(missing)}")

    def class_retention_jar(self) -> Path:
        """Compile a jar whose `@Mixin` annotation has CLASS retention, as sponge-mixin's does."""
        work = Path(self.temp.name) / "class-retention"
        source, classes = work / "src", work / "classes"
        classes.mkdir(parents=True)
        paths = []
        for name, body in CLASS_RETENTION_SOURCES.items():
            path = source / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body, encoding="utf-8")
            paths.append(path)
        subprocess.run(
            ["javac", "-source", "8", "-target", "8", "-d", str(classes), *map(str, paths)],
            check=True,
            text=True,
            capture_output=True,
        )
        (classes / "fabric.mod.json").write_text(json.dumps({
            "schemaVersion": 1,
            "id": "class_retention_fixture",
            "version": "1.0",
            "entrypoints": {},
            "mixins": ["cr.mixins.json"],
        }))
        (classes / "cr.mixins.json").write_text(json.dumps({
            "required": True,
            "package": "demo.cr.mixin",
            "compatibilityLevel": "JAVA_8",
            "mixins": ["ClassRetentionMixin"],
        }))
        jar = work / "class-retention-fixture.jar"
        subprocess.run(
            ["jar", "--create", "--file", str(jar), "-C", str(classes), "."],
            check=True,
            text=True,
            capture_output=True,
        )
        return jar

    def test_class_retention_mixin_reports_a_plan(self) -> None:
        self.require_probes()
        probe = self.bin_dir / "horizon-native-java"
        jar = self.class_retention_jar()
        result = subprocess.run(
            [str(probe), "--mixin-plans", str(jar)],
            check=True,
            text=True,
            capture_output=True,
            timeout=120,
        )
        payload = json.loads(result.stdout.splitlines()[-1])
        self.assertEqual(payload["status"], "ok")
        self.assertEqual(len(payload["plans"]), 1)
        self.assertEqual(payload["targets"], ["demo/cr/Target#tick"])
        self.assertEqual(payload["plans"][0]["callback"], "demo/cr/mixin/ClassRetentionMixin#head")
        # The interpreter runs no pack with Mixin (`crates/horizon-native-java/src/
        # pack_mixins.rs`), so the corpus's main probe stops at load, before it looks for an
        # entrypoint, and the row says why; the plan above is still discovered.
        shutil.copy2(jar, self.fabric_root / jar.name)
        rows = {row["file"]: row for row in self.corpus("--fabric-jars")["jars"]}
        row = rows[jar.name]
        self.assertEqual(row["verdict"], "unsupported")
        # `jar --create` stores `cr.mixins.json` before `fabric.mod.json`, so the config itself
        # is the first trigger found.
        self.assertEqual(
            row["reason"],
            f"cannot load jar: {MIXIN_REFUSAL}{jar.name}: "
            'resource cr.mixins.json is a Mixin config ("package" with "mixins", "client" or "server")',
        )

    def test_manifest_is_deterministic_and_fabric_nested_probe_is_folded(self) -> None:
        self.require_probes()
        self.assertEqual(
            set(self.manifest),
            {"fabric-fixture.jar", "fabric-plain-fixture.jar", "forge-fixture.jar", "neoforge-fixture.jar"},
        )
        report = self.corpus("--fabric-jars")
        self.assertEqual(report["counts"]["total"], 2)
        rows = {row["file"]: row for row in report["jars"]}
        # The Mixin-free twin runs on the interpreter.
        plain = rows["fabric-plain-fixture.jar"]
        self.assertEqual(plain["loader"], "fabric")
        self.assertEqual(plain["verdict"], "ok", plain["reason"])
        self.assertEqual(len(plain["nested"]), 1)
        self.assertEqual(plain["nested"][0]["name"], "META-INF/jars/nested.jar")
        self.assertGreaterEqual(plain["entrypoints"], 1)
        # The fixture with Mixin is refused whole, naming the first trigger in entry order (its
        # mixin class sorts before `fabric.mod.json`). Its nested jar (Mixin-free) is still
        # probed on its own and folded into the reason, but the outer jar declares an
        # entrypoint, so the row stays refused.
        mixin = rows["fabric-fixture.jar"]
        self.assertEqual(mixin["loader"], "fabric")
        self.assertEqual(mixin["verdict"], "unsupported")
        self.assertEqual(
            mixin["reason"],
            f"cannot load jar: {MIXIN_REFUSAL}fabric-fixture.jar: "
            "class demo/fabric/mixin/FixtureMixin references Mixin (org/spongepowered/asm/mixin/); "
            "nested: 1 nested jar(s): 1 ok; 0 skipped",
        )
        self.assertEqual(len(mixin["nested"]), 1)
        self.assertEqual(mixin["nested"][0]["name"], "META-INF/jars/nested.jar")

    def test_neoforge_and_legacy_forge_metadata_only_without_server(self) -> None:
        report = self.corpus("--neoforge-jars")
        self.assertEqual(report["counts"]["metadata-only"], 2)
        for row in report["jars"]:
            self.assertEqual(row["loader"], "neoforge")
            self.assertEqual(row["verdict"], "metadata-only")
            self.assertIn("NeoForge server not supplied", row["reason"])

    def test_neoforge_path_runs_when_local_server_is_available(self) -> None:
        server = Path.home() / "horizon-corpus" / "nf263"
        if not (server / "libraries").is_dir():
            self.skipTest("no local NeoForge server install")
        self.require_probes()
        report = self.corpus("--neoforge-jars", server=server)
        rows = {row["file"]: row for row in report["jars"]}
        self.assertIn(rows["neoforge-fixture.jar"]["verdict"], {"ok", "fallback", "unsupported"})
        self.assertTrue(rows["neoforge-fixture.jar"]["probes"])


    def test_native_probe_json_is_repeatable_for_one_jar(self) -> None:
        """The same binary and jar produce byte-identical census JSON from a real run.

        The jar is the Mixin-free fixture, which the interpreter runs (`fabric-fixture.jar` it
        refuses at load); the run must succeed, so this compares two executions.
        """
        probe = self.bin_dir / "horizon-native-java"
        if not probe.is_file():
            self.skipTest(f"native probe not built in {self.bin_dir.relative_to(ROOT)}")
        jar = self.output / "fabric-plain-fixture.jar"


        def run() -> str:
            result = subprocess.run(
                [str(probe), "--json", "--game-version", "26.3", str(jar), "main"],
                text=True,
                capture_output=True,
                check=True,
                timeout=120,
            )
            payload = result.stdout.strip().splitlines()[-1]
            self.assertEqual(json.loads(payload)["status"], "ok", payload)
            return payload

        first = run()
        second = run()
        self.assertEqual(first, second)


if __name__ == "__main__":
    unittest.main()
