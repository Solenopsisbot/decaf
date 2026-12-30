package decaf.rt.real.swap;

import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.StringReader;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.FieldModel;
import java.lang.classfile.MethodModel;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.reflect.AccessFlag;
import java.nio.charset.StandardCharsets;
import java.nio.file.AtomicMoveNotSupportedException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/**
 * Which classes of one game version hold state the JVM may not own after the stop.
 *
 * <p>Two sets, both computed from the user's own game jar and never listed by hand:
 *
 * <ul>
 * <li><b>world</b>: a root of the version's root table, and every class that extends one. Its
 * instances are the world's own objects. Rust may hand out host-backed ones.
 * <li><b>state</b>: every other game class with an instance field that game code can change after
 * the object exists ({@link FieldUse}). Such an object may have been left behind by the stop.
 * </ul>
 *
 * A class in neither set has no field that can change, so what its fields say at the stop stays
 * true. A record is in the second set when it holds such a container.
 *
 * <p>The version file ties the roots to the SHA-256 of the game jar. Another jar is refused.
 */
public final class WorldTable {
    /** What a field's value can do after its object exists. */
    public enum Kind {
        /** Written by constructors only, and not a container that anything changes. */
        FIXED,
        /** A container the game's code only reads, but which came from outside the constructor. */
        SHARED,
        /** A container or array that something changes, or that leaves the code we can follow. */
        CONTAINER,
        /** Written outside the constructors of its class. */
        WRITTEN
    }

    /** One game class. */
    public static final class Type {
        public final String name;
        public final String superName;
        public final boolean isInterface;
        public final boolean isRecord;
        /** {@code name:descriptor} to kind, instance fields. */
        final Map<String, Kind> fields = new LinkedHashMap<>();
        /** The same for static fields. */
        final Map<String, Kind> statics = new LinkedHashMap<>();
        /** Direct superinterfaces, for static fields inherited from one. */
        final List<String> interfaces = new ArrayList<>();
        boolean world;
        /** The highest class of the chain that carries the mark, or null. */
        String markRoot;

        Type(String name, String superName, boolean isInterface, boolean isRecord) {
            this.name = name;
            this.superName = superName;
            this.isInterface = isInterface;
            this.isRecord = isRecord;
        }

        public boolean world() {
            return world;
        }

        public String markRoot() {
            return markRoot;
        }

        public Map<String, Kind> fields() {
            return fields;
        }

        public Map<String, Kind> statics() {
            return statics;
        }
    }

    public final String version;
    public final String gameSha256;
    public final List<String> roots;
    /** Fields the version file declares true at the stop, with the reason. */
    public final Map<String, String> current;
    final Map<String, Type> types;
    /** Fields that hold containers inside a container or value ({@link FieldUse}). */
    final java.util.Set<String> nested;
    /** A hash of every method the jar declares, sorted. */
    private final long[] methods;

    /** What is read from a jar or from the cache. */
    private record Parsed(Map<String, Type> types, java.util.Set<String> nested, long[] methods) {}

    private WorldTable(Version version, Parsed parsed) {
        Map<String, Type> types = parsed.types;
        this.nested = parsed.nested;
        this.methods = parsed.methods;
        this.version = version.name;
        this.gameSha256 = version.sha256;
        this.roots = version.roots;
        this.current = version.current;
        this.types = types;
        for (String root : roots) {
            if (!types.containsKey(root)) throw new IllegalStateException("root not in the game jar: " + root);
        }
        for (Type t : types.values()) t.world = !t.isInterface && isWorld(t);
        for (Type t : types.values()) t.markRoot = findMarkRoot(t);
    }

    public Type type(String internalName) {
        return types.get(internalName);
    }

    public Iterable<Type> types() {
        return types.values();
    }

    /** Whether the jar declares this method. Another method of a game class came from a Mixin. */
    boolean declares(String owner, String nameAndType) {
        return java.util.Arrays.binarySearch(methods, hash(owner, nameAndType)) >= 0;
    }

    private static long hash(String owner, String nameAndType) {
        long h = 0xcbf29ce484222325L;
        String s = owner + "#" + nameAndType;
        for (int i = 0; i < s.length(); i++) h = (h ^ s.charAt(i)) * 0x100000001b3L;
        return h;
    }

    private boolean isWorld(Type t) {
        for (Type k = t; k != null; k = k.superName == null ? null : types.get(k.superName)) {
            if (roots.contains(k.name)) return true;
        }
        return false;
    }

