package decaf.rt.island;

import java.lang.classfile.AccessFlags;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.classfile.CodeModel;
import java.lang.classfile.FieldModel;
import java.lang.classfile.MethodModel;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.ConstantInstruction;
import java.lang.classfile.instruction.FieldInstruction;
import java.lang.classfile.instruction.InvokeDynamicInstruction;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.NewObjectInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.DirectMethodHandleDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.function.Function;
import java.util.function.Predicate;

/**
 * I2's per-entry neighbour rule (docs/hotspot/island.md, "The neighbour rule per entry").
 *
 * <p>I1's neighbour rule is per island: if any selected Mixin may change a member of a class
 * outside the island that <em>any</em> island code references, the whole island closes. On the
 * 198-jar pack that closes it for nine Mixins on NBT/network classes and {@code Entity}, none of
 * which the shape package itself touches. This class answers the finer question per <b>entry</b>
 * (one member a host call can name: a method, a constructor or a static field of an island class):
 * can running that entry, from the bytes the island loader defines, ever execute a member access
 * the rule forbids?
 *
 * <p>The reach of an entry is a static over-approximation of every method that may run while the
 * entry runs, walked over {@link IslandLoader#bytesFor} (so handler edges and edge classes already
 * abort, and slices are already sliced):
 * <ul>
 *   <li>the entry itself: a static method or constructor by resolution, a virtual method by
 *       resolution from the symbolic owner plus every override of its name and descriptor in any
 *       class the island defines (class-hierarchy analysis over the island and the mod classes it
 *       reaches, not just the subtypes: a mod may have woven its own subclass);</li>
 *   <li>every call a reached method makes, by the same rules ({@code invokevirtual} and
 *       {@code invokeinterface} with every override in any island-defined class, whatever the
 *       symbolic owner, so a call through a library interface such as fastutil's
 *       {@code DoubleList.getDouble} still finds lithium's island overrides);</li>
 *   <li>the static initializer of every class the reached code may initialize ({@code new},
 *       {@code getstatic}/{@code putstatic}, {@code invokestatic}), with its superclasses' and
 *       superinterfaces'. JVM class initialization is global, so a later entry that reads a static
 *       initialized by an earlier one has that initializer in its own reach too;</li>
 *   <li>the implementation method of every lambda or method reference a reached method creates
 *       (it may be invoked later, by anyone it is handed to);</li>
 *   <li>for an island class named by an {@code ldc} constant, every method of that class
 *       (reflection may call any of them: {@code Maps.newEnumMap(Direction.class)} calls
 *       {@code values()});</li>
 *   <li><b>library callbacks</b>: when a reached method hands a reference to code outside the
 *       island (a library or JDK call with a reference operand), that code may call back any
 *       method an island-defined object overrides from an outside supertype ({@code toString},
 *       {@code equals}, {@code hashCode} from {@code Object}; every instance method from any
 *       other outside supertype). Which objects can exist is the set of classes instantiated
 *       anywhere in the reach of <em>any</em> entry ({@link #evaluateAll}, a fixed point), a
 *       superset of the objects a mod can hand back, because island objects only come from
 *       island calls.</li>
 * </ul>
 *
 * <p>An entry is <b>open</b> when its reach makes no member access the rule forbids: a member a
 * selected Mixin may change on a neighbour or slice class ({@code flagged}, from the same audit
 * rows as I1's rule), and, stricter than I1, any member access at all on a game class outside the
 * island (a shim call from island code would re-enter the host in the middle of an island call).
 * Game edges and edge classes are defined by the island with aborting bodies, so reaching one is
 * a count at run time, never a forbidden access. An entry that is itself a member of one is
 * closed: it could only abort.
 *
 * <p><b>Swallowed linkage errors.</b> An edge's initializer throws, so the edge class is erroneous
 * after its first use, and the JVM answers each later one with its own {@code
 * NoClassDefFoundError}, which {@link IslandHits} cannot see. A handler in the reach that could
 * catch that and go on ({@link Handlers}) would hide the abort, so it is forbidden. One that catches
 * it only to throw something else (javac's {@code MatchException} around a record pattern) is
 * forbidden when the same reach has a handler that could catch the replacement and go on.
 * Everything is over-approximated: a larger reach
 * only closes more entries, and a closed entry counts.
 */
public final class EntryReach {
    private static final ClassFile CF = ClassFile.of();
    private static final String OBJECT = "java/lang/Object";
    /** The type whose results the host copies ({@code IslandCalls}). */
    private static final String BOX = "Lnet/minecraft/world/phys/AABB;";
    private static final String LMF = "java/lang/invoke/LambdaMetafactory";
    /** Object's overridable methods a library may call back on any object. */
    private static final Set<String> OBJECT_CALLBACKS = Set.of("toString()Ljava/lang/String;",
            "equals(Ljava/lang/Object;)Z", "hashCode()I");

    /** An entry key whose verdict keeps a reach path to every blocker (diagnosis: {@code decaf.island.explain}). */
    private static final String EXPLAIN = System.getProperty("decaf.island.explain", "");

    /** What an entry names. */
    public enum Kind { STATIC, VIRTUAL, CONSTRUCTOR, STATIC_FIELD }

    /** One host-callable member: {@code owner} internal name, {@code name}, {@code desc} (a field's type for a static field). */
    public record Entry(Kind kind, String owner, String name, String desc) {
        /** {@code owner.name desc}, the form the host reports and asks by. */
        public String key() {
            return owner + "." + name + desc;
        }
    }

    /** One entry's answer: open, or the first forbidden access and one reach path to it. */
    public record Verdict(Entry entry, boolean open, String why, List<String> path, int methods, Set<String> all,
            Map<String, List<String>> paths) {}

    /** Why an instruction of a method may not run in the island (an effect, gated JVM state), or null. */
    @FunctionalInterface
    public interface Effects {
        /** {@code method} is the walk's key, {@code owner.name desc} with an internal owner. */
        String of(String method, java.lang.classfile.CodeElement e);
    }

    private final Function<String, ClassModel> classes;
    private final Predicate<String> outsideGame;
    private final Map<String, Set<String>> flagged;
    private final Predicate<String> isMod;
    private final Predicate<String> confined;
    private final Predicate<String> stub;
    private final Effects effects;
    private final boolean off;
    private final Map<String, ClassModel> models = new HashMap<>();
    /** name+desc to every non-abstract instance method of that name and descriptor in a known class. */
    private final Map<String, List<String>> overrides = new HashMap<>();
    /** Every island-defined class this pass knows of, for class-hierarchy analysis. */
    private final Set<String> known = new TreeSet<>();
    /** Classes instantiated anywhere in any entry's reach ({@link #evaluateAll}'s fixed point). */
    private final Set<String> instantiated = new TreeSet<>();
    /** Every class in {@link #instantiated} and all of its superclasses: the classes an object can be an instance of. */
    private final Set<String> instanceOf = new java.util.HashSet<>();
    /** Where each class in {@link #instantiated} was first found instantiated, for the report. */
    private final Map<String, String> instantiatedBy = new TreeMap<>();

