package decaf.rt.sandbox;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.UncheckedIOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeElement;
import java.lang.classfile.FieldModel;
import java.lang.classfile.Instruction;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.reflect.AccessFlag;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Deque;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;

/**
 * H7 adversarial round 2 (docs/hotspot/sandbox.md, "Game libraries"): writes
 * {@code LibraryMembers.java}, the members of the {@link LibraryPolicy.Family#TAINT} libraries
 * whose own code can reach a JDK member {@link Policy} gates for mod code. A mod's call into a
 * parent library runs that library's code untouched, so the call itself must carry the policy
 * of whatever the library does with it.
 *
 * <p>The analysis reads every class of the given jars and builds a call graph:
 *
 * <ul>
 * <li>An {@code invokestatic} or {@code invokespecial} is an edge to the exact member, resolved
 *     up the hierarchy. A virtual or interface call is an edge to the symbolic declaration only:
 *     a library calling {@code Map.get} on a map it was handed does not reach every
 *     {@code Map} in the jars. A method handle in an {@code invokedynamic} (a lambda body, a
 *     method reference) is an edge too.
 * <li>A call to a JDK member whose {@code Policy.direct} is not PASS is a sink, as is a call into
 *     a {@code COUNT} or {@code REFUSE} family, whether or not the jars hold it (except the
 *     members {@link #INERT} lists), and a member that takes an executor (it may run work on a
 *     pool a mod built: {@code new ThreadPoolExecutor} passes).
 *     {@link #harmless} lists the gated JDK members that library code uses without an effect;
 *     each exclusion says why, and the ones that leave a residual are in the docs.
 * <li>A read of {@code System.out}, {@code System.err} or {@code System.in} is a sink: library
 *     code is not rewritten, so it reaches the host's own console (a mod's read is given
 *     Decaf's console instead). So is {@code Throwable#printStackTrace()}, which prints to
 *     {@code System.err}.
 * <li>A class a mod can extend whose overridable method is handed, or whose subclass-visible
 *     field holds, a {@link LibraryPolicy#guarded} type refuses a mod's call to its constructors:
 *     an override would be handed an object no gated call built
 *     ({@code Log4jLoggerFactory#newLogger} is handed the game's {@code LoggerContext}). That is
 *     no sink: library code constructing the exact class runs no override.
 * <li>A few edges are dead in the state the game's logging is in before any mod runs
 *     ({@link #BOUND}); they are not walked.
 * <li>Symbolic dispatch misses an override a caller cannot see, so a class is dangerous when
 *     one of its tainted instance methods overrides a declaration that is abstract, an
 *     untainted library method, or a JDK member Policy passes: its constructors are tainted, to
 *     a fixpoint. The invariant: a library object whose methods reach the host is only ever
 *     built by a gated call.
 * </ul>
 *
 * <p>A member is tainted when it reaches a sink. It refuses when it reaches a refused sink or is
 * a constructor (a counted constructor has no value), and counts otherwise. Static
 * initializers are not analysed: the JVM runs them once, whoever loads the class first.
 *
 * <p>Usage, with the library jars of the parent class path (scratch/libs):
 * {@code java -cp <runtime classes> decaf.rt.sandbox.LibraryGen <out.java> <jars...>} writes the
 * source; {@code --check <jars...>} exits 1 when the committed {@link LibraryMembers} differs
 * (the test runs this); {@code --list <jars...>} prints the gated members; {@code --coverage [--prefix <binary prefix>]... <jars...>} exits 1 when
 * a package in the jars or a parent-first prefix has no {@link LibraryPolicy} family;
 * {@code --why <owner#name+desc> <jars...>} prints why a member is gated; {@code --sinks <jars...>}
 * prints each gated member with the sink its chain ends at.
 */
public final class LibraryGen {
    private record M(String owner, String name, String desc) {
        String key() { return owner + "#" + name + desc; }
    }

    private final Map<String, ClassModel> classes = new HashMap<>();
    private final Map<M, Set<M>> edges = new HashMap<>();
    private final Map<M, String> sinks = new HashMap<>();
    // Reachability from a simulated worker is stricter than normal dispatch.
    // Propagate these only after unconditional sinks have reached a fixed point.
    private final Map<M, String> inlineSinks = new HashMap<>();
    private final Set<M> inlineOnly = new HashSet<>();
    private final Set<M> refusedSinks = new HashSet<>();
    /** Why each tainted member is tainted: a chain ending in its sink. */
    private final Map<M, String> why = new HashMap<>();
    private final Set<M> refused = new HashSet<>();
    /**
     * Constructors a mod's call refuses because a subclass would be handed a guarded object
     * ({@link #exposedHandles}). Not a sink: library code that constructs the exact class runs
     * no mod override, so its callers stay as they are.
     */
    private final Map<M, String> exposed = new HashMap<>();

    public static void main(String[] args) throws IOException {
        String mode = args.length > 0 && args[0].startsWith("--") ? args[0] : "write";
        List<String> prefixes = new ArrayList<>();
        List<String> jars = new ArrayList<>();
        String out = null, member = null;
        for (int i = mode.equals("write") ? 0 : 1; i < args.length; i++) {
            if (args[i].equals("--prefix")) prefixes.add(args[++i]);
            else if (mode.equals("write") && out == null) out = args[i];
            else if (mode.equals("--why") && member == null) member = args[i];
            else jars.add(args[i]);
        }
        if (mode.equals("--coverage")) {
            System.exit(coverage(prefixes, jars) ? 0 : 1);
        }
        LibraryGen gen = new LibraryGen();
        for (String jar : jars) gen.index(Files.readAllBytes(Path.of(jar)));
        gen.analyse();
        switch (mode) {
            case "write" -> Files.writeString(Path.of(out), gen.source());
            case "--check" -> {
                checkThreadEdges();
                System.exit(gen.check() ? 0 : 1);
            }
            case "--list" -> {
                gen.actions().forEach((key, action) -> {
                    if (action != Policy.Action.PASS) System.out.println(action + " " + key);
                });
                gen.initializers().forEach((type, reason) -> System.out.println("CLINIT " + type + " <- " + reason));
            }
            case "--sinks" -> {
                // Per gated member: its action and the sink its shortest chain ends at, to find
                // which family sinks gate the most (the INERT allow-list's review input).
                Map<String, String> chains = new HashMap<>();
                gen.why.forEach((m, w) -> chains.put(m.key(), " <- " + w));
                gen.actions().forEach((key, action) -> {
                    if (action == Policy.Action.PASS) return;
                    String chain = chains.getOrDefault(key, " <- REFUSE " + gen.exposed.get(new M(key.substring(0, key.indexOf('#')),
                            key.substring(key.indexOf('#') + 1, key.indexOf('(')), key.substring(key.indexOf('(')))));
                    System.out.println(action + " " + key + " | " + chain.substring(chain.lastIndexOf(" <- ") + 1));
                });
            }
            case "--why" -> {
                for (M m : gen.why.keySet()) {
                    if (m.key().equals(member)) System.out.println(m.key() + " <- " + gen.why.get(m));
                }
                String wanted = member;
                gen.exposed.forEach((m, w) -> {
                    if (m.key().equals(wanted)) System.out.println(m.key() + " <- REFUSE " + w);
                });
            }
            default -> throw new IllegalArgumentException(mode);
        }
    }

    // ---- Coverage ---------------------------------------------------------------------------

    /** Namespaces the host models or owns: the game, its loaders, Decaf. Not libraries. */
    private static boolean host(String owner) {
        return Policy.jdk(owner) || Policy.internal(owner) || owner.startsWith("decaf/")
                || owner.startsWith("net/minecraft/") || owner.startsWith("net/fabricmc/")
                || owner.startsWith("net/neoforged/") || owner.startsWith("com/mojang/blaze3d/")
                || owner.startsWith("com/mojang/math/") || owner.startsWith("com/mojang/realmsclient/");
    }

