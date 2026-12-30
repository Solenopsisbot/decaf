package decaf.rt.sandbox;

import decaf.rt.mixin.Weaving;

import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.ClassFile;
import java.net.URL;
import java.net.URLClassLoader;
import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;

/**
 * Whether real Fabric, once it has loaded a class that Decaf answers from a shim, can have applied a
 * Mixin that Decaf did not. The JVM then asks Knot for more classes than the shim makes it ask for
 * here, and Mixin runs mods' code at each class that has a Mixin ({@link RealLoads}).
 *
 * <p>The load applies nothing when all of this holds of the real class file ({@link ClassLinks}):
 * <ul>
 * <li>no Mixin may target the class or a supertype. Not asked for a load during the selection:
 *     {@code MixinProcessor} has no config until {@code prepareConfigs} ends;
 * <li>nor a class that the verifier loads when it is linked, or a supertype of one. The verifier
 *     reads the class and its supertypes, and each of those may be linked at any time later;
 * <li>all this is known, and no class tweaker adds an interface to one of them.
 * </ul>
 *
 * <p>Code that has the class can ask for more by reflection: the types of its members, which the
 * JVM resolves without asking the mod loader. Decaf's copy has the same members, so the JVM loads
 * the shims of those types here too. They are {@link RealLoads#watch}ed: one that is loaded and was
 * not asked for ends the hold. What only the real file names (an annotation, a nested class) must
 * pass this same test itself.
 */
public final class RealLinks {
    /** More classes than this are not followed. */
    private static final int LIMIT = 512;

    private final URLClassLoader mods;
    private final java.util.function.Predicate<String> shim;
    private final boolean client;
    private final Set<String> tweaked;
    /** Asked for while Mixin selected. */
    private final Set<String> early = new LinkedHashSet<>();
    /** One load was not quiet, and the first is all that is kept. */
    private boolean ended;

    public RealLinks(URLClassLoader mods, java.util.function.Predicate<String> shim, boolean client, Set<String> tweaked) {
        this.mods = mods;
        this.shim = shim;
        this.client = client;
        this.tweaked = tweaked;
    }

    /** A mod asked for the shim {@code internal}. */
    public synchronized void load(String internal, Weaving weaving) {
        if (weaving != null && weaving.selecting()) early.add(internal);
        else judge(internal, weaving, false);
    }

    /** The selection is over: what it loaded can be judged. */
    public synchronized void selected(Weaving weaving) {
        for (String internal : early) judge(internal, weaving, true);
        early.clear();
    }

    private void judge(String internal, Weaving weaving, boolean early) {
        if (ended) return;
        String why = weaving == null ? "" : new Reach(weaving).follow(internal, early);
        if (why == null) return;
        ended = true;
        RealLoads.load(internal, why);
    }

    /** What one load can lead to. */
    private final class Reach {
        private final Weaving weaving;
        /** Classes that may be loaded, and those whose links are read. */
        private final Set<String> loaded = new HashSet<>(), linked = new LinkedHashSet<>();
        private final Set<String> watched = new TreeSet<>();
        private final ArrayDeque<String> links = new ArrayDeque<>();

        Reach(Weaving weaving) {
            this.weaving = weaving;
        }

        /** Null when no Mixin can be applied, else why one may be, to follow the class's name. */
        String follow(String first, boolean early) {
            // The likely answer, before any file is read.
            if (!early && weaving.mayApply(List.of(first.replace('/', '.')))) return "";
            links.add(first);
            boolean start = true;
            while (!links.isEmpty()) {
                String next = links.poll();
                // A supertype is linked with its class.
                Set<String> types = new LinkedHashSet<>();
                String unknown = supertypes(next, types);
                if (unknown != null) return unknown;
                if (!start || !early) loaded.addAll(types);
                start = false;
                for (String type : types) {
                    if (!linked.add(type)) continue;
                    if (linked.size() + loaded.size() > LIMIT) return ", which leads to more classes than are followed";
                    ClassLinks read = links(type);
                    if (read == null) return unknown(type);
                    for (String asked : read.asked()) {
                        unknown = supertypes(asked, loaded);
                        if (unknown != null) return unknown;
                    }
                    for (String described : read.described()) {
                        if (own(described)) continue;
                        if (shim.test(described)) watched.add(described);
                        else if ((unknown = supertypes(described, loaded)) != null) return unknown;
                    }
                    for (String named : read.named()) if (!own(named)) links.add(named);
                }
            }
            Set<String> names = new TreeSet<>();
            for (String name : loaded) names.add(name.replace('/', '.'));
            if (weaving.mayApply(names)) {
                for (String name : names) {
                    if (weaving.mayApply(List.of(name))) return ", which leads to " + name.replace('.', '/');
                }
                return ", which leads to a class with Mixins";
            }
            watched.removeAll(linked);
            RealLoads.watch(linked, watched);
            return null;
        }