    static boolean stateful(Type t) {
        return !t.isInterface && t.fields.values().stream().anyMatch(k -> k != Kind.FIXED);
    }

    private String findMarkRoot(Type t) {
        if (t.isInterface) return null;
        String found = null;
        for (Type k = t; k != null; k = k.superName == null ? null : types.get(k.superName)) {
            if (k.world || stateful(k)) found = k.name;
        }
        return found;
    }

    /** The root a world class descends from. */
    public String rootOf(Type t) {
        for (Type k = t; k != null; k = k.superName == null ? null : types.get(k.superName)) {
            if (roots.contains(k.name)) return k.name;
        }
        return null;
    }

    /** The version file: the roots, the reviewed fields, and the jar they are true for. */
    record Version(String name, String sha256, List<String> roots, Map<String, String> current) {
        static Version read(Path file) throws IOException {
            String name = null;
            String sha = null;
            List<String> roots = new ArrayList<>();
            Map<String, String> current = new TreeMap<>();
            for (String line : Files.readAllLines(file)) {
                String s = line.strip();
                if (s.isEmpty() || s.startsWith("#")) continue;
                String[] p = s.split("\\s+", 3);
                switch (p[0]) {
                    case "version" -> name = p[1];
                    case "game-jar" -> sha = p[1];
                    case "root" -> roots.add(p[1]);
                    case "current" -> {
                        if (p.length < 3) throw new IOException("a current field needs its reason: " + s);
                        current.put(p[1], p[2]);
                    }
                    default -> throw new IOException("unknown line in " + file + ": " + s);
                }
            }
            if (name == null || sha == null || roots.isEmpty()) throw new IOException("incomplete version file " + file);
            return new Version(name, sha, List.copyOf(roots), Map.copyOf(current));
        }
    }

    /** The table for {@code gameJar}, from {@code cache} if that was made from the same jar by the same rule. */
    public static WorldTable load(Path versionFile, Path gameJar, Path cache) throws IOException {
        Version v = Version.read(versionFile);
        String sha = sha256(gameJar);
        if (!sha.equals(v.sha256)) {
            throw new IOException("refused: " + versionFile.getFileName() + " is for another game jar than " + sha);
        }
        String head = "decaf-world-table 7 " + sha;
        if (cache != null && Files.isRegularFile(cache)) {
            Parsed types = decode(Files.readString(cache), head);
            if (types != null) return new WorldTable(v, types);
        }
        Parsed types = build(classes(Files.readAllBytes(gameJar)));
        if (cache != null) {
            Path tmp = Files.createTempFile(cache.toAbsolutePath().getParent(), "world", ".tmp");
            Files.writeString(tmp, encode(types, head));
            try {
                Files.move(tmp, cache, StandardCopyOption.ATOMIC_MOVE);
            } catch (AtomicMoveNotSupportedException e) {
                Files.move(tmp, cache, StandardCopyOption.REPLACE_EXISTING);
            }
        }
        return new WorldTable(v, types);
    }

    /** For tests: a table over classes given as bytes. */
    static WorldTable of(List<byte[]> classes, List<String> roots, Map<String, String> current) {
        return new WorldTable(new Version("test", "", roots, current), build(classes));
    }

    /** Every class of the jar, and of the game jar nested in it when it is the server bundle. */
    static List<byte[]> classes(byte[] jar) throws IOException {
        List<byte[]> out = new ArrayList<>();
        List<byte[]> nested = new ArrayList<>();
        try (ZipInputStream in = new ZipInputStream(new ByteArrayInputStream(jar))) {
            for (ZipEntry e; (e = in.getNextEntry()) != null; ) {
                String n = e.getName();
                if (n.startsWith("META-INF/versions/") && n.endsWith(".jar")) nested.add(in.readAllBytes());
                else if (n.endsWith(".class") && !n.startsWith("META-INF/")) out.add(in.readAllBytes());
            }
        }
        if (nested.size() > 1) throw new IOException("more than one game jar in the bundle");
        return nested.isEmpty() ? out : classes(nested.getFirst());
    }

