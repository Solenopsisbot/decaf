package decaf.rt;

import java.io.*;
import java.lang.classfile.*;
import java.lang.classfile.constantpool.*;
import java.util.*;

/** Force the existence check on symbolic field/method references that lazy JVM linking can leave unresolved. */
final class LinkRefs {
    record Type(Set<String> fields, Set<String> methods, List<String> supers) {}
    final ClassLoader loader;
    final Set<String> api;
    final Map<String, Optional<Type>> types = new HashMap<>();

    LinkRefs(ClassLoader loader, Set<String> api) { this.loader = loader; this.api = api; }

    Optional<Type> read(String name) {
        try (var in = loader.getResourceAsStream(name + ".class")) {
            if (in == null) return Optional.empty();
            var cm = ClassFile.of().parse(in.readAllBytes());
            var methods = new HashSet<String>();
            var fields = new HashSet<String>();
            var supers = new ArrayList<String>();
            for (var f : cm.fields()) fields.add(f.fieldName().stringValue() + ":" + f.fieldType().stringValue());
            for (var m : cm.methods()) methods.add(m.methodName().stringValue() + m.methodType().stringValue());
            for (var i : cm.interfaces()) supers.add(i.asInternalName());
            cm.superclass().ifPresent(s -> supers.add(s.asInternalName()));
            return Optional.of(new Type(fields, methods, supers));
        } catch (IOException e) { throw new UncheckedIOException(e); }
    }

    boolean has(String name, String key, boolean field, Set<String> seen) {
        if (!seen.add(name)) return false;
        Type t = types.computeIfAbsent(name, this::read).orElse(null);
        if (t == null) return false;
        if ((field ? t.fields : t.methods).contains(key)) return true;
        if (!key.startsWith("<init>")) {
            for (String s : t.supers) if (has(s, key, field, seen)) return true;
        }
        return false;
    }

    Set<String> missing(Collection<String> classes) throws IOException {
        Set<String> misses = new TreeSet<>();
        for (String name : classes) {
            try (var in = loader.getResourceAsStream(name.replace('.', '/') + ".class")) {
                var cm = ClassFile.of().parse(Objects.requireNonNull(in).readAllBytes());
                for (var constant : cm.constantPool()) {
                    if (!(constant instanceof MemberRefEntry ref)) continue;
                    String owner = ref.owner().asInternalName();
                    if (!api.contains(owner)) continue;
                    boolean field = ref instanceof FieldRefEntry;
                    String key = ref.name().stringValue() + (field ? ":" : "") + ref.type().stringValue();
                    if (!has(owner, key, field, new HashSet<>())) misses.add(owner + "#" + key);
                }
            }
        }
        return misses;
    }
}
