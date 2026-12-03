import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import provision


class ProvisionTests(unittest.TestCase):
    def test_offline_empty_data_directory(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(provision, "verified_download") as download:
            with self.assertRaisesRegex(ValueError, "offline"):
                provision.provision(Path(tmp), offline=True)
            download.assert_not_called()
            self.assertEqual(list(Path(tmp).iterdir()), [])

    def test_same_size_corrupt_download(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(provision.urllib.request, "urlopen",
                                                                 return_value=io.BytesIO(b"test")):
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                provision.verified_download(("test.zip", 4, "0" * 64), Path(tmp) / "download")

    def test_truncated_download(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(provision.urllib.request, "urlopen",
                                                                 return_value=io.BytesIO(b"")):
            with self.assertRaisesRegex(ValueError, "verification"):
                provision.verified_download(("test.zip", 4, "0" * 64), Path(tmp) / "download")

    def test_offline_integrity(self):
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp)
            lib = "lib/server/libjvm.so"
            for rel in (lib, "lib/modules", "bin/java", "conf/security.config"):
                file = image / rel
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_bytes(b"pinned bytes")
            release = image / "release"
            release.write_text('JAVA_VERSION="25.0.5"\nJAVA_RUNTIME_VERSION="25.0.5+8-LTS"\n')
            marker = image / provision.MARKER
            marker.write_text(provision.installation_marker(image, "pin"))
            self.assertTrue(provision.validate(image, "pin", lib))
            for file in [image / lib, image / "lib/modules", image / "conf/security.config",
                         image / "bin/java", release, marker]:
                with self.subTest(file=file):
                    original = file.read_bytes()
                    file.write_bytes(b"tampered")
                    self.assertFalse(provision.validate(image, "pin", lib))
                    file.write_bytes(original)
            release.write_text('JAVA_VERSION="25.0.4"\n')
            marker.write_text(provision.installation_marker(image, "pin"))
            self.assertFalse(provision.validate(image, "pin", lib))

    def test_concurrent_install_and_online_repair(self):
        import concurrent.futures
        import threading
        rendezvous = threading.Barrier(2)

        def unpack(asset, work):
            if asset[0].startswith("OpenJDK25U-jdk_"):
                (work / "bin").mkdir()
                (work / "bin/jlink").touch()
            else:
                (work / "java.base.jmod").touch()

        def link(jdk, image, module_path):
            (image / "lib/server").mkdir(parents=True)
            (image / "lib/server/libjvm.so").touch()
            (image / "lib/modules").touch()
            (image / "release").write_text('JAVA_VERSION="25.0.5"\n')
            if rendezvous is not None:
                rendezvous.wait(timeout=5)

        with tempfile.TemporaryDirectory() as tmp, patch.object(provision, "unpack", unpack), \
             patch.object(provision, "link", link), patch.object(provision.platform, "system", return_value="Linux"), \
             patch.object(provision.platform, "machine", return_value="x86_64"), \
             patch.object(provision.subprocess, "check_output", return_value="Temurin (build 25.0.5+8-LTS)"), \
             concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
            futures = [pool.submit(provision.provision, Path(tmp), False) for _ in range(2)]
            self.assertEqual(futures[0].result(), futures[1].result())
            image = futures[0].result()
            self.assertEqual(provision.provision(Path(tmp), True), image)
            (image / "lib/modules").write_bytes(b"corrupt")
            with self.assertRaisesRegex(ValueError, "offline"):
                provision.provision(Path(tmp), True)
            with patch.object(provision, "unpack", side_effect=OSError("download failed")):
                with self.assertRaisesRegex(OSError, "download failed"):
                    provision.provision(Path(tmp), False)
                self.assertEqual((image / "lib/modules").read_bytes(), b"corrupt")
            rendezvous = None
            self.assertEqual(provision.provision(Path(tmp), False), image)
            self.assertEqual((image / "lib/modules").read_bytes(), b"")
            self.assertEqual(provision.provision(Path(tmp), True), image)

    def test_valid_install_published_at_lookup(self):
        # Publish immediately before the existence check. A stale negative validation
        # followed by an independent exists() check used to reject this case.
        exists = Path.exists
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "decaf/runtimes").mkdir(parents=True)
            def publish(path):
                if path.name.startswith("temurin-25.0.5+8-") and not exists(path):
                    path.mkdir(parents=True)
                return exists(path)
            with patch.object(Path, "exists", publish), patch.object(provision, "verified_download") as download, \
                 patch.object(provision, "validate", side_effect=lambda p, *_: exists(p)):
                image = provision.provision(Path(tmp), offline=True)
                self.assertTrue(exists(image))
                download.assert_not_called()
