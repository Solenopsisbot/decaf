"""The comparison of a real startup with real Fabric, on small recorded launches."""

import copy
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).parents[1] / "crates/decaf-hotspot/tools/realstart/compare.py"
spec = importlib.util.spec_from_file_location("real_startup_compare", TOOL)
compare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compare)


def write(root, files):
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)


ENTRIES = [
    {"ev": "stage", "stage": "main", "depth": 0},
    {"ev": "entry", "depth": 0, "stage": "main", "definition": "a.A::init", "returned": True},
    {"ev": "entry", "depth": 1, "stage": "own", "definition": "a.Nested", "returned": True},
    {"ev": "entry", "depth": 0, "stage": "main", "definition": "a.B", "returned": True},
]


def config(day, order, season):
    return {
        "game/config/a.toml": "x = 1\n",
        "game/config/dated.properties": f"#Mon Dec {day} 15:03:35 AEDT 2026\nx=1\n",
        "game/config/list.toml": f"all = [ {order} ]\n",
        "game/config/free.txt": season,
        "game/logs/latest.log": f"{day}",
        "game/eula.txt": "eula=false\n",
        "game/server.properties": "x\n",
    }


class CompareTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        for name, files, moved in (
            ("one", config(28, '"p", "q"', "winter"), "b:x b:y b:z b:last"),
            ("two", config(29, '"q", "p"', "summer"), "b:y b:z b:x b:last"),
        ):
            rows = "".join(f"all\tr:fixed\t{i}\t{k}\n" for i, k in enumerate(["a:1", "a:2"]))
            rows += "".join(f"all\tr:moved\t{i}\t{k}\n" for i, k in enumerate(moved.split()))
            write(self.root / name, files)
            write(self.root / name, {"registry.tsv": "hash\tx\ty\t1\n" + rows,
                                     "entries.jsonl": "\n".join(map(json.dumps, ENTRIES))})
        write(self.root / "kept", {
            "config/a.toml": "x = 1\n",
            "config/dated.properties": "#Tue Dec 30 09:00:00 AEDT 2026\nx=1\n",
            "config/list.toml": 'all = [ "p", "q" ]\n',
            "config/free.txt": "winter",
            "logs/latest.log": "z",
        })

        def registry(name, keys):
            return {"registry": name, "size": len(keys), "sha256_ordered": compare.digest(keys),
                    "sha256_sorted": compare.digest(sorted(keys))}

        self.registry = registry
        self.report = {
            "verdict": "real-startup-stopped",
            "eula_untouched": True,
            "entrypoint_results": [
                {"stage": "main", "class": "a.A", "definition": "a.A::init", "returned": True},
                {"stage": "main", "class": "a.B", "definition": "a.B", "returned": True},
            ],
            "registries": [registry("r:fixed", ["a:1", "a:2"]), registry("r:moved", ["b:x", "b:y", "b:z", "b:last"]),
                           registry("r:empty", [])],
        }

    def run_it(self, report=None, table=None, keys=None):
        runs = [self.root / "one", self.root / "two"]
        return compare.compare(report or self.report, self.root / "kept", runs, table, (), keys)

    def moved(self, order, written=None):
        """The report with `r:moved` in `order`, and the key file that says so."""
        report = copy.deepcopy(self.report)
        report["registries"][1] = self.registry("r:moved", order.split())
        keys = self.root / "keys.tsv"
        rows = enumerate((written or order).split())
        keys.write_text("".join(f"all\tr:moved\t{i}\t{k}\n" for i, k in rows))
        return report, keys

    def test_a_launch_that_differs_only_as_real_ones_do_is_equal(self):
        result = self.run_it()
        self.assertTrue(result["equal"], result)
        self.assertEqual(result["registries"]["equal"], 3)
        self.assertEqual(result["registries"]["order_varies_between_real_launches"], ["r:moved"])
        self.assertEqual(result["files"]["varies_between_real_launches"], {"config/dated.properties": ["date"]})
        self.assertEqual(result["files"]["after_the_stop"], ["eula.txt", "server.properties"])
        self.assertIn("EQUAL: outcomes 2 of 2", compare.summary(result))

    def test_a_missing_or_different_outcome_counts(self):
        report = copy.deepcopy(self.report)
        report["entrypoint_results"][1].update(returned=False, thrown=[{"class": "E", "message": "no"}])
        result = self.run_it(report)
        self.assertFalse(result["equal"])
        self.assertEqual(result["outcomes"]["equal"], 1)
        self.assertEqual(result["outcomes"]["equal_before_first_difference"], 1)
        report["entrypoint_results"] = report["entrypoint_results"][:1]
        self.assertEqual(self.run_it(report)["outcomes"]["equal"], 1)

    def test_the_table_is_counted_by_stage_and_class(self):
        table = self.root / "table.tsv"
        table.write_text("stage\tclass\treal_without_loadLate\nmain\ta.A\treturned\nmain\ta.B\tthrew E: no\n")
        result = self.run_it(table=table)
        self.assertEqual(result["table"], {"rows": 2, "equal": 1})
        self.assertFalse(result["equal"])

    def test_registry_keys_and_a_fixed_order_count(self):
        report = copy.deepcopy(self.report)
        report["registries"][0] = self.registry("r:fixed", ["a:2", "a:1"])
        self.assertEqual(self.run_it(report)["registries"]["different"][0]["registry"], "r:fixed")
        report = copy.deepcopy(self.report)
        del report["registries"][1]
        self.assertFalse(self.run_it(report)["equal"])

    def test_only_keys_real_launches_move_may_be_in_a_new_order(self):
        report, keys = self.moved("b:z b:y b:x b:last")
        result = self.run_it(report, keys=keys)
        self.assertTrue(result["equal"], result)
        self.assertEqual(result["registries"]["same_keys_in_an_order_real_launches_vary"], {"r:moved": 3})
        self.assertFalse(self.run_it(report)["equal"], "nothing shows the order")
        for order, written in (
            ("b:z b:last b:y b:x", None),  # a key every real launch keeps in place
            ("b:z b:y b:other b:last", None),  # another key
            ("b:z b:y b:x b:last", "b:y b:x b:z b:last"),  # a key file of another launch
        ):
            with self.subTest(order):
                report, keys = self.moved(order, written)
                self.assertFalse(self.run_it(report, keys=keys)["equal"])

    def test_a_file_may_differ_only_in_a_way_real_launches_do(self):
        for name, text in (
            ("config/a.toml", "x = 2\n"),
            ("config/dated.properties", "#Tue Dec 30 09:00:00 AEDT 2026\nx=2\n"),
            ("config/list.toml", 'all = [ "p", "r" ]\n'),
            ("config/free.txt", "spring"),
            ("config/more.txt", "new"),
        ):
            with self.subTest(name):
                path = self.root / "kept" / name
                before = path.read_text() if path.exists() else None
                write(self.root / "kept", {name: text})
                result = self.run_it()
                self.assertFalse(result["equal"])
                self.assertEqual([d["file"] for d in result["files"]["different"]], [name])
                path.unlink() if before is None else path.write_text(before)

    def test_a_file_no_warm_launch_changed_keeps_the_cold_launchs_order(self):
        """Both real launches kept the order their own cold launch chose, and so did Decaf's."""
        for run in ("one", "two"):
            write(self.root / run, {"game/config/list.toml": 'all = [ "p", "q" ]\n'})
            write(self.root / f"{run}-cold", {"game/config/list.toml": 'all = [ "p", "q" ]\n'})
        write(self.root / "kept", {"config/list.toml": 'all = [ "q", "p" ]\n'})
        write(self.root / "cold", {"config/list.toml": 'all = [ "q", "p" ]\n'})
        self.assertFalse(self.run_it()["equal"])
        runs = [self.root / "one", self.root / "two"]
        before = [self.root / "one-cold", self.root / "two-cold"]

        def warm():
            return compare.compare(self.report, self.root / "kept", runs, None, (), None, self.root / "cold", before)

        self.assertEqual(warm()["files"]["kept"], ["config/list.toml"])
        self.assertTrue(warm()["equal"])
        write(self.root / "one-cold", {"game/config/list.toml": "other\n"})
        self.assertFalse(warm()["equal"], "a real launch did change it")
        write(self.root / "one-cold", {"game/config/list.toml": 'all = [ "p", "q" ]\n'})
        write(self.root / "cold", {"config/list.toml": "other\n"})
        self.assertFalse(warm()["equal"], "Decaf's launch did change it")

    def test_the_large_folders_are_compared_by_digest_when_recorded(self):
        def record(folder, rows):
            write(self.root / folder, {"left-out.sha256": "".join(f"{d * 64}  ./{n}\n" for n, d in rows)})

        self.assertNotIn("left_out", self.run_it())
        ours = self.root / "ours"
        ours.mkdir()
        (self.root / "kept").rename(ours / "kept")
        runs = [self.root / "one", self.root / "two"]
        record("ours", [(".fabric/a.jar", "1")])
        self.assertNotIn("left_out", compare.compare(self.report, ours / "kept", runs), "nothing to compare with")
        record("one", [(".fabric/a.jar", "1"), ("libraries/b.jar", "2")])
        for rows, different in (
            ([(".fabric/a.jar", "1"), ("libraries/b.jar", "2")], []),
            ([(".fabric/a.jar", "3")], [".fabric/a.jar", "libraries/b.jar"]),
        ):
            record("ours", rows)
            result = compare.compare(self.report, ours / "kept", runs)
            self.assertEqual(result["left_out"]["different"], different)
            self.assertEqual(result["equal"], not different)

    def test_a_wrong_digest_and_a_touched_eula_count(self):
        report = copy.deepcopy(self.report)
        report["files"] = {"files": [{"file": "config/a.toml", "sha256": "00"}, {"file": "mods/x", "sha256": "0"}]}
        self.assertEqual(self.run_it(report)["reported_digests_wrong"], ["config/a.toml"])
        self.assertFalse(self.run_it(report)["equal"])
        self.assertFalse(self.run_it({**self.report, "eula_untouched": False})["equal"])
        self.assertFalse(self.run_it({**self.report, "verdict": "real-startup-failed"})["equal"])


if __name__ == "__main__":
    unittest.main()
