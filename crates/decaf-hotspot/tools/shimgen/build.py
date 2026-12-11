#!/usr/bin/env python3
"""Generate a shim jar and its matching route table with JDK 25. Input order is precedence."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile


def expand(path, work, origins):
    with zipfile.ZipFile(path) as jar:
        # The vanilla distribution is a bundler. Its real libraries belong on the
        # application classpath. Fabric API modules and FML coremods belong in the shim.
        versions = sorted(n for n in jar.namelist() if n.startswith('META-INF/versions/') and n.endswith('.jar'))
        if versions:
            if len(versions) != 1:
                raise ValueError(f'ambiguous server bundle {path}: {versions}')
            children = versions
        else:
            yield path
            if 'fabric.mod.json' in jar.NameToInfo:
                metadata = json.loads(jar.read('fabric.mod.json'))
                children = [entry['file'] for entry in metadata.get('jars', [])
                            if not Path(entry['file']).name.startswith('mixinextras-')]
            else:
                children = sorted(n for n in jar.namelist() if n.startswith(('META-INF/jars/', 'META-INF/jarjar/'))
                                  and n.endswith('.jar') and not Path(n).name.startswith('mixinextras-'))
        for name in children:
            data = jar.read(name)
            digest = hashlib.sha256(data).hexdigest()
            child = work / (digest + '.jar')
            child.write_bytes(data)
            origins.append([name, digest])
            yield from expand(child, work, origins)


def select_fabric_modules(inputs, rules, roots, metadata, loader, origins, here, stage, classes, classpath):
    # The distribution identifies its modules. Newer packs can also introduce an
    # official module carrying the Fabric API lifecycle marker.
    modules = {meta['id'] for p, meta in metadata.items()
               if 'fabric-api:module-lifecycle' in meta.get('custom', {})
               or (p in inputs and p not in roots and meta['id'].startswith('fabric-'))}
    candidates = {p: meta for p, meta in metadata.items() if meta['id'] in modules}
    if candidates:
        if not loader:
            raise ValueError("Fabric API version selection requires Fabric Loader")
        # An explicitly installed module is a root candidate. A nested copy cannot replace it.
        pinned = {}
        for path in roots:
            if path not in candidates:
                continue
            name = candidates[path]['id']
            if name in pinned and pinned[name] != path:
                raise ValueError(f"multiple installed Fabric modules named {name}")
            pinned[name] = path
        paths = [p for p in candidates if pinned.get(candidates[p]['id'], p) == p]
        table = stage / 'versions.tsv'
        with table.open('w') as rows:
            for path in paths:
                meta = candidates[path]
                fields = [base64.b64encode(meta[k].encode('utf-8')).decode('ascii') for k in ('id', 'version')]
                print(*fields, sep='\t', file=rows)
        tool_cp = os.pathsep.join([str(classes), str(loader), classpath])
        subprocess.run(['javac', '--release', '25', '-cp', tool_cp, '-d', classes,
                        here / 'fabric/FabricVersions.java'], check=True)
        result = subprocess.run(['java', '-cp', tool_cp, 'decaf.tools.FabricVersions', table],
                                check=True, text=True, stdout=subprocess.PIPE)
        selected = [paths[int(line)] for line in result.stdout.splitlines()]
        winners = {metadata[p]['id']: p for p in selected}
        inputs = [winners[metadata[p]['id']] if p in candidates else p for p in inputs]
        inputs = list(dict.fromkeys(inputs + selected))
        rules = [p for p in rules if p not in candidates]
        for mod_id, path in winners.items():
            origins.append([f"selected:{mod_id}@{metadata[path]['version']}", hashlib.sha256(path.read_bytes()).hexdigest()])
    return inputs, rules


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('out', type=Path)
    parser.add_argument('api', type=Path, nargs='+')
    parser.add_argument('--fabric-rules', '--fabric-pack', type=Path, action='append', default=[], metavar='MOD_JAR',
                        help="Resolve this pack mod's nested API modules and apply its declared class tweakers")
    parser.add_argument('--neoforge-rules', type=Path, action='append', default=[], metavar='MOD_JAR',
                        help="Include the access transformers declared by this mod and its nested jars")
    parser.add_argument('--classpath', default='', help="Real libraries used for host-value adapters")
    parser.add_argument('--abi', choices=('lanes', 'boxed'), default='lanes',
                        help="Stub call ABI: H2's lanes where the runtime Bridge has them (default), or the "
                             "boxed Bridge.call ABI every stub of the pinned Fabric release uses")
    args = parser.parse_args()
    args.out = args.out.resolve()
    args.api = [path.resolve() for path in args.api]
    args.fabric_rules = [path.resolve() for path in args.fabric_rules]
    args.neoforge_rules = [path.resolve() for path in args.neoforge_rules]
    args.classpath = os.pathsep.join(os.path.abspath(p) for p in args.classpath.split(os.pathsep) if p)
    here = Path(__file__).resolve().parent
    args.out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.out) as tmp:
        stage = Path(tmp)
        classes = stage / 'classes'
        runtime = here.parents[1] / 'java/decaf/rt'
        # H7's decaf.rt.mixin.impl compiles only against the Mixin jars, and generating shims
        # does not use it, so it is left out as tests/neoforge/build.sh leaves it out; so is
        # decaf.rt.logging.impl, which compiles only against the logging jars.
        sources = [p for p in sorted(runtime.rglob('*.java'))
                   if not any(part in p.relative_to(runtime).as_posix() for part in ('mixin/impl', 'logging/impl'))]
        subprocess.run(['javac', '--release', '25', '-d', classes, *sources,
                        *sorted(here.glob('*.java'))], check=True)
        inputs, origins = [], []
        for path in args.api:
            origins.append([path.name, hashlib.sha256(path.read_bytes()).hexdigest()])
            inputs.extend(expand(path, stage, origins))
        tweakers = []
        rules = []
        for path in args.fabric_rules:
            origins.append([path.name, hashlib.sha256(path.read_bytes()).hexdigest()])
            rules.extend(expand(path, stage, origins))
        metadata = {}
        for path in dict.fromkeys([*inputs, *rules]):
            with zipfile.ZipFile(path) as z:
                if 'fabric.mod.json' in z.NameToInfo:
                    metadata[path] = json.loads(z.read('fabric.mod.json'))
        loader = next((p for p in inputs if metadata.get(p, {}).get('id') == 'fabricloader'), None)
        if rules:
            inputs, rules = select_fabric_modules(inputs, rules, [*args.api, *args.fabric_rules], metadata, loader, origins,
                                                 here, stage, classes, args.classpath)
        for path in dict.fromkeys([*inputs, *rules]):
            meta = metadata.get(path, {})
            if 'accessWidener' in meta:
                tweakers.append([str(path), meta['id'], meta['accessWidener']])
        if tweakers:
            if not loader:
                raise ValueError("Fabric class tweakers require the matching Fabric Loader jar")
            (stage / 'tweakers.tsv').write_text(''.join('\t'.join(r) + '\n' for r in tweakers))
            tool_cp = os.pathsep.join([str(classes), str(loader), args.classpath])
            subprocess.run(['javac', '--release', '25', '-cp', tool_cp, '-d', classes,
                            here / 'fabric/FabricSurface.java'], check=True)
            subprocess.run(['java', '-cp', tool_cp, 'decaf.tools.FabricSurface', stage, *inputs], check=True, cwd=stage)
            inputs.insert(0, stage / 'fabric-surface.jar')
        rule_jars = []
        for path in args.neoforge_rules:
            origins.append([path.name, hashlib.sha256(path.read_bytes()).hexdigest()])
            rule_jars.extend(expand(path, stage, origins))
        transformers, tool_jars = [], []
        for path in [*inputs, *rule_jars]:
            with zipfile.ZipFile(path) as z:
                if any(n in z.NameToInfo for n in ('net/neoforged/accesstransformer/api/AccessTransformerEngine.class',
                                                   'net/neoforged/accesstransformer/parser/AtParser.class')):
                    tool_jars.append(path)
                if 'META-INF/neoforge.mods.toml' not in z.NameToInfo:
                    continue
                import tomllib
                meta = tomllib.loads(z.read('META-INF/neoforge.mods.toml').decode('utf-8'))
                declared = [entry['file'] for entry in meta.get('accessTransformers', [])]
                if not declared and 'META-INF/accesstransformer.cfg' in z.NameToInfo:
                    declared = ['META-INF/accesstransformer.cfg']
                transformers.extend((str(path), n) for n in declared)
        if transformers:
            (stage / 'neo-at.tsv').write_text(''.join('\t'.join(r) + '\n' for r in transformers))
            tool_cp = os.pathsep.join([str(classes), *map(str, tool_jars), args.classpath])
            subprocess.run(['javac', '--release', '25', '-cp', tool_cp, '-d', classes,
                            here / 'neoforge/NeoForgeSurface.java'], check=True)
            subprocess.run(['java', '-cp', tool_cp, 'decaf.tools.NeoForgeSurface', stage, *inputs], check=True, cwd=stage)
            inputs.insert(0, stage / 'neo-surface.jar')
        subprocess.run(['java', '-Xmx1800m', f'-Ddecaf.shimgen.abi={args.abi}',
                        '-cp', os.pathsep.join(filter(None, [str(classes), args.classpath])),
                        'decaf.rt.ShimGen', '--full', stage, *inputs], check=True, cwd=stage)
        (stage / 'sources.json').write_text(json.dumps(origins, indent=2) + '\n')
        for name in ('shims.jar', 'facts.txt', 'sources.json'):
            os.replace(stage / name, args.out / name)


if __name__ == '__main__':
    main()
