package decaf.realstart;

import java.io.IOException;
import java.io.InputStream;
import java.lang.classfile.*;
import java.lang.classfile.instruction.ReturnInstruction;
import java.util.*;

/**
 * Dynamically inspects IMixinConfigPlugin class hierarchies using Java 25's
 * java.lang.classfile API to check whether preApply or postApply has any
 * non-trivial code.
 *
 * Conservative (strict allow-list): returns true (has side effects / NOT cacheable)
 * unless EVERY class in the plugin's superclass chain up to java/lang/Object
 * either omits preApply/postApply or implements it as a single-opcode RETURN.
 * Never keys on any mod id, jar name, or plugin class name.
 */
public final class PluginInspector {
    private PluginInspector() {}

    public interface BytecodeSource {
        byte[] getClassBytes(String internalName) throws IOException;
    }

    public static boolean hasNonTrivialApplyHooks(Class<?> pluginClass) {
        if (pluginClass == null) return false;
        ClassLoader cl = pluginClass.getClassLoader();
        BytecodeSource src = internalName -> {
            String res = internalName + ".class";
            try (InputStream in = (cl != null ? cl.getResourceAsStream(res) : ClassLoader.getSystemResourceAsStream(res))) {
                return in == null ? null : in.readAllBytes();
            }
        };
        return hasNonTrivialApplyHooks(pluginClass.getName().replace('.', '/'), src);
    }

    public static boolean hasNonTrivialApplyHooks(String internalName, BytecodeSource source) {
        Set<String> visited = new HashSet<>();
        String cur = internalName;
        ClassFile cf = ClassFile.of();
        while (cur != null && !cur.equals("java/lang/Object")) {
            if (!visited.add(cur)) return true; // cycle -> conservative
            byte[] bytes;
            try {
                bytes = source.getClassBytes(cur);
            } catch (IOException e) {
                return true; // unreadable -> conservative
            }
            if (bytes == null) return true; // missing bytecode -> conservative
            ClassModel cm;
            try {
                cm = cf.parse(bytes);
            } catch (Throwable t) {
                return true;
            }
            for (MethodModel m : cm.methods()) {
                String mn = m.methodName().stringValue();
                if (mn.equals("preApply") || mn.equals("postApply")) {
                    if (!isTrivialVoidReturn(m)) {
                        return true;
                    }
                }
            }
            // Also check default methods on directly implemented interfaces (conservative)
            for (var iface : cm.interfaces()) {
                String iname = iface.asInternalName();
                if (!iname.equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")) {
                    if (interfaceHasNonTrivialApplyHooks(iname, source, cf, new HashSet<>())) {
                        return true;
                    }
                }
            }
            cur = cm.superclass().map(s -> s.asInternalName()).orElse(null);
        }
        return false;
    }

    private static boolean interfaceHasNonTrivialApplyHooks(
            String internalName, BytecodeSource source, ClassFile cf, Set<String> visited) {
        if (!visited.add(internalName)) return false;
        byte[] bytes;
        try {
            bytes = source.getClassBytes(internalName);
        } catch (IOException e) {
            return true;
        }
        if (bytes == null) return true;
        ClassModel cm;
        try {
            cm = cf.parse(bytes);
        } catch (Throwable t) {
            return true;
        }
        for (MethodModel m : cm.methods()) {
            String mn = m.methodName().stringValue();
            if ((mn.equals("preApply") || mn.equals("postApply")) && m.code().isPresent()) {
                if (!isTrivialVoidReturn(m)) return true;
            }
        }
        for (var iface : cm.interfaces()) {
            String iname = iface.asInternalName();
            if (!iname.equals("org/spongepowered/asm/mixin/extensibility/IMixinConfigPlugin")) {
                if (interfaceHasNonTrivialApplyHooks(iname, source, cf, visited)) return true;
            }
        }
        return false;
    }

    public static boolean isTrivialVoidReturn(MethodModel m) {
        Optional<CodeModel> codeOpt = m.code();
        if (codeOpt.isEmpty()) return false;
        CodeModel code = codeOpt.get();
        int instructionCount = 0;
        boolean sawReturn = false;
        for (CodeElement el : code) {
            if (el instanceof Instruction inst) {
                instructionCount++;
                if (instructionCount == 1 && inst instanceof ReturnInstruction r && r.opcode() == Opcode.RETURN) {
                    sawReturn = true;
                } else {
                    return false;
                }
            }
        }
        return instructionCount == 1 && sawReturn;
    }
}
