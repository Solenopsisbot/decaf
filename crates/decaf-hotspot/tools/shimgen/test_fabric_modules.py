#!/usr/bin/env python3
"""Check pack module precedence with the version comparator of the supplied Fabric Loader."""
import argparse
import json
from pathlib import Path
import tempfile
import zipfile

from build import expand, select_fabric_modules


def module(path, mod_id, version, nested=()):
    with zipfile.ZipFile(path, 'w') as jar:
        meta = {'id': mod_id, 'version': version, 'jars': []}
        if mod_id == 'fabric-networking-api-v1':
            meta['custom'] = {'fabric-api:module-lifecycle': 'stable'}
        for child in nested:
            entry = 'META-INF/jars/' + child.name
            meta['jars'].append({'file': entry})
            jar.write(child, entry)
        jar.writestr('fabric.mod.json', json.dumps(meta))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('loader', type=Path)
    parser.add_argument('scratch', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=args.scratch) as temp:
        stage = Path(temp).resolve()
        a, b, c = (stage / (x + '.jar') for x in ['a', 'b', 'c'])
        base, pack, older = (stage / (x + '.jar') for x in ['base', 'pack', 'older'])
        mod_id = 'fabric-networking-api-v1'
        for path, version in [(a, '6.3.8'), (b, '6.4.10+local'), (c, '6.4.2')]:
            module(path, mod_id, version)
        module(base, 'fabric-api', '1', [a])
        module(pack, 'servux', '1', [b])
        module(older, 'other', '1', [c])
        inputs = list(expand(base, stage, []))
        for order in [[pack, older], [older, pack]]:
            rules = [p for root in order for p in expand(root, stage, [])]
            metadata = {}
            for p in inputs + rules:
                with zipfile.ZipFile(p) as jar:
                    metadata[p] = json.loads(jar.read('fabric.mod.json'))
            selected, rule_owners = select_fabric_modules(inputs, rules, [base], metadata,
                args.loader.resolve(), [], Path(__file__).resolve().parent, stage, stage, '')
            assert [metadata[p]['version'] for p in selected if metadata[p]['id'] == mod_id] == ['6.4.10+local']
            assert set(rule_owners) == {pack, older} and set(selected).isdisjoint(rule_owners)
        pinned, _ = select_fabric_modules(inputs, rules, inputs, metadata, args.loader.resolve(), [],
                                          Path(__file__).resolve().parent, stage, stage, '')
        assert pinned == inputs
    print('Fabric nested module selection passed in both pack orders')


if __name__ == '__main__':
    main()
