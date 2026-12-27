#!/usr/bin/env python3
"""Link every class in each mod and its nested jars. The Java harness never initializes them."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile
import zipfile


def nested(path, tmp):
    with zipfile.ZipFile(path) as jar:
        for n in sorted(jar.namelist()):
            if n.startswith(('META-INF/jars/', 'META-INF/jarjar/')) and n.endswith('.jar'):
                data = jar.read(n)
                child = tmp / (hashlib.sha256(data).hexdigest() + '.jar')
                if not child.exists():
                    child.write_bytes(data)
                yield child
                yield from nested(child, tmp)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('classpath', help="Verify.class, the runtime and the real libraries")
    parser.add_argument('output', type=Path, help="Directory containing facts.txt and shims.jar")
    parser.add_argument('mods', type=Path, nargs='+')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(dir=args.output) as temp:
        tmp = Path(temp)
        rows = ['\t'.join(map(str, [p, *nested(p, tmp)])) for p in args.mods]
        (tmp / 'mods').write_text('\n'.join(rows) + '\n')
        subprocess.run(['java', '-Xmx1500m', '-Xverify:all', '-cp', args.classpath, 'decaf.rt.Verify',
                        'corpus', args.output, tmp / 'mods'], check=True)
