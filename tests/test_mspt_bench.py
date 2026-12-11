import sys
import unittest
from pathlib import Path

VANILLA_DIR = Path(__file__).resolve().parents[1] / "crates/decaf-hotspot/tools/scale/vanilla"
sys.path.insert(0, str(VANILLA_DIR))
import mspt_bench as mb  # noqa: E402


class TestMsptBenchParsing(unittest.TestCase):
    def test_parse_tick_query_vanilla_format(self):
        lines = [
            "[13:45:01] [Server thread/INFO]: The game is running normally",
            "[13:45:01] [Server thread/INFO]: Target tick rate: 20.0 per second.",
            "Average time per tick: 1.4ms (Target: 50.0ms)",
            "[13:45:01] [Server thread/INFO]: Percentiles: P50: 1.2ms P95: 2.4ms P99: 3.1ms. Sample: 100",
        ]
        parsed = mb.parse_tick_query(lines)
        self.assertIsNotNone(parsed)
        self.assertAlmostEqual(parsed["average"], 1.4)
        self.assertAlmostEqual(parsed["p50"], 1.2)
        self.assertAlmostEqual(parsed["p95"], 2.4)
        self.assertAlmostEqual(parsed["p99"], 3.1)
        self.assertEqual(parsed["sample"], 100)

    def test_parse_tick_query_with_spaces_before_ms(self):
        lines = [
            "[Server thread/INFO]: Average time per tick: 12.75 ms",
            "[Server thread/INFO]: Percentiles: P50: 11.5 ms P95: 18.0 ms P99: 24.5 ms",
        ]
        parsed = mb.parse_tick_query(lines)
        self.assertIsNotNone(parsed)
        self.assertAlmostEqual(parsed["average"], 12.75)
        self.assertAlmostEqual(parsed["p50"], 11.5)
        self.assertAlmostEqual(parsed["p95"], 18.0)
        self.assertAlmostEqual(parsed["p99"], 24.5)
        self.assertIsNone(parsed["sample"])

    def test_parse_tick_query_incomplete_returns_none(self):
        self.assertIsNone(mb.parse_tick_query(["Average time per tick: 1.4ms"]))
        self.assertIsNone(mb.parse_tick_query(["Percentiles: P50: 1.0ms P95: 2.0ms P99: 3.0ms"]))

    def test_parse_forceload_query(self):
        self.assertEqual(
            mb.parse_forceload_query(["[Server thread/INFO]: 81 force loaded chunks were found in minecraft:overworld"]),
            81,
        )
        self.assertEqual(
            mb.parse_forceload_query(["[Server thread/INFO]: There are 81 force-loaded chunks in minecraft:overworld"]),
            81,
        )
        self.assertEqual(
            mb.parse_forceload_query(["[Server thread/INFO]: No force loaded chunks were found in minecraft:overworld"]),
            0,
        )

    def test_audit_services_allows_offline_failure_and_aborts_on_success(self):
        offline_log = (
            "[INFO]: Done (1.02s)!\n"
            "[ERROR]: Failed to request Minecraft Services public key: dns error\n"
            "[WARN]: java.net.UnknownHostException: discovery.minecraftservices.com\n"
        )
        ok_res = mb.audit_services(offline_log, "sunrise")
        self.assertTrue(ok_res["ok"])
        self.assertEqual(ok_res["blocked_count"], 2)

        bad_log = "[INFO]: Fetched Minecraft Services public key from discovery.minecraftservices.com\n"
        bad_res = mb.audit_services(bad_log, "sunrise")
        self.assertFalse(bad_res["ok"])
        self.assertEqual(len(bad_res["suspicious_lines"]), 1)

    def test_render_tables_includes_banner_and_never_sums_sunrise_and_decaf(self):
        sample = {
            "sunrise_rev": "7a489357",
            "vanilla": {
                "floor/lowmem768": [{
                    "init": {"ms": 7000},
                    "done": {"ms": 9000, "rss_mib": 340.0},
                    "idle_60s": {"rss_mib": 345.0},
                    "end_rss_mib": 350.0,
                    "end_hwm_mib": 355.0,
                    "mods_loaded": 44,
                    "forceload_chunks": 81,
                    "phase_a": {"average": 0.8, "p50": 0.7, "p95": 1.1, "p99": 1.5, "worst_p99": 2.0},
                    "phase_b": {"average": 1.9, "p50": 1.8, "p95": 2.5, "p99": 3.2, "worst_p99": 4.0},
                }],
            },
            "sunrise_0mod": [{
                "done": {"ms": 1200},
                "done_1s": {"rss_mib": 460.0},
                "idle_60s": {"rss_mib": 415.0},
                "end_engine": {"rss_mib": 420.0, "hwm_mib": 485.0},
                "forceload_chunks": 81,
                "status_b": {"chunks": 81},
                "phase_a": {"average": 0.3, "p50": 0.2, "p95": 0.5, "p99": 0.8, "worst_p99": 1.0},
                "phase_b": {"average": 1.1, "p50": 1.0, "p95": 1.6, "p99": 2.1, "worst_p99": 2.5},
            }],
            "decaf": {
                "settled-186/cold": [{
                    "booted": True,
                    "total_ms": 8500.0,
                    "rss_after_entry_mib": 310.0,
                    "rss_after_gc_mib": 240.0,
                    "peak_rss_mib": 320.0,
                    "entrypoints": 197,
                    "failed": 112,
                    "counted": 987,
                    "refusals": 41,
                }],
            },
            "decaf_tick_bench": [],
            "load": [[2.0, 2.0, 2.0]],
            "services_audit_summary": {"total_runs_checked": 2, "all_ok": True},
        }
        md = mb.render_tables(sample)
        self.assertIn("Decaf mods do not tick inside Sunrise yet", md)
        self.assertNotIn("Sunrise + Decaf, estimated", md)
        self.assertNotIn("Sunrise+Decaf", md)


if __name__ == "__main__":
    unittest.main()
