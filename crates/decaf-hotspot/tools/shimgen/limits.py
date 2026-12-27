#!/usr/bin/env python3
"""List member operations the pinned bridge always refuses, without running mod code."""
import argparse
from functools import cache
from pathlib import Path
import sys
import zipfile

from api_facts import parse_class


def report(directory, output):
    rows = (directory / 'facts.txt').read_text().splitlines()
    parents = {}
    explicit = "# constructor-limits 1" in rows
    refusals = {}
    for row in rows:
        if row.startswith('X '):
            _, owner, desc, parent = row.split()
            refusals[owner, desc] = parent
        if row.startswith('C '):
            _, _, owner, parent, _, _ = row.split()
            parents[owner] = parent

    @cache
    def external_parent(owner):
        parent = parents[owner]
        if parent in parents:
            return external_parent(parent)
        if parent not in ('java/lang/Object', 'java/lang/Record', 'java/lang/Enum'):
            return parent
        return None

    print('route_id\towner\tname\tdescriptor\toperation\treason', file=output)
    with zipfile.ZipFile(directory / 'shims.jar') as jar:
        fingerprint = rows[0].removeprefix('# decaf-shims 1 ')
        jar.getinfo('META-INF/decaf/shims/' + fingerprint)
        current = None
        setters = set()
        route = 0
        for row in rows:
            if not row.startswith(('M ', 'F ')):
                continue
            kind, flags, owner, name, desc, _ = row.split()
            if owner != current:
                methods = parse_class(jar.read(owner + '.class'))[4]
                setters = {(n, d) for f, n, d in methods if f & 0x1000 and n.startswith('$decaf$put$')}
                current = owner
            if kind == 'F':
                static = int(flags, 16) & 0x0008
                signature = '(' + ('' if static else 'L' + owner + ';') + desc + ')V'
                if ('$decaf$put$' + name, signature) in setters:
                    op = 'putstatic' if static else 'putfield'
                    print(route, owner, name, desc, op, 'bridge has no host write route', sep='\t', file=output)
            elif name == '<init>':
                parent = refusals.get((owner, desc)) if explicit else external_parent(owner)
                if parent:
                    print(route, owner, name, desc, 'constructor', 'external superclass ' + parent, sep='\t', file=output)
            route += 1


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path, help='matched shims.jar and facts.txt')
    report(parser.parse_args().directory, sys.stdout)