    /**
     * @param classes internal name to the model of the bytes the island defines for it, or null
     *     when the island leaves the name to its parent (a shim, a library, the JDK)
     * @param outsideGame whether an internal name the island leaves to its parent is a game class
     *     (in a launch, a shim; one access from island code is forbidden)
     * @param flagged internal owner to the member names a selected Mixin may change on it
     *     ({@code *} for any), from the audit rows I1's neighbour rule reads
     * @param seeds the island-defined classes to start the class-hierarchy analysis from (every
     *     island class and every mod class the edge scan reached)
     * @param isMod whether an internal name is a mod class the island defines (MOD)
     * @param confined whether a mod class is {@linkplain Confinement confined} to the island (its
     *     statics are island state, as an island class's are)
     * @param converted island classes whose instances the host makes by converting a value into
     *     the island (I2's plain values: {@code AABB}, {@code Vec3}); they are instantiable from the start
     * @param stub whether {@code classes} answered this internal name with an aborting stub
     * @param off the rule reverted (revert proofs only): every entry is open
     */
    public EntryReach(Function<String, ClassModel> classes, Predicate<String> outsideGame,
            Map<String, Set<String>> flagged, Set<String> seeds, Predicate<String> isMod,
            Predicate<String> confined, Set<String> converted, Predicate<String> stub, Effects effects, boolean off) {
        this.classes = classes;
        this.outsideGame = outsideGame;
        this.flagged = flagged;
        this.isMod = isMod;
        this.confined = confined;
        this.stub = stub;
        this.effects = effects;
        this.off = off;
        for (String s : seeds) know(s);
        for (String c : converted) addInstantiated(c);
    }

    /** The model the island defines for {@code internal}, or null; adds it to the hierarchy analysis. */
    private ClassModel know(String internal) {
        if (internal == null || internal.startsWith("[")) return null;
        if (models.containsKey(internal)) return models.get(internal);
        ClassModel m = classes.apply(internal);
        models.put(internal, m);
        if (m != null && known.add(internal)) {
            for (MethodModel method : m.methods()) {
                int f = method.flags().flagsMask();
                if ((f & (ClassFile.ACC_STATIC | ClassFile.ACC_ABSTRACT)) != 0) continue;
                String nd = method.methodName().stringValue() + method.methodType().stringValue();
                if (nd.startsWith("<")) continue;
                overrides.computeIfAbsent(nd, k -> new ArrayList<>()).add(internal + "." + nd);
            }
            m.superclass().ifPresent(s -> know(s.asInternalName()));
            for (var i : m.interfaces()) know(i.asInternalName());
        }
        return m;
    }

    /**
     * Every entry's verdict. Iterates to a fixed point over {@link #instantiated} (and the classes
     * the analysis knows of): the library callback rule and the pruned tests depend on which
     * classes any entry may instantiate, and widening it can only close more entries. The entries
     * the {@link Graph} finds something for are then walked one by one, for the reason and a path.
     */
    public List<Verdict> evaluateAll(List<Entry> entries) {
        if (off) return entries.stream().map(this::evaluate).toList();
        Graph graph;
        while (true) {
            int before = instantiated.size(), classes = known.size();
            graph = new Graph();
            for (Entry e : entries) graph.root(e);
            graph.expand();
            if (instantiated.size() == before && known.size() == classes) break;
        }
        List<Verdict> out = new ArrayList<>();
        for (Entry e : entries) {
            String aborts = declaring(e);
            boolean walk = aborts == null || stub.test(aborts) || e.key().equals(EXPLAIN) || CHECK;
            int methods = graph.open(e);
            Verdict v = methods < 0 || walk ? evaluate(e) : new Verdict(e, true, null, List.of(), methods, Set.of(), Map.of());
            if (CHECK && aborts != null && !stub.test(aborts) && (v.open() != methods >= 0 || v.open() && v.methods() != methods)) {
                throw new IllegalStateException("the walk of " + e.key() + " says " + v + ", the graph " + methods);
            }
            out.add(v);
        }
        return out;
    }

    /** Walk every entry by itself as well and require the same answer (tests: {@code decaf.island.checkReach}). */
    private static final boolean CHECK = Boolean.getBoolean("decaf.island.checkReach");

    /** One entry's verdict under the current {@link #instantiated} set. */
    public Verdict evaluate(Entry entry) {
        if (off) return new Verdict(entry, true, null, List.of(), 0, Set.of(), Map.of());
        String root = "entry " + entry.key();
        String aborts = declaring(entry);
        if (aborts != null && stub.test(aborts)) {
            String why = "is a member of " + aborts + ", which aborts in the island";
            return new Verdict(entry, false, why, List.of(root), 0, Set.of(why), Map.of());
        }
        Walk w = new Walk(entry.key());
        switch (entry.kind()) {
            case STATIC, CONSTRUCTOR -> {
                w.initialize(entry.owner(), root);
                w.add(resolve(entry.owner(), entry.name(), entry.desc()), root);
            }
            case VIRTUAL -> {
                w.add(resolve(entry.owner(), entry.name(), entry.desc()), root);
                w.virtual(entry.name() + entry.desc(), root);
            }
            case STATIC_FIELD -> w.initialize(entry.owner(), root);
        }
        w.returnsBox = answersBox(entry);
        if (entry.kind() != Kind.STATIC_FIELD && know(entry.owner()) == null) {
            return new Verdict(entry, false, "no island class " + entry.owner(), List.of(root), 0, Set.of("no island class " + entry.owner()), Map.of());
        }
        String why = w.run();
        Map<String, List<String>> paths = new TreeMap<>();
        if (entry.key().equals(EXPLAIN)) for (String h : w.hits) paths.put(h, w.path(h));
        return new Verdict(entry, why == null, why, why == null ? List.of() : w.path(), w.done.size(), w.hits, paths);
    }

    /** The island-defined class whose member {@code entry} is, or null when there is none. */
    private String declaring(Entry entry) {
        if (know(entry.owner()) == null) return null;
        String m = entry.kind() == Kind.STATIC_FIELD ? null : resolve(entry.owner(), entry.name(), entry.desc());
        return m == null ? entry.owner() : m.substring(0, m.indexOf('.'));
    }

    /** Catch types that take a {@code NoClassDefFoundError}. */
    private static final Set<String> LINKAGE_CATCHES = Set.of("java/lang/Throwable", "java/lang/Error",
            "java/lang/LinkageError", "java/lang/NoClassDefFoundError", "java/lang/IncompatibleClassChangeError",
            "java/lang/NoSuchMethodError");
    /** The one a missing field raises: only javac's enum switch maps catch it, one per constant. */
    private static final String NO_FIELD = "java/lang/NoSuchFieldError";

    /**
     * What a method's live handlers may do with the JVM's {@code NoClassDefFoundError}: {@code swallow}
     * it (take it and possibly return), {@code replace} it (take it and only throw), or {@code resume}
     * (take an exception, not that error, and possibly return, so a replacement could end there).
     * Each names the caught type, or is null.
     */
    private record Handlers(String swallow, String replace, String resume) {}

    private static final Handlers NO_HANDLERS = new Handlers(null, null, null);

