package decaf.rt;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

import decaf.rt.sandbox.ClassInputs;
import decaf.rt.sandbox.Rewrite;
import java.io.*;
import java.lang.classfile.*;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.constant.*;
import java.lang.ref.WeakReference;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;

/** Resolve a symbolic field per JVMS 5.4.3.2 without loading or initializing its owner. */
final class ShimFields {
    record Key(String name, String descriptor) {}
    record Field(int flags, boolean mediated) {}
    record Node(ClassDesc owner, boolean iface, String parent, List<String> interfaces, Map<Key, Field> fields, Set<Key> methods) {}
    record Hit(Node node, Field field) {}
    /**
     * Surface index: validates the shim surface marker up front, answers {@link #isShim} directly
     * from Rust's mmap'd facts table when a bridge session with matching digest is active (avoiding
     * ~2 MiB of Java heap for ~21k shim class names), and loads both the class map and the ~50k
     * {@code D } overridden-method rows lazily on demand. Neither table retains the parent loader
     * strongly so {@link #INDEXES} remains collectable.
     */
    static final class Index {
        private final String path;
        private final String digest;
        private final WeakReference<ClassLoader> parentRef;
        private final java.net.URL sourceLocation;
        private volatile Map<String, Boolean> classes;
        private volatile Set<String> overridden;

        Index(String path, String digest, ClassLoader parent, java.net.URL sourceLocation) {
            this.path = path;
            this.digest = digest;
            this.parentRef = new WeakReference<>(parent);
            this.sourceLocation = sourceLocation;
        }

        java.net.URL sourceLocation() {
            return sourceLocation;
        }

        boolean hasClasses() { return classes != null; }

        Map<String, Boolean> classes() {
            ClassLoader parent = parentRef.get();
            if (parent == null) throw new IllegalStateException("parent class loader was collected");
            return classes(parent);
        }

        Map<String, Boolean> classes(ClassLoader parent) {
            Map<String, Boolean> map = classes;
            if (map != null) return map;
            synchronized (this) {
                if (classes != null) return classes;
                var loaded = new HashMap<String, Boolean>(32_768);
                try (var in = parent.getResourceAsStream(path)) {
                    if (in == null) throw new IOException("shim jar and facts table do not match: " + path);
                    try (var rows = new BufferedReader(new InputStreamReader(in, java.nio.charset.StandardCharsets.UTF_8))) {
                        for (String row; (row = rows.readLine()) != null; ) {
                            if (!row.startsWith("D ")) loaded.put(row.substring(2), row.charAt(0) == 'I');
                        }
                    }
                } catch (IOException e) {
                    throw new UncheckedIOException(e);
                }
                classes = loaded;
                return loaded;
            }
        }

        boolean isShim(ClassLoader parent, String internalName) {
            Map<String, Boolean> map = classes;
            if (map != null) return map.containsKey(internalName);
            int nativeAnswer = Bridge.tryIsShim(digest, internalName);
            if (nativeAnswer >= 0) return nativeAnswer != 0;
            return classes(parent).containsKey(internalName);
        }

        void clearClasses() {
            classes = null;
        }

        boolean hasOverridden() { return overridden != null; }

        Set<String> overridden(ClassLoader parent) {
            Set<String> set = overridden;
            if (set != null) return set;
            synchronized (this) {
                if (overridden != null) return overridden;
                var loaded = new HashSet<String>(16_384);
                try (var in = parent.getResourceAsStream(path)) {
                    if (in == null) throw new IOException("shim jar and facts table do not match: " + path);
                    try (var rows = new BufferedReader(new InputStreamReader(in, java.nio.charset.StandardCharsets.UTF_8))) {
                        for (String row; (row = rows.readLine()) != null; ) {
                            if (row.startsWith("D ")) loaded.add(row.substring(2));
                        }
                    }
                } catch (IOException e) {
                    throw new UncheckedIOException(e);
                }
                overridden = loaded;
                return loaded;
            }
        }

        void clearOverridden() {
            overridden = null;
        }
    }

