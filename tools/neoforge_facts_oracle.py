#!/usr/bin/env python3
"""Run NeoForge 26.3 facts and compare Decaf declarations.

Third-party files live under /home/solenopsisbot/coding/hj-scratch/neoforge-facts-oracle.
"""
from __future__ import annotations
import argparse, json, os, shutil, subprocess, urllib.request, zipfile
from pathlib import Path
from typing import Iterable
ROOT = Path(__file__).resolve().parents[1]
ORACLE_ROOT = Path('/home/solenopsisbot/coding/hj-scratch/neoforge-facts-oracle')
VERSION = os.environ.get('DECAF_NEOFORGE', '26.3.0.101')
JDK25 = Path(os.environ.get('DECAF_JDK25', '/home/solenopsisbot/coding/hj-scratch/jdk25/jdk-25.0.5+8'))
MAVEN = 'https://maven.neoforged.net/releases/net/neoforged/neoforge'
MIN_FREE = 6 * 1024 ** 3
SERVER_PROPERTIES = 'level-type=minecraft\\:flat\nonline-mode=false\nserver-port=0\nspawn-protection=0\nview-distance=2\nsimulation-distance=2\ngenerate-structures=false\nspawn-monsters=false\nspawn-animals=false\n'

def ensure_disk():
    free = shutil.disk_usage(Path.home()).free
    if free < MIN_FREE:
        raise RuntimeError(f'only {free / 1024 ** 3:.2f} GiB is free under {Path.home()}')

def java(name):
    p = JDK25 / 'bin' / name
    if not p.exists():
        raise RuntimeError(f'JDK executable missing: {p}')
    return p

def install():
    ensure_disk()
    home = ORACLE_ROOT / VERSION
    args = home / f'libraries/net/neoforged/neoforge/{VERSION}/unix_args.txt'
    if args.exists():
        return home
    ORACLE_ROOT.mkdir(parents=True, exist_ok=True)
    installer = ORACLE_ROOT / f'neoforge-{VERSION}-installer.jar'
    if not installer.exists():
        with urllib.request.urlopen(f'{MAVEN}/{VERSION}/neoforge-{VERSION}-installer.jar', timeout=180) as r:
            installer.write_bytes(r.read())
    with (ORACLE_ROOT / f'install-{VERSION}.log').open('w') as log:
        subprocess.run([str(java('java')), '-jar', str(installer), '--installServer', str(home)], cwd=ORACLE_ROOT, stdout=log, stderr=subprocess.STDOUT, check=True)
    return home

def libraries(home):
    root = home / 'libraries'
    first = [root / f'net/neoforged/neoforge/{VERSION}/neoforge-{VERSION}-server.jar', root / f'net/neoforged/neoforge/{VERSION}/neoforge-{VERSION}-universal.jar']
    rest = sorted((p for p in root.rglob('*.jar') if p not in first and 'slim' not in p.name and ('extra' not in p.name) and (not p.name.endswith('-unpacked.jar'))))
    return [p for p in [*first, *rest] if p.exists()]

