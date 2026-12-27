import unittest

from tools.content_oracle_compare import compare_facts, facts_for_namespaces


def block_facts(**overrides):
    state = {
        "hardness": 2.0,
        "emission": 0,
        "requires_tool": False,
        "map_color": 1,
        "sound": {"volume": 1.0, "pitch": 1.0, "break": "minecraft:block.stone.break"},
        "outline": [[0, 0, 0, 1, 1, 1]],
        "collision": [[0, 0, 0, 1, 1, 1]],
    }
    state.update(overrides.pop("state", {}))
    block = {
        "properties": {},
        "default": "",
        "explosion_resistance": 6.0,
        "friction": 0.6,
        "states": {"": state},
    }
    block.update(overrides)
    return block


class ContentOracleTests(unittest.TestCase):
    def test_namespace_filter_keeps_templates_and_selected_mod(self):
        facts = {
            "blocks": {
                "minecraft:stone": block_facts(),
                "m:lamp": block_facts(),
                "other:lamp": block_facts(state={"emission": 8}),
            },
            "items": {},
        }
        filtered = facts_for_namespaces(facts, {"m"})
        self.assertEqual(set(filtered["blocks"]), {"minecraft:stone", "m:lamp"})

    def test_omitted_non_template_field_is_silent_mismatch(self):
        facts = {"blocks": {"minecraft:stone": block_facts(), "m:lamp": block_facts(state={"emission": 12})}}
        decaf = {
            "registrations": [{"registry": "minecraft:block", "id": "m:lamp"}],
            "content": {"blocks": [{"id": "m:lamp", "file": {"template": "minecraft:stone"}}]},
        }
        result = compare_facts(facts, decaf)
        row = result["rows"][0]
        self.assertEqual(row["status"], "mismatch")
        self.assertIn("light_emission", result["mismatches_by_field"])

    def test_declared_values_match_and_components_include_durability(self):
        facts = {
            "blocks": {"minecraft:stone": block_facts()},
            "items": {
                "m:item": {
                    "max_stack_size": 1,
                    "rarity": "rare",
                    "components": {"minecraft:max_damage": 42, "minecraft:custom_data": {"x": 1}},
                }
            },
        }
        decaf = {
            "registrations": [{"registry": "minecraft:item", "id": "m:item"}],
            "content": {
                "items": [
                    {
                        "id": "m:item",
                        "file": {
                            "template": "minecraft:stick",
                            "max_stack_size": 1,
                            "rarity": "rare",
                            "components": {
                                "minecraft:max_damage": 42,
                                "minecraft:custom_data": {"x": 1},
                            },
                        },
                    }
                ]
            },
        }
        result = compare_facts(facts, decaf)
        self.assertEqual(result["ids_matching_fully"], 1)
        self.assertEqual(result["mismatches_by_field"], {})

    def test_state_property_and_shape_differences_are_reported(self):
        facts = {
            "blocks": {
                "minecraft:stone": block_facts(),
                "m:door": block_facts(
                    properties={"open": ["false", "true"]},
                    default="open=false",
                    states={
                        "open=false": {
                            "hardness": 3.0,
                            "emission": 0,
                            "requires_tool": False,
                            "map_color": 1,
                            "sound": {},
                            "outline": [[0, 0, 0, 1, 1, 1]],
                            "collision": [[0, 0, 0, 1, 1, 1]],
                        }
                    },
                ),
            }
        }
        decaf = {
            "registrations": [{"registry": "minecraft:block", "id": "m:door"}],
            "content": {
                "blocks": [
                    {
                        "id": "m:door",
                        "file": {
                            "template": "minecraft:stone",
                            "state_properties": {"open": {"type": "boolean", "values": ["false"]}},
                            "shapes": {"default": [[0, 0, 0, 0.5, 1, 1]]},
                        },
                    }
                ]
            },
        }
        result = compare_facts(facts, decaf)
        fields = {entry["field"] for entry in result["rows"][0]["mismatches"]}
        self.assertIn("properties", fields)
        self.assertIn("default_state", fields)
        self.assertIn("outline_shape", fields)


if __name__ == "__main__":
    unittest.main()