    private static boolean coverage(List<String> prefixes, List<String> jars) throws IOException {
        Set<String> missing = new TreeSet<>();
        for (String prefix : prefixes) {
            String internal = prefix.replace('.', '/');
            // com.mojang. holds both the game (host) and Mojang's libraries, listed one by one.
            if (internal.equals("com/mojang/") || host(internal + "X")) continue;
            if (LibraryPolicy.family(internal + "X") == null) missing.add("parent-first prefix " + prefix);
        }
        for (String jar : jars) {
            try (var zip = new ZipInputStream(Files.newInputStream(Path.of(jar)))) {
                for (ZipEntry e; (e = zip.getNextEntry()) != null; ) {
                    String n = e.getName();
                    if (!n.endsWith(".class") || n.startsWith("META-INF/") || !n.contains("/")) continue;
                    String owner = n.substring(0, n.length() - ".class".length());
                    if (host(owner) || LibraryPolicy.family(owner) != null) continue;
                    missing.add(owner.substring(0, owner.lastIndexOf('/')) + " (" + Path.of(jar).getFileName() + ")");
                }
            }
        }
        missing.forEach(m -> System.out.println("unclassified: " + m));
        return missing.isEmpty();
    }

    // ---- Analysis ---------------------------------------------------------------------------

    private void index(byte[] jar) throws IOException {
        try (var zip = new ZipInputStream(new ByteArrayInputStream(jar))) {
            for (ZipEntry e; (e = zip.getNextEntry()) != null; ) {
                String n = e.getName();
                if (!n.endsWith(".class") || n.startsWith("META-INF/") || n.endsWith("module-info.class")) continue;
                ClassModel model = ClassFile.of().parse(zip.readAllBytes());
                classes.putIfAbsent(model.thisClass().asInternalName(), model);
            }
        }
    }

    private void analyse() {
        checkInert();
        for (ClassModel model : classes.values()) edges(model);
        for (ClassModel model : classes.values()) exposedHandles(model);
        Map<M, Set<M>> callers = new HashMap<>();
        edges.forEach((from, tos) -> tos.forEach(to -> callers.computeIfAbsent(to, k -> new HashSet<>()).add(from)));
        why.putAll(sinks);
        Deque<M> queue = new ArrayDeque<>(sinks.keySet());
        propagate(callers, queue);
        Set<M> unconditional = new HashSet<>(why.keySet());
        inlineSinks.forEach((m, reason) -> {
            if (why.putIfAbsent(m, reason) == null) queue.add(m);
        });
        propagate(callers, queue);
        inlineOnly.addAll(why.keySet());
        inlineOnly.removeAll(unconditional);
        // Refusal: the members that reach a refused sink, through dangerous classes too (a
        // buffer over a raw address refuses where it is built, Unpooled.wrappedBuffer(JIZ)).
        queue.addAll(refusedSinks);
        refused.addAll(refusedSinks);
        do {
            while (!queue.isEmpty()) {
                M callee = queue.poll();
                for (M caller : callers.getOrDefault(callee, Set.of())) {
                    if (refused.add(caller)) queue.add(caller);
                }
            }
            for (ClassModel model : classes.values()) {
                String self = model.thisClass().asInternalName();
                boolean dangerous = model.methods().stream().anyMatch(m -> !m.flags().has(AccessFlag.STATIC)
                        && !m.flags().has(AccessFlag.PRIVATE) && !m.methodName().stringValue().startsWith("<")
                        && !SERIALIZATION_HOOKS.contains(m.methodName().stringValue())
                        && refused.contains(new M(self, m.methodName().stringValue(), m.methodType().stringValue()))
                        && hidden(model, m.methodName().stringValue(), m.methodType().stringValue()));
                if (!dangerous) continue;
                for (MethodModel method : model.methods()) {
                    M ctor = new M(self, "<init>", method.methodType().stringValue());
                    if (method.methodName().equalsString("<init>") && refused.add(ctor)) queue.add(ctor);
                }
            }
        } while (!queue.isEmpty());
    }

    private void propagate(Map<M, Set<M>> callers, Deque<M> queue) {
        while (true) {
            while (!queue.isEmpty()) {
                M callee = queue.poll();
                for (M caller : callers.getOrDefault(callee, Set.of())) {
                    if (!why.containsKey(caller)) {
                        why.put(caller, callee.key() + " <- " + why.get(callee));
                        queue.add(caller);
                    }
                }
            }
            if (taintDangerousClasses(queue) == 0) break;
        }
    }

    /** Taints the constructors of every newly dangerous class; returns how many. */
    private int taintDangerousClasses(Deque<M> queue) {
        int added = 0;
        for (ClassModel model : classes.values()) {
            String self = model.thisClass().asInternalName();
            String reason = null;
            for (MethodModel method : model.methods()) {
                String name = method.methodName().stringValue(), desc = method.methodType().stringValue();
                if (method.flags().has(AccessFlag.STATIC) || method.flags().has(AccessFlag.PRIVATE)
                        || name.startsWith("<") || SERIALIZATION_HOOKS.contains(name)) continue;
                String w = why.get(new M(self, name, desc));
                if (w != null && hidden(model, name, desc)) {
                    reason = "an instance of " + self + " (" + name + desc + " <- " + w + ")";
                    break;
                }
            }
            if (reason == null) continue;
            for (MethodModel method : model.methods()) {
                if (!method.methodName().equalsString("<init>")) continue;
                M ctor = new M(self, "<init>", method.methodType().stringValue());
                if (!why.containsKey(ctor)) {
                    why.put(ctor, reason);
                    queue.add(ctor);
                    added++;
                }
            }
        }
        return added;
    }

    /**
     * The subclass-and-override rule. A mod can extend a public, non-final library class with an
     * accessible constructor; library code then calls the mod's overrides, and the mod's
     * subclass reads the inherited protected fields. When one of those overridable methods takes
     * a {@link LibraryPolicy#guarded} type, or one of those fields holds one (by its descriptor
     * or its generic signature, so a {@code Map<LoggerContext, ...>} counts), the subclass would be
     * handed an object no gated call built, and could reach the host through a supertype of it
     * nobody gates. Its constructors refuse, which a subclass's constructor must call.
     */
    private void exposedHandles(ClassModel model) {
        String self = model.thisClass().asInternalName();
        if (LibraryPolicy.family(self) != LibraryPolicy.Family.TAINT || !model.flags().has(AccessFlag.PUBLIC)
                || model.flags().has(AccessFlag.FINAL) || model.flags().has(AccessFlag.INTERFACE)) return;
        boolean extendable = model.methods().stream().anyMatch(m -> m.methodName().equalsString("<init>")
                && (m.flags().has(AccessFlag.PUBLIC) || m.flags().has(AccessFlag.PROTECTED)));
        if (!extendable) return;
        String exposed = exposedHandle(model);
        if (exposed == null) return;
        for (MethodModel method : model.methods()) {
            if (method.methodName().equalsString("<init>")) {
                this.exposed.put(new M(self, "<init>", method.methodType().stringValue()), "a subclass is handed " + exposed);
            }
        }
    }

    /** The first overridable method or subclass-visible field of {@code model} that exposes a guarded type. */
    private String exposedHandle(ClassModel model) {
        Set<String> seen = new HashSet<>();
        for (ClassModel c = model; c != null; c = c.superclass().map(x -> classes.get(x.asInternalName())).orElse(null)) {
            String owner = c.thisClass().asInternalName();
            for (MethodModel m : c.methods()) {
                String name = m.methodName().stringValue(), desc = m.methodType().stringValue();
                // The most derived declaration decides: a final override closes the slot.
                if (name.startsWith("<") || m.flags().has(AccessFlag.STATIC) || !seen.add(name + desc)) continue;
                if (m.flags().has(AccessFlag.FINAL) || m.flags().has(AccessFlag.PRIVATE)
                        || !(m.flags().has(AccessFlag.PUBLIC) || m.flags().has(AccessFlag.PROTECTED))) continue;
                String params = desc.substring(1, desc.indexOf(')'));
                String signature = m.findAttribute(Attributes.signature()).map(a -> a.signature().stringValue()).orElse("");
                if (!signature.isEmpty()) params += signature.substring(signature.indexOf('(') + 1, signature.lastIndexOf(')'));
                String type = guardedType(params);
                if (type != null) return owner + "#" + name + desc + " (" + type + ")";
            }
            for (FieldModel f : c.fields()) {
                if (f.flags().has(AccessFlag.STATIC) || f.flags().has(AccessFlag.PRIVATE)
                        || !(f.flags().has(AccessFlag.PUBLIC) || f.flags().has(AccessFlag.PROTECTED))) continue;
                String types = f.fieldType().stringValue()
                        + f.findAttribute(Attributes.signature()).map(a -> a.signature().stringValue()).orElse("");
                String type = guardedType(types);
                if (type != null) return owner + "." + f.fieldName().stringValue() + " (" + type + ")";
            }
        }
        return null;
    }

