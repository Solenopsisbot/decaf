package decaf.rt.fabric;

import decaf.rt.ModClassLoader;
import decaf.rt.sandbox.Rewrite;
import decaf.rt.Refused;
import java.io.IOException;
import java.net.URL;
import java.lang.classfile.*;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.List;
import java.util.Set;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicIntegerArray;
import java.util.stream.Collectors;

/** One context loader for the entire selected set, including declared libraries and services. */
final class FabricClassLoader extends ModClassLoader {
    private static final Set<String> PLATFORM_PACKAGES = ModuleLayer.boot().modules().stream()
            .flatMap(module -> module.getPackages().stream()).collect(Collectors.toUnmodifiableSet());
    private final Map<String, Integer> refused = new HashMap<>();
    private final AtomicIntegerArray counts;
    private final int refusedLength;

    FabricClassLoader(String[] jars, String facts, String[] refused, String[] counted) throws IOException {
        super(jars, facts, FabricClassLoader.class.getClassLoader());
        refusedLength = refused.length;
        counts = new AtomicIntegerArray(refused.length + counted.length);
        for (int i = 0; i < counted.length; i++) this.refused.put(counted[i], refused.length + i);
        for (int i = 0; i < refused.length; i++) this.refused.put(refused[i], i);
    }

    int[] refusedCounts() {
        int[] result = new int[counts.length()];
        for (int i = 0; i < result.length; i++) result[i] = counts.get(i);
        return result;
    }

    // The host models Fabric API, including its implementation state. Only libraries
    // the game itself ships are parent-first: a mod may bundle its own copy of any other
    // library (night-config, for instance), and Knot would load that copy first.
    private static boolean parentFirst(String name) {
        int dot = name.lastIndexOf('.');
        return (dot >= 0 && PLATFORM_PACKAGES.contains(name.substring(0, dot)))
                || name.startsWith("java.") || name.startsWith("decaf.")
                || name.startsWith("net.minecraft.") || name.startsWith("com.mojang.")
                || name.startsWith("net.fabricmc.api.") || name.startsWith("net.fabricmc.loader.")
                || name.startsWith("net.fabricmc.fabric.")
                || name.startsWith("com.google.gson.") || name.startsWith("com.google.common.")
                || name.startsWith("com.google.thirdparty.") || name.startsWith("com.google.errorprone.")
                || name.startsWith("org.slf4j.")
                || name.startsWith("it.unimi.dsi.fastutil.") || name.startsWith("io.netty.")
                || name.startsWith("org.apache.") || name.startsWith("org.joml.")
                || name.startsWith("org.lwjgl.") || name.startsWith("org.objectweb.asm.");
    }

    private static boolean entrypointQuery(CodeElement element) {
        return element instanceof InvokeInstruction call && call.opcode() == Opcode.INVOKEINTERFACE
                && call.owner().asInternalName().equals("net/fabricmc/loader/api/FabricLoader")
                && call.name().equalsString("getEntrypoints")
                && call.type().equalsString("(Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;");
    }

    // Decaf's own entrypoint query joins the methods a weave rewrites: the JDK dispatches a
    // proxy itself, so the query reaches the host's declarations instead.
    @Override
    protected Set<String> rewrittenMethods(ClassModel cm) {
        Set<String> methods = super.rewrittenMethods(cm);
        for (MethodModel mm : cm.methods()) {
            if (mm.code().isPresent()
                    && mm.code().get().elementStream().anyMatch(FabricClassLoader::entrypointQuery)) {
                methods.add(methodKey(mm));
            }
        }
        return methods;
    }

    @Override
    protected void rewrite(CodeBuilder code, CodeElement element, String source, List<Integer> sites, int[] next,
            Rewrite.Pass sandboxPass) {
        if (entrypointQuery(element)) {
            code.invokestatic(ClassDesc.of("decaf.rt.fabric.Entrypoints"), "getEntrypoints",
                    MethodTypeDesc.ofDescriptor("(Ljava/lang/Object;Ljava/lang/String;Ljava/lang/Class;)Ljava/util/List;"));
        } else {
            super.rewrite(code, element, source, sites, next, sandboxPass);
        }
    }

    // Classfile hierarchy queries must see the same bytes that loadClass defines.
    @Override
    public URL getResource(String name) {
        if (name.endsWith(".class") && !parentFirst(name.substring(0, name.length() - 6).replace('/', '.'))) {
            URL selected = findResource(name);
            if (selected != null) return selected;
        }
        return super.getResource(name);
    }

    // The rewrite cache fingerprints the copy this loader would define, not just a local one.
    @Override
    protected boolean childFirst(String name) {
        return !parentFirst(name.replace('/', '.'));
    }

    @Override
    protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
        Integer index = refused.get(name);
        if (index != null) {
            counts.incrementAndGet(index);
            if (index < refusedLength) throw new Refused("Mixin transformation of " + name + " failed");
        }
        if (parentFirst(name)) return super.loadClass(name, resolve);
        synchronized (getClassLoadingLock(name)) {
            Class<?> type = findLoadedClass(name);
            if (type == null) {
                if (findResource(name.replace('.', '/') + ".class") == null) return super.loadClass(name, resolve);
                type = findClass(name);
            }
            if (resolve) resolveClass(type);
            return type;
        }
    }
}
