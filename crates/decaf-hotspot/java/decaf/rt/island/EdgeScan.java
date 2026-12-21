package decaf.rt.island;

import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeModel;
import java.lang.classfile.MethodModel;
import java.lang.classfile.constantpool.ClassEntry;
import java.lang.classfile.constantpool.MethodHandleEntry;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.NewMultiArrayInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.classfile.instruction.NewReferenceArrayInstruction;
import java.lang.classfile.instruction.TypeCheckInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;

/**
 * The static edge scan (docs/hotspot/island.md, "Edges"; S1 §4 rule 4c).
 *
 * <p>A woven island class can reach mod code: a Mixin handler merged into it calls into its mod,
 * and that mod's classes call others. The island defines those mod classes itself (they must link
 * against island types), so their static initializers would run inside the island. One that
 * reaches outside it (the world, registries, config, the network, the loader) must never run
 * there. This scan finds them before anything runs:
 *
 * <ol>
 *   <li><b>Roots</b>: every mod class any method of a woven island class references (game code
 *       never names a mod class, so every such reference comes from a Mixin: a handler, a merged
 *       initializer, an added interface).</li>
 *   <li><b>Clean</b>: a mod class is clean when its static initializer, followed through the
 *       class's own methods it calls and the lambdas it creates, references only the JDK, island
 *       classes, the parent's libraries (not game or loader classes) and clean mod classes.
 *       Computed over the whole initializer-reference closure at once: a class is unclean when
 *       it reaches, through other mod classes' initializers, one that names an outside class
 *       directly (the least fixed point). A cycle of initializers with no outside reference is
 *       clean, and a cycle with one is unclean all the way round.</li>
 *   <li><b>Edges</b>: the reached mod classes that are not clean. The scan does not expand past
 *       an edge (its code never runs in the island); from a clean class it follows every class
 *       reference of every method, so "reached" over-approximates what can run.</li>
 *   <li><b>Handler edges</b> (S2's second pass): every method Mixin merged into a woven island
 *       class ({@code @MixinMerged}) is walked at method level, through the mod methods it calls
 *       and the lambdas it creates. A handler whose reach leaves the island becomes an edge
 *       itself: its body aborts and counts. Leaving means an effectful JDK or library call
 *       ({@link #effect}), a game class outside the island, the loader, or a mod class's
 *       <b>mutable static</b>: the island defines its own copy of a mod class, so a static the
 *       mod sets at run time (a plugin's {@code onLoad}, a toggle such as mcwifipnp's
 *       {@code UUIDFixer.enabled}) has its default there, not the mod's value.</li>
 * </ol>
 *
 * <p>The initializer pass also treats an effectful JDK or library call as outside (S2's form of
 * the rule): a mod initializer that opens a file, a socket or a thread never runs in the island.
 *
 * A static pass suffices because Mixin handlers are plain bytecode. It over-approximates what can
 * run: S1 found by running that only {@code team.creative.creativecore.CreativeCore} is reached on
 * the 198 pack; this scan also marks classes no oracle step reaches but whose initializers do name
 * outside classes (tests/island/README.md has the list). Marking more is the safe direction: an
 * edge aborts and counts, it never answers.
 */
public final class EdgeScan {
    private static final ClassFile CF = ClassFile.of();

    /** How the scan classifies a name it meets (binary names). */
    public interface Names {
        /** A class the island defines from the jar (island or slice). */
        boolean island(String binary);

        /** A game or loader class outside the island (a shim in a launch). */
        boolean outsideGame(String binary);

        /** A mod class's woven bytes, or null when no mod jar has it. */
        byte[] mod(String binary) throws java.io.IOException;

        /** Whether the parent supplies {@code binary} as a library (not a game or loader class). */
        boolean library(String binary);

        /**
         * Why mod instruction {@code e} may not run in the island by itself, or null. The island
         * adds what H6 would model, guard or count there ({@code Island.effect}).
         */
        default String effect(java.lang.classfile.CodeElement e) {
            return EdgeScan.effect(e);
        }

        /** Island class {@code binary} before Mixin wove it, or null when unknown. */
        default byte[] unwoven(String binary) {
            return null;
        }
    }

