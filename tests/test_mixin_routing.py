# Adapted from sunrise-org/sunrise branch java-mods (commit c2a2acb5e1), MIT, by UMCEKO; used with permission.

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("mixin_routing", ROOT / "tools/mixin_routing.py")
assert SPEC and SPEC.loader
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class MixinRoutingTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        (ROOT / "scratch").mkdir(exist_ok=True)

    def setUp(self):
        self.ledger = {
            "fns": [{"file": "entity.rs", "line": i} for i in range(3)],
            "methods": {
                "net/minecraft/world/entity/Entity#tick": {"client": False},
                "net/minecraft/world/entity/Entity#move": {"client": False},
                "net/minecraft/client/gui/screens/Screen#render": {"client": True},
                "net/minecraft/world/entity/Entity#missing": {"client": False},
            },
            "ported": {"net/minecraft/world/entity/Entity#tick": [1]},
            "mapped": {"net/minecraft/world/entity/Entity#move": {"fn": 2, "verdict": "port"}},
            "skipped": {"net/minecraft/world/entity/Entity#missing": {"reason": "java"}},
        }
        self.sites = [{
            "hook": "entity_tick",
            "owner": "net/minecraft/world/entity/Entity",
            "name": "tick",
            "descriptor": "()V",
            "anchors": ["HEAD"],
            "contract": "listen",
            "bound": True,
            "can_cancel": False,
            "side": "server",
        }]
        self.callback = "(Lorg/spongepowered/asm/mixin/injection/callback/CallbackInfo;)V"

    def test_route_preserves_sunrise_rule_for_owned_and_weak_rows(self):
        native = MODULE._entry(self.ledger, "net/minecraft/world/entity/Entity#tick")
        self.assertEqual(MODULE.route("mixin", native), "java")
        weak = {"status": "mentioned", "owned": False}
        self.assertEqual(MODULE.route("mixin", weak, "X#f", {"X.f": "port"}), "java")
        self.assertEqual(MODULE.route("mixin", weak, "X#f", {}), "undecided")
        self.assertEqual(
            MODULE.route(
                "mixin",
                weak,
                "net/minecraft/world/entity/Entity#f()V",
                {"Entity.f": "skip:java"},
            ),
            "java-already",
        )
        self.assertEqual(MODULE.route("access", native), "inert")

    def test_owned_requires_a_function_entry(self):
        ledger = {"methods": {"X#f": {}}, "ported": {"X#f": []}}
        self.assertFalse(MODULE._entry(ledger, "X#f")["owned"])
        ledger["fns"] = [{"file": "x.rs", "line": 1}]
        ledger["ported"]["X#f"] = [0]
        self.assertTrue(MODULE._entry(ledger, "X#f")["owned"])

    def test_classifies_hooked_lost_not_ported_and_client(self):
        plans = [
            {"mod": "hook", "target": "net/minecraft/world/entity/Entity", "method": "tick", "descriptor": "()V", "at": "HEAD", "callback": "M#h", "callback_descriptor": self.callback},
            {"mod": "lost", "target": "net/minecraft/world/entity/Entity", "method": "move", "descriptor": "(I)V", "at": "HEAD", "callback": "M#l"},
            {"mod": "absent", "target": "net/minecraft/world/entity/Entity", "method": "missing", "descriptor": "()V", "at": "HEAD", "callback": "M#a"},
            {"mod": "gui", "target": "net/minecraft/client/gui/screens/Screen", "method": "render", "descriptor": "()V", "at": "HEAD", "callback": "M#g"},
        ]
        result = MODULE.analyze(plans, self.ledger, self.sites)
        self.assertEqual([row["verdict"] for row in result["rows"]], ["not-ported", "client-gui", "hooked", "lost"])
        self.assertEqual(result["counts"], {"client-gui": 1, "hooked": 1, "lost": 1, "not-ported": 1})
        self.assertEqual(result["backlog"][0]["target"], "net/minecraft/world/entity/Entity#move")

    def test_payload_groups_get_injector_kind_and_deduplicate(self):
        payload = {
            "plans": [{"target": "net/minecraft/world/entity/Entity", "method": "tick", "descriptor": "()V", "at": "HEAD"}],
            "anchor_plans": [{"target": "net/minecraft/world/entity/Entity", "method": "move", "descriptor": "(I)V", "at": "INVOKE"}],
            "modify_arg_plans": [{"target": "net/minecraft/world/entity/Entity", "method": "move", "descriptor": "(I)V", "at": "INVOKE"}],
        }
        rows = MODULE.plans_from_payload(payload, "demo", "wide")
        self.assertEqual([row["injector"] for row in rows], ["inject", "inject", "modify-arg"])
        self.assertEqual({row["corpus"] for row in rows}, {"wide"})

    def test_hook_matching_requires_bound_site_and_fitting_callback(self):
        plan = {"target": "net/minecraft/world/entity/Entity", "method": "tick", "at": "HEAD", "callback_descriptor": self.callback}
        self.assertIsNotNone(MODULE.hook_for(plan, self.sites))
        self.assertIsNone(MODULE.hook_for(plan, [dict(self.sites[0], bound=False)]))
        self.assertIsNone(MODULE.hook_for(plan, [dict(self.sites[0], departure="known late firing")]))
        self.assertIsNone(MODULE.hook_for(dict(plan, callback_descriptor="(I)V"), self.sites))
        self.assertIsNone(MODULE.hook_for(dict(plan, descriptor="(I)V"), self.sites))

    def test_modifiers_side_unresolved_and_cancel_do_not_claim_hook_coverage(self):
        plan = {"target": "net/minecraft/world/entity/Entity", "method": "tick", "at": "HEAD", "callback_descriptor": self.callback}
        for extra in ({"ordinal": 0}, {"shift": "NONE"}, {"slice": {}}, {"side": "client"}, {"unresolved": True}, {"cancellable": True}, {"injector": "modify-arg"}, {"at": "RETURN"}):
            with self.subTest(extra=extra):
                self.assertIsNone(MODULE.hook_for(dict(plan, **extra), self.sites))

    def test_unknown_ledger_entry_stays_undecided(self):
        plan = {"target": "net/minecraft/X", "method": "missing", "descriptor": "()V"}
        self.assertEqual(MODULE.classify(plan, self.ledger, [], {})["verdict"], "undecided")
        self.assertEqual(MODULE.classify(plan, self.ledger, [], {"X.missing": "skip:java"})["verdict"], "not-ported")
        self.assertEqual(MODULE.classify(plan, self.ledger, [], {"X.missing": "inline"})["verdict"], "lost")

    def test_ledger_client_effect_flag_does_not_hide_a_shared_method(self):
        self.ledger["methods"]["net/minecraft/world/entity/Entity#tick"]["client"] = True
        plan = {"target": "net/minecraft/world/entity/Entity", "method": "tick", "descriptor": "()V"}
        self.assertEqual(MODULE.classify(plan, self.ledger, [], {})["verdict"], "lost")

    def test_simple_and_nested_verdict_lookup(self):
        self.assertEqual(MODULE.verdict_of({"Inner.f": "port"}, "p/Outer$Inner#f(I)V"), "port")
        self.assertEqual(MODULE.verdict_of({"Outer$Inner.f": "inline", "Inner.f": "port"}, "p/Outer$Inner#f"), "inline")

    def test_selector_and_corpus_membership_are_not_deduplicated(self):
        plan = {"target": "net/minecraft/world/entity/Entity", "method": "move", "descriptor": "(I)V", "callback": "M#h", "mod": "demo", "corpus": "fabric", "ordinal": 0}
        result = MODULE.analyze([plan, plan, dict(plan, ordinal=1), dict(plan, corpus="neoforge")], self.ledger, [])
        self.assertEqual(len(result["rows"]), 3)
        self.assertEqual(result["backlog"][0]["mods"], 1)
        self.assertEqual(result["backlog"][0]["plans"], 3)

    def test_backlog_ranks_distinct_mods_before_plan_volume(self):
        plans = [
            {"target": "net/minecraft/world/entity/Entity", "method": "tick", "descriptor": "()V", "mod": f"mod{i}"}
            for i in range(2)
        ] + [
            {"target": "net/minecraft/world/entity/Entity", "method": "move", "descriptor": "(I)V", "mod": "one-mod", "ordinal": i}
            for i in range(4)
        ]
        backlog = MODULE.analyze(plans, self.ledger, [])["backlog"]
        self.assertEqual([(row["mods"], row["plans"]) for row in backlog], [(2, 2), (1, 4)])

    def test_config_side_and_manifest_identity_are_preserved(self):
        row = {"target": "net/minecraft/world/entity/Entity", "method": "tick", "callback": "p/M#h"}
        payload = {"plans": [row], "configs": [{"client": ["p.M"]}]}
        plans = MODULE.plans_from_payload(payload, "versioned-jar", "fabric", "demo")
        self.assertEqual(plans[0]["mod"], "demo")
        self.assertEqual(plans[0]["side"], "client")
        self.assertEqual(MODULE.analyze(plans, self.ledger, self.sites)["counts"], {"client-gui": 1})

    def test_catalogue_requires_a_matching_public_contract_and_host_binding(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "scratch") as tmp:
            root = Path(tmp)
            source = root / "crates/horizon-native-java/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text('''GameHookSite {
                hook: "entity_tick", version: 1,
                target_owner: "net/minecraft/world/entity/Entity", target_name: "tick",
                target_descriptor: "()V", anchors: &["HEAD"],
                contract: GameHookContract::Listen, side: Some(MixinSide::Server),
                note: "exact point",
            },''')
            host = root / "mod/src/game_hooks.rs"
            host.parent.mkdir(parents=True)
            host.write_text('const BOUND: &[(&str, &str)] = &[\n("entity_tick", "point"),\n];')
            hooks = root / "native-hooks.json"
            hooks.write_text(json.dumps({"hooks": [{"name": "entity_tick", "version": 1, "mod_api": {"contract": "listen"}}]}))
            self.assertTrue(MODULE.load_hook_sites(root, hooks)[0]["bound"])
            hooks.write_text(json.dumps({"hooks": [{"name": "entity_tick", "version": 1, "mod_api": {"contract": "cancel"}}]}))
            self.assertFalse(MODULE.load_hook_sites(root, hooks)[0]["bound"])

    def test_input_failures_are_not_empty_successful_samples(self):
        with self.assertRaises(ValueError):
            MODULE.plans_from_payload({"status": "error"}, "bad")
        with self.assertRaises(ValueError):
            MODULE.plans_from_payload({"counts": {}}, "summary-is-not-a-capture")
        with tempfile.TemporaryDirectory(dir=ROOT / "scratch") as tmp:
            with self.assertRaises(ValueError):
                MODULE._payload_paths([Path(tmp)], None, "test")

    def test_cli_joins_saved_probes_and_manifest_without_network(self):
        with tempfile.TemporaryDirectory(dir=ROOT / "scratch") as tmp:
            root = Path(tmp)
            corpus = root / "fabric"
            corpus.mkdir()
            (corpus / "versioned-demo.json").write_text(json.dumps({"plans": [{
                "target": "net/minecraft/world/entity/Entity", "method": "move", "descriptor": "(I)V",
            }]}))
            ledger = root / "ledger.json"
            ledger.write_text(json.dumps(self.ledger))
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps({"fabric": [{"slug": "demo", "filename": "versioned-demo.jar"}]}))
            output, report = root / "out.json", root / "out.md"
            with patch("sys.argv", ["mixin_routing", "--corpus", str(corpus), "--ledger", str(ledger),
                                    "--manifest", str(manifest), "--root", str(ROOT),
                                    "--json-output", str(output), "--output", str(report)]):
                self.assertEqual(MODULE.main(), 0)
            result = json.loads(output.read_text())
            self.assertEqual(result["rows"][0]["mod"], "demo")
            self.assertEqual(result["corpora"], {"fabric": {"lost": 1}})
            self.assertIn("net/minecraft/world/entity/Entity#move", report.read_text())

    def test_report_can_be_written_as_json_and_markdown(self):
        result = MODULE.analyze([], self.ledger, self.sites)
        text = MODULE.render_markdown(result, "sample")
        self.assertIn("Top 50 hook backlog", text)
        self.assertIn("sample", text)
        with tempfile.TemporaryDirectory(dir=ROOT / "scratch") as tmp:
            path = Path(tmp) / "result.json"
            path.write_text(json.dumps(result))
            self.assertEqual(json.loads(path.read_text())["counts"], {})


if __name__ == "__main__":
    unittest.main()