    private static final Pattern CLASS_NAME = Pattern.compile("L([\\w/$]+)[;<]");

    /** The first {@link LibraryPolicy#guarded} class a descriptor or signature names, or null. */
    private static String guardedType(String types) {
        Matcher m = CLASS_NAME.matcher(types);
        while (m.find()) {
            if (LibraryPolicy.guarded(m.group(1))) return m.group(1);
        }
        return null;
    }

    /**
     * Whether a call can reach this override without its caller naming it: it overrides a
     * supertype declaration that is abstract, an untainted library method, or a JDK member
     * Policy passes. A JDK member Policy gates is gated at every call site already.
     */
    private boolean hidden(ClassModel model, String name, String desc) {
        Deque<String> queue = new ArrayDeque<>();
        model.superclass().ifPresent(c -> queue.add(c.asInternalName()));
        model.interfaces().forEach(i -> queue.add(i.asInternalName()));
        Set<String> seen = new HashSet<>();
        while (!queue.isEmpty()) {
            String type = queue.poll();
            if (!seen.add(type)) continue;
            ClassModel c = classes.get(type);
            if (c == null) {
                c = Policy.jdk(type) ? platform(type) : null;
                if (c == null) continue;
                if (declares(c, name, desc) && Policy.direct(type, name, desc) == Policy.Action.PASS) return true;
            } else {
                var declared = c.methods().stream().filter(m -> m.methodName().equalsString(name)
                        && m.methodType().equalsString(desc)).findFirst();
                if (declared.isPresent() && (declared.get().flags().has(AccessFlag.ABSTRACT)
                        || !why.containsKey(new M(type, name, desc)))) return true;
            }
            c.superclass().ifPresent(x -> queue.add(x.asInternalName()));
            c.interfaces().forEach(i -> queue.add(i.asInternalName()));
        }
        return false;
    }

    private static final Map<String, ClassModel> PLATFORM = new HashMap<>();

