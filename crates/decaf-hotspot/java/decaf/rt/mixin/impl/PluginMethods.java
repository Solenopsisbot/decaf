package decaf.rt.mixin.impl;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.util.ArrayDeque;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * M1: what a config plugin's callback does whatever Mixin passes it, read from the bytecode of
 * the method the JVM would select. Most plugins leave {@code acceptTargets} empty and
 * {@code getMixins} null, either by hand or by inheriting {@code IMixinConfigPlugin}'s defaults.
 */
final class PluginMethods {
    private PluginMethods() {}

    /** A hierarchy deeper than this is not read. */
    private static final int LIMIT = 64;

    /**
     * Whether calling {@code name} on the plugin always runs exactly {@code body}. A method a
     * superclass declares wins over any interface's (JVMS 5.4.6); without one, every interface of
     * the hierarchy that declares it must have that body, whichever is selected. False for a
     * method that is abstract or absent, and for a hierarchy that cannot be read.
     */
    static boolean always(String plugin, String name, String descriptor, List<Opcode> body) {
        try {
            var interfaces = new ArrayDeque<String>();
            String type = plugin;
            for (int depth = 0; type != null && !type.equals("java/lang/Object"); depth++) {
                if (depth > LIMIT) return false;
                ClassModel model = ClassFile.of().parse(Service.classBytes(type));
                MethodModel method = declared(model, name, descriptor);
                if (method != null) return runs(method, body);
                model.interfaces().forEach(i -> interfaces.add(i.asInternalName()));
                type = model.superclass().map(c -> c.asInternalName()).orElse(null);
            }
            boolean found = false;
            Set<String> seen = new HashSet<>();
            while (!interfaces.isEmpty()) {
                String next = interfaces.poll();
                if (!seen.add(next)) continue;
                if (seen.size() > LIMIT) return false;
                ClassModel model = ClassFile.of().parse(Service.classBytes(next));
                MethodModel method = declared(model, name, descriptor);
                if (method != null) {
                    if (!runs(method, body)) return false;
                    found = true;
                }
                model.interfaces().forEach(i -> interfaces.add(i.asInternalName()));
            }
            return found;
        } catch (Exception | LinkageError unreadable) {
            return false;
        }
    }

    private static MethodModel declared(ClassModel model, String name, String descriptor) {
        for (MethodModel method : model.methods()) {
            if (method.methodName().equalsString(name) && method.methodType().equalsString(descriptor)) return method;
        }
        return null;
    }

    private static boolean runs(MethodModel method, List<Opcode> body) {
        return method.code().isPresent() && method.code().get().elementStream()
                .filter(e -> e instanceof Instruction).map(e -> ((Instruction) e).opcode()).toList().equals(body);
    }
}