    /**
     * The scan's answer. {@code via} gives, for each reached class, the class the scan reached it
     * from (an island class for a root): following it back gives one path from island code.
     */
    public record Result(Set<String> edges, Set<String> reached, Map<String, Set<String>> edgeReasons,
            Map<String, Set<String>> rootsByIslandClass, Map<String, String> via, java.util.List<HandlerEdge> handlerEdges,
            Map<String, Set<String>> splicedInitializers) {
        /** One reference path from island code to {@code c}: island class first. */
        public java.util.List<String> path(String c) {
            java.util.LinkedList<String> out = new java.util.LinkedList<>();
            for (String at = c; at != null && !out.contains(at); at = via.get(at)) out.addFirst(at);
            return out;
        }
    }

    /**
     * A merged method of island class {@code islandClass} ({@code method} is name plus
     * descriptor) from Mixin {@code mixin} whose reach leaves the island, and why.
     */
    public record HandlerEdge(String islandClass, String method, String mixin, Set<String> reasons) {
        /** What the aborting body reports: {@code <class>.<method> (<mixin>)}. */
        public String label() {
            return islandClass + "." + method.substring(0, method.indexOf('(')) + " (" + mixin + ")";
        }
    }

    /** At most this many methods are walked from one handler; past it the handler is an edge. */
    static final int REACH_LIMIT = 20_000;
    private static final String MIXIN_MERGED = "Lorg/spongepowered/asm/mixin/transformer/meta/MixinMerged;";

    private final Names names;
    private final Map<String, Boolean> clean = new HashMap<>();
    /** The class pass's reached mod classes, for the handler pass's override walk (P2-4(b)). */
    private Set<String> reached = Set.of();

    /**
     * The effects the game's own copy of initializer {@code nameAndDesc} of island class
     * {@code binary} makes (before weaving): those are the game's, not a Mixin's.
     */
    private Set<String> gameEffects(String binary, String nameAndDesc) {
        byte[] raw = names.unwoven(binary);
        return raw == null ? Set.of() : methodEffects(CF.parse(raw), nameAndDesc, names::effect);
    }

    /** What {@code effect} says of each instruction of {@code model}'s method, or an empty set without one. */
    static Set<String> methodEffects(ClassModel model, String nameAndDesc,
            java.util.function.Function<java.lang.classfile.CodeElement, String> effect) {
        MethodModel m = method(model, nameAndDesc);
        Set<String> out = new TreeSet<>();
        if (m != null && m.code().isPresent()) {
            for (var e : m.code().get()) {
                String why = effect.apply(e);
                if (why != null) out.add(why);
            }
        }
        return out;
    }

    /**
     * Whether woven method {@code m} names a class that is neither the JDK, the game jar nor the
     * island, or makes an effect not in {@code own} (the game's own effects there).
     */
    private boolean mayBeSpliced(MethodModel m, Set<String> own) throws java.io.IOException {
        CodeModel code = m.code().orElse(null);
        if (code == null) return false;
        for (var e : code) {
            String effect = names.effect(e);
            if (effect != null && !own.contains(effect)) return true;
            for (String ref : instructionReferences(e)) {
                if (ref.startsWith("java.") || ref.startsWith("javax.") || names.island(ref)) continue;
                if (ref.startsWith("net.fabricmc.") || mod(ref) != null) return true;
            }
        }
        return false;
    }
    private final Map<String, Set<String>> reasons = new TreeMap<>();

    private EdgeScan(Names names) {
        this.names = names;
    }

    /** Each mod class's woven bytes, parsed once; empty for a name no mod jar has. */
    private final Map<String, java.util.Optional<ClassModel>> models = new HashMap<>();

    private ClassModel mod(String binary) throws java.io.IOException {
        var known = models.get(binary);
        if (known == null) {
            byte[] bytes = names.mod(binary);
            models.put(binary, known = java.util.Optional.ofNullable(bytes == null ? null : CF.parse(bytes)));
        }
        return known.orElse(null);
    }

    /** What a virtual call of each name and descriptor may run in the reached mod classes (edges aside); built by the handler pass. */
    private Map<String, java.util.List<Object[]>> overrides;

    private java.util.List<Object[]> overrides(String key, Set<String> edges) throws java.io.IOException {
        if (overrides == null) {
            overrides = new HashMap<>();
            for (String r : reached) {
                ClassModel model = edges.contains(r) ? null : mod(r);
                if (model == null) continue;
                methods(model).forEach((nd, m) -> {
                    if (m.code().isPresent()) overrides.computeIfAbsent(nd, k -> new java.util.ArrayList<>()).add(new Object[] {r, model, m});
                });
            }
        }
        return overrides.getOrDefault(key, java.util.List.of());
    }

