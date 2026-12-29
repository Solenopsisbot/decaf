package decaf.rt.fabric;

import decaf.rt.ModClassLoader;
import java.io.IOException;

/** A Fabric loader with the fixture as its only mod and no Mixin configs. */
public final class AttributeTestLoader {
    public static ModClassLoader open(String jar, String facts) throws IOException {
        String[] empty = {};
        return new FabricClassLoader(new String[] {jar}, facts, empty, empty, empty, empty, empty,
                "SERVER", empty, "", true, true, false);
    }

    private AttributeTestLoader() {}
}
