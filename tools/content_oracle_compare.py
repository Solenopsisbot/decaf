#!/usr/bin/env python3
"""Compare NeoForge schema-3 facts with Decaf's native declarations."""
from __future__ import annotations
import argparse, json
from collections import Counter
from pathlib import Path
from typing import Any
BLOCK_FIELDS = ('hardness', 'explosion_resistance', 'requires_tool', 'friction', 'sound', 'light_emission', 'map_color', 'default_state', 'properties', 'collision_shape', 'outline_shape')
ITEM_FIELDS = ('max_stack_size', 'rarity', 'durability', 'components')
DEFAULT_BLOCK_TEMPLATE = 'minecraft:stone'
DEFAULT_ITEM_TEMPLATE = 'minecraft:stick'
DEFAULT_ITEM_TEMPLATES = {DEFAULT_ITEM_TEMPLATE: {'max_stack_size': 64, 'rarity': 'common', 'components': {}}}

def _state_key_values(key: str) -> dict[str, str]:
    return {name: value for part in key.split(',') if '=' in part for name, value in [part.split('=', 1)]}

def _default_state(block: dict[str, Any]) -> dict[str, Any]:
    key = str(block.get('default', ''))
    return dict((block.get('states') or {}).get(key) or {})

def _template_block(facts: dict[str, Any], template: str) -> dict[str, Any]:
    return dict((facts.get('blocks') or {}).get(template) or {})

def _template_item(facts: dict[str, Any], template: str) -> dict[str, Any]:
    found = (facts.get('items') or {}).get(template)
    return found if isinstance(found, dict) else DEFAULT_ITEM_TEMPLATES.get(template, {})

def _state_value(block: dict[str, Any], field: str) -> Any:
    return _default_state(block).get(field)

def _block_shape(block: dict[str, Any], field: str) -> Any:
    return _default_state(block).get('collision' if field == 'collision_shape' else 'outline')

def _declared_shape(declaration: dict[str, Any], field: str, state_key: str) -> Any:
    shapes = declaration.get('collision_shapes' if field == 'collision_shape' else 'shapes')
    if not isinstance(shapes, dict):
        return None
    values = shapes.get('values')
    if isinstance(values, dict):
        names = shapes.get('properties') or []
        state_values = _state_key_values(state_key)
        key = ','.join((f"{name}={state_values.get(name, '')}" for name in names))
        if key in values:
            return values[key]
    return shapes.get('default')

def _declared_properties(declaration: dict[str, Any]) -> dict[str, list[str]]:
    return {str(name): [str(v) for v in prop['values']] for name, prop in (declaration.get('state_properties') or {}).items() if isinstance(prop, dict) and isinstance(prop.get('values'), list)}

def _template_properties(block: dict[str, Any]) -> dict[str, list[str]]:
    return {str(name): [str(v) for v in values] for name, values in (block.get('properties') or {}).items() if isinstance(values, list)}

def _template_default(block: dict[str, Any]) -> dict[str, str]:
    return _state_key_values(str(block.get('default', '')))

def _expected_block_field(facts, declaration, field, actual):
    template = _template_block(facts, declaration.get('template', DEFAULT_BLOCK_TEMPLATE))
    state = _default_state(template)
    props = declaration.get('properties') or {}
    if field in {'hardness', 'explosion_resistance', 'friction'}:
        return props.get(field, template.get(field, state.get(field)))
    if field == 'requires_tool':
        return props.get(field, state.get(field))
    if field == 'light_emission':
        return state.get('emission')
    if field == 'map_color':
        return state.get('map_color')
    if field == 'sound':
        return state.get('sound')
    if field in {'outline_shape', 'collision_shape'}:
        return _declared_shape(declaration, field, str(template.get('default', ''))) if ('shapes' if field == 'outline_shape' else 'collision_shapes') in declaration else _block_shape(template, field)
    if field == 'properties':
        return _declared_properties(declaration) or _template_properties(template)
    if field == 'default_state':
        return declaration.get('default_state') or _template_default(template)
    return None

def _actual_block_field(block, field):
    if field in {'hardness', 'light_emission', 'map_color', 'sound'}:
        return _state_value(block, {'light_emission': 'emission', 'map_color': 'map_color'}.get(field, field))
    if field == 'requires_tool':
        return _state_value(block, field)
    if field in {'outline_shape', 'collision_shape'}:
        return _state_value(block, 'collision' if field == 'collision_shape' else 'outline')
    if field in {'explosion_resistance', 'friction'}:
        return block.get(field)
    if field == 'properties':
        return _template_properties(block)
    if field == 'default_state':
        return _template_default(block)
    return None