    /** Scan the woven island classes {@code woven} (binary name to bytes). */
    public static Result scan(Map<String, byte[]> woven, Names names) throws java.io.IOException {
        EdgeScan scan = new EdgeScan(names);
        Map<String, Set<String>> roots = new TreeMap<>();
        Map<String, String> via = new HashMap<>();
        ArrayDeque<String> work = new ArrayDeque<>();
        for (var entry : new TreeMap<>(woven).entrySet()) {
            Set<String> mods = new TreeSet<>();
            for (String ref : references(CF.parse(entry.getValue()))) {
                if (scan.isMod(ref)) mods.add(ref);
            }
            if (!mods.isEmpty()) roots.put(entry.getKey(), mods);
            for (String m : mods) via.putIfAbsent(m, entry.getKey());
            work.addAll(mods);
        }
        Set<String> reached = new TreeSet<>();
        Set<String> edges = new TreeSet<>();
        while (!work.isEmpty()) {
            String c = work.poll();
            if (!reached.add(c)) continue;
            if (!scan.clean(c)) {
                edges.add(c);
                continue;
            }
            for (String ref : references(scan.mod(c))) {
                if (scan.isMod(ref) && !reached.contains(ref)) {
                    via.putIfAbsent(ref, c);
                    work.add(ref);
                }
            }
        }
        Map<String, Set<String>> edgeReasons = new TreeMap<>();
        for (String e : edges) edgeReasons.put(e, scan.reasons.getOrDefault(e, Set.of()));
        via.keySet().retainAll(reached);
        scan.reached = reached;
        java.util.List<HandlerEdge> handlers = new java.util.ArrayList<>();
        Map<String, Set<String>> spliced = new TreeMap<>();
        for (var entry : new TreeMap<>(woven).entrySet()) {
            ClassModel model = CF.parse(entry.getValue());
            for (MethodModel m : model.methods()) {
                String mixin = mergedFrom(m);
                String nd = m.methodName().stringValue() + m.methodType().stringValue();
                if (mixin == null) {
                    // I1 review P2-4(d): Mixin splices a Mixin's static initializer into the
                    // target's <clinit> and its field initializers into every <init>; that code is
                    // no @MixinMerged method. Game code never names a mod or loader class and
                    // makes no effect the list knows, so any such instruction in a woven
                    // initializer is spliced: walk it like a handler. It cannot abort (the class
                    // could never initialize or construct), so its reasons close the island.
                    if (!m.methodName().stringValue().startsWith("<")) continue;
                    Set<String> own = scan.gameEffects(entry.getKey(), nd);
                    if (!scan.mayBeSpliced(m, own)) continue;
                    Set<String> why = scan.handlerReach(entry.getKey(), model, m, edges, own);
                    if (!why.isEmpty()) spliced.put(entry.getKey() + "." + nd, why);
                    continue;
                }
                Set<String> why = scan.handlerReach(entry.getKey(), model, m, edges, Set.of());
                if (!why.isEmpty()) {
                    handlers.add(new HandlerEdge(entry.getKey(), nd, mixin, why));
                }
            }
        }
        return new Result(edges, reached, edgeReasons, roots, via, java.util.List.copyOf(handlers), spliced);
    }

    /** The Mixin a method was merged from ({@code @MixinMerged}), or null for the class's own. */
    static String mergedFrom(MethodModel m) {
        for (var attr : m.attributes()) {
            if (attr instanceof java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute visible) {
                for (var a : visible.annotations()) {
                    if (!a.className().equalsString(MIXIN_MERGED)) continue;
                    for (var el : a.elements()) {
                        if (el.name().equalsString("mixin") && el.value() instanceof java.lang.classfile.AnnotationValue.OfString v) {
                            return v.stringValue();
                        }
                    }
                    return "?";
                }
            }
        }
        return null;
    }

