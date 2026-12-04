# `containsKey`/`get`/`getOptional` oracle for a built-in registry (#721)

`java25.txt` is the unmodified stdout of `Capture` on Temurin 25.0.5+8 with the
real 26.3 server jar and its bundled libraries. It holds the nine booleans
`demo.Probe.rows()` asks `BuiltInRegistries.ITEM` for:

| row | id | `containsKey` | `getOptional` | `get` |
| --- | --- | --- | --- | --- |
| vanilla | `minecraft:stone` | `true` | present | present |
| mod-registered | `demo:test_item` | `true` | present | present |
| missing | `minecraft:not_a_real_item` | `false` | empty | empty |

`demo:test_item` is registered the way a mod's registry step registers into a
built-in registry: on a bootstrapped game the registry is frozen, so `Capture`
unfreezes `BuiltInRegistries.ITEM` (NeoForge does this for the registry step),
registers the entry, and binds its holder to the value — the work
`MappedRegistry.freeze()` does for every entry it holds. `Probe.rows()` then
runs unchanged, as it does under Decaf, where the probe's own `register()`
call is the host's modelled `Registry.register`.

## Capturing

From the checkout root, set `JAVA_HOME` to JDK 25.0.5+8 and `GAME_ROOT` to an
extracted 26.3 server bundle containing
`META-INF/versions/26.3/server-26.3.jar` and `META-INF/libraries`:

```sh
python3 - <<'PY'
import os
from pathlib import Path
import subprocess

jdk = Path(os.environ['JAVA_HOME']) / 'bin'
game = Path(os.environ['GAME_ROOT'])
classpath = ':'.join(str(path) for path in game.rglob('*.jar'))
fixture = Path('crates/horizon-native-java/tests/fixtures/registry_contains_vanilla')
classes = Path('scratch/registry-contains/classes').resolve()
classes.mkdir(parents=True, exist_ok=True)
subprocess.run([str(jdk / 'javac'), '--release', '21', '-cp', classpath,
                '-d', str(classes), str(fixture / 'demo/Probe.java'),
                str(fixture / 'oracle/Capture.java')], check=True)
result = subprocess.run([str(jdk / 'java'), '-cp', f'{classes}:{classpath}',
                         'Capture'], cwd=classes.parent, text=True, capture_output=True, check=True)
(fixture / 'java25.txt').write_text(result.stdout)
PY
```

## Rows Decaf counts

The block registry's contents are **not** complete in the model: the captured
`Blocks` table holds 878 of the registry's 1,286 entries (`minecraft:black_bed`
and the other dyed blocks are registered from another 26.3 class). So Decaf
counts both of these instead of answering, and the Rust fixture asserts the
counted call:

- `BuiltInRegistries.BLOCK.containsKey(minecraft:black_bed)` — Java: `true`
- `BuiltInRegistries.BLOCK.containsKey(minecraft:not_a_real_block)` — Java:
  `false`

Both were run on the same JDK 25 / 26.3 jar as above. The item registry's
table is complete (1,658 = its real `keySet()`), and the entity type table is
complete (161 = its real `keySet()`), so those two registries answer an absent
id exactly.