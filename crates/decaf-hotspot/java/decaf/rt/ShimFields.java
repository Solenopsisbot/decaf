package decaf.rt;

import static java.lang.classfile.ClassFile.*;
import static java.lang.constant.ConstantDescs.*;

import java.io.*;
import java.lang.classfile.*;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.constant.*;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;

/** Resolve a symbolic field per JVMS 5.4.3.2 without loading or initializing its owner. */
final class ShimFields {
    record Key(String name, String descriptor) {}
    record Field(int flags, boolean mediated) {}
    record Node(ClassDesc owner, boolean iface, String parent, List<String> interfaces, Map<Key, Field> fields) {}
    record Hit(Node node, Field field) {}
    private static final Map<ClassLoader, Map<String, Map<String, Boolean>>> INDEXES = new WeakHashMap<>();
    private final ClassLoader loader;
    private final Map<String, Boolean> shims;
    private final Map<String, Optional<Node>> nodes = new ConcurrentHashMap<>();

    ShimFields(ClassLoader loader, Map<String, Boolean> shims) {
        this.loader = loader;
        this.shims = shims;
    }

    /** A single small index per surface and parent loader. The 160k+ route rows stay on the native side. */
    static synchronized Map<String, Boolean> index(ClassLoader parent, String digest) throws IOException {
        if (!digest.matches("[0-9a-f]{64}")) throw new IOException("invalid shim table fingerprint");
        var byDigest = INDEXES.computeIfAbsent(parent, k -> new HashMap<>());
        var index = byDigest.get(digest);
        if (index != null) return index;
        String path = "META-INF/decaf/shims/" + digest;
        try (var in = parent.getResourceAsStream(path)) {
            if (in == null) throw new IOException("shim jar and facts table do not match: " + digest);
            try (var rows = new BufferedReader(new InputStreamReader(in, java.nio.charset.StandardCharsets.UTF_8))) {
                index = new HashMap<>();
                for (String row; (row = rows.readLine()) != null; )
                    index.put(row.substring(2), row.charAt(0) == 'I');
                byDigest.put(digest, index);
                return index;
            }
        }
    }

    private Optional<Node> read(String owner) {
        if (owner.startsWith("[")) return Optional.empty();
        try (InputStream in = loader.getResourceAsStream(owner + ".class")) {
            if (in == null) return Optional.empty();
            ClassModel cm = ClassFile.of().parse(in.readAllBytes());
            var fields = new HashMap<Key, Field>();
            var getters = new HashSet<Key>();
            // Only a parent-defined shim has generated accessors. A mod may hide a field.
            if (shims.containsKey(owner)) {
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
                    cm.interfaces().stream().map(i -> i.asInternalName()).toList(), fields));
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    private Hit lookup(String owner, Key key, Set<String> seen) {
        if (owner == null || !seen.add(owner)) return null;
        Node node = nodes.computeIfAbsent(owner, this::read).orElse(null);
        if (node == null) return null;
        Field f = node.fields.get(key);
        if (f != null) return new Hit(node, f);
        for (String i : node.interfaces) {
            Hit hit = lookup(i, key, seen);
            if (hit != null) return hit;
        }
        return lookup(node.parent, key, seen);
    }

    record Access(ClassDesc owner, String name, MethodTypeDesc type, boolean iface) {
        void emit(CodeBuilder code) { code.invokestatic(owner, name, type, iface); }
    }

    Access resolve(FieldInstruction fi) {
        Hit hit = lookup(fi.owner().asInternalName(), new Key(fi.name().stringValue(), fi.type().stringValue()),
                new HashSet<>());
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
        return new Access(hit.node.iface ? owner : fi.owner().asSymbol(),
                (get ? "$decaf$get$" : "$decaf$put$") + fi.name().stringValue(), mt, hit.node.iface);
    }
}