    /**
     * Where handler {@code start} of island class {@code islandClass} leaves the island (class
     * docs, handler edges); empty when it stays. Mod methods are followed by owner, name and
     * descriptor (inherited ones through the mod superclass chain); an interface or abstract
     * method has no body here, so a call through one to another mod class's override is not
     * followed: that class is still reached by the class pass, which marks it if its
     * initializer leaves. Edges (game or mod) are not followed: reaching one aborts by itself.
     * {@code own} is what the game's own part of {@code start} does (a spliced initializer).
     */
    private Set<String> handlerReach(String islandClass, ClassModel island, MethodModel start, Set<String> edges, Set<String> own)
            throws java.io.IOException {
        Set<String> why = new TreeSet<>();
        Set<String> seen = new java.util.HashSet<>();
        ArrayDeque<Object[]> work = new ArrayDeque<>(); // {owner binary, ClassModel, MethodModel}
        work.add(new Object[] {islandClass, island, start});
        while (!work.isEmpty()) {
            Object[] at = work.poll();
            String owner = (String) at[0];
            ClassModel model = (ClassModel) at[1];
            MethodModel m = (MethodModel) at[2];
            if (!seen.add(owner + "." + m.methodName().stringValue() + m.methodType().stringValue())) continue;
            if (seen.size() > REACH_LIMIT) {
                why.add("reach over " + REACH_LIMIT + " methods");
                break;
            }
            CodeModel code = m.code().orElse(null);
            if (code == null) continue;
            for (var e : code) {
                String effect = names.effect(e);
                if (effect != null && !(m == start && own.contains(effect))) why.add(effect);
                for (String ref : instructionReferences(e)) {
                    if (ref.startsWith("java.") || ref.startsWith("javax.") || ref.equals(owner) || names.island(ref)
                            || edges.contains(ref)) continue;
                    if (names.outsideGame(ref)) {
                        why.add((ref.startsWith("net.fabricmc.") ? "loader " : "game class ") + ref);
                    } else if (mod(ref) == null && !names.library(ref)) {
                        why.add(ref + " (absent)");
                    }
                }
                if (e instanceof FieldInstruction field
                        && (field.opcode() == java.lang.classfile.Opcode.GETSTATIC || field.opcode() == java.lang.classfile.Opcode.PUTSTATIC)) {
                    String fowner = field.owner().asInternalName().replace('/', '.');
                    if (!edges.contains(fowner) && isMod(fowner)) {
                        if (!finalStatic(fowner, field.name().stringValue())) {
                            why.add("mutable static " + fowner + "." + field.name().stringValue());
                        }
                        // A final static holding a mutable object (the I1 review's P2-4(a)) is not
                        // an edge: EntryReach's per-entry rule decides it (a primitive, or a
                        // confined class), and only entries it opens are routed.
                        // Instance fields need no rule here or there: every mod object island code
                        // holds was made by island code (host values never convert into mod objects).
                    }
                } else if (e instanceof InvokeInstruction call) {
                    String cowner = call.owner().asInternalName().replace('/', '.');
                    String key = call.name().stringValue() + call.typeSymbol().descriptorString();
                    if (cowner.equals(islandClass)) {
                        MethodModel callee = method(island, key);
                        // Only merged (mod) methods: the island class's own code is the island.
                        if (callee != null && mergedFrom(callee) != null) work.add(new Object[] {islandClass, island, callee});
                    } else if (!edges.contains(cowner) && isMod(cowner)) {
                        Object[] found = modMethod(cowner, key);
                        if (found != null) work.add(found);
                    }
                    // I1 review P2-4(b): a virtual or interface call may dispatch to any reached mod
                    // class's override (a clean initializer can store a ModSub in a ModBase static),
                    // whatever the symbolic owner: walk them all.
                    if (call.opcode() == java.lang.classfile.Opcode.INVOKEVIRTUAL || call.opcode() == java.lang.classfile.Opcode.INVOKEINTERFACE) {
                        work.addAll(overrides(key, edges));
                    }
                } else if (e instanceof InvokeDynamicInstruction indy) {
                    for (var arg : indy.bootstrapArgs()) {
                        if (!(arg instanceof DirectMethodHandleDesc handle)) continue;
                        String d = handle.owner().descriptorString();
                        String howner = d.substring(1, d.length() - 1).replace('/', '.');
                        String key = handle.methodName() + handle.lookupDescriptor();
                        if (howner.equals(islandClass)) {
                            MethodModel callee = method(island, key);
                            if (callee != null && mergedFrom(callee) != null) work.add(new Object[] {islandClass, island, callee});
                        } else if (!edges.contains(howner) && isMod(howner)) {
                            Object[] found = modMethod(howner, key);
                            if (found != null) work.add(found);
                        }
                    }
                }
            }
        }
        return why;
    }