    private Handlers handlers(CodeModel code, List<java.lang.classfile.CodeElement> elements, boolean[] live) {
        if (code.exceptionHandlers().isEmpty()) return NO_HANDLERS;
        Map<java.lang.classfile.Label, Integer> at = new HashMap<>();
        for (int i = 0; i < elements.size(); i++) if (elements.get(i) instanceof java.lang.classfile.instruction.LabelTarget t) at.put(t.label(), i);
        String swallow = null, replace = null, resume = null;
        for (var h : code.exceptionHandlers()) {
            int handler = at.get(h.handler());
            if (!live[handler]) continue;
            String type = h.catchType().map(t -> t.asInternalName()).orElse(null);
            boolean returns = mayReturn(elements, at, handler);
            if ((type == null || LINKAGE_CATCHES.contains(type)) && onlyAccessors(elements, live, at.get(h.tryStart()), at.get(h.tryEnd()))) continue;
            if (type == null) {
                // A finally or a monitor exit: rethrows what it caught, unless it can return.
                if (returns) swallow = "everything";
            } else if (type.equals(NO_FIELD)) {
                if (returns && !switchMap(elements, live, at.get(h.tryStart()), at.get(h.tryEnd()))) swallow = type;
            } else if (LINKAGE_CATCHES.contains(type)) {
                if (returns) swallow = type;
                else replace = type;
            } else if (returns) {
                resume = type;
            }
        }
        return new Handlers(swallow, replace, resume);
    }

    /**
     * Whether no instruction from {@code start} to {@code end} can reach a class's initializer or a
     * stub's body: javac covers a record pattern's component reads alone ({@code StringTag(var s)}
     * calls {@code s()}, whose body reads the field) with a {@code catch (Throwable)}. Anything but
     * plain stack code and such a read counts as one that can.
     */
    private boolean onlyAccessors(List<java.lang.classfile.CodeElement> elements, boolean[] live, int start, int end) {
        for (int i = start; i < end; i++) {
            if (!live[i] || !(elements.get(i) instanceof java.lang.classfile.Instruction e)) continue;
            switch (e) {
                case java.lang.classfile.instruction.LoadInstruction l -> { }
                case java.lang.classfile.instruction.StoreInstruction st -> { }
                case java.lang.classfile.instruction.StackInstruction st -> { }
                case java.lang.classfile.instruction.NopInstruction n -> { }
                case java.lang.classfile.instruction.BranchInstruction b -> { }
                case InvokeInstruction call when call.opcode() == Opcode.INVOKEVIRTUAL && accessor(call) -> { }
                default -> { return false; }
            }
        }
        return true;
    }

    /**
     * Whether the code from {@code start} to {@code end} is a switch map's {@code
     * $SwitchMap[E.A.ordinal()] = n}, for an enum the island has the real fields of: no other
     * missing field can end in its handler.
     */
    private boolean switchMap(List<java.lang.classfile.CodeElement> elements, boolean[] live, int start, int end) {
        for (int i = start; i < end; i++) {
            if (!live[i] || !(elements.get(i) instanceof java.lang.classfile.Instruction e)) continue;
            switch (e) {
                case ConstantInstruction c when !(c.constantValue() instanceof ClassDesc) -> { }
                case java.lang.classfile.instruction.ArrayStoreInstruction a -> { }
                case InvokeInstruction call when call.name().equalsString("ordinal") && call.type().equalsString("()I") -> { }
                case FieldInstruction f -> {
                    ClassModel owner = know(f.owner().asInternalName());
                    if (owner != null && owner.fields().stream().noneMatch(x -> x.fieldName().equalsString(f.name().stringValue()))) return false;
                }
                default -> { return false; }
            }
        }
        return true;
    }

    /**
     * Whether {@code call} runs exactly {@code return this.field} of a final island-defined class,
     * or nothing: a stub's constructors abort, so a call on one has no receiver to run on.
     */
    private boolean accessor(InvokeInstruction call) {
        String owner = call.owner().asInternalName();
        ClassModel m = know(owner);
        if (m != null && stub.test(owner)) return true;
        if (m == null || (m.flags().flagsMask() & ClassFile.ACC_FINAL) == 0) return false;
        MethodModel body = method(m, call.name().stringValue() + call.type().stringValue());
        if (body == null || body.code().isEmpty()) return false;
        List<java.lang.classfile.Instruction> code = new ArrayList<>();
        for (var e : body.code().get()) if (e instanceof java.lang.classfile.Instruction i) code.add(i);
        return code.size() == 3 && code.get(0).opcode() == Opcode.ALOAD_0 && code.get(1).opcode() == Opcode.GETFIELD
                && code.get(2) instanceof java.lang.classfile.instruction.ReturnInstruction;
    }

    /** Whether a return is reachable from element {@code from} (the handlers it may throw into aside). */
    private static boolean mayReturn(List<java.lang.classfile.CodeElement> elements, Map<java.lang.classfile.Label, Integer> at, int from) {
        ArrayDeque<Integer> work = new ArrayDeque<>(List.of(from));
        Set<Integer> seen = new java.util.HashSet<>();
        while (!work.isEmpty()) {
            int i = work.poll();
            if (i >= elements.size() || !seen.add(i)) continue;
            var e = elements.get(i);
            if (e instanceof java.lang.classfile.instruction.ReturnInstruction) return true;
            if (e instanceof java.lang.classfile.instruction.ThrowInstruction) continue;
            if (e instanceof java.lang.classfile.instruction.BranchInstruction b) {
                work.add(at.get(b.target()));
                if (b.opcode() == Opcode.GOTO || b.opcode() == Opcode.GOTO_W) continue;
            } else if (e instanceof java.lang.classfile.instruction.TableSwitchInstruction t) {
                for (var c : t.cases()) work.add(at.get(c.target()));
                work.add(at.get(t.defaultTarget()));
                continue;
            } else if (e instanceof java.lang.classfile.instruction.LookupSwitchInstruction l) {
                for (var c : l.cases()) work.add(at.get(c.target()));
                work.add(at.get(l.defaultTarget()));
                continue;
            }
            work.add(i + 1);
        }
        return false;
    }

    /** Whether method {@code key} is a mod's: of a mod class, or merged into an island class by Mixin. */
    private boolean modMethod(String key) {
        int dot = key.indexOf('.');
        String owner = key.substring(0, dot);
        if (isMod.test(owner)) return true;
        ClassModel m = know(owner);
        MethodModel body = m == null ? null : method(m, key.substring(dot + 1));
        return body != null && EdgeScan.mergedFrom(body) != null;
    }

    /** The class that declares {@code name+desc} for a call through {@code owner}, walking superclasses, or null. */
    private String resolve(String owner, String name, String desc) {
        for (String c = owner; c != null; ) {
            ClassModel m = know(c);
            if (m == null) return null;
            for (MethodModel method : m.methods()) {
                if (method.methodName().equalsString(name) && method.methodType().equalsString(desc)) return c + "." + name + desc;
            }
            c = m.superclass().map(s -> s.asInternalName()).orElse(null);
        }
        return null;
    }

    /**
     * What a call through {@code owner} resolves to: {@link #resolve}'s method, or with none in
     * the superclasses, every body an island-defined superinterface gives it ({@code X.super.foo()}
     * and an inherited default; the JVM takes the most specific one).
     */
    private List<String> targets(String owner, String name, String desc) {
        String found = resolve(owner, name, desc);
        if (found != null) return List.of(found);
        List<String> out = new ArrayList<>();
        ArrayDeque<String> work = new ArrayDeque<>();
        for (String c = owner; c != null; c = superOf(know(c))) {
            if (know(c) == null) break;
            for (var i : know(c).interfaces()) work.add(i.asInternalName());
        }
        Set<String> seen = new java.util.HashSet<>();
        while (!work.isEmpty()) {
            String i = work.poll();
            ClassModel m = know(i);
            if (m == null || !seen.add(i)) continue;
            MethodModel body = method(m, name + desc);
            if (body != null && body.code().isPresent()) out.add(i + "." + name + desc);
            for (var up : m.interfaces()) work.add(up.asInternalName());
        }
        return out;
    }

