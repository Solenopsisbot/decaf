# Real 26.3 registry oracle

`java25.txt` contains the unmodified stdout of `Capture` on Temurin
25.0.5+8 with the real 26.3 server jar and its bundled libraries. The runner
preserves stdout before `SharedConstants.tryDetectVersion()` and
`Bootstrap.bootStrap()` redirect the game's logging streams.

From the checkout root, set `JAVA_HOME` to JDK 25.0.5+8 and `GAME_ROOT` to an
extracted 26.3 server bundle containing `META-INF/versions/26.3/server-26.3.jar`
and `META-INF/libraries`. This command writes all temporary classes under
`scratch/registry-real` and captures the probe directly against game classes.

```sh
python3 - <<'PY'
import os
from pathlib import Path
import subprocess

jdk = Path(os.environ['JAVA_HOME']) / 'bin'
game = Path(os.environ['GAME_ROOT'])
classpath = ':'.join(str(path) for path in game.rglob('*.jar'))
fixture = Path('crates/horizon-native-java/tests/fixtures/registry_holders')
classes = Path('scratch/registry-real/classes').resolve()
classes.mkdir(parents=True, exist_ok=True)
subprocess.run([str(jdk / 'javac'), '--release', '21', '-cp', classpath,
                '-d', str(classes), str(fixture / 'demo/Probe.java'),
                str(fixture / 'oracle/Capture.java')], check=True)
result = subprocess.run([str(jdk / 'java'), '-cp', f'{classes}:{classpath}',
                         'Capture'], cwd=classes.parent, text=True, capture_output=True, check=True)
(fixture / 'java25.txt').write_text(result.stdout)
PY
```

The first row distinguishes registry values from holder references. Its sixth
column compares a block value with `Registry.get(Identifier).get()` and is
`false`. The second row checks the holder's concrete class, binding, identity
across Identifier/ResourceKey lookups, value, identifier/key predicates, and
interned key. `getOptional(ResourceKey)` returns the value.

Unknown rows are exercised individually by the Rust fixture and assert counted
calls. These registry reads have no mutating effects, and the fixture confirms
that a later known membership read still answers exactly.

`java25-absent.txt` is the five absent-id probes
(`unknownItemGet`, `unknownItemKeyGet`, `unknownItemKeyOptional`,
`unknownEntityContains`, `unknownEntityGet`) captured on the same JDK 25 /
26.3 run. `minecraft:item` and `minecraft:entity_type` hold their complete
captured `keySet()`s (1,658 and 161 entries), so each is Java's `false` and
Decaf answers it exactly instead of counting (#721).