    private static MethodModel method(ClassModel model, String nameAndDesc) {
        return methods(model).get(nameAndDesc);
    }

    /** {@code model}'s methods by name and descriptor, looked up once per model. */
    private static Map<String, MethodModel> methods(ClassModel model) {
        return METHODS.computeIfAbsent(model, k -> {
            Map<String, MethodModel> out = new HashMap<>();
            for (MethodModel m : k.methods()) out.putIfAbsent(m.methodName().stringValue() + m.methodType().stringValue(), m);
            return out;
        });
    }

    private static final Map<ClassModel, Map<String, MethodModel>> METHODS = java.util.Collections.synchronizedMap(new java.util.WeakHashMap<>());

    /** Mod method {@code key} of {@code owner} or its nearest mod superclass: {owner, model, method}, or null. */
    private Object[] modMethod(String owner, String key) throws java.io.IOException {
        for (int depth = 0; owner != null && depth < 32; depth++) {
            ClassModel model = mod(owner);
            if (model == null) return null;
            MethodModel m = method(model, key);
            if (m != null) return new Object[] {owner, model, m};
            owner = model.superclass().map(c -> c.asInternalName().replace('/', '.')).orElse(null);
            if (owner != null && !isMod(owner)) return null;
        }
        return null;
    }

    /** Whether static field {@code name} of mod class {@code owner} (or a mod superclass) is final. */
    private boolean finalStatic(String owner, String name) throws java.io.IOException {
        for (int depth = 0; owner != null && depth < 32; depth++) {
            ClassModel model = mod(owner);
            if (model == null) return false;
            for (var f : model.fields()) {
                if (f.fieldName().equalsString(name)) return (f.flags().flagsMask() & ClassFile.ACC_FINAL) != 0;
            }
            owner = model.superclass().map(c -> c.asInternalName().replace('/', '.')).orElse(null);
            if (owner != null && !isMod(owner)) return false;
        }
        return false;
    }

    /** JDK classes whose every use is an effect (files, network, processes, threads, the environment). */
    private static final Set<String> EFFECT_CLASSES = Set.of(
            "java/io/File", "java/io/FileInputStream", "java/io/FileOutputStream", "java/io/FileReader",
            "java/io/FileWriter", "java/io/RandomAccessFile", "java/lang/Process", "java/lang/ProcessBuilder",
            "java/lang/ProcessHandle", "java/lang/ThreadGroup", "java/lang/Runtime", "java/util/Timer",
            "java/util/concurrent/Executors", "java/util/concurrent/ExecutorService",
            "java/util/concurrent/ThreadPoolExecutor", "java/util/concurrent/ScheduledExecutorService",
            "java/util/concurrent/ScheduledThreadPoolExecutor", "java/util/concurrent/ForkJoinPool");
    /** JDK packages whose every use is an effect (a package name ends with '/': no class shares the prefix). */
    private static final java.util.List<String> EFFECT_PACKAGES = java.util.List.of(
            "java/nio/file/", "java/nio/channels/", "java/net/");
    /** {@code System} members that read or change the process's environment. */
    private static final Set<String> SYSTEM_EFFECTS = Set.of("getenv", "exit", "load", "loadLibrary", "setProperty",
            "clearProperty", "setProperties", "setOut", "setErr", "setIn", "console", "inheritedChannel");
    /**
     * {@code Thread} members that do not start, stop or wait: reading the current thread is the
     * caller's own. Not {@code getStackTrace} and {@code getContextClassLoader}: both show the island.
     */
    private static final Set<String> THREAD_PURE = Set.of("currentThread", "holdsLock", "onSpinWait", "getName",
            "getId", "threadId", "isDaemon", "isVirtual", "interrupted", "isInterrupted", "getPriority");
    /** Parameter types that hand a library a file or network target. */
    private static final java.util.List<String> TARGET_TYPES = java.util.List.of(
            "Ljava/net/URI;", "Ljava/net/URL;", "Ljava/io/File;", "Ljava/nio/file/Path;", "Ljava/net/Socket;");