    private static ClassModel platform(String type) {
        return PLATFORM.computeIfAbsent(type, t -> {
            var url = ClassLoader.getPlatformClassLoader().getResource(t + ".class");
            if (url == null) return null;
            try (InputStream in = url.openStream()) {
                return ClassFile.of().parse(in.readAllBytes());
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        });
    }

    private static boolean declares(ClassModel model, String name, String desc) {
        return model.methods().stream().anyMatch(m -> m.methodName().equalsString(name) && m.methodType().equalsString(desc));
    }

    /** The class that declares the member a call on {@code owner} resolves to, or null. */
    private String declaration(String owner, String name, String desc, Set<String> seen) {
        if (owner == null || !seen.add(owner)) return null;
        ClassModel model = classes.get(owner);
        if (model == null) return owner;
        if (declares(model, name, desc)) return owner;
        String found = declaration(model.superclass().map(c -> c.asInternalName()).orElse(null), name, desc, seen);
        if (found != null && classes.containsKey(found)) return found;
        for (var iface : model.interfaces()) {
            String d = declaration(iface.asInternalName(), name, desc, seen);
            if (d != null && (classes.containsKey(d) || found == null)) found = d;
            if (found != null && classes.containsKey(found)) return found;
        }
        return found;
    }

    /**
     * The host's console streams. A library that reads one prints to, or reads from, the
     * process Decaf reports on, so the member counts: the output is an effect a count describes,
     * and an input's answer is the host's. ({@code Policy} refuses a mod's own read, which
     * {@code Rewrite} gives Decaf's console instead.)
     */
    private static final Set<String> CONSOLE = Set.of("out", "err", "in");

    /**
     * Whether the console stream read at {@code at} is only compared by reference
     * ({@code is == System.in}, fastutil's buffered streams): the next instruction, or the one
     * after a load, is an {@code if_acmp}.
     */
    private static boolean compared(List<Instruction> instructions, int at) {
        for (int i = at + 1; i < Math.min(at + 3, instructions.size()); i++) {
            Opcode op = instructions.get(i).opcode();
            if (op == Opcode.IF_ACMPEQ || op == Opcode.IF_ACMPNE) return true;
            if (!(instructions.get(i) instanceof java.lang.classfile.instruction.LoadInstruction)
                    && !(instructions.get(i) instanceof FieldInstruction f && f.opcode() == Opcode.GETFIELD)) return false;
        }
        return false;
    }

    /**
     * Edges dead in the state Decaf's game logging is in before any mod runs
     * ({@code decaf.rt.logging.impl.Log4jBinding#bind}, on the parent): each leads only into
     * slf4j's own console reporting. A mod cannot undo that state: {@code LoggerFactoryFriend}
     * counts ({@code LibraryPolicy#gameLoggingState}).
     */
    private static final Map<String, String> BOUND = Map.of(
            "org/slf4j/LoggerFactory#getProvider()Lorg/slf4j/spi/SLF4JServiceProvider; -> "
                    + "org/slf4j/LoggerFactory#performInitialization()V",
            "runs only while INITIALIZATION_STATE is UNINITIALIZED; the binding's getILoggerFactory bound it",
            "org/slf4j/MDC#getMDCAdapter()Lorg/slf4j/spi/MDCAdapter; -> "
                    + "org/slf4j/MDC#getMDCAdapterGivenByProvider()Lorg/slf4j/spi/MDCAdapter;",
            "runs only while MDC_ADAPTER is null; the binding's MDC.getMDCAdapter set it",
            "org/slf4j/LoggerFactory#getLogger(Ljava/lang/Class;)Lorg/slf4j/Logger; -> "
                    + "org/slf4j/helpers/Reporter#warn(Ljava/lang/String;)V",
            "runs only with DETECT_LOGGER_NAME_MISMATCH, read from the host property "
                    + "slf4j.detectLoggerNameMismatch at LoggerFactory's initialization (a residual); "
                    + "the setter, LoggerFactoryFriend's, counts");

    private static final Set<String> EXECUTORS = Set.of("java/util/concurrent/Executor",
            "java/util/concurrent/ExecutorService", "java/util/concurrent/AbstractExecutorService",
            "java/util/concurrent/ScheduledExecutorService", "java/util/concurrent/ThreadFactory");

    /** Per instruction: the caller class, and the three facts {@link #harmless} reads. */
    private String caller = "";
    private boolean afterFalse, afterCurrentThread;
    private String afterStringLiteral;

    private void edges(ClassModel model) {
        String self = model.thisClass().asInternalName();
        caller = self;
        for (MethodModel method : model.methods()) {
            M from = new M(self, method.methodName().stringValue(), method.methodType().stringValue());
            // Provider dispatch hides the storage behind these facades and the adapter
            // interface. Seed the declarations so callers such as MDCCloseable.close
            // and the binding's Log4jMDCAdapter.put inherit the same inline guard.
            if (!from.name.startsWith("<") && (self.equals("org/slf4j/MDC")
                    || self.equals("org/slf4j/spi/MDCAdapter")
                    || self.equals("org/apache/logging/log4j/ThreadContext"))) {
                inlineSinks.put(from, "INLINE " + from.key());
            }
            Set<M> out = edges.computeIfAbsent(from, k -> new HashSet<>());
            // A member handed an executor may run work on it. Guava's futures are exempt: mods
            // reach that package only through counted calls, and every other member that hands
            // it an executor took one itself.
            if (!self.startsWith("com/google/common/util/concurrent/")) {
                for (var parameter : method.methodTypeSymbol().parameterList()) {
                    String d = parameter.descriptorString();
                    if (d.length() > 2 && EXECUTORS.contains(d.substring(1, d.length() - 1))) {
                        sinks.putIfAbsent(from, "takes an executor");
                    }
                }
            }
            method.code().ifPresent(code -> {
                CodeElement previous = null;
                List<Instruction> instructions = code.elementStream().filter(e -> e instanceof Instruction)
                        .map(e -> (Instruction) e).toList();
                int index = -1;
                for (CodeElement element : code) {
                    if (element instanceof Instruction) index++;
                    if (!(element instanceof Instruction)) continue;
                    afterFalse = previous instanceof ConstantInstruction c && c.opcode() == Opcode.ICONST_0;
                    afterCurrentThread = previous instanceof InvokeInstruction p && p.name().equalsString("currentThread")
                            && p.owner().asInternalName().equals("java/lang/Thread");
                    afterStringLiteral = previous instanceof ConstantInstruction c && c.constantValue() instanceof String s
                            ? s : null;
                    previous = element;
                    if (element instanceof FieldInstruction field && field.opcode() == Opcode.GETSTATIC
                            && field.owner().asInternalName().equals("java/lang/System")
                            && CONSOLE.contains(field.name().stringValue())) {
                        if (!compared(instructions, index)) {
                            sink(from, Policy.Action.COUNT, "java/lang/System." + field.name().stringValue() + " (the host's console)");
                        }
                    } else if (element instanceof InvokeInstruction call) {
                        call(from, out, call.owner().asInternalName(), call.name().stringValue(), call.type().stringValue());
                    } else if (element instanceof InvokeDynamicInstruction indy) {
                        for (var arg : indy.bootstrapArgs()) {
                            if (arg instanceof DirectMethodHandleDesc handle) {
                                String o = handle.owner().descriptorString();
                                call(from, out, o.substring(1, o.length() - 1), handle.methodName(), handle.lookupDescriptor());
                            }
                        }
                    }
                }
            });
        }
    }

    private void call(M from, Set<M> out, String owner, String name, String desc) {
        if (owner.startsWith("[")) return;
        String declared = Policy.jdk(owner) ? owner : declaration(owner, name, desc, new HashSet<>());
        if (declared == null) return;
        if (BOUND.containsKey(from.key() + " -> " + declared + "#" + name + desc)) return;
        if (Policy.jdk(declared)) {
            if (harmless(declared, name, desc)) return;
            Policy.Action action = Policy.direct(declared, name, desc);
            if (Policy.inlineIdentity(declared, name)) {
                inlineSinks.putIfAbsent(from, "INLINE " + declared + "#" + name + desc);
                return;
            }
            // H6 ("File streams"): a mod's `new FileOutputStream(...)` is modelled, because the
            // rewrite swaps the class; a library's own runs unrewritten and opens a host file.
            if (action == Policy.Action.MODEL && name.equals("<init>")) action = Policy.Action.REFUSE;
            // Only a rewritten URL constructor checks the calling loader's exact manifest table.
            if (action == Policy.Action.INIT && declared.equals("java/net/URL")) action = Policy.Action.REFUSE;
            // Admitted for a mod's own site only: its rewrite checks the port and refuses a
            // subclass, and its receiver is one a mod site made. A library's use stays a sink.
            if (declared.equals("java/net/ServerSocket") || declared.equals("java/security/SecureRandom")) {
                action = name.equals("<init>") ? Policy.Action.REFUSE : Policy.Action.COUNT;
            }
            // Offline admits a mod's own site only. A library's use runs unrewritten and stays a sink.
            if (declared.equals("java/net/DatagramSocket") || declared.equals("java/net/InetAddress")
                    || declared.equals("java/net/URLConnection") && action == Policy.Action.GUARD
                    || declared.equals("java/net/HttpURLConnection") && action == Policy.Action.GUARD
                    || declared.equals("java/net/URL") && name.equals("openConnection")) {
                action = name.equals("<init>") ? Policy.Action.REFUSE : Policy.Action.COUNT;
            }
            // Realpack-r20 (Policy.serviceClassExact): a `Class` member's GUARD only counts it on
            // the Mixin service's class, at a mod's own site. A library's reflection runs
            // unrewritten, as it did when these were PASS, so it is no sink here (the route
            // through a library to the service's class is a documented residual,
            // docs/hotspot/mixin.md, "The service's class").
            if (action == Policy.Action.GUARD && declared.equals("java/lang/Class") && !name.equals("newInstance")) {
                return;
            }
            // Like Class queries, the filtered-component check is for a mod
            // site. A library allocating its own arrays has no host effect.
            // Preserve all other sinks, including reflective Array.set.
            if (action == Policy.Action.GUARD
                    && (declared.equals("java/lang/reflect/Array") && name.equals("newInstance")
                        || declared.equals("java/util/Arrays") && (name.equals("copyOf") || name.equals("copyOfRange"))
                            && desc.contains("Ljava/lang/Class;"))) return;
            sink(from, action, declared + "#" + name + desc);
        } else if (classes.containsKey(declared)) {
            // A COUNT or REFUSE family is a sink even when the jars hold it (io/netty/util/ beside
            // the TAINT io/netty/buffer/, guava util/concurrent/ beside cache/): its family says
            // the host is its point, so a path through it never passes. The edge is kept, so a
            // refused sink further in still refuses (refuse beats count). An INERT member was
            // read whole and found to have no such effect: it is a leaf, neither a sink nor
            // walked into (its body uses its own family's internals, which stay sinks for
            // everyone else).
            LibraryPolicy.Family family = LibraryPolicy.family(declared);
            if (family == LibraryPolicy.Family.COUNT || family == LibraryPolicy.Family.REFUSE) {
                if (inert(declared, name, desc)) return;
                sink(from, family == LibraryPolicy.Family.REFUSE ? Policy.Action.REFUSE : Policy.Action.COUNT,
                        declared + "#" + name + desc);
            }
            out.add(new M(declared, name, desc));
        } else {
            // A library the jars don't hold: its family decides (counted until analysed).
            LibraryPolicy.Family family = LibraryPolicy.family(declared);
            if (family == LibraryPolicy.Family.REFUSE) sink(from, Policy.Action.REFUSE, declared + "#" + name + desc);
            else if (family == LibraryPolicy.Family.COUNT || family == LibraryPolicy.Family.TAINT) {
                sink(from, Policy.Action.COUNT, declared + "#" + name + desc);
            }
        }
    }

    /**
     * The allow-list for COUNT- and REFUSE-family members the jars hold: exact classes
     * ({@code owner}) or exact members ({@code owner#name+desc}), each read and found to have
     * no effect Decaf cannot answer exactly (threads or executors, properties or environment,
     * Unsafe or off-heap memory, time, randomness, files or network, global mutable state
     * shared across mods, or a call into code the caller supplies), through everything it
     * calls. An entry is a leaf: the analysis does not walk into it, so its justification
     * covers its whole body. Never a deny-list, never a package prefix: anything not named
     * here stays a sink. It changes only this analysis; a mod's own call into a COUNT family
     * still counts. {@link #analyse} fails on an entry the jars don't hold.
     */
    static final Map<String, String> INERT = inertEntries(
            "com/google/common/util/concurrent/ExecutionError",
            "an Error subclass: constructors and inherited Throwable members only",
            "com/google/common/util/concurrent/UncheckedExecutionException",
            "a RuntimeException subclass: constructors and inherited Throwable members only",
            "com/google/common/util/concurrent/MoreExecutors#directExecutor()Ljava/util/concurrent/Executor;",
            "returns the DirectExecutor singleton, which runs a task inline on the calling thread",
            "com/google/common/util/concurrent/Futures#immediateFuture(Ljava/lang/Object;)Lcom/google/common/util/concurrent/ListenableFuture;",
            "builds an already-completed future: no thread, no wait",
            "com/google/common/util/concurrent/Futures#immediateFailedFuture(Ljava/lang/Throwable;)Lcom/google/common/util/concurrent/ListenableFuture;",
            "builds an already-failed future: no thread, no wait",
            "com/google/common/util/concurrent/SettableFuture#create()Lcom/google/common/util/concurrent/SettableFuture;",
            "a new, incomplete future object: no thread",
            "com/google/common/util/concurrent/SettableFuture#set(Ljava/lang/Object;)Z",
            "completes the caller's own future like CompletableFuture#complete (Policy PASS); listeners run on the executor each was added with, which library code only holds from a sink or directExecutor",
            "com/google/common/util/concurrent/SettableFuture#setException(Ljava/lang/Throwable;)Z",
            "as SettableFuture#set, failing the future",
            "com/google/common/util/concurrent/Uninterruptibles#getUninterruptibly(Ljava/util/concurrent/Future;)Ljava/lang/Object;",
            "Future#get (Policy PASS) retried across interrupts, then the self-interrupt idiom harmless() already accepts",
            "com/google/common/util/concurrent/ListenableFuture#addListener(Ljava/lang/Runnable;Ljava/util/concurrent/Executor;)V",
            "like CompletionStage#whenComplete (Policy PASS); LocalCache passes directExecutor, and library code only holds an executor from a sink",
            "com/google/common/util/concurrent/Futures#transform(Lcom/google/common/util/concurrent/ListenableFuture;Lcom/google/common/base/Function;Ljava/util/concurrent/Executor;)Lcom/google/common/util/concurrent/ListenableFuture;",
            "like CompletableFuture#thenApply (Policy PASS): adds a listener on the given executor (directExecutor in LocalCache; any other came from a sink)",
            "io/netty/util/IllegalReferenceCountException",
            "an IllegalStateException subclass: constructors only",
            "io/netty/util/internal/ObjectUtil",
            "argument checks: return the argument or throw; reads only the argument (an array length, a collection, map or char sequence size)",
            "io/netty/util/internal/MathUtil",
            "int and long arithmetic",
            "io/netty/util/internal/SWARUtil",
            "bit arithmetic on longs and ints",
            "io/netty/util/internal/RefCnt",
            "a reference count in the RefCnt object's own int field (Unsafe at that field's fixed offset, a VarHandle or an AtomicIntegerFieldUpdater, picked once at class init); throws IllegalReferenceCountException",
            "io/netty/util/internal/ThrowableUtil#addSuppressed(Ljava/lang/Throwable;Ljava/lang/Throwable;)V",
            "Throwable#addSuppressed on the caller's throwables",
            "io/netty/util/internal/StringUtil#simpleClassName(Ljava/lang/Object;)Ljava/lang/String;",
            "Class#getName and a substring",
            "io/netty/util/internal/StringUtil#simpleClassName(Ljava/lang/Class;)Ljava/lang/String;",
            "Class#getName and a substring",
            "io/netty/util/internal/StringUtil#isSurrogate(C)Z",
            "char range check",
            "io/netty/util/internal/StringUtil#decodeHexDump(Ljava/lang/CharSequence;II)[B",
            "hex decoding from a static table",
            "io/netty/util/internal/StringUtil#decodeHexByte(Ljava/lang/CharSequence;I)B",
            "hex decoding from a static table",
            "io/netty/util/internal/StringUtil#byteToHexStringPadded(I)Ljava/lang/String;",
            "reads a static table of strings",
            "io/netty/util/AsciiString#<init>([BZ)V",
            "copies or wraps the caller's array after a bounds check",
            "io/netty/util/AsciiString#array()[B",
            "field read",
            "io/netty/util/AsciiString#arrayOffset()I",
            "field read",
            "io/netty/util/AsciiString#length()I",
            "field read",
            "io/netty/util/AsciiString#c2b(C)B",
            "char-to-byte arithmetic",
            "io/netty/util/internal/PlatformDependent#throwException(Ljava/lang/Throwable;)V",
            "rethrows its argument unchecked",
            "io/netty/util/ReferenceCounted#refCnt()I",
            "abstract, no body: the receiver's own count. A netty buffer's implementation is analysed here (a tainted override taints its constructors); a COUNT-family object came from a counted call; a mod's is rewritten mod code",
            "io/netty/util/ReferenceCounted#release()Z",
            "abstract, no body: the receiver's own count. A netty buffer's implementation is analysed here (a tainted override taints its constructors); a COUNT-family object came from a counted call; a mod's is rewritten mod code",
            "io/netty/util/ReferenceCounted#release(I)Z",
            "abstract, no body: the receiver's own count. A netty buffer's implementation is analysed here (a tainted override taints its constructors); a COUNT-family object came from a counted call; a mod's is rewritten mod code",
            "io/netty/util/internal/PlatformDependent#byteArrayBaseOffset()J",
            "a constant fixed at class init",
            "io/netty/util/internal/PlatformDependent#hasUnsafe()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#hasVarHandle()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#isUnaligned()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#isJfrEnabled()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#hasAlignDirectByteBuffer()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#directBufferPreferred()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#isExplicitNoPreferDirect()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#useVarHandleForMultiByteAccess()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#canUnalignedAccess()Z",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#javaVersion()I",
            "a flag PlatformDependent fixed at class init (the host configuration, like the System.getProperty residual)",
            "io/netty/util/internal/PlatformDependent#shortLeArrayView()Ljava/lang/invoke/VarHandle;",
            "returns a static byte[]-view VarHandle, whose accesses are bounds-checked against the array",
            "io/netty/util/internal/PlatformDependent#shortLeByteBufferView()Ljava/lang/invoke/VarHandle;",
            "returns a static ByteBuffer-view VarHandle; the access itself is a JDK call the analysis sees",
            "io/netty/util/internal/PlatformDependent#shortBeArrayView()Ljava/lang/invoke/VarHandle;",
            "returns a static byte[]-view VarHandle, whose accesses are bounds-checked against the array",
            "io/netty/util/internal/PlatformDependent#shortBeByteBufferView()Ljava/lang/invoke/VarHandle;",
            "returns a static ByteBuffer-view VarHandle; the access itself is a JDK call the analysis sees",
            "io/netty/util/internal/PlatformDependent#intLeArrayView()Ljava/lang/invoke/VarHandle;",
            "returns a static byte[]-view VarHandle, whose accesses are bounds-checked against the array",
            "io/netty/util/internal/PlatformDependent#intLeByteBufferView()Ljava/lang/invoke/VarHandle;",
            "returns a static ByteBuffer-view VarHandle; the access itself is a JDK call the analysis sees",
            "io/netty/util/internal/PlatformDependent#intBeArrayView()Ljava/lang/invoke/VarHandle;",
            "returns a static byte[]-view VarHandle, whose accesses are bounds-checked against the array",
            "io/netty/util/internal/PlatformDependent#intBeByteBufferView()Ljava/lang/invoke/VarHandle;",
            "returns a static ByteBuffer-view VarHandle; the access itself is a JDK call the analysis sees",
            "io/netty/util/internal/PlatformDependent#longLeArrayView()Ljava/lang/invoke/VarHandle;",
            "returns a static byte[]-view VarHandle, whose accesses are bounds-checked against the array",
            "io/netty/util/internal/PlatformDependent#longLeByteBufferView()Ljava/lang/invoke/VarHandle;",
            "returns a static ByteBuffer-view VarHandle; the access itself is a JDK call the analysis sees",
            "io/netty/util/internal/PlatformDependent#longBeArrayView()Ljava/lang/invoke/VarHandle;",
            "returns a static byte[]-view VarHandle, whose accesses are bounds-checked against the array",
            "io/netty/util/internal/PlatformDependent#longBeByteBufferView()Ljava/lang/invoke/VarHandle;",
            "returns a static ByteBuffer-view VarHandle; the access itself is a JDK call the analysis sees"
    );

    private static Map<String, String> inertEntries(String... pairs) {
        Map<String, String> result = new TreeMap<>();
        for (int i = 0; i < pairs.length; i += 2) {
            if (result.put(pairs[i], pairs[i + 1]) != null) throw new IllegalStateException("duplicate " + pairs[i]);
        }
        return result;
    }

    private static boolean inert(String owner, String name, String desc) {
        return INERT.containsKey(owner) || INERT.containsKey(owner + "#" + name + desc);
    }

    /** Every INERT entry names a COUNT- or REFUSE-family class or member the jars hold. */
    private void checkInert() {
        for (String entry : INERT.keySet()) {
            int hash = entry.indexOf('#');
            String owner = hash < 0 ? entry : entry.substring(0, hash);
            ClassModel model = classes.get(owner);
            LibraryPolicy.Family family = LibraryPolicy.family(owner);
            boolean ok = model != null && (family == LibraryPolicy.Family.COUNT || family == LibraryPolicy.Family.REFUSE);
            if (ok && hash >= 0) {
                int paren = entry.indexOf('(', hash);
                ok = paren > hash && declares(model, entry.substring(hash + 1, paren), entry.substring(paren));
            }
            if (!ok) throw new IllegalStateException("INERT entry not a COUNT/REFUSE member of these jars: " + entry);
        }
    }

    private void sink(M from, Policy.Action action, String target) {
        if (action == Policy.Action.PASS) return;
        sinks.putIfAbsent(from, action + " " + target);
        if (action == Policy.Action.REFUSE) refusedSinks.add(from);
    }

    private static final Set<String> SERIALIZATION_HOOKS = Set.of("writeObject", "readObject",
            "readObjectNoData", "writeReplace", "readResolve", "writeExternal", "readExternal");

    /**
     * Calls through a stream, channel, sink or closeable the caller supplied: a mod gets a
     * host-backed one only from a gated call, and a library that opens its own calls a sink.
     */
    private static final Set<String> SUPPLIED_IO = Set.of("java/io/ObjectOutput", "java/io/ObjectInput",
            "java/io/Flushable", "java/io/Closeable", "java/lang/AutoCloseable", "java/io/DataOutput",
            "java/io/DataInput", "java/lang/Appendable", "java/nio/channels/Channel", "java/nio/channels/ByteChannel",
            "java/nio/channels/ReadableByteChannel", "java/nio/channels/WritableByteChannel",
            "java/nio/channels/GatheringByteChannel", "java/nio/channels/ScatteringByteChannel",
            "java/nio/channels/SeekableByteChannel", "java/nio/channels/FileChannel");

    /**
     * Reflection whose target the library fixes itself: log4j's stack walker, Guava's own
     * proxy, slf4j's replay onto its logger, and fastutil's {@code getChannel()} on the stream
     * the caller wrapped.
     */
    private static final Set<String> FIXED_REFLECTION = Set.of("org/apache/logging/log4j/util/StackLocator",
            "com/google/common/reflect/Types$TypeVariableInvocationHandler", "org/slf4j/helpers/SubstituteLogger",
            "it/unimi/dsi/fastutil/io/FastBufferedInputStream");

    /** Gated JDK members that library code uses without a host effect a count could describe. */
    private boolean harmless(String owner, String name, String desc) {
        switch (owner + "#" + name) {
            // Clock and pure JVM-metadata reads (calls-r3 re-review M2: System property,
            // environment, and Runtime memory reads are NOT harmless; every wrapper is either
            // explicitly guarded via LibraryPolicy.libraryPropertyAction or stays counted here).
            case "java/lang/System#lineSeparator", "java/lang/System#currentTimeMillis", "java/lang/System#nanoTime",
                    "java/lang/System#getSecurityManager", "java/nio/charset/Charset#defaultCharset",
                    "java/lang/Runtime#availableProcessors", "java/lang/Class#forName",
                    "java/util/Calendar#getInstance", "java/util/Calendar#<init>", "java/util/GregorianCalendar#<init>",
                    "java/util/Date#<init>", "java/time/Clock#systemUTC", "java/time/Clock#systemDefaultZone",
                    "java/time/ZoneId#systemDefault", "java/time/Instant#now",
                    // Pure answers Policy counts only because it never audited them.
                    "java/util/Date#toInstant", "java/nio/charset/Charset#equals", "java/nio/charset/Charset#hashCode",
                    // B1 safety net (codecs-r4): Policy guards Class metadata inspection only to
                    // count mod calls targeting unverified Decaf hidden classes at runtime; these
                    // methods have no host effect, and static library tainting cannot inspect the
                    // receiver class without tainting Gson/Guava/Fastutil/Commons-Lang on normal DTOs.
                    "java/lang/Class#getMethods", "java/lang/Class#getMethod",
                    "java/lang/Class#getDeclaredMethods", "java/lang/Class#getDeclaredMethod",
                    "java/lang/Class#getFields", "java/lang/Class#getField",
                    "java/lang/Class#getDeclaredFields", "java/lang/Class#getDeclaredField",
                    "java/lang/Class#getConstructor", "java/lang/Class#getConstructors",
                    "java/lang/Class#getDeclaredConstructor", "java/lang/Class#getDeclaredConstructors",
                    "java/lang/Class#getClasses", "java/lang/Class#getDeclaredClasses",
                    "java/lang/Class#getRecordComponents", "java/lang/Class#getNestMembers",
                    "java/lang/Class#getNestHost", "java/lang/Class#getPermittedSubclasses",
                    "java/lang/Class#getSigners", "java/lang/Class#getDeclaredAnnotations",
                    "java/lang/Class#getDeclaredAnnotation", "java/lang/Class#getDeclaredAnnotationsByType",
                    // P2-B: GUARD only to count shimmed game class probes inside PluginCalls.inWindow().
                    "java/lang/Class#getAnnotations", "java/lang/Class#getAnnotation",
                    "java/lang/Class#isAnnotationPresent", "java/lang/Class#getAnnotationsByType",
                    "java/lang/Class#getGenericSuperclass", "java/lang/Class#getGenericInterfaces",
                    "java/lang/Class#getTypeParameters", "java/lang/Class#getEnumConstants",
                    "java/lang/Class#getSuperclass", "java/lang/Class#getInterfaces",
                    // M-stack: Policy guards stack-trace observation so mod calls seeing decaf.*
                    // runtime frames are counted. Mod-facing library readers (ExceptionUtils,
                    // Throwables) are runtime-guarded in LibraryPolicy/Boundary. Open (re-review
                    // r5): library code that walks the stack itself is NOT guarded, and some of it
                    // is public API a mod can call: Log4j StackLocatorUtil (getCallerClass(int),
                    // getCurrentStackTrace(), getStackTraceElement(int)) and slf4j
                    // Util.getCallingClass() answer Decaf's launcher frames uncounted.
                    "java/lang/Throwable#getStackTrace",
                    "java/lang/StackWalker#walk", "java/lang/StackWalker#forEach",
                    "java/lang/StackWalker#getCallerClass",
                    // The caller's own action, analysed as its own lambda or class.
                    "java/security/PrivilegedAction#run", "java/security/PrivilegedExceptionAction#run",
                    // The current thread's own interrupt flag (a residual).
                    "java/lang/Thread#interrupted",
                    // calls-r4 ruling 1: GUARD for mod code only, so the result can be checked
                    // for Guava's StandardSystemProperty; a library resolving a class is no sink.
                    "java/lang/ClassLoader#loadClass", "java/lang/ClassLoader#findClass",
                    "java/lang/ClassLoader#findSystemClass", "java/lang/ClassLoader#findLoadedClass",
                    // GUARD to count what a mod asks of the mod loader (Policy.loaderState).
                    "java/lang/ClassLoader#getDefinedPackage", "java/lang/ClassLoader#getDefinedPackages",
                    "java/lang/ClassLoader#getPackage", "java/lang/ClassLoader#getPackages",
                    "java/lang/ClassLoader#setPackageAssertionStatus", "java/lang/ClassLoader#setClassAssertionStatus",
                    "java/lang/ClassLoader#clearAssertionStatus", "java/lang/Package#getPackage",
                    "java/lang/Package#getPackages", "java/lang/Module#getPackages",
                    "java/lang/invoke/MethodType#fromMethodDescriptorString",
                    "java/lang/constant/ClassDesc#resolveConstantDesc", "java/lang/constant/ConstantDesc#resolveConstantDesc",
                    "java/lang/constant/MethodTypeDesc#resolveConstantDesc",
                    "java/lang/Enum$EnumDesc#resolveConstantDesc" -> {
                return true;
            }
            default -> {}
        }
        // Exact-literal property reads of (a) intrinsic or (c) mod-owned keys inside trusted
        // library internals where mods cannot steer the key name (and (c) writes propagate via
        // SystemProperties write-through): Gson TypeToken, NightConfig Config & NewlineStyle.
        if (owner.equals("java/lang/System") && name.equals("getProperty")
                && desc.equals("(Ljava/lang/String;)Ljava/lang/String;")
                && afterStringLiteral != null
                && (afterStringLiteral.equals("gson.allowCapturingTypeVariables")
                        && caller.equals("com/google/gson/reflect/TypeToken")
                        || afterStringLiteral.equals("nightconfig.preserveInsertionOrder")
                                && caller.equals("com/electronwill/nightconfig/core/Config")
                        || afterStringLiteral.equals("line.separator")
                                && caller.equals("com/electronwill/nightconfig/core/io/NewlineStyle"))) {
            return true;
        }
        // printStackTrace onto a stream or writer the caller supplied (the no-argument form prints
        // to the host's System.err, a console sink like a read of System.err).
        if (owner.equals("java/lang/Throwable") && name.equals("printStackTrace") && !desc.equals("()V")) return true;
        // A seeded or caller-supplied generator: its sequence is the library's answer.
        if (owner.equals("java/util/Random")) return true;
        // Pure transcoding Policy counts only because it never audited it.
        if (owner.equals("java/nio/charset/CharsetEncoder") || owner.equals("java/nio/charset/CharsetDecoder")
                || owner.equals("java/nio/charset/CoderResult")) return true;
        // Re-asserting the current thread's own interrupt flag after an interrupted wait.
        if (owner.equals("java/lang/Thread") && name.equals("interrupt") && afterCurrentThread) return true;
        // Guava's futures run listeners on the executor they were handed and park while waiting.
        // Mods reach that package only through counted calls, and every other member that hands
        // it an executor took one itself (a sink).
        if ((EXECUTORS.contains(owner) || owner.equals("java/util/concurrent/locks/LockSupport"))
                && caller.startsWith("com/google/common/util/concurrent/")) return true;
        // Guava's proxies for its own TypeVariable implementation.
        if (owner.equals("java/lang/reflect/Proxy") && caller.startsWith("com/google/common/reflect/")) return true;
        // The logging facades bind their provider once, from the class path and properties; on
        // the real game that already happened before any mod ran (a residual).
        if ((caller.startsWith("org/slf4j/") || caller.startsWith("org/apache/logging/log4j/spi/"))
                && (owner.equals("java/util/ServiceLoader") || owner.equals("java/util/ServiceLoader$Provider")
                || owner.equals("java/lang/ClassLoader") && (name.equals("getResources") || name.equals("getSystemResources"))
                || owner.equals("java/lang/reflect/Constructor") && name.equals("newInstance"))) return true;
        // Guava's Streams keeps its inputs' parallelism: a parallel input came from a gated call.
        if (owner.equals("java/util/stream/StreamSupport") && caller.startsWith("com/google/common/collect/Streams")) return true;
        // A sequential stream (the flag is a constant false), and Stream.concat of the caller's streams.
        if (owner.equals("java/util/stream/StreamSupport") && afterFalse && desc.contains("Z)")) return true;
        if (owner.startsWith("java/util/stream/") && name.equals("concat")) return true;
        if (owner.equals("java/lang/reflect/Method") && name.equals("invoke") && FIXED_REFLECTION.contains(caller)) return true;
        if (SUPPLIED_IO.contains(owner)) return true;
        // Gson binds JSON by reflection on the type the caller asks for: it constructs, reads and
        // writes fields and calls record accessors (a residual: any no-argument constructor).
        if (caller.startsWith("com/google/gson/") && (owner.equals("java/lang/reflect/Constructor") && name.equals("newInstance")
                || owner.equals("java/lang/reflect/Method") && name.equals("invoke")
                || owner.startsWith("java/lang/reflect/") && (name.equals("setAccessible") || name.equals("trySetAccessible")
                || name.startsWith("set") || name.startsWith("get")))) return true;
        // Unsafe on an object and an offset stays inside that object's own memory; an absolute
        // address (JOML's *FromAddress, direct buffers) is any memory, and refuses.
        if (owner.equals("sun/misc/Unsafe") || owner.equals("jdk/internal/misc/Unsafe")) {
            if (desc.startsWith("(Ljava/lang/Object;J")) return true;
            return switch (name) {
                case "objectFieldOffset", "staticFieldOffset", "staticFieldBase", "arrayBaseOffset", "arrayIndexScale",
                        "addressSize", "pageSize", "fullFence", "loadFence", "storeFence", "getUnsafe" -> true;
                default -> false;
            };
        }
        return false;
    }

    // ---- Output -----------------------------------------------------------------------------

    /** Every member of an analysed TAINT-family class, with its dispatch or inline action. */
    private TreeMap<String, Policy.Action> actions() {
        TreeMap<String, Policy.Action> result = new TreeMap<>();
        for (ClassModel model : classes.values()) {
            String self = model.thisClass().asInternalName();
            if (LibraryPolicy.family(self) != LibraryPolicy.Family.TAINT) continue;
            for (MethodModel method : model.methods()) {
                String name = method.methodName().stringValue();
                if (method.flags().has(AccessFlag.PRIVATE) || name.equals("<clinit>")) continue;
                M m = new M(self, name, method.methodType().stringValue());
                Policy.Action action = exposed.containsKey(m) ? Policy.Action.REFUSE
                        : inlineOnly.contains(m) ? (name.equals("<init>") ? Policy.Action.INIT : Policy.Action.GUARD)
                        : !why.containsKey(m) ? Policy.Action.PASS
                        : refused.contains(m) || name.equals("<init>") ? Policy.Action.REFUSE : Policy.Action.COUNT;
                result.put(m.key(), action);
            }
        }
        return result;
    }

    private Set<String> analysedPackages() {
        Set<String> result = new TreeSet<>();
        for (String name : classes.keySet()) {
            if (LibraryPolicy.family(name) == LibraryPolicy.Family.TAINT) {
                result.add(name.substring(0, Math.max(name.lastIndexOf('/'), 0)));
            }
        }
        return result;
    }

    /**
     * The residual the analysis leaves: static initializers of TAINT-family classes that call
     * a tainted member, typically building a singleton whose methods reach the host (Gson's
     * built-in {@code InetAddress} adapter). Listed by {@code --list}, documented in the docs.
     */
    private Map<String, String> initializers() {
        Map<String, String> result = new TreeMap<>();
        for (ClassModel model : classes.values()) {
            String self = model.thisClass().asInternalName();
            if (LibraryPolicy.family(self) != LibraryPolicy.Family.TAINT) continue;
            M clinit = new M(self, "<clinit>", "()V");
            String reason = why.get(clinit);
            if (reason != null) result.put(self, reason);
        }
        return result;
    }

    // Inspect javac's actual instructions without executing these methods. Only
    // interrupt itself is exempt in the self-interrupt idiom. Every currentThread
    // site, including a separate method handle, remains an inline sink.
    private static class ThreadEdges {
        static void reset() { Thread.currentThread().interrupt(); }
        static Thread separate() { reset(); return Thread.currentThread(); }
        static java.util.function.Supplier<Thread> reference() { reset(); return Thread::currentThread; }
        static Thread mixed() { Thread.currentThread().interrupt(); return Thread.currentThread(); }
        static void other(Thread t) { t.interrupt(); }
    }

    private static void checkThreadEdges() throws IOException {
        LibraryGen probe = new LibraryGen();
        try (InputStream stream = ThreadEdges.class.getResourceAsStream("LibraryGen$ThreadEdges.class")) {
            probe.edges(ClassFile.of().parse(stream.readAllBytes()));
        }
        Set<String> guarded = new HashSet<>(), counted = new HashSet<>();
        probe.inlineSinks.keySet().forEach(m -> guarded.add(m.name));
        probe.sinks.keySet().forEach(m -> counted.add(m.name));
        if (!guarded.equals(Set.of("reset", "separate", "reference", "mixed"))
                || !counted.equals(Set.of("other"))) {
            throw new AssertionError("inline " + guarded + ", unconditional " + counted);
        }
    }

    private boolean check() {
        int wrong = 0;
        for (var entry : actions().entrySet()) {
            String key = entry.getKey();
            int hash = key.indexOf('#'), paren = key.indexOf('(', hash);
            String owner = key.substring(0, hash);
            Policy.Action committed = LibraryMembers.analysed(owner.substring(0, Math.max(owner.lastIndexOf('/'), 0)))
                    ? LibraryMembers.action(owner, key.substring(hash + 1, paren), key.substring(paren)) : null;
            if (committed != entry.getValue()) {
                if (wrong++ < 50) System.out.println(key + ": committed " + committed + ", generated " + entry.getValue());
            }
        }
        Set<String> packages = analysedPackages();
        for (String p : LibraryMembers.packages()) {
            if (!packages.contains(p)) {
                wrong++;
                System.out.println("package " + p + ": committed, not in these jars");
            }
        }
        if (wrong > 0) System.out.println(wrong + " differences: regenerate with fixtures/LibraryGen.java");
        return wrong == 0;
    }

    private String source() {
        TreeMap<String, Policy.Action> actions = actions();
        List<Long> counted = new ArrayList<>(), refusing = new ArrayList<>(), inline = new ArrayList<>();
        Map<Long, String> seen = new HashMap<>();
        for (var entry : actions.entrySet()) {
            long hash = LibraryMembers.hash(entry.getKey());
            String other = seen.put(hash, entry.getKey());
            if (other != null) throw new IllegalStateException("hash collision: " + other + " " + entry.getKey());
            if (entry.getValue() == Policy.Action.COUNT) counted.add(hash);
            else if (entry.getValue() == Policy.Action.REFUSE) refusing.add(hash);
            else if (entry.getValue() != Policy.Action.PASS) inline.add(hash);
        }
        counted.sort(null);
        refusing.sort(null);
        inline.sort(null);
        Set<String> packages = analysedPackages();
        StringBuilder out = new StringBuilder();
        out.append("package decaf.rt.sandbox;\n\n");
        out.append("import decaf.rt.sandbox.Policy.Action;\n");
        out.append("import java.util.Arrays;\n\n");
        out.append("/**\n");
        out.append(" * GENERATED by fixtures/LibraryGen.java on ").append(System.getProperty("java.runtime.version"))
                .append(": do not edit.\n");
        out.append(" * ").append(actions.size()).append(" members of ").append(packages.size())
                .append(" packages: ").append(counted.size()).append(" counted, ").append(refusing.size())
                .append(" refused, ").append(inline.size()).append(" guarded in inline tasks.\n");
        out.append(" *\n");
        out.append(" * <p>H7 adversarial round 2 (docs/hotspot/sandbox.md, \"Game libraries\"): the members of the\n");
        out.append(" * {@link LibraryPolicy.Family#TAINT} libraries whose code reaches a JDK member {@link Policy}\n");
        out.append(" * gates, by 64-bit hash of {@code owner#name+descriptor} (the declaring class). Every other\n");
        out.append(" * member of an analysed package passes. Print a member's reason with\n");
        out.append(" * {@code java -cp <runtime classes> decaf.rt.sandbox.LibraryGen --why <member> <jars...>}.\n");
        out.append(" */\n");
        out.append("final class LibraryMembers {\n");
        out.append("    private LibraryMembers() {}\n\n");
        out.append("    /** FNV-1a over the key's chars; the generator and the lookup share it. */\n");
        out.append("    static long hash(String key) {\n");
        out.append("        long h = 0xcbf29ce484222325L;\n");
        out.append("        for (int i = 0; i < key.length(); i++) {\n");
        out.append("            h = (h ^ key.charAt(i)) * 0x100000001b3L;\n");
        out.append("        }\n");
        out.append("        return h;\n");
        out.append("    }\n\n");
        out.append("    /** Whether the generator read {@code pkg} (internal name, no trailing slash). */\n");
        out.append("    static boolean analysed(String pkg) {\n");
        out.append("        return Arrays.binarySearch(PACKAGES, pkg) >= 0;\n");
        out.append("    }\n\n");
        out.append("    static String[] packages() {\n");
        out.append("        return PACKAGES.clone();\n");
        out.append("    }\n\n");
        out.append("    static Action action(String owner, String name, String type) {\n");
        out.append("        long h = hash(owner + \"#\" + name + type);\n");
        out.append("        if (Arrays.binarySearch(Table.REFUSED, h) >= 0) return Action.REFUSE;\n");
        out.append("        if (Arrays.binarySearch(Table.COUNTED, h) >= 0) return Action.COUNT;\n");
        out.append("        if (Arrays.binarySearch(Table.INLINE, h) < 0) return Action.PASS;\n");
        out.append("        return name.equals(\"<init>\") ? Action.INIT : Action.GUARD;\n");
        out.append("    }\n\n");
        out.append("    private static final String[] PACKAGES = {\n");
        for (String p : packages) out.append("        \"").append(p).append("\",\n");
        out.append("    };\n\n");
        out.append("    /** A holder: the tables are built on the first library call a rewrite meets. */\n");
        out.append("    private static final class Table {\n");
        table(out, "COUNTED", counted);
        table(out, "REFUSED", refusing);
        table(out, "INLINE", inline);
        out.append("\n        private static long[] unpack(int size, String... parts) {\n");
        out.append("            long[] table = new long[size];\n");
        out.append("            int at = 0;\n");
        out.append("            for (String part : parts) {\n");
        out.append("                for (int i = 0; i < part.length(); i += 4) {\n");
        out.append("                    table[at++] = (long) part.charAt(i) << 48 | (long) part.charAt(i + 1) << 32\n");
        out.append("                            | (long) part.charAt(i + 2) << 16 | part.charAt(i + 3);\n");
        out.append("                }\n");
        out.append("            }\n");
        out.append("            return table;\n");
        out.append("        }\n");
        out.append("    }\n");
        out.append("}\n");
        return out.toString();
    }

    /**
     * A sorted long table as string constants of 4 chars per entry, 1024 entries a part (one
     * constant holds at most 65535 bytes of modified UTF-8). Java reads a {@code \\u} escape
     * before it lexes, so a line break, a quote and a backslash get their plain escapes.
     */
    private static void table(StringBuilder out, String name, List<Long> values) {
        out.append("        static final long[] ").append(name).append(" = unpack(").append(values.size());
        for (int i = 0; i < values.size(); i += 16) {
            out.append(i % 1024 == 0 ? ",\n                \"" : " +\n                \"");
            for (int j = i; j < Math.min(i + 16, values.size()); j++) {
                long v = values.get(j);
                for (int shift = 48; shift >= 0; shift -= 16) out.append(escape((char) (v >>> shift)));
            }
            out.append('"');
        }
        out.append(");\n");
    }

    private static String escape(char c) {
        return switch (c) {
            case '\n' -> "\\n";
            case '\r' -> "\\r";
            case '"' -> "\\\"";
            case '\\' -> "\\\\";
            default -> String.format("\\u%04x", (int) c);
        };
    }
}
