"""tools/fabric_api.py reads fabric.mod.json with the leniencies Fabric Loader 0.20.1's Gson
reader has and Decaf's own reader allows (crates/horizon-native-java/src/fabric_json.rs). A
document it cannot read drops the jar's ids, so a launch that needs the Fabric API jar would go
without it."""

import importlib.util
import io
import json
import unittest
import zipfile
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "fabric_api", Path(__file__).resolve().parents[1] / "tools/fabric_api.py"
)
fabric_api = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fabric_api)


def jar(text):
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("fabric.mod.json", text)
    return buf.getvalue()


class FabricJsonTest(unittest.TestCase):
    def test_fabric_leniencies_read_as_fabric_reads_them(self):
        text = (
            '{"schemaVersion":1,"id":"m","version":"1",'
            '"description":"it\\\'s\\\nhere\tand \\"quoted\\" \\\\",'
            '"depends":{"fabric-api":"*"}} trailing'
        )
        meta = fabric_api._fabric_json(text)
        self.assertEqual(meta["description"], 'it\'s\nhere\tand "quoted" \\')
        self.assertEqual(meta["depends"], {"fabric-api": "*"})
        # Through a jar, the document's ids are found.
        self.assertEqual(fabric_api._metadata(jar(text))[0]["id"], "m")

    def test_what_fabric_refuses_stays_unread(self):
        for text in ['{"id":"m",}', "{'id':'m'}", '{"id":"m" // c\n}', '{"id":"\\q"}']:
            with self.assertRaises(ValueError, msg=text):
                fabric_api._fabric_json(text)
            self.assertEqual(fabric_api._metadata(jar(text)), [], text)

    def test_strict_json_is_unchanged(self):
        doc = {"schemaVersion": 1, "id": "m", "version": "1", "x": ["a\\b", "c'd"]}
        self.assertEqual(fabric_api._fabric_json(json.dumps(doc)), doc)


if __name__ == "__main__":
    unittest.main()