def build_exporter(home):
    source = ROOT / 'tools/neoforge_facts_oracle_src'
    out = ORACLE_ROOT / 'build' / VERSION
    jar = out / 'decaf-neoforge-facts-oracle.jar'
    sources = sorted(source.rglob('*.java'))
    resources = [p for p in source.rglob('*') if p.is_file() and p.suffix != '.java']
    if jar.exists() and jar.stat().st_mtime >= max((p.stat().st_mtime for p in [*sources, *resources])):
        return jar
    classes = out / 'classes'
    shutil.rmtree(classes, ignore_errors=True)
    classes.mkdir(parents=True)
    result = subprocess.run([str(java('javac')), '--release', '25', '-proc:none', '-nowarn', '-cp', os.pathsep.join(map(str, libraries(home))), '-d', str(classes), *map(str, sources)], capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(f'exporter compilation failed:\n{result.stdout}{result.stderr}')
    jar.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(jar, 'w', zipfile.ZIP_DEFLATED) as z:
        for p in sorted(classes.rglob('*.class')):
            z.write(p, p.relative_to(classes).as_posix())
        for p in resources:
            z.write(p, p.relative_to(source).as_posix())
    return jar

def mod_ids(jar):
    try:
        import tomllib
        with zipfile.ZipFile(jar) as z:
            for name in ('META-INF/neoforge.mods.toml', 'META-INF/mods.toml'):
                if name in z.namelist():
                    data = tomllib.loads(z.read(name).decode('utf-8', 'replace'))
                    return [str(m['modId']) for m in data.get('mods', []) if m.get('modId')]
    except (OSError, ValueError, zipfile.BadZipFile):
        pass
    return []

def server_run(home, jars, namespaces, output):
    ensure_disk()
    run = ORACLE_ROOT / 'runs/export'
    shutil.rmtree(run, ignore_errors=True)
    (run / 'mods').mkdir(parents=True)
    (run / 'libraries').symlink_to(home / 'libraries')
    (run / 'eula.txt').write_text('eula=true\n')
    (run / 'server.properties').write_text(SERVER_PROPERTIES)
    for jar in jars:
        target = run / 'mods' / jar.name
        target.unlink(missing_ok=True)
        target.symlink_to(jar.resolve())
    output = output.resolve()
    output.parent.mkdir(parents=True, exist_ok=True)
    output.unlink(missing_ok=True)
    log_path = run / 'server.log'
    args = home / f'libraries/net/neoforged/neoforge/{VERSION}/unix_args.txt'
    with log_path.open('w') as log:
        subprocess.run([str(java('java')), '-Xmx4G', f'-Dhorizon.oracle.out={output}', f'-Dhorizon.oracle.namespaces={namespaces}', f'@{args}', 'nogui'], cwd=run, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT, timeout=900, check=False)
    if not output.exists():
        raise RuntimeError('NeoForge exporter wrote no facts:\n' + '\n'.join(log_path.read_text(errors='replace').splitlines()[-60:]))

def export_facts(jars, output, deps=None):
    home = install()
    exporter = build_exporter(home)
    namespaces = sorted({i for j in jars for i in mod_ids(j)})
    if not namespaces:
        raise RuntimeError('none of the selected jars has NeoForge metadata')
    server_run(home, [*jars, *(deps or []), exporter], ','.join(namespaces), output)
    facts = json.loads(Path(output).read_text())
    print(f"{output}: {len(facts.get('blocks', {}))} blocks, {len(facts.get('items', {}))} items")
    return facts

def build_probe():
    scratch = ROOT / 'scratch'
    scratch.mkdir(exist_ok=True)
    probe = scratch / 'horizon-native-java'
    if probe.exists():
        return probe
    box = 'decaf-content-oracle'
    command = ['agentbox', 'run', '--id', box, '--snapshot', 'decaf-dev', '--timeout', '90m', '-e', 'PATH=/opt/jdk25/bin:/root/.cargo/bin:/usr/local/bin:/usr/bin:/bin', '-e', 'JAVA_HOME=/opt/jdk25', '-e', 'RUSTC_WRAPPER=sccache', '-e', 'CARGO_INCREMENTAL=0', '-e', 'CARGO_BUILD_JOBS=4', '-e', 'CARGO_PROFILE_DEV_DEBUG=0', '-e', 'CARGO_PROFILE_TEST_DEBUG=0', '--cache', 'cargo-reg-decaf-{{hash:Cargo.lock}}=/root/.cargo/registry,/root/.cargo/git', '--pull', 'scratch/horizon-native-java', '--', 'env -u RUST_MIN_STACK cargo build --locked --profile fast -p horizon-native-java && mkdir -p scratch && cp target/fast/horizon-native-java scratch/horizon-native-java']
    try:
        subprocess.run(command, cwd=ROOT, check=True)
    finally:
        subprocess.run(['agentbox', 'destroy', box], cwd=ROOT, check=False, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not probe.exists():
        raise RuntimeError('agentbox did not pull scratch/horizon-native-java')
    probe.chmod(493)
    return probe

def run_probe(probe, jar, deps):
    command = [str(probe), '--json', '--game-version', '26.3']
    command.extend((a for d in deps for a in ('--link', str(d))))
    command.extend([str(jar), 'neoforge'])
    result = subprocess.run(command, cwd=ROOT, text=True, capture_output=True, timeout=900, check=False)
    for line in reversed(result.stdout.splitlines()):
        try:
            value = json.loads(line)
        except json.JSONDecodeError:
            continue
        if isinstance(value, dict):
            return value
    raise RuntimeError(f'Decaf produced no JSON for {jar}:\n{result.stdout[-4000:]}\n{result.stderr[-4000:]}')

def markdown_report(rows):
    lines = ['# Decaf CONTENT differential oracle', '', 'The oracle runs NeoForge 26.3.0.101 with the Decaf-owned exporter and compares schema-3 facts with the native probe. An omitted field is evaluated as the selected template value. Differences are silent wrong-answer candidates.', '', 'Run it with `python3 tools/neoforge_facts_oracle.py run --jars ~/horizon-corpus/neoforge --limit 5 --report docs/content-oracle.md`.', '', '| mod | probe status | ids registered | ids matching fully | mismatches by field |', '|---|---|---:|---:|---|']
    causes = {}
    for mod, result in rows:
        fields = result.get('mismatches_by_field', {})
        causes.update({f: causes.get(f, 0) + int(c) for f, c in fields.items()})
        details = ', '.join((f'{f}: {c}' for f, c in fields.items())) or 'none'
        lines.append(f"| `{mod}` | {result.get('probe_status', 'unknown')} | {result.get('ids_registered', 0)} | {result.get('ids_matching_fully', 0)} | {details} |")
    lines += ['', '## Top mismatch causes', '']
    lines += [f'- `{f}`: {c} declaration(s) differ' for f, c in sorted(causes.items(), key=lambda x: (-x[1], x[0]))] or ['- No mismatches were observed.']
    lines += ['', 'Concrete fixes are around `inferred_declaration` (approximately lines 7843-7906) and `block_declaration_properties` (approximately lines 18312-18346) in `crates/horizon-native-java/src/lib.rs`. Capture sound, light emission, map colour, state shapes, and item durability when exact, or count the declaration.', '']
    return '\n'.join(lines)

def run_command(args):
    source = Path(args.jars).expanduser()
    jars = sorted(source.glob('*.jar'))[:args.limit]
    if not jars:
        raise RuntimeError(f'no jars found in {source}')
    deps = sorted(Path(args.deps).expanduser().glob('*.jar')) if args.deps else []
    facts = export_facts(jars, Path(args.facts), deps)
    probe = Path(args.probe) if args.probe else build_probe()
    from content_oracle_compare import compare_facts, facts_for_namespaces
    rows = []
    for jar in jars:
        report = run_probe(probe, jar, deps)
        result = compare_facts(facts_for_namespaces(facts, set(mod_ids(jar))), report)
        result['probe_status'] = report.get('status', 'unknown')
        result['probe_error'] = report.get('error', '')
        rows.append((jar.stem, result))
        print(f"{jar.name}: {result['ids_matching_fully']}/{result['ids_registered']} fully matching")
    path = Path(args.report)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(markdown_report(rows) + '\n## Probe refusals\n\n' + '\n'.join((f"- `{m}` stopped before registration comparison: {' '.join(str(r.get('probe_error', '')).split())}" for m, r in rows if r.get('probe_status') == 'error')) + '\n')

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    e = sub.add_parser('export')
    e.add_argument('--jars', required=True)
    e.add_argument('--deps')
    e.add_argument('--out', required=True, type=Path)
    r = sub.add_parser('run')
    r.add_argument('--jars', required=True)
    r.add_argument('--deps')
    r.add_argument('--limit', type=int, default=5)
    r.add_argument('--facts', type=Path, default=ROOT / 'scratch/neoforge-facts.json')
    r.add_argument('--probe')
    r.add_argument('--report', type=Path, default=ROOT / 'docs/content-oracle.md')
    args = parser.parse_args()
    if args.command == 'export':
        jars = sorted(Path(args.jars).expanduser().glob('*.jar'))
        if not jars:
            parser.error('--jars contains no jars')
        export_facts(jars, args.out, sorted(Path(args.deps).expanduser().glob('*.jar')) if args.deps else [])
    else:
        run_command(args)
if __name__ == '__main__':
    try:
        main()
    except (OSError, RuntimeError, subprocess.SubprocessError) as error:
        raise SystemExit(f'neoforge_facts_oracle: {error}') from error