    /**
     * The effect instruction {@code e} has, or null: a JDK file, network, process, thread or
     * environment use, an async {@code CompletableFuture}, or a call that hands a non-JDK class
     * a file or network target (a URI to commons-io). A conservative list: a call it does not
     * name is not proved pure, but the rest of the pass still applies to it.
     */
    static String effect(Object e) {
        String owner, name, desc;
        if (e instanceof InvokeInstruction call) {
            owner = call.owner().asInternalName();
            name = call.name().stringValue();
            desc = call.typeSymbol().descriptorString();
        } else if (e instanceof NewObjectInstruction n) {
            owner = n.className().asInternalName();
            name = "<new>";
            desc = "";
        } else if (e instanceof FieldInstruction f) {
            owner = f.owner().asInternalName();
            name = f.name().stringValue();
            desc = "";
            // Reading a constant of java.nio.file (StandardOpenOption.READ) opens nothing.
            if (f.opcode() == java.lang.classfile.Opcode.GETSTATIC) return null;
        } else {
            return null;
        }
        String what = owner.replace('/', '.') + "." + name;
        if (owner.startsWith("java/")) {
            String outer = owner.contains("$") ? owner.substring(0, owner.indexOf('$')) : owner;
            if (EFFECT_CLASSES.contains(outer)) return "effect " + what;
            for (String p : EFFECT_PACKAGES) if (owner.startsWith(p)) return "effect " + what;
            if (owner.equals("java/lang/System") && SYSTEM_EFFECTS.contains(name)) return "effect " + what;
            if ((owner.equals("java/lang/Thread") || owner.startsWith("java/lang/Thread$")) && !THREAD_PURE.contains(name)) {
                return "effect " + what;
            }
            if (owner.equals("java/util/concurrent/CompletableFuture") && name.endsWith("Async")) return "effect " + what;
            // I1 review P2-4(c): reflection, method handles by name, class loading and service
            // lookup leave the island by string, past every reference the scans can see.
            if (owner.startsWith("java/lang/reflect/") || owner.equals("java/util/ServiceLoader")) return "reflection " + what;
            if (owner.equals("java/lang/invoke/MethodHandles$Lookup")
                    && (name.startsWith("find") || name.startsWith("unreflect") || name.equals("defineClass") || name.equals("ensureInitialized"))) {
                return "reflection " + what;
            }
            if (owner.equals("java/lang/Class") && (name.equals("forName") || name.startsWith("getMethod") || name.startsWith("getDeclaredMethod")
                    || name.startsWith("getField") || name.startsWith("getDeclaredField") || name.startsWith("getConstructor")
                    || name.startsWith("getDeclaredConstructor") || name.equals("newInstance") || name.startsWith("getResource"))) {
                return "reflection " + what;
            }
            if (owner.equals("java/lang/ClassLoader") && (name.startsWith("loadClass") || name.startsWith("getResource")
                    || name.startsWith("getSystemResource") || name.startsWith("defineClass") || name.equals("findClass"))) {
                return "reflection " + what;
            }
            return null;
        }
        for (String t : TARGET_TYPES) {
            int close = desc.indexOf(')');
            if (close > 0 && desc.substring(0, close).contains(t)) return "effect " + what + " (" + t.substring(1, t.length() - 1).replace('/', '.') + ")";
        }
        return null;
    }

    private boolean isMod(String binary) throws java.io.IOException {
        if (binary.startsWith("java.") || names.island(binary) || names.outsideGame(binary)) return false;
        return mod(binary) != null;
    }

