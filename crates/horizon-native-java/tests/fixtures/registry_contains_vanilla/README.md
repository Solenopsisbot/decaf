# `containsKey`/`get`/`getOptional` oracle for a built-in registry (#721)

`java25.txt` is the unmodified stdout of `Capture` on Temurin 25.0.5+8 with the
real 26.3 server jar and its bundled libraries. It holds the six booleans
`demo.Probe.rows()` asks `BuiltInRegistries.ITEM` for:

| id | `containsKey` | `getOptional` | `get` |
| --- | --- | --- | --- |
| `minecraft:stone` (vanilla) | `true` | present | present |
| `demo:test_item` (mod-registered) | `true` | present | present |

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

The host is one jar's: an id it did not observe may still be in the game
registry because another mod registered it, so an absent id is counted, never
answered `false`. That covers:

- `BuiltInRegistries.ITEM.containsKey/getOptional/get(minecraft:not_a_real_item)`
  — Java: `false` / empty / empty.
- `BuiltInRegistries.BLOCK.containsKey(minecraft:black_bed)` — Java: `true`
  (the captured `Blocks` table holds 878 of the registry's 1,286 entries; the
  dyed blocks are registered from another 26.3 class).
- `BuiltInRegistries.BLOCK.containsKey(minecraft:not_a_real_block)` — Java:
  `false`.

Those Java answers were run on the same JDK 25 / 26.3 jar as above; the Rust
fixture asserts the counted call for each.