    private static final ClassFile CLASS_FILE = ClassFile.of();
    private static final Map<ClassLoader, Map<String, Index>> INDEXES = new WeakHashMap<>();
    private final Map<String, Boolean> modClasses = new ConcurrentHashMap<>();
    private final Map<String, Boolean> shimCache = new ConcurrentHashMap<>();
    private final Index index;
    private final ClassLoader loader;
    private final ClassLoader parent;
    private final ClassInputs inputs;
    private final Map<String, Optional<Node>> nodes = new ConcurrentHashMap<>();

    ShimFields(ClassLoader loader, ClassLoader parent, ClassInputs inputs, Index index) {
        this.loader = loader;
        this.parent = parent;
        this.inputs = inputs;
        this.index = index;
    }

    boolean hasSurface(String digest) {
        return digest.equals(index.digest);
    }

    java.net.URL shimSourceLocation() {
        return index.sourceLocation();
    }

    boolean isShim(String owner) {
        if (owner == null || loader instanceof ModClassLoader mods
                && (mods.absentOnSide(owner) || mods.localImplementation(owner))) {
            return false;
        }
        Boolean cached = shimCache.get(owner);
        if (cached != null) return cached;
        boolean answer = index.isShim(parent, owner);
        shimCache.put(owner, answer);
        return answer;
    }

    /** Invalidate cached class shape after Mixin weaves {@code type}. */
    void woven(String type) {
        nodes.remove(type);
    }

    /** Release transient parsed class models and lazily-loaded surface tables after startup. */
    void clearTransientCaches() {
        nodes.clear();
        modClasses.clear();
        shimCache.clear();
        index.clearClasses();
        index.clearOverridden();
    }

    /** A single small index per surface and parent loader. The 160k+ route rows stay on the native side. */
    static synchronized Index index(ClassLoader parent, String digest) throws IOException {
        if (!hexDigest(digest)) throw new IOException("invalid shim table fingerprint");
        var byDigest = INDEXES.computeIfAbsent(parent, k -> new HashMap<>());
        var index = byDigest.get(digest);
        if (index != null) return index;
        String path = "META-INF/decaf/shims/" + digest;
        java.net.URL marker = parent.getResource(path);
        if (marker == null) {
            throw new IOException("shim jar and facts table do not match: " + digest);
        }
        index = new Index(path, digest, parent, resolveSourceLocation(marker, path));
        byDigest.put(digest, index);
        return index;
    }

    private static java.net.URL resolveSourceLocation(java.net.URL marker, String path) {
        try {
            if ("jar".equalsIgnoreCase(marker.getProtocol())
                    && marker.openConnection() instanceof java.net.JarURLConnection jar
                    && "file".equalsIgnoreCase(jar.getJarFileURL().getProtocol())
                    && path.equals(jar.getEntryName())) {
                return jar.getJarFileURL();
            }
            if ("file".equalsIgnoreCase(marker.getProtocol())) {
                String ext = marker.toExternalForm();
                if (ext.endsWith("/" + path)) {
                    return java.net.URI.create(ext.substring(0, ext.length() - path.length())).toURL();
                }
            }
        } catch (IOException | IllegalArgumentException ignored) {
            return null;
        }
        return null;
    }

    /** 64 lowercase hex characters. A hand-written test: the regex engine costs a cold JVM more. */
    private static boolean hexDigest(String text) {
        if (text.length() != 64) return false;
        for (int i = 0; i < 64; i++) {
            char c = text.charAt(i);
            if (!(c >= '0' && c <= '9' || c >= 'a' && c <= 'f')) return false;
        }
        return true;
    }

    private Optional<Node> node(String owner) {
        inputs.depend(owner);
        return nodes.computeIfAbsent(owner, this::read);
    }

