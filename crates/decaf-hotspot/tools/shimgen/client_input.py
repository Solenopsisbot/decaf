#!/usr/bin/env python3
"""Build a local client-only shim overlay. The game jar is only read by javap."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import zipfile

HERE = Path(__file__).resolve().parent
CLIENT = json.loads((HERE / '../../facts/26.3-fabric-sources.json').read_text())[0][1]
SHIMS = '075a1a68fbab9ff9d91768a8f888fb1678f91b28c1dff5d7ee96682fa65c86fd'
FACTS = '7a993f1f2cec769a375b863303b1d4bbc9a2f74b4fbbd9623bdfa9c7437fc7a8'
KEY_MAPPING_API = '22766b3e1e10cd85a6448f252234e927b05b39eb037b7e933cf91d019c871515'
INPUT = 'com.mojang.blaze3d.platform.InputConstants'
CATEGORY = 'net.minecraft.client.KeyMapping$Category'
TABLE = "da7ef59c01393343fe9c69d4661102dd2757a403f36d437258db3e173585d161"


def require(data, digest):
    actual = hashlib.sha256(data).hexdigest()
    if actual != digest:
        raise ValueError(f'expected SHA-256 {digest}, got {actual}')


def extract(jar):
    require(jar.read_bytes(), CLIENT)

    def instructions(name):
        text = subprocess.check_output(['javap', '-J-Duser.language=en', '-c', '-p',
                                        '-classpath', jar, name], text=True)
        return [s.strip() for s in text.splitlines() if re.match(r'^\s*\d+:', s)]

    def literal(line):
        # javap escapes single quotes even in a double-quoted Java literal.
        return line.split('// String ', 1)[1].replace(r"\'", "'")

    def field(line):
        return line.split('// Field ', 1)[1].split(':', 1)[0]

    def integer(line):
        operation = line.split(':', 1)[1].strip()
        if operation.startswith('iconst_'):
            return int(operation[7:])
        op, value = operation.split()
        if op not in ('bipush', 'sipush'):
            raise ValueError(line)
        return int(value)

    cat = instructions(CATEGORY)
    categories = [(field(row), literal(cat[i - 2])) for i, row in enumerate(cat)
                  if 'putstatic' in row and 'KeyMapping$Category;' in row]
    duplicate, = [literal(row) for row in cat if '// String ' in row and '%s' in row]
    outer = subprocess.check_output(['javap', '-J-Duser.language=en', '-v', '-p',
                                     '-classpath', jar, INPUT], text=True)
    unknown, = re.findall(r'= String +#\d+ +// (.*)\\u0001$', outer, re.M)
    types = instructions(INPUT + '$Type')
    prefixes = [literal(types[i - 3]) for i, row in enumerate(types)
                if 'putstatic' in row and ':Lcom/mojang/blaze3d/platform/InputConstants$Type;' in row]
    keys = [(field(types[i - 3]), integer(types[i - 1]), literal(types[i - 2]))
            for i, row in enumerate(types) if '// Method addKey:' in row]
    # Each non-default arm of Key.getNumericKeyValue points at an integer push.
    key = instructions(INPUT + '$Key')
    digits = {int(row.split(':')[0]): integer(row) for i, row in enumerate(key[:-1])
              if 'OptionalInt.of:' in key[i + 1]}
    numeric = [(int(code), digits[int(target)]) for row in key
               if (m := re.fullmatch(r'(\d+):\s+(\d+)', row))
               for code, target in [m.groups()] if int(target) in digits]
    return json.dumps(dict(categories=categories, duplicate=duplicate, prefixes=prefixes, unknown=unknown,
                           keys=keys, numeric=numeric), separators=(',', ':')).encode()


def build(table, release, cp, output, fabric_api=None):
    if fabric_api:
        with zipfile.ZipFile(fabric_api) as api:
            module, = [n for n in api.namelist() if n.startswith('META-INF/jars/fabric-key-mapping-')]
            require(api.read(module), KEY_MAPPING_API)
    require(table, TABLE)
    require((release / 'facts.txt').read_bytes(), FACTS)
    require((release / 'shims.jar').read_bytes(), SHIMS)
    data = json.loads(table)
    quote = json.dumps
    replacements = {
        '@CATEGORIES@': '\n'.join(f'public static final Category {field} = register({quote(path)});'
                                 for field, path in data['categories']),
        '@AFTER_REGISTER@': 'SORT_ORDER.sort(decaf.rt.ClientCategoryOrder.INSTANCE);' if fabric_api else '',
        '@DUPLICATE@': quote(data['duplicate']),
        '@UNKNOWN@': quote(data['unknown']),
        '@KEYBOARD@': quote(data['prefixes'][0]),
        '@MOUSE@': quote(data['prefixes'][1]),
        '@KEYS@': '\n'.join(f'addKey({kind}, {quote(name)}, {code});'
                           for kind, code, name in data['keys']),
        '@DIGITS@': '\n'.join(f'case {key} -> OptionalInt.of({digit});'
                             for key, digit in data['numeric']),
    }
    cp = os.pathsep.join([str(release / 'shims.jar'), cp])
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as stage:
        stage = Path(stage)
        sources = []
        templates = ['KeyMapping.java', 'InputConstants.java']
        if fabric_api:
            templates.append('ClientCategoryOrder.java')
        for name in templates:
            source = (HERE / 'client' / (name + '.in')).read_text()
            for k, v in replacements.items():
                source = source.replace(k, v)
            sources.append(stage / name)
            sources[-1].write_text(source)
        compile_java = ['javac', '--release', '25', '-g:vars', '-proc:none', '-cp', cp, '-d']
        subprocess.run([*compile_java, stage, HERE / 'client/Install.java'], check=True)
        subprocess.run([*compile_java, stage / 'bodies', *sources], check=True)
        subprocess.run(['java', '-cp', os.pathsep.join([str(stage), cp]), 'decaf.rt.Install',
                        release / 'shims.jar', stage / 'bodies', stage / 'input.jar'], check=True)
        os.replace(stage / 'input.jar', output)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(required=True, dest='action')
    generate = actions.add_parser('extract')
    generate.add_argument('client', type=Path)
    generate.add_argument('table', type=Path)
    install = actions.add_parser('build')
    install.add_argument('table', type=Path)
    install.add_argument('release', type=Path)
    install.add_argument('classpath')
    install.add_argument('output', type=Path)
    install.add_argument('--fabric-api', type=Path, help='also apply the pinned key mapping module sort')
    args = parser.parse_args()
    if args.action == 'extract':
        result = extract(args.client)
        require(result, TABLE)
        args.table.write_bytes(result)
    else:
        build(args.table.read_bytes(), args.release, args.classpath, args.output, args.fabric_api)