    /**
     * Whether mod class {@code c}'s static initializer stays in the island (class docs, step 2).
     * Settles every class of {@code c}'s initializer-reference closure at once, so no answer is
     * cached while it still rests on a class not yet settled.
     */
    private boolean clean(String c) throws java.io.IOException {
        Boolean known = clean.get(c);
        if (known != null) return known;
        // The closure over initializer references to mod classes not yet settled, with each
        // class's direct outside references and its mod dependencies.
        Map<String, Set<String>> outside = new TreeMap<>();
        Map<String, Set<String>> deps = new HashMap<>();
        ArrayDeque<String> work = new ArrayDeque<>();
        work.add(c);
        while (!work.isEmpty()) {
            String at = work.poll();
            if (deps.containsKey(at)) continue;
            Set<String> out = new TreeSet<>();
            Set<String> mods = new TreeSet<>();
            ClassModel atModel = mod(at);
            for (String effect : initializerEffects(atModel, names)) out.add(effect);
            // I1 review P3-7: initializing a class initializes its superclass first; a game
            // superclass outside the island would run its own initializer from inside an island call.
            atModel.superclass().ifPresent(sup -> {
                String sb = sup.asInternalName().replace('/', '.');
                if (!sb.startsWith("java.") && !names.island(sb) && names.outsideGame(sb)) out.add(sb + " (game superclass outside the island)");
            });
            for (String ref : initializerReferences(atModel)) {
                if (ref.equals(at) || ref.startsWith("java.") || ref.startsWith("javax.") || names.island(ref)) continue;
                if (names.outsideGame(ref)) {
                    out.add(ref);
                } else if (mod(ref) != null) {
                    mods.add(ref);
                    if (!clean.containsKey(ref)) work.add(ref);
                } else if (!names.library(ref)) {
                    out.add(ref + " (absent)");
                }
            }
            outside.put(at, out);
            deps.put(at, mods);
        }
        // Least fixed point: unclean when a direct outside reference, or a dependency already
        // settled unclean or found unclean here.
        Set<String> unclean = new TreeSet<>();
        for (var e : outside.entrySet()) if (!e.getValue().isEmpty()) unclean.add(e.getKey());
        for (boolean grew = true; grew; ) {
            grew = false;
            for (var e : deps.entrySet()) {
                if (unclean.contains(e.getKey())) continue;
                for (String d : e.getValue()) {
                    if (unclean.contains(d) || Boolean.FALSE.equals(clean.get(d))) {
                        unclean.add(e.getKey());
                        grew = true;
                        break;
                    }
                }
            }
        }
        for (var e : deps.entrySet()) {
            String at = e.getKey();
            boolean ok = !unclean.contains(at);
            clean.put(at, ok);
            if (!ok) {
                Set<String> why = new TreeSet<>(outside.get(at));
                for (String d : e.getValue()) {
                    if (unclean.contains(d) || Boolean.FALSE.equals(clean.get(d))) why.add(d + " (edge)");
                }
                reasons.put(at, why);
            }
        }
        return clean.get(c);
    }

    /**
     * The classes {@code <clinit>} references, following the class's own methods it calls and
     * the lambda bodies it creates (those may run during initialization: {@code Util.make}).
     */
    static Set<String> initializerReferences(ClassModel model) {
        Set<String> out = new TreeSet<>();
        for (var e : initializerCode(model)) out.addAll(instructionReferences(e));
        return out;
    }

    /** The effects ({@link Names#effect}) of the code {@link #initializerReferences} walks. */
    static Set<String> initializerEffects(ClassModel model, Names names) {
        Set<String> out = new TreeSet<>();
        for (var e : initializerCode(model)) {
            String effect = names.effect(e);
            if (effect != null) out.add(effect);
        }
        return out;
    }

    /**
     * Why woven island class {@code model} could never initialize in the island, or an empty set:
     * its initializer (with the own methods and lambdas it reaches) names an edge class in
     * {@code edgeClasses} or calls one of its own handler edges ({@code abortedMethods}, name
     * plus descriptor). Every use of such a class would abort, so the island is wrong for the pack.
     */
    static Set<String> initializerBlockers(ClassModel model, Set<String> edgeClasses, Set<String> abortedMethods) {
        Set<String> walked = new LinkedHashSet<>();
        Set<String> out = new TreeSet<>();
        for (var e : initializerCode(model, walked)) {
            for (String ref : instructionReferences(e)) if (edgeClasses.contains(ref)) out.add("edge " + ref);
        }
        for (String m : walked) if (abortedMethods.contains(m)) out.add("handler edge " + m);
        return out;
    }

    /** Every instruction of {@code <clinit>} and of the own methods and lambdas it reaches. */
    private static java.util.List<java.lang.classfile.CodeElement> initializerCode(ClassModel model) {
        return initializerCode(model, new LinkedHashSet<>());
    }