    private static Parsed build(List<byte[]> classes) {
        Map<String, Type> types = new TreeMap<>();
        java.util.Set<String> nested = new java.util.TreeSet<>();
        List<Long> methods = new ArrayList<>();
        for (byte[] b : classes) {
            ClassModel m = ClassFile.of().parse(b);
            String name = m.thisClass().asInternalName();
            String sup = m.superclass().map(ClassEntry::asInternalName).orElse(null);
            Type t = new Type(name, sup, m.flags().has(AccessFlag.INTERFACE),
                m.findAttribute(Attributes.record()).isPresent());
            types.put(name, t);
            m.interfaces().forEach(i -> t.interfaces.add(i.asInternalName()));
            for (FieldModel f : m.fields()) {
                String key = f.fieldName().stringValue() + ":" + f.fieldType().stringValue();
                (f.flags().has(AccessFlag.STATIC) ? t.statics : t.fields).put(key, Kind.FIXED);
            }
            FieldUse.nested(m, nested);
            for (var mm : m.methods()) {
                methods.add(hash(name, mm.methodName().stringValue() + mm.methodType().stringValue()));
            }
        }
        // An instruction may name a subclass as the owner of a field.
        FieldUse use = new FieldUse(nested, key -> {
            int h = key.indexOf('#');
            Type t = declaring(types, key.substring(0, h), key.substring(h + 1));
            return t == null ? key : t.name + key.substring(h);
        });
        for (byte[] b : classes) use.read(ClassFile.of().parse(b));
        for (Type t : types.values()) {
            t.fields.replaceAll((f, k) -> use.kind(t.name + "#" + f));
            t.statics.replaceAll((f, k) -> use.kind(t.name + "#" + f));
        }
        return new Parsed(types, nested, methods.stream().mapToLong(Long::longValue).sorted().toArray());
    }

    /** Where the JVM resolves a field reference (JVMS 5.4.3.2), as far as game classes go. */
    private static Type declaring(Map<String, Type> types, String owner, String field) {
        Type t = types.get(owner);
        if (t == null) return null;
        if (t.fields.containsKey(field) || t.statics.containsKey(field)) return t;
        for (String i : t.interfaces) {
            Type d = declaring(types, i, field);
            if (d != null) return d;
        }
        return t.superName == null ? null : declaring(types, t.superName, field);
    }

    Type declaring(String owner, String field) {
        return declaring(types, owner, field);
    }

    private static String encode(Parsed p, String head) {
        StringBuilder out = new StringBuilder(head).append('\n');
        for (String n : p.nested) out.append("N ").append(n).append('\n');
        for (long h : p.methods) out.append("M ").append(Long.toHexString(h)).append('\n');
        for (Type t : p.types.values()) {
            out.append("C ").append(t.name).append(' ').append(t.superName).append(' ')
                .append(t.isInterface ? 'i' : t.isRecord ? 'r' : 'c');
            t.interfaces.forEach(i -> out.append(' ').append(i));
            out.append('\n');
            t.fields.forEach((f, k) -> out.append("F ").append(f).append(' ').append(k).append('\n'));
            t.statics.forEach((f, k) -> out.append("S ").append(f).append(' ').append(k).append('\n'));
        }
        return out.append("end\n").toString();
    }

    private static Parsed decode(String text, String head) throws IOException {
        Map<String, Type> types = new TreeMap<>();
        java.util.Set<String> nested = new java.util.HashSet<>();
        List<Long> methods = new ArrayList<>();
        try (BufferedReader in = new BufferedReader(new StringReader(text))) {
            if (!head.equals(in.readLine())) return null;
            Type t = null;
            for (String line; (line = in.readLine()) != null; ) {
                if (line.equals("end")) {
                    return new Parsed(types, nested, methods.stream().mapToLong(Long::longValue).toArray());
                }
                String[] p = line.split(" ");
                switch (p[0]) {
                    case "C" -> {
                        t = new Type(p[1], p[2].equals("null") ? null : p[2], p[3].equals("i"), p[3].equals("r"));
                        t.interfaces.addAll(List.of(p).subList(4, p.length));
                        types.put(p[1], t);
                    }
                    case "N" -> nested.add(p[1]);
                    case "M" -> methods.add(Long.parseUnsignedLong(p[1], 16));
                    case "F" -> t.fields.put(p[1], Kind.valueOf(p[2]));
                    case "S" -> t.statics.put(p[1], Kind.valueOf(p[2]));
                    default -> {
                        return null;
                    }
                }
            }
        }
        return null; // cut short: build it again
    }

    private static String sha256(Path file) throws IOException {
        try (InputStream in = Files.newInputStream(file)) {
            MessageDigest d = MessageDigest.getInstance("SHA-256");
            byte[] part = new byte[1 << 16];
            for (int n; (n = in.read(part)) > 0; ) d.update(part, 0, n);
            return HexFormat.of().formatHex(d.digest());
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e);
        }
    }

    static String sha256(byte[] b) {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(b));
        } catch (NoSuchAlgorithmException e) {
            throw new AssertionError(e);
        }
    }
}
