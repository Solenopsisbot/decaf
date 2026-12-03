"""Integration regressions. Set DECAF_HOTSPOT_BIN and JAVA_HOME, run in a network namespace."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
import zipfile

HERE = Path(__file__).resolve().parent
JDK = Path(os.environ["JAVA_HOME"]) / "bin"


@unittest.skipUnless(os.environ.get("DECAF_HOTSPOT_BIN"), "needs built decaf-hotspot CLI")
class CliTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        scratch = Path("scratch")
        scratch.mkdir(exist_ok=True)
        cls.tmp = tempfile.TemporaryDirectory(dir=scratch)
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.work = Path(cls.tmp.name).resolve()
        cls.classes = cls.work / "classes"
        cls.classes.mkdir()
        java = HERE.parents[1] / "java/decaf/rt"
        subprocess.run([JDK / "javac", "-d", cls.classes, *[s for s in java.glob("*.java") if s.name != "Driver.java"],
                        HERE / "FixtureDriver.java", HERE / "CacheTrainer.java"], check=True)
        cls.rt = cls.work / "rt.jar"
        subprocess.run([JDK / "jar", "cf", cls.rt, "-C", cls.classes, "."], check=True)
        (cls.work / "facts").touch()

    def shim(self, value):
        path = self.work / "Shim.java"
        path.write_text(f"public class Shim {{public static int value() {{return {value};}}}}")
        subprocess.run([JDK / "javac", "-d", self.work, path], check=True)
        archive = self.work / "shim.jar"
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("Shim.class", (self.work / "Shim.class").read_bytes())
        return archive

    def cli(self, n=0, **env):
        cp = os.pathsep.join(map(str, [self.rt, self.work / "shim.jar"]))
        return subprocess.run([os.environ["DECAF_HOTSPOT_BIN"], "copies", "--cp", cp,
                               "--facts", self.work / "facts", "--n", str(n)],
                              env={**os.environ, **env}, capture_output=True, text=True, timeout=60)

    def test_shutdown(self):
        self.shim(1)
        hook = self.cli(1)
        self.assertEqual(hook.returncode, 0, hook.stderr)
        self.assertIn("hook refusal received", hook.stderr)
        stuck = self.cli(2)
        self.assertEqual(stuck.returncode, 124, stuck.stderr)
        self.assertEqual(json.loads(stuck.stdout)["status"], "ok")

    def test_failed_measurement(self):
        self.shim(1)
        result = self.cli(3)
        self.assertEqual(result.returncode, 1)
        self.assertIn("measurement fixture failed", json.loads(result.stdout)["error"])

    def test_unkeyed_archive(self):
        self.shim(1)
        for opts in ["-Xshare:on -XX:SharedArchiveFile=missing", "-XX:AOTMode=on -XX:AOTCache=missing"]:
            result = self.cli(DECAF_JVM_OPTS=opts)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("ignoring unkeyed", result.stderr)

    def test_implicit_options(self):
        self.shim(1)
        result = self.cli(JAVA_TOOL_OPTIONS="-Duser.language=de", DECAF_ARCHIVE_MODE="cds")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("implicit JVM options present", result.stderr)

    def test_replaced_jar_and_mismatch(self):
        for mode in ("cds", "aot"):
            cache = self.work / mode
            env = dict(DECAF_ARCHIVE_MODE=mode, DECAF_ARCHIVE_DIR=str(cache), DECAF_JVM_PROFILE="lowmem")
            jar = self.shim(1)
            old = jar.stat()
            first = self.cli(**env)
            self.assertEqual(json.loads(first.stdout)["classes_loaded"], 1, first.stderr)
            old_dirs = {p for p in cache.iterdir() if p.is_dir()}
            self.assertEqual(len(old_dirs), 1, first.stderr)
            self.shim(2)
            os.utime(jar, ns=(old.st_atime_ns, old.st_mtime_ns))
            self.assertEqual(jar.stat().st_size, old.st_size)
            second = self.cli(**env)
            self.assertEqual(json.loads(second.stdout)["classes_loaded"], 2, second.stderr)
            new_dir, = {p for p in cache.iterdir() if p.is_dir()} - old_dirs
            marker = new_dir / "sha256"
            correct = marker.read_bytes()
            marker.write_bytes(next(iter(old_dirs)).name.encode() + correct[64:])
            wrong = self.cli(**env)
            self.assertEqual(json.loads(wrong.stdout)["classes_loaded"], 2)
            self.assertIn("replacing archive with invalid key or checksum", wrong.stderr)
            self.assertTrue(marker.read_bytes().startswith(new_dir.name.encode()))
            # Valid integrity metadata around an incompatible file exercises HotSpot's auto fallback.
            data = b"not a HotSpot archive"
            (new_dir / "cache").write_bytes(data)
            (new_dir / "sha256").write_bytes(new_dir.name.encode() + hashlib.sha256(data).digest())
            fallback = self.cli(**env)
            self.assertEqual(fallback.returncode, 0, fallback.stderr)
            self.assertTrue(fallback.stdout.startswith("{"), fallback.stdout + fallback.stderr)
            self.assertEqual(json.loads(fallback.stdout)["classes_loaded"], 2)