    /**
     * Which elements of a method's code can execute, given which classes can be instantiated
     * (I2). Control flow from the first instruction, with one fact used: {@code instanceof X}
     * straight before {@code ifeq}/{@code ifne} is false when no instantiable class is a subtype
     * of an island-defined class {@code X}, so the branch it guards is dead. That is how a Mixin
     * handler such as creativecore's {@code ShapesMixin.joinUnoptimized} ("return unless an
     * operand is a {@code BoxesVoxelShape}") leaves the reach when the island never makes one.
     * Interfaces are never pruned (a lambda or a proxy may implement one), nor library types.
     * An exception handler is live when any instruction it covers is.
     *
     * <p>Sound at {@link #evaluateAll}'s fixed point: take the first object an island call could
     * create of a class outside {@link #instantiated}. Every object before it has a class in the
     * set (island objects), is a converted value ({@code converted}, seeded) or a library object
     * (no subtype of an island class), so every pruned test really was false, the {@code new}
     * that made it was live, and its class is in the set.
     *
     * <p>{@code pruned} receives every class whose test it decided: the answer holds until one of
     * them can have an instance.
     */
    private boolean[] live(CodeModel code, List<java.lang.classfile.CodeElement> elements, Set<String> pruned) {
        int n = elements.size();
        Map<java.lang.classfile.Label, Integer> at = new HashMap<>();
        for (int i = 0; i < n; i++) if (elements.get(i) instanceof java.lang.classfile.instruction.LabelTarget t) at.put(t.label(), i);
        boolean[] live = new boolean[n];
        ArrayDeque<Integer> work = new ArrayDeque<>();
        work.add(0);
        boolean grew = true;
        while (grew) {
            while (!work.isEmpty()) {
                int i = work.poll();
                if (i >= n || live[i]) continue;
                live[i] = true;
                var e = elements.get(i);
                if (e instanceof java.lang.classfile.instruction.BranchInstruction b) {
                    work.add(at.get(b.target()));
                    if (b.opcode() != Opcode.GOTO && b.opcode() != Opcode.GOTO_W) work.add(i + 1);
                } else if (e instanceof java.lang.classfile.instruction.TableSwitchInstruction t) {
                    work.add(at.get(t.defaultTarget()));
                    t.cases().forEach(c -> work.add(at.get(c.target())));
                } else if (e instanceof java.lang.classfile.instruction.LookupSwitchInstruction l) {
                    work.add(at.get(l.defaultTarget()));
                    l.cases().forEach(c -> work.add(at.get(c.target())));
                } else if (e instanceof java.lang.classfile.instruction.ReturnInstruction
                        || e instanceof java.lang.classfile.instruction.ThrowInstruction) {
                    // no successor
                } else if (e instanceof java.lang.classfile.instruction.TypeCheckInstruction tc && tc.opcode() == Opcode.INSTANCEOF
                        && neverInstance(tc.type().asInternalName())) {
                    int next = i + 1;
                    while (next < n && !(elements.get(next) instanceof java.lang.classfile.Instruction)) next++;
                    if (next < n && elements.get(next) instanceof java.lang.classfile.instruction.BranchInstruction b
                            && (b.opcode() == Opcode.IFEQ || b.opcode() == Opcode.IFNE)) {
                        pruned.add(tc.type().asInternalName());
                        for (int k = i + 1; k <= next; k++) live[k] = true; // pseudo-elements and the branch
                        // false: ifeq always jumps, ifne never does.
                        work.add(b.opcode() == Opcode.IFEQ ? at.get(b.target()) : next + 1);
                    } else {
                        work.add(i + 1);
                    }
                } else {
                    work.add(i + 1);
                }
            }
            grew = false;
            for (var h : code.exceptionHandlers()) {
                int start = at.get(h.tryStart()), end = at.get(h.tryEnd()), handler = at.get(h.handler());
                if (live[handler]) continue;
                for (int k = start; k < end; k++) {
                    if (live[k]) {
                        work.add(handler);
                        grew = true;
                        break;
                    }
                }
            }
        }
        return live;
    }

    /** Adds {@code c} to {@link #instantiated}; whether it is new. */
    private boolean addInstantiated(String c) {
        if (!instantiated.add(c)) return false;
        for (String s = c; s != null && instanceOf.add(s); s = superOf(know(s))) { }
        return true;
    }