def _expected_item_field(facts, declaration, field):
    template = _template_item(facts, declaration.get('template', DEFAULT_ITEM_TEMPLATE))
    components = dict(template.get('components') or {})
    components.update(declaration.get('components') or {})
    props = declaration.get('properties') or declaration
    if field == 'components':
        return components
    if field in {'max_stack_size', 'rarity'}:
        return props.get(field, template.get(field))
    if field == 'durability':
        return components.get('minecraft:max_damage')
    return None

def _actual_item_field(item, field):
    components = item.get('components') or {}
    if field == 'components':
        return components
    if field == 'durability':
        return components.get('minecraft:max_damage')
    return item.get(field)

def _registration_map(decaf):
    rows = {}
    for row in decaf.get('registrations') or []:
        registry, identifier = (str(row.get('registry', '')), str(row.get('id', '')))
        if registry in {'minecraft:block', 'minecraft:item'} and identifier:
            rows[registry, identifier] = row
    for kind, registry in (('blocks', 'minecraft:block'), ('items', 'minecraft:item')):
        for row in decaf.get('content', {}).get(kind, []) or []:
            identifier = str(row.get('id', ''))
            if identifier:
                rows[registry, identifier] = row
    return rows

def facts_for_namespaces(facts: dict[str, Any], namespaces: set[str]) -> dict[str, Any]:
    """Keep vanilla templates and one jar's own namespaces for a per-mod row."""
    allowed = set(namespaces) | {'minecraft'}
    result = dict(facts)
    for section in ('blocks', 'items'):
        result[section] = {identifier: value for identifier, value in (facts.get(section) or {}).items() if identifier.split(':', 1)[0] in allowed}
    return result

def compare_facts(facts: dict[str, Any], decaf: dict[str, Any]) -> dict[str, Any]:
    registrations = _registration_map(decaf)
    rows = []
    mismatch_counts = Counter()
    for (registry, identifier), registration in sorted(registrations.items()):
        kind = 'block' if registry.endswith('block') else 'item'
        source = facts.get('blocks') if kind == 'block' else facts.get('items')
        oracle = (source or {}).get(identifier)
        if oracle is None:
            rows.append({'id': identifier, 'kind': kind, 'status': 'missing_oracle', 'mismatches': []})
            continue
        declaration = registration.get('file') if isinstance(registration.get('file'), dict) else {}
        fields = BLOCK_FIELDS if kind == 'block' else ITEM_FIELDS
        mismatches = []
        for field in fields:
            actual = _actual_block_field(oracle, field) if kind == 'block' else _actual_item_field(oracle, field)
            expected = _expected_block_field(facts, declaration, field, actual) if kind == 'block' else _expected_item_field(facts, declaration, field)
            if actual != expected:
                mismatch_counts[field] += 1
                mismatches.append({'field': field, 'expected': expected, 'actual': actual})
        rows.append({'id': identifier, 'kind': kind, 'status': 'match' if not mismatches else 'mismatch', 'mismatches': mismatches})
    oracle_ids = {('minecraft:block', i) for i in facts.get('blocks') or {}} | {('minecraft:item', i) for i in facts.get('items') or {}}
    for registry, identifier in sorted(oracle_ids - set(registrations)):
        if not identifier.startswith('minecraft:'):
            mismatch_counts['missing_decaf'] += 1
            rows.append({'id': identifier, 'kind': 'block' if registry.endswith('block') else 'item', 'status': 'missing_decaf', 'mismatches': []})
    return {'ids_registered': len(rows), 'ids_matching_fully': sum((row['status'] == 'match' for row in rows)), 'mismatches_by_field': dict(sorted(mismatch_counts.items())), 'rows': rows}

def compare_files(facts_path: Path, decaf_path: Path) -> dict[str, Any]:
    return compare_facts(json.loads(facts_path.read_text()), json.loads(decaf_path.read_text()))

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('facts', type=Path)
    parser.add_argument('decaf', type=Path)
    parser.add_argument('--json', action='store_true')
    args = parser.parse_args()
    result = compare_files(args.facts, args.decaf)
    print(json.dumps(result, indent=2, sort_keys=True) if args.json else f"{result['ids_registered']} ids, {result['ids_matching_fully']} fully matching")
if __name__ == '__main__':
    main()
