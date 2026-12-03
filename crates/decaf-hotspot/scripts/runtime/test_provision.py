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
