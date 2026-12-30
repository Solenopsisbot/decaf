package decaf.rt.sandbox;

/**
 * H7 adversarial round (docs/hotspot/mixin.md, "The parent class path"): whether a class or
 * resource name a mod hands Mixin's service names Decaf's runtime. The service
 * ({@code decaf.rt.mixin.impl.Service}) refuses such names; so does the boundary's model of a
 * mod's own {@code IClassProvider#findClass} on it ({@link Models}, realpack-r20), which is why
 * the check lives here, where the sandbox compiles without Mixin.
 */
public final class DecafNames {
    private DecafNames() {}

    /**
     * Round 2: the check reads the name the way a class path does, so
     * {@code getClassNode("java/../decaf/rt/Bridge")}, {@code "./decaf/..."}, {@code "/decaf/..."}
     * and backslashes no longer slip past it. A directory entry on the class path resolves
     * {@code ..} through the file system.
     */
    public static boolean isDecafName(String name) {
        // Re-review 2 B3: an array name is its element's (`[Ldecaf.rt.Bridge;`, `[[Ldecaf/rt/Log;`):
        // `Class.forName` and `loadClass` resolve one by loading the element.
        name = element(name);
        // Fast path for normal class/resource names without path traversal or backslashes.
        if (!name.isEmpty() && name.charAt(0) != '/' && name.charAt(0) != '.'
                && name.indexOf('\\') < 0 && !name.contains("..") && !name.contains("/./")
                && !name.contains("//")) {
            return name.equals("decaf") || name.startsWith("decaf/") || name.startsWith("decaf.");
        }
        String path = normalized(name).replace('.', '/');
        return path.equals("decaf") || path.startsWith("decaf/");
    }

    // Fabric's package-private MixinLogger is observable even without access to its
    // constructor. Neither a missing class nor a shim is the type of Service.logger's Log.
    private static final String MIXIN_LOGGER = "net/fabricmc/loader/impl/launch/knot/MixinLogger";

    static boolean unsupportedLookup(String name) {
        String type = element(name);
        return isDecafName(type) || type.endsWith("MixinLogger") && type.replace('.', '/').equals(MIXIN_LOGGER);
    }

    /** The service and the loader have Knot's names, but their class files are Decaf's. */
    public static boolean unsupportedMixinBytes(String name) {
        if (!name.endsWith("MixinServiceKnot") && !name.endsWith("MixinLogger")
                && !name.endsWith("KnotClassLoader")) return false;
        // Check the path classBytes actually requests, including mixed separators and empty segments.
        String path = normalized(name.replace('.', '/'));
        return path.equals(Policy.MIXIN_SERVICE) || path.equals(MIXIN_LOGGER) || path.equals(Policy.KNOT_LOADER);
    }

    /**
     * Re-review 2 B2/B3: the element class an array name or descriptor names, in its own spelling
     * ({@code [Ldecaf.rt.Bridge;} and {@code [[Ldecaf/rt/Bridge;} name {@code decaf.rt.Bridge} and
     * {@code decaf/rt/Bridge}; {@code [I} names {@code I}), else {@code name}. Every identity check
     * on a name reads this. An array of a class is that class to a class path, a loader and a
     * module.
     */
    public static String element(String name) {
        int i = 0;
        while (i < name.length() && name.charAt(i) == '[') i++;
        if (i == 0) return name;
        if (i < name.length() && name.charAt(i) == 'L') {
            return name.substring(i + 1, name.endsWith(";") ? name.length() - 1 : name.length());
        }
        return name.substring(i);
    }

    /**
     * Re-review 2 B2: {@code type}'s element class, through every array dimension. An array
     * class's loader, module, package, protection domain and resources are its element's
     * ({@code Class#getClassLoader} and the rest delegate), so every identity check on a
     * {@code Class} reads this.
     */
    public static Class<?> element(Class<?> type) {
        while (type != null && type.isArray()) type = type.getComponentType();
        return type;
    }

