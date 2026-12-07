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
        # Compile the runtime the way scripts/build.sh does: every source of the packages the CLI
        # loads, not only those another class names. The top-level classes import
        # decaf.rt.sandbox, and the sandbox reads VfsCalls.class as a resource, so both packages
        # go in whole (minus fixtures). -sourcepath resolves anything else they reach. The loader
        # packages (fabric, neoforge, mixin) and the Mixin jars they compile against stay out:
        # the `copies` command never loads them. FixtureDriver is given explicitly, so it, not
        # java/decaf/rt/Driver.java, is the decaf.rt.Driver the CLI finds.
        java = HERE.parents[1] / "java"
        rt = [s for package in ("decaf/rt", "decaf/rt/sandbox") for s in (java / package).glob("*.java")
              if s.name != "Driver.java"]
        subprocess.run([JDK / "javac", "--release", "25", "-d", cls.classes, "-sourcepath", java, *rt,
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

    def args(self, n=0):
        cp = os.pathsep.join(map(str, [self.rt, self.work / "shim.jar"]))
        return [os.environ["DECAF_HOTSPOT_BIN"], "copies", "--cp", cp,
                "--facts", self.work / "facts", "--n", str(n)]

    def cli(self, n=0, *extra, **env):
        return subprocess.run([*self.args(n), *extra],
                              env={**os.environ, **env}, capture_output=True, text=True, timeout=60)

    def test_shutdown(self):
        self.shim(1)
        report = self.work / "hook.json"
        hook = self.cli(1, "--report-file", report)
        self.assertEqual(json.loads(report.read_text())["status"], "ok")
        self.assertIn("stdout from shutdown hook", hook.stdout)
        self.assertEqual(hook.returncode, 0, hook.stderr)
        self.assertIn("hook refusal received", hook.stderr)
        stuck = self.cli(2)
        self.assertEqual(stuck.returncode, 124, stuck.stderr)
        self.assertEqual(json.loads(stuck.stdout)["status"], "ok")

    @unittest.skipUnless(os.name == "posix", "POSIX pipes")
    def test_shutdown_with_unwritable_stderr(self):
        self.shim(1)
        for full in [True, False]:
            with self.subTest(full=full):
                read_fd, write_fd = os.pipe()
                try:
                    if full:
                        os.set_blocking(write_fd, False)
                        with self.assertRaises(BlockingIOError):
                            while True:
                                os.write(write_fd, b"x" * 4096)
                        # The timeout diagnostic would fit in a partial page.
                        with self.assertRaises(BlockingIOError):
                            while True:
                                os.write(write_fd, b"x")
                        os.set_blocking(write_fd, True)
                    else:
                        os.close(read_fd)  # No reader: writes get EPIPE.
                    result = subprocess.run(self.args(2), stdout=subprocess.PIPE,
                                            stderr=write_fd, timeout=8)
                    self.assertEqual(result.returncode, 124)
                    self.assertEqual(json.loads(result.stdout)["status"], "ok")
                finally:
                    if full:
                        os.close(read_fd)
                    os.close(write_fd)

        # Also exercise an absent fd 2 (EBADF), in addition to a closed pipe reader.
        result = subprocess.run(self.args(2), preexec_fn=lambda: os.close(2),
                                stdout=subprocess.PIPE, timeout=8)
        self.assertEqual(result.returncode, 124)
        self.assertEqual(json.loads(result.stdout)["status"], "ok")

    def test_cached_refusal(self):
        jar = self.shim(1)
        env = dict(DECAF_ARCHIVE_MODE="cds", DECAF_ARCHIVE_DIR=str(self.work / "refused"))
        with zipfile.ZipFile(jar, "a") as z:
            z.writestr("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\nClass-Path: dep.jar\n\n")
        first = self.cli(**env)
        self.assertIn("without application archive: jar declares", first.stderr)
        again = self.cli(**env)
        self.assertIn("cached refusal", again.stderr)
        self.assertEqual(json.loads(again.stdout)["classes_loaded"], 1)
        self.shim(2)
        changed = self.cli(**env)
        self.assertIn("requesting cds archive", changed.stderr)
        self.assertEqual(json.loads(changed.stdout)["classes_loaded"], 2)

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
        # `selective` trains at the first launch's exit, so its archive exists after that launch,
        # as the others' do after theirs; a replaced jar is another key and trains another archive.
        for mode in ("cds", "aot", "selective"):
            cache = self.work / mode
            env = dict(DECAF_ARCHIVE_MODE=mode, DECAF_ARCHIVE_DIR=str(cache), DECAF_JVM_PROFILE="lowmem")
            jar = self.shim(1)
            old = jar.stat()
            first = self.cli(**env)
            self.assertEqual(json.loads(first.stdout)["classes_loaded"], 1, first.stderr)
            old_dirs = {p for p in cache.iterdir() if (p / "cache").is_file()}
            self.assertEqual(len(old_dirs), 1, first.stderr)
            self.shim(2)
            os.utime(jar, ns=(old.st_atime_ns, old.st_mtime_ns))
            self.assertEqual(jar.stat().st_size, old.st_size)
            second = self.cli(**env)
            self.assertEqual(json.loads(second.stdout)["classes_loaded"], 2, second.stderr)
            new_dir, = {p for p in cache.iterdir() if (p / "cache").is_file()} - old_dirs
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
