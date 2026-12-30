# Run in an empty directory. Only the fixture's code and metadata go in the mod jar.
set -eu
crate=$1
fixture=$crate/tests/neoforge
mkdir -p runtime annotations nested mod/META-INF/jarjar
# H7: decaf.rt.mixin.impl needs the Mixin jars; NeoForge does not weave (yet) and the
# runtime finds the weaver reflectively, so leave it out. decaf.rt.logging.impl needs the
# logging jars, which this parent does not serve (docs/hotspot/sandbox.md, "Game logging").
find "$crate/java" -name '*.java' -not -path '*/fixtures/*' -not -path '*/mixin/impl/*' -not -path '*/logging/impl/*' -not -path '*/brigadier/*' > sources
javac --release 25 -d runtime @sources "$crate"/tools/shimgen/*.java
java -cp runtime decaf.rt.ShimGen "$fixture/facts.txt" shims
javac --release 25 -d annotations "$fixture/Mod.java" "$fixture/EventBusSubscriber.java" "$fixture/SubscribeEvent.java"
javac --release 25 -d nested "$fixture/Nested.java"
mkdir -p nested/META-INF/services
echo 'fixture.Nested' >nested/META-INF/services/fixture.Helper
jar cf mod/META-INF/jarjar/helper.jar -C nested .
cat >mod/META-INF/jarjar/metadata.json <<'JSON'
{"jars":[{"identifier":{"group":"fixture","artifact":"helper"},"version":{"range":"[1,2)","artifactVersion":"1"},"path":"META-INF/jarjar/helper.jar"}]}
JSON
javac --release 25 -cp shims:annotations:runtime:nested -d mod "$fixture/Example.java"
cat >mod/META-INF/neoforge.mods.toml <<'TOML'
modLoader="javafml"
loaderVersion="[1,)"
license="MIT"
[[mods]]
modId="example"
version="1"
TOML
jar cf example.jar -C mod .

mkdir dependencies
echo 'package fixture; public class OptionalDependency { public static void call() {} }' >OptionalDependency.java
javac --release 25 -d dependencies OptionalDependency.java
jar cf dependency.jar -C dependencies .
# An H6 refusal the mod catches. `new URL(String)` of an ftp URL is refused with a network and without; H6's ledger still records it,
# and the lifecycle must fail the stage it happened in. One jar per callback kind.
caught='try { new java.net.URL("ftp://example.invalid/"); } catch (Throwable expected) { }'
helper='    static void caughtRefusal() { '"$caught"'; }'
# Jars whose whole class is written here: a class on no class path, a primitive constructor
# parameter, and the caught refusal in the constructor.
for variant in missing primitive constructor props fmlprops libdir; do
    mkdir -p "$variant/META-INF" "$variant-src"
    cp mod/META-INF/neoforge.mods.toml "$variant/META-INF/"
    case "$variant" in
        missing) body='public Example() { try { OptionalDependency.call(); } catch (NoClassDefFoundError expected) {} }' ;;
        primitive) body='public Example(int unsupported) { throw new AssertionError("primitive injection ran"); }' ;;
        constructor) body="public Example() { $caught; }" ;;
        # calls-r4: FML's launcher is not Fabric's, so user.dir (b1 on a Fabric server) counts.
        props) body='public Example() { System.getProperty("user.dir"); }' ;;
        # calls-r4 ruling 3: FML's server args file passes -Dfml.* and -DlibraryDirectory, which
        # Decaf's JVM never holds: on a NeoForge launch they count, never a mod-owned null.
        fmlprops) body='public Example() { System.getProperty("fml.modFolders"); }' ;;
        libdir) body='public Example() { System.getProperty("libraryDirectory"); }' ;;
    esac
    echo "package fixture; @net.neoforged.fml.common.Mod(\"example\") public class Example { $body }" >"$variant-src/Example.java"
    javac --release 25 -cp annotations:dependencies:runtime -d "$variant" "$variant-src/Example.java"
    jar cf "$variant.jar" -C "$variant" .
done
# The fixture's own class, with the refusal caught in one kind of callback.
for variant in subscriber work denied; do
    mkdir -p "$variant/META-INF" "$variant-src"
    cp mod/META-INF/neoforge.mods.toml "$variant/META-INF/"
    case "$variant" in
        subscriber)
            sed -e "/^public class Example {/a\\$helper" -e '/private static void subscriber(FMLCommonSetupEvent event) {/a\        caughtRefusal();' \
                "$fixture/Example.java" >"$variant-src/Example.java" ;;
        work)
            sed -e "/^public class Example {/a\\$helper" -e '/private void setup(FMLCommonSetupEvent event) {/a\        caughtRefusal();' \
                -e 's|event.enqueueWork((Runnable) () -> register.register("deferred", Object::new));|event.enqueueWork((Runnable) () -> { caughtRefusal(); register.register("deferred", Object::new); });|' \
                "$fixture/Example.java" >"$variant-src/Example.java" ;;
        denied)
            sed '/register.register("attachment_supplier"/i\            '"$caught" "$fixture/Example.java" >"$variant-src/Example.java" ;;
    esac
    cp -R mod/. "$variant"
    javac --release 25 -cp shims:annotations:runtime:nested -d "$variant" "$variant-src/Example.java"
    jar cf "$variant.jar" -C "$variant" .
done
# A Fabric run keeps its own routing for an object the mod allocated from a shim.
mkdir fabric
echo '{"schemaVersion":1,"id":"fabric_example","version":"1","entrypoints":{"main":["fixture.FabricExample"]}}' >fabric/fabric.mod.json
cat >FabricExample.java <<'JAVA'
package fixture;
import net.neoforged.neoforge.common.ModConfigSpec$Builder;
public class FabricExample {
    public void onInitialize() { new ModConfigSpec$Builder().comment("example"); }
}
JAVA
javac --release 25 -cp shims -d fabric FabricExample.java
jar cf fabric.jar -C fabric .