    /**
     * Re-review 2 B3: whether a method or field descriptor names a class of Decaf's runtime
     * ({@code (Ldecaf/rt/Bridge;)V}, {@code [[Ldecaf/rt/Bridge;}). {@code MethodType} and the
     * {@code java.lang.constant} descriptors resolve every class they name.
     */
    public static boolean descriptorNamesDecaf(String descriptor) {
        return namesType(descriptor, DecafNames::isDecafName);
    }

    /** Resolving a ClassDesc or MethodType has the same lookup restrictions as Class.forName. */
    static boolean unsupportedDescriptor(String descriptor) {
        return namesType(descriptor, DecafNames::unsupportedLookup);
    }

    static boolean namesType(String descriptor, java.util.function.Predicate<String> refused) {
        for (int i = descriptor.indexOf('L'); i >= 0; i = descriptor.indexOf('L', i + 1)) {
            int end = descriptor.indexOf(';', i);
            if (end < 0) return false;
            if (refused.test(descriptor.substring(i + 1, end))) return true;
            i = end;
        }
        return false;
    }

    private static final byte[] DECAF_SLASH = "decaf/".getBytes(java.nio.charset.StandardCharsets.US_ASCII);

    /**
     * Re-review 2 B3: the first class of Decaf's runtime that class file {@code bytes} names
     * where the JVM would resolve it through the defining loader, or null. That covers a class
     * entry ({@code ldc}, {@code checkcast}, {@code instanceof}, {@code new}, an array of any
     * dimension, a catch type, a supertype, a member's owner), method type constants and
     * descriptors of declared and referenced members. Decaf's
     * runtime is parent-first in the mod loader, so mod bytecode that names one would get Decaf's
     * class, where Knot has none. The scan only parses a class whose bytes contain
     * {@code decaf/}. None of the settled pack's 88,005 classes do, nested jars included.
     */
    public static String runtimeReference(byte[] bytes) {
        if (!contains(bytes, DECAF_SLASH)) return null;
        java.lang.classfile.ClassModel model;
        try {
            model = java.lang.classfile.ClassFile.of().parse(bytes);
        } catch (IllegalArgumentException malformed) {
            return null; // the define reports its ClassFormatError, as for any other class
        }
        for (var entry : model.constantPool()) {
            if (entry instanceof java.lang.classfile.constantpool.ClassEntry c && isDecafName(c.asInternalName())) {
                return c.asInternalName();
            }
            if (entry instanceof java.lang.classfile.constantpool.MethodTypeEntry m
                    && descriptorNamesDecaf(m.descriptor().stringValue())) {
                return m.descriptor().stringValue();
            }
            if (entry instanceof java.lang.classfile.constantpool.NameAndTypeEntry n
                    && descriptorNamesDecaf(n.type().stringValue())) {
                return n.type().stringValue();
            }
        }
        // A declaration alone needs only a UTF-8 descriptor, with no Class or NameAndType
        // constant for the declared type. Never treat arbitrary UTF-8 strings as descriptors.
        for (var field : model.fields()) {
            String descriptor = field.fieldType().stringValue();
            if (descriptorNamesDecaf(descriptor)) return descriptor;
        }
        for (var method : model.methods()) {
            String descriptor = method.methodType().stringValue();
            if (descriptorNamesDecaf(descriptor)) return descriptor;
        }
        return null;
    }

    private static boolean contains(byte[] bytes, byte[] needle) {
        outer:
        for (int i = 0, last = bytes.length - needle.length; i <= last; i++) {
            for (int j = 0; j < needle.length; j++) {
                if (bytes[i + j] != needle[j]) continue outer;
            }
            return true;
        }
        return false;
    }

    /** {@code name} with backslashes as slashes and its empty, {@code .} and {@code ..} segments resolved. */
    public static String normalized(String name) {
        java.util.ArrayDeque<String> segments = new java.util.ArrayDeque<>();
        for (String segment : name.replace('\\', '/').split("/")) {
            if (segment.isEmpty() || segment.equals(".")) continue;
            if (segment.equals("..")) segments.pollLast();
            else segments.addLast(segment);
        }
        return String.join("/", segments) + (name.endsWith("/") ? "/" : "");
    }
}