    private Optional<Node> read(String owner) {
        if (owner.startsWith("[")) return Optional.empty();
        try {
            InputStream stream;
            if (loader instanceof ModClassLoader mod) {
                java.net.URL url = mod.getResource(owner + ".class");
                stream = url == null ? null : mod.openResource(url);
            } else {
                stream = loader.getResourceAsStream(owner + ".class");
            }
            if (stream == null) return Optional.empty();
            ClassModel cm;
            try (InputStream in = stream) {
                cm = CLASS_FILE.parse(in.readAllBytes());
            }
            var fields = new HashMap<Key, Field>();
            var getters = new HashSet<Key>();
            var methods = new HashSet<Key>();
            for (var m : cm.methods()) methods.add(new Key(m.methodName().stringValue(), m.methodType().stringValue()));
            // Only a parent-defined shim has generated accessors. A mod may hide a field.
            if (isShim(owner)) {
                for (var m : cm.methods()) {
                    String name = m.methodName().stringValue();
                    if (name.startsWith("$decaf$get$") && (m.flags().flagsMask() & ACC_SYNTHETIC) != 0)
                        getters.add(new Key(name.substring("$decaf$get$".length()), m.methodType().stringValue()));
                }
            }
            for (var f : cm.fields()) {
                var k = new Key(f.fieldName().stringValue(), f.fieldType().stringValue());
                int flags = f.flags().flagsMask();
                var mt = (flags & ACC_STATIC) != 0 ? MethodTypeDesc.of(f.fieldTypeSymbol())
                        : MethodTypeDesc.of(f.fieldTypeSymbol(), cm.thisClass().asSymbol());
                fields.put(k, new Field(flags, getters.contains(new Key(k.name, mt.descriptorString()))));
            }
            return Optional.of(new Node(cm.thisClass().asSymbol(), (cm.flags().flagsMask() & ACC_INTERFACE) != 0,
                    cm.superclass().map(s -> s.asInternalName()).orElse(null),
                    cm.interfaces().stream().map(i -> i.asInternalName()).toList(), fields, methods));
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    private Hit lookup(String owner, Key key, Set<String> seen) {
        if (owner == null || !seen.add(owner)) return null;
        Node node = node(owner).orElse(null);
        if (node == null) return null;
        Field f = node.fields.get(key);
        if (f != null) return new Hit(node, f);
        for (String i : node.interfaces) {
            Hit hit = lookup(i, key, seen);
            if (hit != null) return hit;
        }
        return lookup(node.parent, key, seen);
    }

    private Hit lookupDirect(String owner, Key key) {
        Node node = node(owner).orElse(null);
        if (node == null) return null;
        Field f = node.fields.get(key);
        if (f != null) return new Hit(node, f);
        if (node.interfaces.isEmpty() && node.parent == null) return null;
        var seen = new HashSet<String>();
        seen.add(owner);
        for (String i : node.interfaces) {
            Hit hit = lookup(i, key, seen);
            if (hit != null) return hit;
        }
        return lookup(node.parent, key, seen);
    }

    String routedOwner(java.lang.classfile.instruction.InvokeInstruction call) {
        String owner = call.owner().asInternalName();
        String methodName = call.name().stringValue();
        if (methodName.startsWith("<") || owner.startsWith("[") || Rewrite.platformOwner(owner)) return null;
        Key key = null;
        // Decaf walks the mod's own superclasses until it finds a body or leaves the mod.
        Set<String> seen = null;
        String firstOwner = null;
        while (!isShim(owner)) {
            inputs.dependLocal(owner);
            if (firstOwner == null) {
                firstOwner = owner;
            } else {
                if (seen == null) {
                    if (owner.equals(firstOwner)) return null;
                    seen = new HashSet<>();
                    seen.add(firstOwner);
                }
                if (!seen.add(owner)) return null;
            }
            if (!(loader instanceof ModClassLoader mods)
                    || !modClasses.computeIfAbsent(owner, n -> mods.findResource(n + ".class") != null)) return null;
            var mod = node(owner).orElse(null);
            if (mod == null) return null;
            if (key == null) key = new Key(methodName, call.type().stringValue());
            if (mod.methods.contains(key) || mod.parent == null) return null;
            owner = mod.parent;
        }
        if (key == null) key = new Key(methodName, call.type().stringValue());
        var node = node(owner).orElseThrow();
        if (node.methods.contains(key)) {
            boolean virtual = call.opcode() == Opcode.INVOKEVIRTUAL || call.opcode() == Opcode.INVOKEINTERFACE;
            return virtual && (node.iface || index.overridden(parent).contains(owner + "#" + key.name + key.descriptor)) ? owner : null;
        }
        if (declaresShimMethod(node.parent, key, new HashSet<>())) return owner;
        for (String iface : node.interfaces) {
            if (declaresShimMethod(iface, key, new HashSet<>())) return owner;
        }
        return null;
    }

    private boolean declaresShimMethod(String name, Key key, Set<String> seen) {
        if (!isShim(name) || !seen.add(name)) return false;
        Node n = node(name).orElseThrow();
        if (n.methods.contains(key) || declaresShimMethod(n.parent, key, seen)) return true;
        for (String iface : n.interfaces) {
            if (declaresShimMethod(iface, key, seen)) return true;
        }
        return false;
    }

    static final ClassDesc BRIDGE = ClassDesc.of("decaf.rt.Bridge");
    static final ClassDesc REFUSED = ClassDesc.of("decaf.rt.Refused");
    static final MethodTypeDesc REFUSE =
            MethodTypeDesc.of(REFUSED, ClassDesc.of("java.lang.String"));

    record Access(ClassDesc owner, String name, MethodTypeDesc type, boolean iface, String counted) {
        void emit(CodeBuilder code) {
            code.invokestatic(owner, name, type, iface);
            // A static reference field the host does not model is a counted call whose
            // answer is `null`. Handing that null to the mod makes a counted unknown
            // indistinguishable from a real null: a mod can branch on it and take a path
            // the game never takes, or dereference it and read as a plain NPE. The
            // interpreter hands a value that refuses on use, so refuse here instead.
            if (counted == null) return;
            var present = code.newLabel();
            code.dup().ifnonnull(present)
                    .ldc(counted)
                    .invokestatic(BRIDGE, "refuse", REFUSE)
                    .athrow()
                    .labelBinding(present);
        }
    }

    Access resolve(FieldInstruction fi) {
        String ownerName = fi.owner().asInternalName();
        if (Rewrite.platformOwner(ownerName)) return null;
        Hit hit = lookupDirect(ownerName, new Key(fi.name().stringValue(), fi.type().stringValue()));
        if (hit == null || !hit.field.mediated) return null;
        boolean get = fi.opcode() == Opcode.GETSTATIC || fi.opcode() == Opcode.GETFIELD;
        boolean stat = fi.opcode() == Opcode.GETSTATIC || fi.opcode() == Opcode.PUTSTATIC;
        int flags = hit.field.flags;
        if (stat != ((flags & ACC_STATIC) != 0) || !get && (flags & ACC_FINAL) != 0) return null;
        var owner = hit.node.owner;
        var type = fi.typeSymbol();
        MethodTypeDesc mt;
        if (get) mt = stat ? MethodTypeDesc.of(type) : MethodTypeDesc.of(type, owner);
        else mt = stat ? MethodTypeDesc.of(CD_void, type) : MethodTypeDesc.of(CD_void, owner, type);
        // Static methods on a class resolve through its superclasses. Keep the accessible
        // symbolic owner when the actual declaring class is package-private. Interface
        // static methods must be referenced directly on their declaring interface.
        String desc = type.descriptorString();
        boolean reference = get && stat && (desc.startsWith("L") || desc.startsWith("["));
        String symbolic = hit.node.owner.descriptorString();
        return new Access(hit.node.iface ? owner : fi.owner().asSymbol(),
                (get ? "$decaf$get$" : "$decaf$put$") + fi.name().stringValue(), mt, hit.node.iface,
                reference ? "counted static field " + symbolic.substring(1, symbolic.length() - 1) + "#"
                        + fi.name().stringValue() + desc : null);
    }
}
