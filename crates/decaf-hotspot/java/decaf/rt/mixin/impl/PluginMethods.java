package decaf.rt.mixin.impl;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.constantpool.StringEntry;
import java.lang.classfile.instruction.ConstantInstruction;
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
            if (method.methodName().equalsString(name) && method.methodType().equalsString(descriptor)
                    && method.flags().has(java.lang.reflect.AccessFlag.PUBLIC)
                    && !method.flags().has(java.lang.reflect.AccessFlag.STATIC)
                    && !method.flags().has(java.lang.reflect.AccessFlag.PRIVATE)) {
                return method;
            }
        }
        return null;
    }

    private static boolean runs(MethodModel method, List<Opcode> body) {
        return method.code().isPresent() && method.code().get().elementStream()
                .filter(e -> e instanceof Instruction).map(e -> ((Instruction) e).opcode()).toList().equals(body);
    }

    private static final Object NOT_CONSTANT = new Object();
    private static final Object NULL_CONSTANT = new Object();

    /**
     * P2-A: whether calling {@code name} on the plugin always returns a compile-time constant
     * {@code String} literal ({@code [LDC/LDC_W <String>, ARETURN]}) or {@code null}
     * ({@code [ACONST_NULL, ARETURN]}). Follows the same JVMS 5.4.6 method lookup as
     * {@link #always}; when resolved across default interface methods, all declaring interfaces
     * must return the exact same constant.
     */
    static boolean alwaysConstantStringOrNull(String plugin, String name, String descriptor) {
        try {
            var interfaces = new ArrayDeque<String>();
            String type = plugin;
            for (int depth = 0; type != null && !type.equals("java/lang/Object"); depth++) {
                if (depth > LIMIT) return false;
                ClassModel model = ClassFile.of().parse(Service.classBytes(type));
                MethodModel method = declared(model, name, descriptor);
                if (method != null) return constantStringOrNull(method) != NOT_CONSTANT;
                model.interfaces().forEach(i -> interfaces.add(i.asInternalName()));
                type = model.superclass().map(c -> c.asInternalName()).orElse(null);
            }
            Object expected = NOT_CONSTANT;
            Set<String> seen = new HashSet<>();
            while (!interfaces.isEmpty()) {
                String next = interfaces.poll();
                if (!seen.add(next)) continue;
                if (seen.size() > LIMIT) return false;
                ClassModel model = ClassFile.of().parse(Service.classBytes(next));
                MethodModel method = declared(model, name, descriptor);
                if (method != null) {
                    Object value = constantStringOrNull(method);
                    if (value == NOT_CONSTANT) return false;
                    if (expected == NOT_CONSTANT) expected = value;
                    else if (!expected.equals(value)) return false;
                }
                model.interfaces().forEach(i -> interfaces.add(i.asInternalName()));
            }
            return expected != NOT_CONSTANT;
        } catch (Exception | LinkageError unreadable) {
            return false;
        }
    }

    private static Object constantStringOrNull(MethodModel method) {
        if (method.code().isEmpty()) return NOT_CONSTANT;
        List<Instruction> insns = method.code().get().elementStream()
                .filter(e -> e instanceof Instruction).map(e -> (Instruction) e).toList();
        if (insns.size() != 2 || insns.get(1).opcode() != Opcode.ARETURN) return NOT_CONSTANT;
        Instruction first = insns.get(0);
        if (first.opcode() == Opcode.ACONST_NULL) return NULL_CONSTANT;
        if (first instanceof ConstantInstruction.LoadConstantInstruction ldc
                && ldc.constantEntry() instanceof StringEntry str) {
            return str.stringValue();
        }
        return NOT_CONSTANT;
    }
}
