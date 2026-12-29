package decaf.rt;

import java.net.URL;
import java.net.URLClassLoader;

/** The fixture mod's classes, with the digest the real loader would have kept of the watched one. */
public class ModClassLoader extends URLClassLoader {
    /** Null for a class a Mixin changed. */
    String digest = WeaponFiles.REGISTRY_SHA256;

    ModClassLoader(URL classes) { super(new URL[] {classes}, ModClassLoader.class.getClassLoader()); }

    public String sourceDigest(String name) { return WeaponFiles.watched(name) ? digest : null; }
}
