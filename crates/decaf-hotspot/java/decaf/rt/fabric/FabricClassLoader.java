package decaf.rt.fabric;

import decaf.rt.ModClassLoader;
import decaf.rt.sandbox.Rewrite;
import decaf.rt.Refused;
import decaf.rt.Scale;
import decaf.rt.mixin.Weaving;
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
    /** H7: counted loads made on each thread, for Weaving.Owners.countedLoads. */
    private static final ThreadLocal<long[]> COUNTED_LOADS = ThreadLocal.withInitial(() -> new long[1]);
    /** Per index of {@link #counts}: whether a load of that class is refused as well as counted. */
    private final boolean[] refuses;
    /** H7: the first index of the plugin-state list in {@link #counts}. */
    private final int pluginStart;
    /** H7: the real Mixin weave for this mod set, or null when the Mixin libraries are absent. */
    final Weaving weaving;

    /**
     * @param weaveRefused classes H5a refuses because a selected weave changes them (H7)
     * @param weaveCounted classes H5a counts for the same reason
     * @param pluginCounted classes whose static state only an interpreted config plugin set
     *     (H7 adversarial round: Collective's {@code DuskConfig} classes)
     * @param mixinRows {@link Weaving#open}'s rows; when the real Mixin runs, it weaves those
     *     classes itself, so the two weave lists are not applied. It also reruns the plugins, so
     *     a plugin-state load counts only while {@link Weaving#pluginExact} is false. The
     *     counts array keeps all five lists in order: refused, counted, weaveRefused,
     *     weaveCounted, pluginCounted.
     */
    FabricClassLoader(String[] jars, String facts, String[] refused, String[] counted, String[] weaveRefused,
            String[] weaveCounted, String[] pluginCounted, String side, String[] mixinRows) throws IOException {
        // H7: the weave context names the rewrite cache file (docs/hotspot/mixin.md, "Load path").
        super(jars, facts, FabricClassLoader.class.getClassLoader(), Weaving.context(side, mixinRows));
        String[][] lists = {refused, counted, weaveRefused, weaveCounted, pluginCounted};
        int total = 0;
        for (String[] list : lists) total += list.length;
        counts = new AtomicIntegerArray(total);
        refuses = new boolean[total];
        // H7 (docs/hotspot/mixin.md): no config, no Mixin, and no startup cost. Opening reads
        // configs and class bytes but loads no mod class: selection waits for start().
        // H9 (docs/hotspot/scale.md): reading the configs is the MIXIN_OPEN phase.
        Scale.begin();
        try {
        weaving = mixinRows.length == 0 ? null : Weaving.open(this, new Weaving.Owners() {
            @Override public int owner(String name) { return FabricClassLoader.this.owner(name); }
            @Override public boolean isLoaded(String name) { return findLoadedClass(name) != null; }
            @Override public long countedLoads() { return COUNTED_LOADS.get()[0]; }
            @Override public void reselected(java.util.Map<String, String> kept) { weaveReselected(kept); }
        }, side, mixinRows);
        } finally {
            Scale.end(Scale.MIXIN_OPEN);
        }
        // H7: until startWeaving, plugins may still choose which mixins apply.
        if (weaving != null) weaveSelecting();
        int[] start = new int[lists.length];
        for (int l = 0, at = 0; l < lists.length; at += lists[l].length, l++) start[l] = at;
        pluginStart = start[4];
        // A class on a refused list wins over the same class on a counted one; a plugin-state
        // class on any other list takes that list's rule.
        for (int l : weaving == null ? new int[] {4, 3, 1, 2, 0} : new int[] {4, 1, 0}) {
            for (int i = 0; i < lists[l].length; i++) {
                this.refused.put(lists[l][i], start[l] + i);
                refuses[start[l] + i] = l == 0 || l == 2;
            }
        }
    }

    /** H7: where this loader takes a class from, as {@link #loadClass} decides it. */
    private int owner(String name) {
        String path = name.replace('.', '/') + ".class";
        if (!parentFirst(name) && findResource(path) != null) return Weaving.MOD;
        if (getParent().getResource(path) != null) return Weaving.PARENT;
        return findResource(path) != null ? Weaving.MOD : Weaving.ABSENT;
    }

    @Override
    protected byte[] weave(String name, byte[] bytes) {
        return weaving == null ? bytes : weaving.weave(name, bytes);
    }

    @Override
    protected byte[] generateClass(String name) {
        return weaving == null ? null : weaving.generate(name);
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
                || name.startsWith("org.lwjgl.") || name.startsWith("org.objectweb.asm.")
                // H7: Mixin and the MixinExtras the host runs, as Knot shares them with every mod.
                || name.startsWith("org.spongepowered.") || name.startsWith("com.llamalad7.mixinextras.");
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
        // H9: this loader's own lookup (guards, the resource search) is LOOKUP; the parent's
        // load and findClass are timed inside it and charged to their own phases.
        Scale.begin();
        try {
            return lookUp(name, resolve);
        } finally {
            Scale.end(Scale.LOOKUP);
        }
    }

    @Override
    public void reachedParent(String how) {
        if (weaving != null) weaving.reachedParent(how);
    }

    private Class<?> lookUp(String name, boolean resolve) throws ClassNotFoundException {
        // H7: a weaver that left Mixin unbooted boots it before a mod gets a Mixin class.
        if (weaving != null) weaving.loading(name);
        Integer index = refused.get(name);
        // H7: with the real Mixin running, a mixin package is Mixin's to enforce, as on Knot.
        // H5a's model of it would refuse the plugin loads Mixin itself makes there.
        if (index != null && weaving != null && weaving.mixinPackage(name)) index = null;
        // H7 adversarial round: the JVM's plugins ran exactly as Fabric's, so their state is
        // the JVM's own answer (docs/hotspot/mixin.md, "Plugin state").
        if (index != null && index >= pluginStart && weaving != null && weaving.pluginExact(name)) index = null;
        if (index != null) {
            counts.incrementAndGet(index);
            COUNTED_LOADS.get()[0]++;
            if (refuses[index]) throw new Refused("Mixin transformation of " + name + " failed");
        }
        Class<?> type = select(name, resolve);
        // H7: a class whose weave is uncertain counts on every load, a parent library's too.
        if (weaving != null) weaving.loaded(name);
        return type;
    }

    private Class<?> select(String name, boolean resolve) throws ClassNotFoundException {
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

    /**
     * H7 (docs/hotspot/mixin.md): Mixin selects every config, running plugin {@code onLoad},
     * {@code getMixins} and {@code shouldApplyMixin}, then H6 learns the targets of the mixins
     * it will apply. That happens even when selection fails: every later weave refuses then.
     */
    void startWeaving() {
        // H9: Mixin's boot and selection are the MIXIN_SELECT phase.
        Scale.begin();
        try {
            weaving.start();
        } finally {
            weaveTargets(weaving.keptTargets());
            Scale.end(Scale.MIXIN_SELECT);
        }
    }
}
