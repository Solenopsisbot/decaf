// This source lives with the loader it names (decaf/rt/fabric/), as MixinServiceKnot's lives with
// the Mixin service. javac places the class by its package.
package net.fabricmc.loader.impl.launch.knot;

import decaf.rt.fabric.FabricClassLoader;
import java.io.IOException;

/**
 * Decaf's mod class loader under the name, modifiers and package of Fabric Loader 0.20.1's. The
 * loader's text, its class's names, the JVM's own messages and every type test against a JDK class
 * are then Knot's. It has no member of its own: what a mod reads further
 * ({@code decaf.rt.sandbox.RealLoads#loaderShape}) is counted, because the members, the
 * superclass and the interface are not Knot's.
 */
final class KnotClassLoader extends FabricClassLoader {
    static {
        registerAsParallelCapable();
    }

    KnotClassLoader(String[] jars, String facts, String[] refused, String[] counted, String[] weaveRefused,
            String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows, String configKey,
            boolean pinnedServer, boolean emptyServerArguments, boolean transfer, boolean blockEntities,
            byte[] clientVersion) throws IOException {
        super(jars, facts, refused, counted, weaveRefused, weaveCounted, pluginCounted, side, mixinRows,
                configKey, pinnedServer, emptyServerArguments, transfer, blockEntities, clientVersion);
    }
}