    private static java.util.List<java.lang.classfile.CodeElement> initializerCode(ClassModel model, Set<String> seen) {
        String self = model.thisClass().asInternalName();
        Map<String, MethodModel> methods = new HashMap<>();
        for (MethodModel m : model.methods()) methods.put(m.methodName().stringValue() + m.methodType().stringValue(), m);
        java.util.List<java.lang.classfile.CodeElement> out = new java.util.ArrayList<>();
        ArrayDeque<MethodModel> work = new ArrayDeque<>();
        MethodModel clinit = methods.get("<clinit>()V");
        if (clinit == null) return out;
        work.add(clinit);
        while (!work.isEmpty()) {
            MethodModel m = work.poll();
            if (!seen.add(m.methodName().stringValue() + m.methodType().stringValue())) continue;
            CodeModel code = m.code().orElse(null);
            if (code == null) continue;
            for (var e : code) {
                out.add(e);
                if (e instanceof InvokeInstruction call && call.owner().asInternalName().equals(self)) {
                    MethodModel callee = methods.get(call.name().stringValue() + call.typeSymbol().descriptorString());
                    if (callee != null) work.add(callee);
                } else if (e instanceof InvokeDynamicInstruction indy) {
                    for (var arg : indy.bootstrapArgs()) {
                        if (arg instanceof DirectMethodHandleDesc handle
                                && handle.owner().descriptorString().equals("L" + self + ";")) {
                            MethodModel callee = methods.get(handle.methodName() + handle.lookupDescriptor());
                            if (callee != null) work.add(callee);
                        }
                    }
                }
            }
        }
        return out;
    }

    /** Every class an instruction names (binary names; array types give their element class). */
    private static Set<String> instructionReferences(Object e) {
        Set<String> out = new TreeSet<>();
        if (e instanceof InvokeInstruction call) add(out, call.owner());
        else if (e instanceof FieldInstruction field) add(out, field.owner());
        else if (e instanceof NewObjectInstruction n) add(out, n.className());
        else if (e instanceof NewReferenceArrayInstruction n) add(out, n.componentType());
        else if (e instanceof NewMultiArrayInstruction n) add(out, n.arrayType());
        else if (e instanceof TypeCheckInstruction t) add(out, t.type());
        else if (e instanceof ConstantInstruction c) {
            // I1 review P2-4(e): a handle, a method type or a dynamic constant names classes too.
            Object v = c.constantValue();
            if (v instanceof ClassDesc d) addDesc(out, d);
            else if (v instanceof DirectMethodHandleDesc h) {
                addDesc(out, h.owner());
                addMethodType(out, h.invocationType());
            } else if (v instanceof java.lang.constant.MethodTypeDesc t) addMethodType(out, t);
            else if (v instanceof java.lang.constant.DynamicConstantDesc<?> dc) {
                addDesc(out, dc.bootstrapMethod().owner());
                addDesc(out, dc.constantType());
                for (var arg : dc.bootstrapArgsList()) {
                    if (arg instanceof ClassDesc d) addDesc(out, d);
                    else if (arg instanceof DirectMethodHandleDesc h) addDesc(out, h.owner());
                }
            }
        }
        else if (e instanceof InvokeDynamicInstruction indy) {
            addDesc(out, indy.bootstrapMethod().owner());
            for (var arg : indy.bootstrapArgs()) {
                if (arg instanceof DirectMethodHandleDesc handle) addDesc(out, handle.owner());
                else if (arg instanceof ClassDesc d) addDesc(out, d);
                else if (arg instanceof java.lang.constant.MethodTypeDesc t) addMethodType(out, t);
                else if (arg instanceof java.lang.constant.DynamicConstantDesc<?> dc) {
                    addDesc(out, dc.bootstrapMethod().owner());
                    addDesc(out, dc.constantType());
                }
            }
        }
        return out;
    }

    private static void addMethodType(Set<String> out, java.lang.constant.MethodTypeDesc t) {
        addDesc(out, t.returnType());
        for (ClassDesc p : t.parameterList()) addDesc(out, p);
    }

    /** Every class a whole class names through its constant pool (binary names, element classes for arrays). */
    static Set<String> references(ClassModel model) {
        Set<String> out = new TreeSet<>();
        for (var entry : model.constantPool()) {
            if (entry instanceof ClassEntry c) add(out, c);
            else if (entry instanceof MethodHandleEntry h) add(out, h.reference().owner());
        }
        out.remove(model.thisClass().asInternalName().replace('/', '.'));
        return out;
    }

    private static void add(Set<String> out, ClassEntry entry) {
        String internal = entry.asInternalName();
        if (internal.startsWith("[")) {
            addDesc(out, ClassDesc.ofDescriptor(internal));
        } else {
            out.add(internal.replace('/', '.'));
        }
    }

    private static void addDesc(Set<String> out, ClassDesc desc) {
        while (desc.isArray()) desc = desc.componentType();
        if (desc.isClassOrInterface()) {
            String d = desc.descriptorString();
            out.add(d.substring(1, d.length() - 1).replace('/', '.'));
        }
    }
}
