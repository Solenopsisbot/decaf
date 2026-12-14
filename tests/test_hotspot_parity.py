"""tools/hotspot_parity.py compares a jar's repeated samples to find UNSTABLE rows. A JVM
class loader identity hash in a linkage error moves from run
to run with thread start order, on a real launch as on Decaf, so two samples that differ only in
one are the same row. Any other textual difference still makes the row UNSTABLE, and the
reported text keeps the hash."""

import importlib.util
import sys
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parents[1] / "tools"
sys.path.insert(0, str(TOOLS))
SPEC = importlib.util.spec_from_file_location("hotspot_parity", TOOLS / "hotspot_parity.py")
hotspot_parity = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(hotspot_parity)

# The shape of the board's Jade samples (r5 re-review): the JVM's IllegalAccessError names the
# mod's class loader with its identity hash.
MESSAGE = (
    "class snownee.jade.Jade tried to access private method 'p.GameRule p.GameRules.registerInteger"
    "(java.lang.String, int)' (snownee.jade.Jade is in unnamed module of loader "
    "decaf.rt.fabric.FabricClassLoader @{hash}; p.GameRules is in unnamed module of loader 'app')"
)


def sample(hash_="3a7cba67", message=MESSAGE, failure_extra=""):
    text = message.format(hash=hash_)
    failure = f"main snownee.jade.util.CommonProxy: java.lang.IllegalAccessError: {text}{failure_extra}"
    return {
        "schema_version": 2,
        "kind": "main",
        "verdict": "partial",
        "reason": failure,
        "stops": [{
            "stage": "entrypoints",
            "site": "snownee.jade.util.CommonProxy",
            "entry": "snownee.jade.util.CommonProxy",
            "error_class": "java.lang.IllegalAccessError",
            "message": text,
            "causes": [],
            "detail": failure,
        }],
        "phases": [{"stage": "entrypoints", "failures": [failure], "registrations": []}],
        "counted_calls": {},
        "unpaired_counts": {},
        "peak_rss_kib": 1000,
        "timings_ms": {"wall": 10.0},
    }


class SampleIdentityHashTest(unittest.TestCase):
    def test_samples_differing_only_in_an_identity_hash_are_one_row(self):
        summary = hotspot_parity.summarize([sample("3a7cba67"), sample("71e8e2b8"), sample("3a7cba67")])
        self.assertNotIn("sample_variants", summary)
        # The report keeps the first sample's text as the JVM printed it.
        self.assertIn("FabricClassLoader @3a7cba67", summary["reason"])
        self.assertIn("@3a7cba67", summary["stops"][0]["message"])

    def test_module_versions_in_failure_text_stay_distinct(self):
        for name in ("Minecraft", "com.example.core", "Widget"):
            text = "expected " + name + "@{hash}"
            summary = hotspot_parity.summarize([sample("1", text), sample("2", text)])
            self.assertIn("sample_variants", summary, name)

    def test_a_real_textual_difference_is_still_unstable(self):
        other = MESSAGE.replace("registerInteger", "registerBoolean")
        summary = hotspot_parity.summarize([sample("3a7cba67"), sample("71e8e2b8", message=other)])
        self.assertIn("sample_variants", summary)
        self.assertEqual(hotspot_parity.diff(sample(), summary)["class"], "UNSTABLE")

    def test_non_failure_values_are_never_masked(self):
        left, right = sample(), sample()
        left["phases"][0]["registrations"] = ["p.Foo@1"]
        right["phases"][0]["registrations"] = ["p.Foo@2"]
        self.assertIn("sample_variants", hotspot_parity.summarize([left, right]))

    def test_nested_failure_hashes_are_masked_without_editing_the_report(self):
        left, right = sample(), sample()
        left["stops"][0]["causes"] = ["loader 'knot' @1"]
        right["stops"][0]["causes"] = ["loader 'knot' @2"]
        summary = hotspot_parity.summarize([left, right])
        self.assertNotIn("sample_variants", summary)
        self.assertEqual(summary["stops"][0]["causes"], ["loader 'knot' @1"])

    def test_only_a_loader_identity_hash_is_masked(self):
        # Not after a name, not hex, or longer than a 32-bit hash: real text that must still compare.
        for left, right in (("(@1)", "(@2)"), ("loader Foo @zz", "loader Foo @zy"), ("loader Foo @123456789", "loader Foo @123456788")):
            summary = hotspot_parity.summarize([sample(message=left), sample(message=right)])
            self.assertIn("sample_variants", summary, (left, right))


if __name__ == "__main__":
    unittest.main()
