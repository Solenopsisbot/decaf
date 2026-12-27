# #721 review rows: whose registry is "the registry"?

`java25.txt` is the unmodified stdout of `Capture` on Temurin 25.0.5+8 with
the real 26.3 server jar, its bundled libraries and NeoForge 26.3.0.101's
universal jar. It records what Java says when an entry is in a built-in
registry but the Decaf host (one `StdHost` per jar) may not have observed its
id:

| row | how the entry is in the game | Java |
| --- | --- | --- |
| `writable` | `WritableRegistry.register(key, value, RegistrationInfo.BUILT_IN)` | `true` |
| `filtered` | `Registry.register` with an id from `StringUtil.filterText` | `true` |
| `trimmed` | the same through `StringUtil.trimChatMessage` | `true` |
| `queryItemX` | another jar registered `othermod:x` | `true` |
| `queryEntity` | another jar registered `othermod:wisp` | `true` |
| `queryCompat` | a `DeferredRegister` never handed to a mod bus | `false` |
| `stone` | a vanilla id | `true` |

`java25-neoforge-server.txt` is the escape row, captured from a NeoForge
26.3.0.101 server (`oracle/server/`): the mod creates the register, hands it
to `compat.Escape.install` — a helper this jar does not ship, whose body calls
`register(IEventBus)` — and the oracle records `construct=false` (in the mod
constructor, before the `RegisterEvent`) and `server=true` (on
`ServerStartedEvent`, after the registry step). The host cannot see the
helper's body, so it must count the membership of that register's ids; a
register that never escaped still answers `Unregistered` exactly.

The registries are unfrozen for the registrations exactly as NeoForge does
for the registry step; `containsKey` does not need the holders bound.
`queryCompat` is Java's `false` because NeoForge only adds a register's
entries through the listener `DeferredRegister.register(IEventBus)` installs,
and this probe never installs it. Decaf knows that register never joined a
bus, so it answers that row exactly; every other row is counted (the host is
one jar's, so another mod's registration is invisible to it).

## Capturing

From the checkout root, set `JAVA_HOME` to JDK 25.0.5+8, `GAME_ROOT` to an
extracted 26.3 server bundle (`META-INF/versions/26.3/server-26.3.jar` and
`META-INF/libraries`), `NEOFORGE` to NeoForge 26.3.0.101's universal jar and
`NEOFORGE_LIBS` to the directory holding the NeoForge bus jar:

```sh
python3 - <<'PY'
import os
from pathlib import Path
import subprocess

jdk = Path(os.environ['JAVA_HOME']) / 'bin'
game = Path(os.environ['GAME_ROOT'])
jars = list(game.rglob('*.jar'))
jars.append(Path(os.environ['NEOFORGE']))
jars.extend(Path(os.environ['NEOFORGE_LIBS']).rglob('*bus*.jar'))
classpath = ':'.join(str(path) for path in jars)
fixture = Path('crates/horizon-native-java/tests/fixtures/registry_membership')
classes = Path('scratch/registry-membership/classes').resolve()
classes.mkdir(parents=True, exist_ok=True)
subprocess.run([str(jdk / 'javac'), '--release', '21', '-cp', classpath,
                '-d', str(classes), str(fixture / 'demo/Probe.java'),
                str(fixture / 'oracle/Capture.java'),
                # `Probe`'s escape row names the helper jar and the pre-26.3
                # static bus context; neither is called here, they only compile.
                str(fixture / 'oracle/server/Escape.java'),
                str(fixture / 'oracle/server/net/neoforged/fml/javafmlmod/FMLJavaModLoadingContext.java')], check=True)
result = subprocess.run([str(jdk / 'java'), '-cp', f'{classes}:{classpath}',
                         'Capture'], cwd=classes.parent, text=True, capture_output=True, check=True)
(fixture / 'java25.txt').write_text(result.stdout)
PY
```

The NeoForge jar used was
`net/neoforged/neoforge/26.3.0.101/neoforge-26.3.0.101-universal.jar` from a
NeoForge 26.3.0.101 server install's `libraries/`.
## The escape row (NeoForge server)

`oracle/server/` is a tiny NeoForge mod (`oracle723`) with the same
`demo/Probe.java`, the real `compat/Escape.java` and the 26.3 bus shim. It is
compiled against a NeoForge 26.3.0.101 server install's `libraries`, packed
with `META-INF/neoforge.mods.toml`, and run in a server whose only mod is that
jar. `-Ddecaf.oracle.out` names the file the mod appends its answers to; it
halts the server on `ServerStartedEvent`.

```sh
NEO=/path/to/neoforge/26.3.0.101          # has libraries/net/neoforged/neoforge/...
CP=$(find $NEO/libraries -name '*.jar' | paste -sd: -)
FIX=crates/horizon-native-java/tests/fixtures/registry_membership
javac --release 25 -proc:none -cp "$CP" -d build/classes \
  $FIX/demo/Probe.java $FIX/oracle/server/Escape.java \
  $FIX/oracle/server/Oracle.java \
  $FIX/oracle/server/net/neoforged/fml/javafmlmod/FMLJavaModLoadingContext.java
cp $FIX/oracle/server/neoforge.mods.toml build/classes/META-INF/
jar --create --file build/oracle723.jar -C build/classes .
# A run directory with `libraries` linked to the install's, eula=true, flat
# world, only build/oracle723.jar in mods/:
java -Xmx3G -Ddecaf.oracle.out=$PWD/result.txt \
  "@libraries/net/neoforged/neoforge/26.3.0.101/unix_args.txt" nogui
```

`result.txt` is `java25-neoforge-server.txt`.
