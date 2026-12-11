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


def exercise(work, hotspot, interpreter=None):
    here = Path(__file__).resolve().parent
    src = here / 'tests'
    rt = here.parents[1] / 'java/decaf/rt'
    api, mod, out = work / 'api.jar', work / 'mod.jar', work / 'generated'
    data = work / 'LibraryData.java'
    data.write_text('package lib; public class LibraryData { public final String text; public final boolean flag;'
                    ' public LibraryData(String text, boolean flag) { this.text=text; this.flag=flag; } }')
    failure = work / 'LibraryFailure.java'
    failure.write_text('package lib; public class LibraryFailure extends RuntimeException {'
                       ' public LibraryFailure(String message) { super(message); } }')
    # ShimGen admits a static in a prologue by exact name (PURE_STATICS), never by its body,
    # so the fixture's stand-in for commons-lang3's escapeJava can mark what it did.
    escape = work / 'StringEscapeUtils.java'
    escape.write_text('package org.apache.commons.lang3; public class StringEscapeUtils {'
                      ' public static String escapeJava(String s) { return "escaped:" + s; } }')
    lib = work / 'library.jar'
    run('javac', '--release', '25', '-d', work / 'lib', data, failure, escape)
    jar(lib, work / 'lib')
    identifier = work / 'Identifier.java'
    identifier.write_text('package net.minecraft.resources; public class Identifier extends '
                          'net.minecraft.shimtest.Surface<Integer> {}')
    run('javac', '--release', '25', '-cp', lib, '-d', work / 'api', src / 'Surface.java', identifier)
    jar(api, work / 'api')
    source_cp = os.pathsep.join(map(str, [api, lib]))
    run('javac', '--release', '25', '-cp', source_cp, '-d', work / 'mod', src / 'Probe.java')
    jar(mod, work / 'mod', {'schemaVersion': 1, 'id': 'shimtest', 'version': '1',
                            'entrypoints': {'main': ['mod.Probe']}})
    run('python3', here / 'build.py', out, api, '--classpath', lib)
    with zipfile.ZipFile(out / 'shims.jar') as z:
        for name in z.namelist():
            assert b'BODY_SHOULD_NEVER_SURVIVE' not in z.read(name), name
    runtime, recording = work / 'rt', work / 'recording'
    # H7's decaf.rt.mixin.impl compiles only against the Mixin jars; the fixture runs no Mixin.
    # decaf.rt.logging.impl needs the logging jars; the fixture's parent has none.
    run('javac', '--release', '25', '-d', runtime,
        *[p for p in sorted(rt.rglob('*.java'))
          if not any(part in p.relative_to(rt).as_posix() for part in ('mixin/impl', 'logging/impl'))])
    run('javac', '--release', '25', '-cp', runtime, '-d', recording, here / 'SpikeShimGen.java', here / 'BridgeLanes.java', src / 'LaneProbe.java',
        src / 'Bridge.java', src / 'Refused.java', src / 'Run.java')
    cp = os.pathsep.join(map(str, [runtime, out / 'shims.jar', lib]))
    run('java', '-Xverify:all', '-cp', str(recording) + os.pathsep + cp, 'decaf.rt.Run', out / 'facts.txt', mod)
    if hotspot:
        # The mod is compiled against real declarations and run without the API jar.
        main = work / 'Entry.java'
        main.write_text('package mod; public class Entry { public void onInitialize() {'
                        ' if(net.minecraft.shimtest.Surface.absent(9)!=0) throw new AssertionError();'
                        ' if(!net.minecraft.resources.Identifier.isValidNamespace("runes")) throw new AssertionError();'
                        ' net.minecraft.shimtest.Surface.Middle alias = new Child();'
                        ' if(alias.inheritedNumber()!=0) throw new AssertionError();'
                        ' new net.minecraft.shimtest.Surface.ExternalFailure("reason");'
                        ' new net.minecraft.shimtest.Surface.Data("value");'
                        ' if(!new net.minecraft.shimtest.Surface.IndexFailure(5).getMessage().equals("Missing entry 5."))'
                        ' throw new AssertionError();'
                        ' new net.minecraft.shimtest.Surface.Tags();'
                        ' try { new net.minecraft.shimtest.Surface.ExternalThread(); }'
                        ' catch(Error ex) { if(!ex.getClass().getName().equals("decaf.rt.Refused")) throw ex; } }'
                        ' static final class Child extends net.minecraft.shimtest.Surface.Middle {} }')
        run('javac', '--release', '25', '-cp', source_cp, '-d', work / 'entry', main)
        jar(mod, work / 'entry', {'schemaVersion': 1, 'id': 'shimtest', 'version': '1',
                                  'entrypoints': {'main': ['mod.Entry']}})
        p = run(hotspot, 'run', '--facts', out / 'facts.txt', '--cp', cp, '--kind', 'main', mod,
                capture_output=True, text=True)
        report = json.loads(p.stdout)
        # The shim refuses the constructor whose superclass is a JDK class, counted. The
        # loader fails a stage in which any bridge refusal was recorded, even one the
        # mod caught, so the entrypoint's failure is that refusal and nothing else.
        refusal = ('main mod.Entry: net/minecraft/shimtest/Surface$ExternalThread#<init>()V: '
                   'external superclass constructor java/lang/Thread')
        assert report['failed'] == [refusal] and report['bridge_refusals'] == [refusal.removeprefix('main mod.Entry: ')], report
        counts = dict(report['unknown_host_calls'])
        for key in ['Surface#absent(I)I', 'Surface$Middle#inheritedNumber()I', 'Surface$ExternalThread#<init>()V']:
            assert counts['net/minecraft/shimtest/' + key] == 1, report
        assert 'net/minecraft/shimtest/Surface#inheritedNumber()I' not in counts, report
        # A copied prologue then takes the host route the real StdHost counts; this(...) that
        # ends the body leaves it to the constructor it delegated to.
        for key in ['Surface$IndexFailure#<init>(I)V', 'Surface$Tags#<init>(Ljava/util/List;)V']:
            assert counts['net/minecraft/shimtest/' + key] == 1, report
        assert 'net/minecraft/shimtest/Surface$Tags#<init>()V' not in counts, report
        assert not any('isValidNamespace' in key for key in counts), report
        if interpreter:
            canonical = run(interpreter, '--json', mod, 'main', capture_output=True, text=True)
            oracle = json.loads(canonical.stdout)
            assert oracle['status'] == 'ok', oracle
            # The bounded interpreter can create a marker for ExternalThread. HotSpot
            # must count the refusal because constructing a JDK Thread has side effects.
            member = 'net/minecraft/shimtest/Surface$Middle#inheritedNumber()I'
            assert dict(oracle['unknown_host_calls'])[member] == counts[member], (oracle, report)
            for suffix in ['ExternalFailure', 'Data']:
                key = f'net/minecraft/shimtest/Surface${suffix}#<init>(Ljava/lang/String;)V'
                assert dict(oracle['unknown_host_calls']).get(key, 0) == counts.get(key, 0), (oracle, report)
            assert not any('isValidNamespace' in key for key, _ in oracle['unknown_host_calls']), oracle
    print('shimgen fixture passed' + (' including StdHost counted path' if hotspot else ''))


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('scratch', type=Path)
    p.add_argument('--hotspot', type=Path)
    p.add_argument('--interpreter', type=Path, help='compare the owner-sensitive methods against Decaf')
    args = p.parse_args()
    args.scratch.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.scratch) as tmp:
        exercise(Path(tmp).resolve(), args.hotspot, args.interpreter)