    /** Whether no instantiable class can be an instance of island-defined, non-interface {@code x}. */
    private boolean neverInstance(String x) {
        if (x.startsWith("[")) return false;
        ClassModel m = know(x);
        if (m == null || (m.flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0) return false;
        return !instanceOf.contains(x);
    }

    /**
     * Whether an instance method declared in {@code owner} can be the target of a virtual call
     * (rapid type analysis, I2): some instantiable class is {@code owner} or extends it. A default
     * method of an interface always can (a lambda or a proxy may implement the interface). Sound
     * at {@link #evaluateAll}'s fixed point by {@link #live}'s argument: a receiver's class is
     * always instantiable.
     */
    private boolean dispatchable(String owner) {
        ClassModel m = know(owner);
        if (m == null || (m.flags().flagsMask() & ClassFile.ACC_INTERFACE) != 0) return true;
        return instanceOf.contains(owner);
    }

    /** Each parsed class's methods by name and descriptor (lookups are the walk's hottest path). */
    private static final Map<ClassModel, Map<String, MethodModel>> METHODS = java.util.Collections.synchronizedMap(new java.util.WeakHashMap<>());

    private static MethodModel method(ClassModel model, String nameAndDesc) {
        return METHODS.computeIfAbsent(model, m -> {
            Map<String, MethodModel> out = new HashMap<>();
            for (MethodModel method : m.methods()) out.putIfAbsent(method.methodName().stringValue() + method.methodType().stringValue(), method);
            return out;
        }).get(nameAndDesc);
    }

    /**
     * Whether static method {@code nameAndDesc} of {@code model} does nothing with its last
     * parameter, an array, but stream its elements into a reduction, as 26.3's varargs
     * {@code Shapes.or} does ({@code Arrays.stream(rest).reduce(first, Shapes::or)}): every load of
     * it goes straight into {@code Arrays.stream}, and only plain loads and lambdas stand between
     * that and {@code Stream.reduce}. The host hands such an entry a copy of the mod's array
     * ({@code IslandCalls}); a Mixin that keeps the array, writes to it or passes it on (an
     * injector with the target's arguments, a {@code @ModifyVariable}) would act on the copy, and
     * the call must count.
     */
    static boolean onlyReducesArray(ClassModel model, String nameAndDesc) {
        MethodModel m = method(model, nameAndDesc);
        if (m == null || m.code().isEmpty() || (m.flags().flagsMask() & ClassFile.ACC_STATIC) == 0) return false;
        List<ClassDesc> params = m.methodTypeSymbol().parameterList();
        if (params.isEmpty() || !params.getLast().isArray()) return false;
        int slot = 0;
        for (ClassDesc p : params.subList(0, params.size() - 1)) slot += java.lang.classfile.TypeKind.from(p).slotSize();
        List<java.lang.classfile.Instruction> code = new ArrayList<>();
        for (var e : m.code().get()) if (e instanceof java.lang.classfile.Instruction i) code.add(i);
        for (int i = 0; i < code.size(); i++) {
            var e = code.get(i);
            if (e instanceof java.lang.classfile.instruction.StoreInstruction st && st.slot() == slot) return false;
            if (!(e instanceof java.lang.classfile.instruction.LoadInstruction l) || l.slot() != slot) continue;
            if (i + 1 >= code.size() || !calls(code.get(i + 1), "java/util/Arrays", "stream", "([Ljava/lang/Object;)Ljava/util/stream/Stream;")) return false;
            int k = i + 2;
            while (k < code.size() && (code.get(k) instanceof java.lang.classfile.instruction.LoadInstruction n && n.slot() != slot
                    || code.get(k) instanceof InvokeDynamicInstruction)) k++;
            if (k >= code.size() || !calls(code.get(k), "java/util/stream/Stream", "reduce",
                    "(Ljava/lang/Object;Ljava/util/function/BinaryOperator;)Ljava/lang/Object;")) return false;
        }
        return true;
    }

    private static boolean calls(java.lang.classfile.Instruction e, String owner, String name, String desc) {
        return e instanceof InvokeInstruction c && c.owner().asInternalName().equals(owner) && c.name().equalsString(name)
                && c.type().equalsString(desc);
    }

    /** What code outside the island may call back: every outside-supertype override of every instantiable class. */
    private Set<String> callbacks() {
        Set<String> out = new LinkedHashSet<>();
        for (String c : new ArrayList<>(instantiated)) {
            if (know(c) == null) continue;
            Set<String> overridable = outsideOverridable(c);
            // Inherited bodies from island superclasses run for this object too.
            for (String s = c; s != null && know(s) != null; s = superOf(know(s))) {
                for (MethodModel method : know(s).methods()) {
                    String nd = method.methodName().stringValue() + method.methodType().stringValue();
                    if (overridable.contains("*") ? !nd.startsWith("<") && (method.flags().flagsMask() & ClassFile.ACC_STATIC) == 0
                            : overridable.contains(nd)) {
                        out.add(s + "." + nd);
                    }
                }
            }
        }
        return out;
    }

    /**
     * The reach of every entry at once: one node per method, per virtual call site (a name and
     * descriptor), per class initialization, and one for the library callbacks, each expanded
     * once by the rules {@link Walk} follows. The reaches of two entries are mostly the same
     * thousand methods, so walking each entry by itself costs hundreds of times this. An entry is
     * open exactly when its walk would find nothing: no node it reaches forbids anything, and no
     * pair of facts it reaches does ({@code Walk.run}'s last rules).
     */
    private final class Graph {
        private static final int FORBIDS = 1, REPLACES = 2, RESUMES = 4, STORES_BOX = 8;
        private final Map<String, Integer> ids = new HashMap<>();
        private final List<String> nodes = new ArrayList<>();
        private int[][] next = new int[1024][];
        private int[] flags = new int[1024];
        private int expanded;
        private final Map<Entry, int[]> roots = new HashMap<>();

        /** The node {@code kind} ({@code M}ethod, {@code V}irtual, {@code I}nitialize, {@code C}allbacks) of {@code name}. */
        private int node(char kind, String name) {
            return ids.computeIfAbsent(kind + name, k -> {
                nodes.add(k);
                return nodes.size() - 1;
            });
        }

        /** Adds what {@link #evaluate} starts {@code e}'s walk from. */
        void root(Entry e) {
            List<Integer> out = new ArrayList<>();
            String nd = e.name() + e.desc();
            if (e.kind() != Kind.VIRTUAL) out.add(node('I', e.owner()));
            if (e.kind() != Kind.STATIC_FIELD) {
                String m = resolve(e.owner(), e.name(), e.desc());
                if (m != null) out.add(node('M', m));
            }
            if (e.kind() == Kind.VIRTUAL) out.add(node('V', nd));
            roots.put(e, ints(out));
        }

        /** Expands every node reached so far. */
        void expand() {
            for (; expanded < nodes.size(); expanded++) {
                if (expanded == next.length) {
                    next = java.util.Arrays.copyOf(next, 2 * expanded);
                    flags = java.util.Arrays.copyOf(flags, 2 * expanded);
                }
                List<Integer> out = new ArrayList<>();
                String name = nodes.get(expanded).substring(1);
                switch (nodes.get(expanded).charAt(0)) {
                    case 'M' -> method(name, out);
                    case 'V' -> {
                        for (String m : overrides.getOrDefault(name, List.of())) {
                            if (dispatchable(m.substring(0, m.indexOf('.')))) out.add(node('M', m));
                        }
                    }
                    case 'I' -> {
                        ClassModel m = know(name);
                        if (m == null) break;
                        if (EntryReach.method(m, "<clinit>()V") != null) out.add(node('M', name + ".<clinit>()V"));
                        m.superclass().ifPresent(s -> out.add(node('I', s.asInternalName())));
                        for (var i : m.interfaces()) out.add(node('I', i.asInternalName()));
                    }
                    default -> { for (String m : callbacks()) out.add(node('M', m)); }
                }
                next[expanded] = ints(out);
            }
        }

        private void method(String key, List<Integer> out) {
            int dot = key.indexOf('.');
            ClassModel model = know(key.substring(0, dot));
            MethodModel m = model == null ? null : EntryReach.method(model, key.substring(dot + 1));
            if (m == null || m.code().isEmpty()) return;
            for (Op op : summary(key, m.code().get()).ops) {
                switch (op.kind()) {
                    case FORBID -> flags[expanded] |= FORBIDS;
                    case ADD -> out.add(node('M', op.a()));
                    case VIRTUAL -> out.add(node('V', op.a()));
                    case INITIALIZE -> out.add(node('I', op.a()));
                    case INSTANTIATE -> { if (addInstantiated(op.a())) instantiatedBy.put(op.a(), op.b()); }
                    case CALLBACKS -> out.add(node('C', ""));
                    case REPLACES -> flags[expanded] |= REPLACES;
                    case RESUMES -> flags[expanded] |= RESUMES;
                    case STORED_BOX -> flags[expanded] |= STORES_BOX;
                }
            }
        }

        private int[] stamp = new int[0];
        private int stamps;

        /** How many methods {@code e} reaches when nothing it reaches closes it, else -1. */
        int open(Entry e) {
            if (stamp.length < nodes.size()) stamp = new int[nodes.size()];
            int mark = ++stamps, found = 0, methods = 0;
            int[] queue = new int[nodes.size()];
            int tail = 0;
            for (int r : roots.get(e)) if (stamp[r] != mark) { stamp[r] = mark; queue[tail++] = r; }
            for (int head = 0; head < tail; head++) {
                int at = queue[head];
                found |= flags[at];
                if (nodes.get(at).charAt(0) == 'M') methods++;
                for (int n : next[at]) if (stamp[n] != mark) { stamp[n] = mark; queue[tail++] = n; }
            }
            boolean closed = (found & FORBIDS) != 0 || (found & (REPLACES | RESUMES)) == (REPLACES | RESUMES)
                    || (found & STORES_BOX) != 0 && answersBox(e);
            return closed ? -1 : methods;
        }

        private static int[] ints(List<Integer> list) {
            return list.stream().distinct().mapToInt(Integer::intValue).toArray();
        }
    }

    private static boolean answersBox(Entry entry) {
        return entry.kind() != Kind.STATIC_FIELD ? entry.desc().endsWith(")" + BOX) : entry.desc().equals(BOX);
    }

    /** One entry's walk. */
    private final class Walk {
        final String entryKey;

        Walk(String entryKey) {
            this.entryKey = entryKey;
        }

        final Map<String, String> via = new LinkedHashMap<>();
        final ArrayDeque<String> work = new ArrayDeque<>();
        final Set<String> done = new TreeSet<>();
        final Set<String> initialized = new TreeSet<>();
        final Set<String> virtualSites = new TreeSet<>();
        boolean libraryCallbacks;
        /** The first handler that replaces a linkage error, and the first that could end its replacement. */
        Op replaces, resumes;
        /** The first read of a stored {@code AABB}, and whether the entry answers one. */
        Op storedBox;
        boolean returnsBox;
        /** The first forbidden access, the one {@link #path} explains. */
        String hit;
        /**
         * Every forbidden access in the reach. The walk goes on past the first (never into what a
         * forbidden access would reach), so a report can say everything that stands in the way.
         */
        final Set<String> hits = new TreeSet<>();

        void add(String method, String from) {
            if (method == null || via.containsKey(method)) return;
            via.put(method, from);
            work.add(method);
        }

        void virtual(String nameAndDesc, String from) {
            if (!virtualSites.add(nameAndDesc)) return;
            for (String m : overrides.getOrDefault(nameAndDesc, List.of())) {
                if (dispatchable(m.substring(0, m.indexOf('.')))) add(m, from);
            }
        }

        void initialize(String internal, String from) {
            if (internal == null || !initialized.add(internal)) return;
            ClassModel m = know(internal);
            if (m == null) return;
            if (method(m, "<clinit>()V") != null) add(internal + ".<clinit>()V", from);
            m.superclass().ifPresent(s -> initialize(s.asInternalName(), from));
            for (var i : m.interfaces()) initialize(i.asInternalName(), from);
        }

        /** Runs the walk; returns why the entry is closed, or null when it is open. */
        String run() {
            String last = "entry";
            while (true) {
                while (!work.isEmpty()) {
                    String key = work.poll();
                    if (!done.add(key)) continue;
                    int dot = key.indexOf('.');
                    String owner = key.substring(0, dot);
                    ClassModel model = know(owner);
                    MethodModel m = model == null ? null : method(model, key.substring(dot + 1));
                    if (m == null || m.code().isEmpty()) continue;
                    last = key;
                    scan(key, m.code().get());
                }
                // Once anything hands a reference to code outside the island, add the callbacks
                // that code may make, then walk what they reach.
                if (!libraryCallbacks || callbacksAdded) break;
                addCallbacks(last);
            }
            if (returnsBox && storedBox != null) {
                forbid("may answer an AABB it stored (" + storedBox.a() + "), which the host copies: == would differ", storedBox.b());
            }
            if (replaces != null && resumes != null) {
                forbid("replaces a caught " + replaces.a() + " in " + replaces.b() + " while " + resumes.b() + " catches "
                        + resumes.a() + " and may go on, which could hide an island abort", replaces.b());
            }
            return hit;
        }

        /** Once a library may call back: every outside-supertype override of every instantiable class. */
        private boolean callbacksAdded;
        void addCallbacks(String from) {
            if (callbacksAdded) return;
            callbacksAdded = true;
            for (String m : callbacks()) add(m, "library callback (from " + from + ")");
        }

        /** Walks one method: replays its {@link Summary}. */
        void scan(String key, CodeModel code) {
            for (Op op : summary(key, code).ops) {
                switch (op.kind()) {
                    case FORBID -> forbid(op.a(), op.b());
                    case ADD -> add(op.a(), op.b());
                    case VIRTUAL -> virtual(op.a(), op.b());
                    case INITIALIZE -> initialize(op.a(), op.b());
                    case INSTANTIATE -> instantiate(op.a(), op.b());
                    case CALLBACKS -> libraryCallbacks = true;
                    case REPLACES -> { if (replaces == null) replaces = op; }
                    case RESUMES -> { if (resumes == null) resumes = op; }
                    case STORED_BOX -> { if (storedBox == null) storedBox = op; }
                }
            }
        }

        void instantiate(String c, String where) {
            if (addInstantiated(c)) instantiatedBy.put(c, entryKey + " at " + where);
        }

        void forbid(String why, String from) {
            if (hit == null) hit = why;
            via.putIfAbsent("!" + why, from);
            hits.add(why);
        }

        List<String> path() {
            return path(hit);
        }

        /** One reach path from the entry to forbidden access {@code why}. */
        List<String> path(String why) {
            List<String> out = new ArrayList<>();
            String at = "!" + why;
            while (at != null && out.size() < 64) {
                out.add(0, at);
                String next = via.get(at);
                if (next == null || next.startsWith("entry ")) {
                    if (next != null) out.add(0, next);
                    break;
                }
                // "x (lambda)" style annotations: strip back to the method key.
                int sp = next.indexOf(' ');
                at = sp > 0 && !next.startsWith("library") ? next.substring(0, sp) : next;
                if (out.contains(at)) break;
            }
            return out;
        }
    }

    /** What walking one method does, recorded once and replayed into each entry's walk. */
    private interface Sink {
        void forbid(String why, String from);
        void add(String method, String from);
        void virtual(String nameAndDesc, String from);
        void initialize(String internal, String from);
        void instantiate(String internal, String where);
        void libraryCallbacks();
        void replaces(String type, String method);
        void resumes(String type, String method);
        void storedBox(String where, String method);
    }

    private enum OpKind { FORBID, ADD, VIRTUAL, INITIALIZE, INSTANTIATE, CALLBACKS, REPLACES, RESUMES, STORED_BOX }

    private record Op(OpKind kind, String a, String b) {}

    /** One method's recorded walk. */
    private static final class Summary implements Sink {
        final List<Op> ops = new ArrayList<>();
        /** The classes {@link #live} took to have no instance: the record holds while that is so. */
        final Set<String> pruned = new TreeSet<>();
        @Override public void forbid(String why, String from) { ops.add(new Op(OpKind.FORBID, why, from)); }
        @Override public void add(String method, String from) { if (method != null) ops.add(new Op(OpKind.ADD, method, from)); }
        @Override public void virtual(String nameAndDesc, String from) { ops.add(new Op(OpKind.VIRTUAL, nameAndDesc, from)); }
        @Override public void initialize(String internal, String from) { if (internal != null) ops.add(new Op(OpKind.INITIALIZE, internal, from)); }
        @Override public void instantiate(String internal, String where) { ops.add(new Op(OpKind.INSTANTIATE, internal, where)); }
        @Override public void libraryCallbacks() { ops.add(new Op(OpKind.CALLBACKS, null, null)); }
        @Override public void replaces(String type, String method) { ops.add(new Op(OpKind.REPLACES, type, method)); }
        @Override public void resumes(String type, String method) { ops.add(new Op(OpKind.RESUMES, type, method)); }
        @Override public void storedBox(String where, String method) { ops.add(new Op(OpKind.STORED_BOX, where, method)); }
    }

    /** Method summaries by method key. */
    private final Map<String, Summary> summaries = new HashMap<>();

    /**
     * Method {@code key}'s recorded walk, made once and again only when a class it was pruned by can
     * have an instance after all: its live code and nothing else depends on {@link #instantiated}.
     */
    private Summary summary(String key, CodeModel code) {
        Summary r = summaries.get(key);
        if (r != null && java.util.Collections.disjoint(r.pruned, instanceOf)) return r;
        r = new Summary();
        record(key, code, r);
        summaries.put(key, r);
        return r;
    }

    /** Records what walking method {@code key}'s live code does. */
    private void record(String key, CodeModel code, Summary s) {
        List<java.lang.classfile.CodeElement> elements = code.elementList();
        boolean[] live = live(code, elements, s.pruned);
        Handlers handlers = handlers(code, elements, live);
        if (handlers.swallow() != null) s.forbid("catches " + handlers.swallow() + " and may go on, which could hide an island abort", key);
        if (handlers.replace() != null) s.replaces(handlers.replace(), key);
        if (handlers.resume() != null) s.resumes(handlers.resume(), key);
        for (int at = 0; at < elements.size(); at++) {
            if (!live[at]) continue;
            var e = elements.get(at);
            // Effects and reflection (EdgeScan's list, with the I1 review's P2-4(c)): the
            // island's mod classes run unsandboxed (no H6 rewrites), so an open entry may make none.
            String effect = effects.of(key, e);
            if (effect != null) {
                s.forbid(effect, key);
                continue;
            }
            // A box read back from a field, or by mod code out of a collection: the host makes a new value of
            // every AABB an entry answers, which is right for one the call just built only.
            if (e instanceof FieldInstruction f && (f.opcode() == Opcode.GETFIELD || f.opcode() == Opcode.GETSTATIC)
                    && f.type().equalsString(BOX)) {
                s.storedBox(f.owner().asInternalName() + "." + f.name().stringValue(), key);
            } else if (e instanceof java.lang.classfile.instruction.TypeCheckInstruction t && t.opcode() == Opcode.CHECKCAST
                    && modMethod(key) && BOX.equals("L" + t.type().asInternalName() + ";")) {
                s.storedBox("a cast to it", key);
            }
            if (e instanceof FieldInstruction f && (f.opcode() == Opcode.GETSTATIC || f.opcode() == Opcode.PUTSTATIC)
                    && isMod.test(f.owner().asInternalName())) {
                String why = modStatic(f);
                if (why != null) {
                    s.forbid(why, key);
                    continue;
                }
            }
            if (e instanceof InvokeInstruction call) {
                String owner = call.owner().asInternalName();
                String name = call.name().stringValue();
                String desc = call.type().stringValue();
                if (forbidden(s, owner, name, key)) continue;
                Opcode op = call.opcode();
                if (know(owner) == null) {
                    if (!owner.startsWith("[") && (op != Opcode.INVOKESTATIC || hasReference(desc))) s.libraryCallbacks();
                    if (op == Opcode.INVOKEVIRTUAL || op == Opcode.INVOKEINTERFACE) s.virtual(name + desc, key);
                    continue;
                }
                switch (op) {
                    case INVOKESTATIC -> {
                        s.initialize(owner, key);
                        for (String t : targets(owner, name, desc)) s.add(t, key);
                    }
                    case INVOKESPECIAL -> { for (String t : targets(owner, name, desc)) s.add(t, key); }
                    default -> {
                        for (String t : targets(owner, name, desc)) s.add(t, key);
                        s.virtual(name + desc, key);
                    }
                }
            } else if (e instanceof FieldInstruction field) {
                String owner = field.owner().asInternalName();
                if (forbidden(s, owner, field.name().stringValue(), key)) continue;
                if (field.opcode() == Opcode.GETSTATIC || field.opcode() == Opcode.PUTSTATIC) s.initialize(owner, key);
            } else if (e instanceof NewObjectInstruction n) {
                String owner = n.className().asInternalName();
                if (know(owner) == null) {
                    if (outsideGame.test(owner)) {
                        s.forbid("constructs game class " + owner + " outside the island (a shim)", key);
                        continue;
                    }
                    continue;
                }
                s.instantiate(owner, key);
                s.initialize(owner, key);
            } else if (e instanceof ConstantInstruction c && c.constantValue() instanceof ClassDesc d) {
                String internal = internal(d);
                ClassModel m = internal == null ? null : know(internal);
                if (m != null) {
                    // Reflection may call anything on a class whose literal escapes, and make one.
                    if ((m.flags().flagsMask() & ClassFile.ACC_INTERFACE) == 0) s.instantiate(internal, key + " (ldc)");
                    for (MethodModel method : m.methods()) {
                        s.add(internal + "." + method.methodName().stringValue() + method.methodType().stringValue(), key + " (ldc " + internal + ")");
                    }
                    s.initialize(internal, key);
                }
            } else if (e instanceof ConstantInstruction c && (c.constantValue() instanceof java.lang.constant.MethodHandleDesc
                    || c.constantValue() instanceof java.lang.constant.DynamicConstantDesc<?> d
                            && !d.bootstrapMethod().equals(java.lang.constant.ConstantDescs.BSM_NULL_CONSTANT))) {
                // Resolving a dynamic constant runs its bootstrap, and a handle may be called by
                // anyone. (javac's nullConstant is only null.)
                s.forbid("loads a method handle or dynamic constant " + c.constantValue(), key);
            } else if (e instanceof InvokeDynamicInstruction indy) {
                boolean lambda = indy.bootstrapMethod().owner().descriptorString().equals("L" + LMF + ";");
                for (var arg : indy.bootstrapArgs()) {
                    if (arg instanceof DirectMethodHandleDesc handle) {
                        String owner = internal(handle.owner());
                        if (owner == null) continue;
                        if (forbidden(s, owner, handle.methodName(), key)) continue;
                        if (know(owner) != null) {
                            for (String t : targets(owner, handle.methodName(), handle.lookupDescriptor())) s.add(t, key + " (lambda)");
                            if (handle.kind() == DirectMethodHandleDesc.Kind.VIRTUAL || handle.kind() == DirectMethodHandleDesc.Kind.INTERFACE_VIRTUAL) {
                                s.virtual(handle.methodName() + handle.lookupDescriptor(), key);
                            }
                            if (handle.kind() == DirectMethodHandleDesc.Kind.STATIC || handle.kind() == DirectMethodHandleDesc.Kind.CONSTRUCTOR) {
                                s.initialize(owner, key);
                            }
                            if (handle.kind() == DirectMethodHandleDesc.Kind.CONSTRUCTOR) s.instantiate(owner, key + " (constructor handle)");
                        } else {
                            s.libraryCallbacks();
                        }
                    }
                }
                if (!lambda && know(internal(indy.bootstrapMethod().owner())) != null) {
                    s.add(resolve(internal(indy.bootstrapMethod().owner()), indy.bootstrapMethod().methodName(),
                            indy.bootstrapMethod().lookupDescriptor()), key + " (bootstrap)");
                }
                // The call site's operands go to the bootstrap's target: with no island bootstrap,
                // that is library code (string concatenation formats its operands).
                if (!lambda && hasReference(indy.typeSymbol().descriptorString())) s.libraryCallbacks();
            }
        }
    }

    boolean forbidden(Sink s, String owner, String name, String from) {
        Set<String> names = flagged.get(owner);
        if (names != null && (names.contains("*") || names.contains(name))) {
            s.forbid("uses " + owner + "." + name + ", which a selected Mixin may change", from);
            return true;
        }
        if (!owner.startsWith("[") && know(owner) == null && outsideGame.test(owner)) {
            s.forbid("uses " + owner + "." + name + " outside the island (a shim call from island code)", from);
            return true;
        }
        return false;
    }


    /**
     * Why a mod static access {@code f} reads state that may differ from the launch's, or null.
     *
     * <p>The island defines its own copy of every mod class it reaches, so each mod static exists
     * twice at run time: the island's and the launch's. Reading the island's copy gives the
     * launch's answer only when both copies hold the same value when read. The initializers run
     * the same bytes (the island's is in this entry's reach, so it makes no forbidden access); what
     * can differ is a later change, made by mod code outside the island to the launch's copy, or
     * by island code to the island's. So a static may be read only when nothing can change it or
     * anything it holds after its initializer:
     * <ul>
     *   <li>any static of a {@linkplain Confinement confined} class qualifies: the launch's copy
     *       never runs, so the island's is the real one;</li>
     *   <li>otherwise a final static of a primitive type qualifies: its value is all it holds;</li>
     *   <li>everything else does not: a non-final static (a toggle, a plugin's config), and any
     *       final reference, whatever it points to (an array, a list, a String).</li>
     * </ul>
     * Instance fields need no rule: every mod object the island holds was made by island code
     * (operands from outside never convert into mod objects), so its state is the island's own.
     */
    private final Map<String, java.util.Optional<String>> modStaticMemo = new HashMap<>();

    private String modStatic(FieldInstruction f) {
        String owner = f.owner().asInternalName();
        String name = f.name().stringValue();
        return modStaticMemo.computeIfAbsent(owner + "." + name, k -> java.util.Optional.ofNullable(modStatic(owner, name))).orElse(null);
    }

    private String modStatic(String owner, String name) {
        for (String c = owner; c != null && isMod.test(c); ) {
            ClassModel m = know(c);
            if (m == null) break;
            for (FieldModel field : m.fields()) {
                if (!field.fieldName().equalsString(name)) continue;
                // No copy of c runs outside the island: its statics are island state (Confinement).
                if (confined.test(c)) return null;
                boolean fin = (field.flags().flagsMask() & ClassFile.ACC_FINAL) != 0;
                if (!fin) return "mutable mod static " + owner + "." + name;
                ClassDesc t = field.fieldTypeSymbol();
                if (t.isPrimitive()) return null;
                // I2 round 2 dropped the read-only-array and immutable-type rules: on the 198 they
                // opened no entry that confinement does not (revert proofs), so a final reference
                // of an unconfined class never qualifies, however immutable it looks.
                return "final mod static of reference type " + owner + "." + name + " (" + t.descriptorString()
                        + ") in a class that is not confined";
            }
            c = superOf(m);
        }
        return "mod static " + owner + "." + name + " not found";
    }

    /**
     * Which methods of island-defined class {@code c} an outside supertype lets a library call
     * back: Object's three, or {@code *} when any supertype other than {@code Object} is outside.
     */
    private Set<String> outsideOverridable(String c) {
        Set<String> done = overridable.get(c);
        if (done != null) return done;
        Set<String> out = new TreeSet<>(OBJECT_CALLBACKS);
        ArrayDeque<String> todo = new ArrayDeque<>();
        todo.add(c);
        Set<String> seen = new TreeSet<>();
        while (!todo.isEmpty()) {
            String t = todo.poll();
            if (!seen.add(t)) continue;
            ClassModel m = know(t);
            if (m == null) {
                if (!t.equals(OBJECT)) out.add("*");
                continue;
            }
            m.superclass().ifPresent(s -> todo.add(s.asInternalName()));
            for (var i : m.interfaces()) todo.add(i.asInternalName());
        }
        overridable.put(c, out);
        return out;
    }

    private final Map<String, Set<String>> overridable = new HashMap<>();

    private static String superOf(ClassModel m) {
        return m == null ? null : m.superclass().map(s -> s.asInternalName()).orElse(null);
    }

    private static boolean hasReference(String desc) {
        MethodTypeDesc t = MethodTypeDesc.ofDescriptor(desc);
        for (ClassDesc p : t.parameterList()) if (!p.isPrimitive()) return true;
        return false;
    }

    private static String internal(ClassDesc d) {
        while (d.isArray()) d = d.componentType();
        if (!d.isClassOrInterface()) return null;
        String s = d.descriptorString();
        return s.substring(1, s.length() - 1);
    }

    /**
     * The entries a host call can name on {@code owners} (internal names): every non-private,
     * non-synthetic method and constructor each declares, every inherited island method under the
     * symbolic owner, and every non-private static field. Sorted by key.
     */
    public List<Entry> entriesOf(List<String> owners) {
        Map<String, Entry> out = new TreeMap<>();
        for (String owner : owners) {
            ClassModel m = know(owner);
            if (m == null) continue;
            for (String c = owner; c != null && know(c) != null; c = superOf(know(c))) {
                for (MethodModel method : know(c).methods()) {
                    int f = method.flags().flagsMask();
                    if ((f & (ClassFile.ACC_PRIVATE | ClassFile.ACC_SYNTHETIC)) != 0) continue;
                    String name = method.methodName().stringValue();
                    if (name.equals("<clinit>")) continue;
                    if (!c.equals(owner) && (name.equals("<init>") || (f & ClassFile.ACC_STATIC) != 0)) continue;
                    Kind kind = name.equals("<init>") ? Kind.CONSTRUCTOR : (f & ClassFile.ACC_STATIC) != 0 ? Kind.STATIC : Kind.VIRTUAL;
                    Entry e = new Entry(kind, owner, name, method.methodType().stringValue());
                    out.putIfAbsent(e.key(), e);
                }
            }
            for (FieldModel field : m.fields()) {
                int f = field.flags().flagsMask();
                if ((f & ClassFile.ACC_STATIC) == 0 || (f & ClassFile.ACC_PRIVATE) != 0) continue;
                Entry e = new Entry(Kind.STATIC_FIELD, owner, field.fieldName().stringValue(), field.fieldType().stringValue());
                out.putIfAbsent(e.key(), e);
            }
        }
        return new ArrayList<>(out.values());
    }

    /** Every class an island call may instantiate, with where it was first found (for the report). */
    public Map<String, String> instantiated() {
        Map<String, String> out = new TreeMap<>();
        for (String c : instantiated) out.put(c, instantiatedBy.getOrDefault(c, "converted from a host value"));
        return out;
    }

    /** The parsed form of {@code bytes}, for callers building the {@code classes} function. */
    public static ClassModel parse(byte[] bytes) {
        return bytes == null ? null : CF.parse(bytes);
    }

    @SuppressWarnings("unused")
    private static boolean flag(AccessFlags f, int mask) {
        return (f.flagsMask() & mask) != 0;
    }
}
