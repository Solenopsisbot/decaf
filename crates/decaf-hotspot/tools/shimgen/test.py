#!/usr/bin/env python3
"""Compile the API and mod separately. Optional --hotspot also proves the real StdHost counted path."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile


def run(*cmd, **kwargs):
    return subprocess.run(cmd, check=True, **kwargs)


def jar(path, classes, metadata=None):
    with zipfile.ZipFile(path, 'w') as z:
        for c in sorted(classes.rglob('*.class')):
            z.write(c, c.relative_to(classes))
        if metadata:
            z.writestr('fabric.mod.json', json.dumps(metadata))


def exercise(work, hotspot):
    here = Path(__file__).resolve().parent
    src = here / 'tests'
    rt = here.parents[1] / 'java/decaf/rt'
    api, mod, out = work / 'api.jar', work / 'mod.jar', work / 'generated'
    run('javac', '--release', '25', '-d', work / 'api', src / 'Surface.java')
    jar(api, work / 'api')
    run('javac', '--release', '25', '-cp', api, '-d', work / 'mod', src / 'Probe.java')
    jar(mod, work / 'mod', {'schemaVersion': 1, 'id': 'shimtest', 'version': '1',
                            'entrypoints': {'main': ['mod.Probe']}})
    run('python3', here / 'build.py', out, api)
    with zipfile.ZipFile(out / 'shims.jar') as z:
        for name in z.namelist():
            assert b'BODY_SHOULD_NEVER_SURVIVE' not in z.read(name), name
    runtime, recording = work / 'rt', work / 'recording'
    run('javac', '--release', '25', '-d', runtime, *sorted(rt.rglob('*.java')))
    run('javac', '--release', '25', '-cp', runtime, '-d', recording, here / 'SpikeShimGen.java', here / 'BridgeLanes.java', src / 'LaneProbe.java',
        src / 'Bridge.java', src / 'Run.java')
    cp = os.pathsep.join(map(str, [runtime, out / 'shims.jar']))
    run('java', '-Xverify:all', '-cp', str(recording) + os.pathsep + cp, 'decaf.rt.Run', out / 'facts.txt', mod)
    if hotspot:
        # Use a plain mod object to isolate the single counted call.
        main = work / 'Entry.java'
        main.write_text('package mod; public class Entry { public void onInitialize() {'
                        ' if(net.minecraft.shimtest.Surface.absent(9)!=0) throw new AssertionError(); } }')
        run('javac', '--release', '25', '-cp', api, '-d', work / 'entry', main)
        jar(mod, work / 'entry', {'schemaVersion': 1, 'id': 'shimtest', 'version': '1',
                                  'entrypoints': {'main': ['mod.Entry']}})
        p = run(hotspot, 'run', '--facts', out / 'facts.txt', '--cp', cp, '--kind', 'main', mod,
                capture_output=True, text=True)
        report = json.loads(p.stdout)
        assert report['failed'] == [] and report['bridge_refusals'] == [], report
        assert report['unknown_host_calls'] == [['net/minecraft/shimtest/Surface#absent(I)I', 1]], report
    print('shimgen fixture passed' + (' including StdHost counted path' if hotspot else ''))


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('scratch', type=Path)
    p.add_argument('--hotspot', type=Path)
    args = p.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.scratch) as tmp:
        exercise(Path(tmp).resolve(), args.hotspot)