        /** Add {@code type} and all above it. Null, or why that is not known. */
        private String supertypes(String type, Set<String> into) {
            if (own(type) || !into.add(type)) return null;
            if (tweaked.contains(type)) return ", which leads to " + type + " with an interface a class tweaker adds";
            List<String> parents;
            if (shim.test(type)) {
                ClassLinks read = links(type);
                if (read == null) return unknown(type);
                parents = read.parents();
            } else {
                byte[] file = library(type);
                if (file == null) return unknown(type);
                try {
                    parents = ClassLinks.parents(ClassFile.of().parse(file));
                } catch (RuntimeException unreadable) {
                    return unknown(type);
                }
            }
            for (String parent : parents) {
                String unknown = supertypes(parent, into);
                if (unknown != null) return unknown;
            }
            return null;
        }
    }

    private static String unknown(String type) {
        return ", which leads to " + type + ", whose class file is not known";
    }

    /**
     * The JDK's classes, which Knot leaves to the platform loader, and the Loader's, which its
     * parent defines. Mixin sees neither.
     */
    private static boolean own(String type) {
        return type.startsWith("java/") || type.startsWith("net/fabricmc/loader/") || type.startsWith("net/fabricmc/api/")
                || ClassLoader.getPlatformClassLoader().getResource(type + ".class") != null;
    }

    private final java.util.Map<String, java.util.Optional<ClassLinks>> read = new java.util.HashMap<>();

    /** The links of the class as Knot has it, or null. */
    private ClassLinks links(String type) {
        var known = read.get(type);
        if (known == null) read.put(type, known = java.util.Optional.ofNullable(readLinks(type)));
        return known.orElse(null);
    }

    private ClassLinks readLinks(String type) {
        if (!shim.test(type)) {
            byte[] file = library(type);
            return file == null ? null : ClassLinks.read(file, file, this::file);
        }
        byte[] here = bytes(mods.getParent().getResource(type + ".class"));
        if (here == null) return null;
        // Fabric API's classes are in its jar. The game's are not in any.
        byte[] real = bytes(mods.findResource(type + ".class"));
        if (real != null) return ClassLinks.read(real, here, this::file);
        return client ? null : ClassLinks.listed(here, Boundary.serverLinks(type));
    }

    /** A class file for its kind and superclass, which a shim has from the real one. */
    private byte[] file(String type) {
        if (shim.test(type)) {
            byte[] real = bytes(mods.findResource(type + ".class"));
            return real != null ? real : bytes(mods.getParent().getResource(type + ".class"));
        }
        URL jdk = type.startsWith("java/") ? null : ClassLoader.getPlatformClassLoader().getResource(type + ".class");
        return type.startsWith("java/") ? bytes(Object.class.getResource("/" + type + ".class"))
                : jdk != null ? bytes(jdk) : library(type);
    }

    /** The one class file of that name, a mod's or a library's. Two that differ are not known. */
    private byte[] library(String type) {
        byte[] mod = bytes(mods.findResource(type + ".class"));
        byte[] library = bytes(mods.getParent().getResource(type + ".class"));
        if (mod == null || library == null) return mod == null ? library : mod;
        return Arrays.equals(mod, library) ? mod : null;
    }

    private static byte[] bytes(URL url) {
        if (url == null) return null;
        try (InputStream in = url.openStream()) {
            return in.readAllBytes();
        } catch (IOException unreadable) {
            return null;
        }
    }
}
