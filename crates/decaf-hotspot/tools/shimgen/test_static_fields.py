#!/usr/bin/env python3
"""Read unmodelled static reference fields of a generated surface on the real host.

The interpreter counts a `getstatic` it cannot answer exactly and hands the mod a value
that refuses on use. A shim static reference field the host does not model must not do
worse: never a null that a mod can read as the game's own value. This probe reads several
(`Blocks.COPPER_LANTERN` among them) and fails if any answers null instead of refusing.

```sh
python3 tools/shimgen/test_static_fields.py scratch/surface \
  --shims scratch/h3/shims.jar --facts scratch/h3/facts.txt \
  --hotspot crates/decaf-hotspot/target/release/decaf-hotspot \
  --classes scratch/h3/classes --libs scratch/repro/libs
```
"""
import argparse
import json
import os
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path

PROBE = '''package probe;

import net.minecraft.world.item.Items;
import net.minecraft.world.level.block.Blocks;

public final class Fields {
    /** Read one unmodelled reference field. The refusal is counted; keep reading the rest. */
    static void refused(int which) {
        try {
            Object value = switch (which) {
                case 0 -> Blocks.COPPER_LANTERN;
                case 1 -> Blocks.COPPER_BARS;
                case 2 -> Blocks.COPPER_CHAIN;
                case 3 -> Items.COPPER_LANTERN;
                default -> throw new AssertionError(which);
            };
            throw new AssertionError("unmodelled static answered " + value);
        } catch (decaf.rt.Refused expected) {
        }
    }

    /** The host models these exactly; the guard must hand the model's value through. */
    static void present(Object value, String name) {
        if (value == null) throw new AssertionError(name + " answered null");
    }

    public void onInitialize() {
        for (int i = 0; i < 4; i++) refused(i);
        present(Blocks.LANTERN, "Blocks.LANTERN");
        present(Blocks.SOUL_LANTERN, "Blocks.SOUL_LANTERN");
    }
}
'''


def run(*cmd, **kwargs):
    return subprocess.run(cmd, check=True, **kwargs)


def exercise(work, args):
    probe = work / 'probe'
    probe.mkdir()
    source = probe / 'Fields.java'
    source.write_text(PROBE)
    compile_cp = os.pathsep.join(map(str, [args.classes, args.shims]))
    run('javac', '--release', '25', '-cp', compile_cp, '-d', probe / 'classes', source)
    jar = work / 'probe.jar'
    with zipfile.ZipFile(jar, 'w') as archive:
        archive.write(probe / 'classes' / 'probe' / 'Fields.class', 'probe/Fields.class')
        archive.writestr('fabric.mod.json', json.dumps(
            {'schemaVersion': 1, 'id': 'staticfields', 'version': '1',
             'entrypoints': {'main': ['probe.Fields']}}))
    cp = os.pathsep.join(map(str, [args.classes, args.shims, *sorted(args.libs.glob('*.jar'))]))
    report = work / 'report.json'
    command = [str(args.hotspot), 'run', '--kind', 'main', '--facts', str(args.facts),
               '--cp', cp, '--report-file', str(report), str(jar)]
    if shutil.which('unshare') and not args.no_isolation:
        command = ['unshare', '-rn', *command]
    run(*command, text=True)
    facts = json.loads(report.read_text())
    descriptor = 'Lnet/minecraft/world/level/block/WeatheringCopperCollection;'
    assert facts.get('status') == 'ok', facts
    assert facts.get('entrypoints') == ['probe.Fields'], facts

    calls = facts['unknown_host_calls']
    calls = dict(calls) if isinstance(calls, list) else calls
    assert set(calls) == {key + descriptor for key in PROBE_KEYS.values()}, calls
    assert all(count == 1 for count in calls.values()), calls

    refusals = facts['bridge_refusals']
    assert refusals, 'unmodelled static fields answered without a refusal: ' + json.dumps(facts['failed'])
    assert len(refusals) == len(PROBE_KEYS), refusals
    for key in PROBE_KEYS.values():
        expected = f'counted static field {key}{descriptor}'
        assert refusals.count(expected) == 1, (expected, refusals)
    # H5a fails the stage for a counted refusal even when the mod catches it: the run is
    # refused at the same site either way, so this is the honest verdict, not a silent null.
    assert facts['verdict'] == 'refused', facts
    assert facts['failed'] == ['main probe.Fields: ' + refusals[0]], facts
    assert facts['outside_context_refusals'] == 0, facts
    print(f'static field fixture passed: {len(PROBE_KEYS)} unmodelled reference fields refused')


PROBE_KEYS = {field[0]: field[1] for field in (
    ('copper_lantern', 'net/minecraft/world/level/block/Blocks#COPPER_LANTERN'),
    ('copper_bars', 'net/minecraft/world/level/block/Blocks#COPPER_BARS'),
    ('copper_chain', 'net/minecraft/world/level/block/Blocks#COPPER_CHAIN'),
    ('item_copper_lantern', 'net/minecraft/world/item/Items#COPPER_LANTERN'),
)}


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('scratch', type=Path)
    p.add_argument('--shims', type=Path, required=True, help='generated shims.jar')
    p.add_argument('--facts', type=Path, required=True, help='the facts.txt that generated it')
    p.add_argument('--hotspot', type=Path, required=True, help='the decaf-hotspot executable')
    p.add_argument('--classes', type=Path, required=True, help='the compiled decaf/rt classes')
    p.add_argument('--libs', type=Path, required=True, help='the real library jars on the runtime class path')
    p.add_argument('--no-isolation', action='store_true', help='do not wrap the JVM in `unshare -rn`')
    values = p.parse_args()
    for name in ('shims', 'facts', 'hotspot', 'classes'):
        if not getattr(values, name).exists():
            raise SystemExit(f'{name} not found: {getattr(values, name)}')
    values.scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=values.scratch) as tmp:
        exercise(Path(tmp).resolve(), values)