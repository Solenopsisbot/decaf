package decaf.rt.island;

import java.lang.classfile.Annotation;
import java.lang.classfile.AnnotationElement;
import java.lang.classfile.ClassBuilder;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.attribute.RuntimeVisibleAnnotationsAttribute;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.function.Consumer;

/**
 * The island's rules on synthetic classes, with no game jar and no Mixin (tests/island.rs runs it;
 * docs/hotspot/island.md, "Tests"). Prints {@code ISLAND-SELFTEST OK} or the first failure and
 * exits 1. Each block pins one rule:
 *
 * <ul>
 *   <li>the declaration parser: every line kind, and the errors that must refuse a declaration;</li>
 *   <li>the class pass: an initializer with an effect (the environment) is unclean; a mod class
 *       whose initializer initializes an unclean class is unclean too,
 *       in a cycle as well (a greatest fixed point with early caching got this wrong), and a
 *       cycle with no outside reference is clean;</li>
 *   <li>the handler pass: a merged method that reads a mod's mutable static, makes a file call
 *       directly or through a mod method, or names a game class outside the island is an edge; one
 *       that only builds a {@code RuntimeException} is not (a prefix bug once said it was);</li>
 *   <li>the edge shape: it drops supertypes its loader cannot resolve and aborts with
 *       {@link IslandEdge}; {@code abortMethods} replaces exactly the named bodies;</li>
 *   <li>the launch caches ({@link LaunchIsland}, "Caches"): only a CLOSED outcome is trusted,
 *       and an entry-cache record reads back as written (escapes included), a damaged one as a
 *       miss.</li>
 *   <li>JVM state ({@link decaf.rt.sandbox.IslandGate}): what H6 models or guards is barred to mod
 *       code and to the game's; what it only counts is the game's to run;</li>
 *   <li>the per-entry rule ({@link EntryReach}): handlers that could hide an abort, members of
 *       stubs, superinterface bodies, stored boxes, effects in mod code; and which array
 *       entries only reduce their array (the others may not be handed a copy);</li>
 *   <li>the loader over a synthetic bundler: a declared library's class comes from the bundler
 *       when the parent has none, a class with an uncertain weave aborts, and an abort inside an
 *       initializer spoils the island;</li>
 *   <li>the stored island ({@link StoredIsland}): its classes are the built loader's own, a name it
 *       does not hold aborts and counts, a damaged file, another key or a CLOSED status is a miss,
 *       another selection or an uncertain one refuses it, and old files go;</li>
 *   <li>the pack pass's raw filter ({@link PackFilter}) and its parallel reader
 *       ({@link PackFiles}).</li>
 * </ul>
 */
public final class IslandSelfTest {
    private static final ClassFile CF = ClassFile.of();
    private static final String SHA = "0".repeat(64);
    private static int checks;

    private IslandSelfTest() {}

    public static void main(String[] args) throws Exception {
        try {
            declaration();
            edges();
            shapes();
            caches();
            sandbox();
            reach();
            arrays();
            launchJar();
            selections();
            keepsNoClass();
            pack();
        } catch (Throwable e) {
            System.out.println("ISLAND-SELFTEST FAILED after " + checks + " checks: " + e);
            e.printStackTrace(System.out);
            System.exit(1);
        }
        System.out.println("ISLAND-SELFTEST OK " + checks + " checks");
    }

    static void check(boolean ok, String what) {
        checks++;
        if (!ok) throw new AssertionError(what);
    }

    static void refused(String text, String what) {
        try {
            IslandSet.parse(text);
        } catch (IllegalArgumentException expected) {
            checks++;
            return;
        }
        throw new AssertionError("declaration accepted: " + what);
    }

    static String head() {
        return "# decaf island 1\nisland t\nversion 1\ngame-jar-sha256 " + SHA + "\nbundler-entry META-INF/versions/1/s.jar\n";
    }

    static void declaration() {
        IslandSet set = IslandSet.parse(head() + "class g.A\nclass g.B\nslice g.S m n\nidentity g.S id(Ljava/lang/Object;)Ljava/lang/Object;\n"
                + "guard g.G IDE\nedge g.E\nsingleton g.B\n");
        check(set.classes.equals(Set.of("g.A", "g.B")), "classes");
        check(set.slices.get("g.S").equals(Set.of("m", "n")), "slice members");
        check(set.isGameEdge("g.E") && set.definesFromJar("g.E") && !set.isJarClass("g.E"), "game edge");
        check(set.singletons.equals(Set.of("g.B")), "singleton");
        refused(head() + "class g.A\nfrobnicate g.A\n", "unknown line kind");
        refused(head() + "class g.A\nsingleton g.Z\n", "singleton that is not an island class");
        refused(head() + "class g.A\nedge g.A\n", "edge that is also an island class");
        refused(head() + "class g.A\nidentity g.Q id(I)I\nguard g.G IDE\n", "identity of a class that is not a slice");
        refused(head() + "class g.A\nslice g.S m\nidentity g.S id(I)I\n", "identity without the guard its model assumes (P2-7)");
        refused(head().replace(SHA, "xyz") + "class g.A\n", "bad SHA-256");
        IslandSet lib = IslandSet.parse(head() + "library META-INF/libraries/l.jar " + SHA + "\nclass g.A\n");
        check(lib.libraries.equals(Map.of("META-INF/libraries/l.jar", SHA)), "library");
        refused(head() + "library META-INF/libraries/l.jar xyz\nclass g.A\n", "library with a bad SHA-256");
        refused("# decaf island 2\n" + head().substring(head().indexOf('\n') + 1) + "class g.A\n", "wrong header");
    }

    // ---- edges ----

    static final ClassDesc MERGED = ClassDesc.of("org.spongepowered.asm.mixin.transformer.meta.MixinMerged");

    static byte[] cls(String name, Consumer<ClassBuilder> body) {
        return CF.build(ClassDesc.of(name), b -> {
            b.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_SUPER);
            body.accept(b);
        });
    }

    static void method(ClassBuilder b, String name, boolean merged, Consumer<CodeBuilder> code) {
        b.withMethod(name, MethodTypeDesc.of(ConstantDescs.CD_void), ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, mb -> {
            if (merged) {
                mb.with(RuntimeVisibleAnnotationsAttribute.of(Annotation.of(MERGED, AnnotationElement.ofString("mixin", "m.Mix"))));
            }
            mb.withCode(c -> {
                code.accept(c);
                c.return_();
            });
        });
    }

    static void clinit(ClassBuilder b, Consumer<CodeBuilder> code) {
        b.withMethod("<clinit>", MethodTypeDesc.of(ConstantDescs.CD_void), ClassFile.ACC_STATIC, mb -> mb.withCode(c -> {
            code.accept(c);
            c.return_();
        }));
    }

    static void callStatic(CodeBuilder c, String owner, String name) {
        c.invokestatic(ClassDesc.of(owner), name, MethodTypeDesc.of(ConstantDescs.CD_void));
    }

    static void edges() throws Exception {
        Map<String, byte[]> mods = new HashMap<>();
        // m.A names a game class outside the island in its initializer and initializes m.B;
        // m.B's initializer initializes m.A back. Both are unclean.
        mods.put("m.A", cls("m.A", b -> {
            clinit(b, c -> {
                c.getstatic(ClassDesc.of("g.Out"), "Y", ConstantDescs.CD_int).pop();
                callStatic(c, "m.B", "b");
            });
            method(b, "a", false, c -> {});
        }));
        mods.put("m.B", cls("m.B", b -> {
            clinit(b, c -> callStatic(c, "m.A", "a"));
            method(b, "b", false, c -> {});
        }));
        // m.E and m.F initialize each other and nothing else: both clean.
        mods.put("m.E", cls("m.E", b -> {
            clinit(b, c -> callStatic(c, "m.F", "f"));
            method(b, "e", false, c -> {});
        }));
        mods.put("m.F", cls("m.F", b -> {
            clinit(b, c -> callStatic(c, "m.E", "e"));
            method(b, "f", false, c -> {});
        }));
        // m.G's initializer reads the environment (an effect, nothing outside named): unclean.
        mods.put("m.G", cls("m.G", b -> {
            clinit(b, c -> {
                c.ldc("HOME");
                c.invokestatic(ClassDesc.of("java.lang.System"), "getenv", MethodTypeDesc.of(ConstantDescs.CD_String, ConstantDescs.CD_String));
                c.pop();
            });
            method(b, "g", false, c -> {});
        }));
        // m.C holds a mutable static; m.D's method reads the environment.
        mods.put("m.C", cls("m.C", b -> b.withField("flag", ConstantDescs.CD_boolean, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC)));
        mods.put("m.D", cls("m.D", b -> method(b, "go", false, c -> {
            c.ldc("HOME");
            c.invokestatic(ClassDesc.of("java.lang.System"), "getenv", MethodTypeDesc.of(ConstantDescs.CD_String, ConstantDescs.CD_String));
            c.pop();
        })));
        ClassDesc file = ClassDesc.of("java.io.File");
        ClassDesc rte = ClassDesc.of("java.lang.RuntimeException");
        byte[] island = cls("g.I", b -> {
            method(b, "own", false, c -> {
                callStatic(c, "m.A", "a");
                callStatic(c, "m.B", "b");
                callStatic(c, "m.E", "e");
                callStatic(c, "m.G", "g");
            });
            method(b, "handlerStatic", true, c -> c.getstatic(ClassDesc.of("m.C"), "flag", ConstantDescs.CD_boolean).pop());
            method(b, "handlerFile", true, c -> c.new_(file).dup().ldc("x")
                    .invokespecial(file, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_String)).pop());
            method(b, "handlerThrowable", true, c -> c.new_(rte).dup()
                    .invokespecial(rte, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void)).pop());
            method(b, "handlerThroughMod", true, c -> callStatic(c, "m.D", "go"));
            method(b, "handlerGame", true, c -> c.getstatic(ClassDesc.of("g.Out"), "Y", ConstantDescs.CD_int).pop());
        });
        EdgeScan.Result r = EdgeScan.scan(Map.of("g.I", island), new EdgeScan.Names() {
            @Override public boolean island(String binary) { return binary.equals("g.I"); }
            @Override public boolean outsideGame(String binary) { return binary.startsWith("g."); }
            @Override public byte[] mod(String binary) { return mods.get(binary); }
            @Override public boolean library(String binary) { return false; }
        });
        check(r.edges().contains("m.A"), "m.A names an outside class in its initializer: edge");
        check(r.edges().contains("m.B"), "m.B initializes the unclean m.A (a cycle): edge, got " + r.edges());
        check(!r.edges().contains("m.E") && !r.edges().contains("m.F"), "a cycle with no outside reference is clean");
        check(r.edges().contains("m.G") && r.edgeReasons().get("m.G").toString().contains("effect java.lang.System.getenv"),
                "an initializer with an effect is an edge: " + r.edgeReasons().get("m.G"));
        Set<String> handlers = new TreeSet<>();
        for (var h : r.handlerEdges()) handlers.add(h.method().substring(0, h.method().indexOf('(')) + " " + h.reasons());
        check(handlers.stream().anyMatch(h -> h.startsWith("handlerStatic ") && h.contains("mutable static m.C.flag")),
                "a handler reading a mod's mutable static is an edge: " + handlers);
        check(handlers.stream().anyMatch(h -> h.startsWith("handlerFile ") && h.contains("effect java.io.File")),
                "a handler making a file call is an edge: " + handlers);
        check(handlers.stream().anyMatch(h -> h.startsWith("handlerThroughMod ") && h.contains("effect java.lang.System.getenv")),
                "a handler reaching the environment through a mod method is an edge: " + handlers);
        check(handlers.stream().anyMatch(h -> h.startsWith("handlerGame ") && h.contains("game class g.Out")),
                "a handler naming a game class outside the island is an edge: " + handlers);
        check(handlers.stream().noneMatch(h -> h.startsWith("handlerThrowable ")), "building a RuntimeException is no effect: " + handlers);
        check(handlers.stream().noneMatch(h -> h.startsWith("own ")), "the island class's own methods are not handlers");
    }

    // ---- shapes ----

    static void shapes() throws Exception {
        byte[] raw = CF.build(ClassDesc.of("m.Init"), b -> {
            b.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_SUPER);
            b.withInterfaceSymbols(ClassDesc.of("x.Missing"), ClassDesc.of("java.lang.Runnable"));
            b.withMethodBody("<init>", MethodTypeDesc.of(ConstantDescs.CD_void), ClassFile.ACC_PUBLIC,
                    c -> c.aload(0).invokespecial(ConstantDescs.CD_Object, "<init>", MethodTypeDesc.of(ConstantDescs.CD_void)).return_());
            b.withMethodBody("run", MethodTypeDesc.of(ConstantDescs.CD_void), ClassFile.ACC_PUBLIC, CodeBuilder::return_);
            b.withMethodBody("value", MethodTypeDesc.of(ConstantDescs.CD_int), ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                    c -> c.iconst_1().ireturn());
        });
        byte[] edge = ClassShapes.edge(raw, internal -> internal.startsWith("java/"));
        var model = CF.parse(edge);
        List<String> interfaces = model.interfaces().stream().map(i -> i.asInternalName()).toList();
        check(interfaces.equals(List.of("java/lang/Runnable")), "edge keeps resolvable supertypes only: " + interfaces);
        Class<?> c = new ClassLoader(IslandSelfTest.class.getClassLoader()) {
            Class<?> define() { return defineClass("m.Init", edge, 0, edge.length); }
        }.define();
        Throwable reached = null;
        try {
            c.getMethod("value").invoke(null);
        } catch (java.lang.reflect.InvocationTargetException e) {
            reached = e.getCause();
        } catch (IslandEdge e) {
            reached = e; // thrown by <clinit> as initialization starts: an Error is not wrapped
        }
        check(reached instanceof IslandEdge && reached.getMessage().equals("island edge: m.Init"),
                "reaching an edge aborts with IslandEdge: " + reached);
        byte[] aborted = ClassShapes.abortMethods(raw, Map.of("value()I", "m.Init.value (m.Mix)"));
        check(CF.parse(aborted).methods().size() == CF.parse(raw).methods().size(), "abortMethods keeps every method");
        check(CF.parse(aborted).interfaces().size() == 2, "abortMethods keeps the supertypes");
        // Load it where x.Missing resolves to nothing: only value() is touched, so the class
        // still needs x.Missing; give the loader a stand-in interface for it.
        byte[] missing = CF.build(ClassDesc.of("x.Missing"), b -> b.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT));
        ClassLoader l = new ClassLoader(IslandSelfTest.class.getClassLoader()) {
            @Override
            protected Class<?> findClass(String name) throws ClassNotFoundException {
                byte[] b = name.equals("m.Init") ? aborted : name.equals("x.Missing") ? missing : null;
                if (b == null) throw new ClassNotFoundException(name);
                return defineClass(name, b, 0, b.length);
            }
        };
        Class<?> a = l.loadClass("m.Init");
        ((Runnable) a.getConstructor().newInstance()).run(); // untouched methods still run
        checks++;
        try {
            a.getMethod("value").invoke(null);
            throw new AssertionError("an aborted method ran its body");
        } catch (java.lang.reflect.InvocationTargetException e) {
            check(e.getCause() instanceof IslandEdge && e.getCause().getMessage().equals("island edge: m.Init.value (m.Mix)"),
                    "an aborted method reports its label: " + e.getCause());
        }
    }

    static void caches() throws Exception {
        Path cache = Files.createTempDirectory("decaf-island-caches");
        String key = "k".repeat(64);
        check(LaunchIsland.cachedClosed(cache, key) == null, "no outcome yet");
        LaunchIsland.storeOutcome(cache, key, "{\"status\":\"OPEN\",\"reasons\":[]}");
        check(LaunchIsland.cachedClosed(cache, key) == null, "an OPEN outcome is not trusted");
        String closed = "{\"status\":\"CLOSED\",\"reasons\":[\"r\"]}";
        LaunchIsland.storeOutcome(cache, key, closed);
        check(closed.equals(LaunchIsland.cachedClosed(cache, key)), "a CLOSED outcome reads back");

        var entries = new LaunchIsland.EntryFiles(cache.resolve("entries"));
        check(entries.get(key) == null, "no entry record yet");
        var written = new Island.Cached(List.of("a reason\nover two lines \\ with a backslash"), 7,
                List.of("net.example.A#m()V", "net.example.B#n(I)Z"));
        entries.put(key, written);
        check(written.equals(entries.get(key)), "an entry record reads back as written");
        Files.writeString(cache.resolve("entries").resolve(key + ".txt"), "decaf island entries 1\nentries x\n");
        check(entries.get(key) == null, "a damaged entry record is a miss");
        Files.writeString(cache.resolve("entries").resolve(key + ".txt"), "decaf island entries 1\nopen e\n");
        check(entries.get(key) == null, "an entry record without its count is a miss");
    }

    // ---- JVM state (review P1-4) ----

    static final MethodTypeDesc VOID = MethodTypeDesc.of(ConstantDescs.CD_void);

    /** The first instruction {@code code} builds that is an invocation. */
    static java.lang.classfile.CodeElement call(Consumer<CodeBuilder> code) {
        byte[] raw = cls("t.Call", b -> method(b, "m", false, code));
        for (var e : CF.parse(raw).methods().get(0).code().get()) {
            if (e instanceof java.lang.classfile.instruction.InvokeInstruction) return e;
        }
        throw new AssertionError("no call");
    }

    static void sandbox() {
        var gate = new decaf.rt.sandbox.IslandGate(internal -> null);
        ClassDesc system = ClassDesc.of("java.lang.System"), string = ConstantDescs.CD_String;
        var property = call(c -> c.ldc("x").invokestatic(system, "getProperty", MethodTypeDesc.of(string, string)).pop());
        var integer = call(c -> c.ldc("x").invokestatic(ConstantDescs.CD_Integer, "getInteger",
                MethodTypeDesc.of(ConstantDescs.CD_Integer, string)).pop());
        var bool = call(c -> c.ldc("x").invokestatic(ConstantDescs.CD_Boolean, "getBoolean",
                MethodTypeDesc.of(ConstantDescs.CD_boolean, string)).pop());
        var max = call(c -> c.iconst_1().iconst_1().invokestatic(ClassDesc.of("java.lang.Math"), "max",
                MethodTypeDesc.of(ConstantDescs.CD_int, ConstantDescs.CD_int, ConstantDescs.CD_int)).pop());
        ClassDesc signature = ClassDesc.of("java.security.Signature");
        var counted = call(c -> c.ldc("x").invokestatic(signature, "getInstance", MethodTypeDesc.of(signature, string)).pop());
        for (var e : List.of(property, integer, bool)) {
            check(gate.mod(e, Set.of()) != null, "mod code may not read a property: " + e);
            check(gate.game(e, Set.of()) != null, "neither may game code: " + e);
        }
        check(gate.mod(max, Set.of()) == null, "arithmetic runs as written: " + gate.mod(max, Set.of()));
        check(gate.mod(counted, Set.of()) != null && gate.game(counted, Set.of()) == null,
                "a call H6 only counts for a mod is the game's to make: " + gate.mod(counted, Set.of()) + ", " + gate.game(counted, Set.of()));

        ClassDesc mixin = ClassDesc.of("org.spongepowered.asm.mixin.Mixin");
        check(Island.isMixin(CF.parse(cls("m.Mix", b -> b.with(
                java.lang.classfile.attribute.RuntimeInvisibleAnnotationsAttribute.of(Annotation.of(mixin)))))), "an @Mixin class");
        check(!Island.isMixin(CF.parse(cls("m.Plugin", b -> { }))), "a config plugin beside the Mixins is no Mixin (P1-2)");
    }

    // ---- the per-entry rule (review P2-2, P2-3, P3-2, P3-3) ----

    static final ClassDesc AABB = ClassDesc.of("net.minecraft.world.phys.AABB");
    static final ClassDesc THROWABLE = ConstantDescs.CD_Throwable, RTE = ClassDesc.of("java.lang.RuntimeException");

    /** try { m.Edge.go(); } catch (type) { handler }. */
    static void guarded(ClassBuilder b, String name, ClassDesc type, Consumer<CodeBuilder> handler) {
        method(b, name, false, c -> c.trying(t -> callStatic(t, "m.Edge", "go"), k -> k.catching(type, h -> handler.accept(h))));
    }

    /** Whether static method {@code name} of {@code g/I} is an open entry; {@code why} gets the reason. */
    static boolean open(Map<String, byte[]> classes, EntryReach.Entry entry, String[] why) {
        var reach = new EntryReach(n -> classes.containsKey(n) ? CF.parse(classes.get(n)) : null, n -> n.startsWith("out/"), Map.of(),
                classes.keySet(), n -> n.startsWith("m/"), n -> false, Set.of(), "m/Edge"::equals,
                (method, e) -> method.startsWith("m/") ? EdgeScan.effect(e) : null, false);
        var v = reach.evaluateAll(List.of(entry)).get(0);
        why[0] = v.why();
        return v.open();
    }

    static void reach() {
        Map<String, byte[]> classes = new HashMap<>();
        classes.put("m/Edge", cls("m.Edge", b -> method(b, "go", false, c -> { })));
        ClassDesc up = ClassDesc.of("g.Up");
        classes.put("g/Up", CF.build(up, b -> {
            b.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT);
            b.withMethodBody("inherited", VOID, ClassFile.ACC_PUBLIC, c -> { callStatic(c, "out.Shim", "x"); c.return_(); });
        }));
        ClassDesc below = ClassDesc.of("g.Below");
        classes.put("g/Below", CF.build(below, b -> b.withFlags(ClassFile.ACC_PUBLIC | ClassFile.ACC_INTERFACE | ClassFile.ACC_ABSTRACT)
                .withInterfaceSymbols(up)));
        classes.put("m/Env", cls("m.Env", b -> method(b, "go", false, c -> c.ldc("x").invokestatic(ClassDesc.of("java.lang.System"),
                "getenv", MethodTypeDesc.of(ConstantDescs.CD_String, ConstantDescs.CD_String)).pop())));
        classes.put("g/I", cls("g.I", b -> {
            guarded(b, "swallows", THROWABLE, h -> h.pop());
            guarded(b, "swallowsLinkage", ClassDesc.of("java.lang.IncompatibleClassChangeError"), h -> h.pop());
            guarded(b, "unrelated", ClassDesc.of("java.lang.ArithmeticException"), h -> h.pop());
            guarded(b, "replaces", THROWABLE, h -> h.pop().new_(RTE).dup().invokespecial(RTE, "<init>", VOID).athrow());
            method(b, "replacedThenCaught", false, c -> c.trying(t -> callStatic(t, "g.I", "replaces"), k -> k.catching(RTE, h -> h.pop())));
            method(b, "handle", false, c -> c.loadConstant(java.lang.constant.MethodHandleDesc.ofMethod(
                    java.lang.constant.DirectMethodHandleDesc.Kind.STATIC, ClassDesc.of("g.I"), "plain", VOID)).pop());
            method(b, "plain", false, c -> callStatic(c, "m.Edge", "go"));
            method(b, "environment", false, c -> callStatic(c, "m.Env", "go"));
            // Below.super.inherited(), whose body is Below's superinterface's.
            method(b, "superDefault", false, c -> c.aconst_null().invokespecial(below, "inherited", VOID, true));
            b.withField("box", AABB, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC);
            b.withMethodBody("storedBox", MethodTypeDesc.of(AABB), ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                    c -> c.getstatic(ClassDesc.of("g.I"), "box", AABB).areturn());
            b.withMethodBody("boxRead", VOID, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                    c -> c.getstatic(ClassDesc.of("g.I"), "box", AABB).pop().return_());
        }));
        Map<String, Boolean> want = new java.util.TreeMap<>(Map.of("handle", false, "swallows", false, "swallowsLinkage", false, "unrelated", true,
                "replaces", true, "replacedThenCaught", false, "plain", true, "environment", false, "superDefault", false, "boxRead", true));
        String[] why = new String[1];
        want.forEach((name, answer) -> {
            boolean open = open(classes, new EntryReach.Entry(EntryReach.Kind.STATIC, "g/I", name, "()V"), why);
            check(open == answer, "entry " + name + " open=" + open + ": " + why[0]);
        });
        check(!open(classes, new EntryReach.Entry(EntryReach.Kind.STATIC, "g/I", "storedBox", "()Lnet/minecraft/world/phys/AABB;"), why)
                && why[0].contains("AABB it stored"), "an entry may not answer a stored box: " + why[0]);
        check(!open(classes, new EntryReach.Entry(EntryReach.Kind.STATIC, "m/Edge", "go", "()V"), why)
                && why[0].contains("aborts in the island"), "a stub's member is no open entry: " + why[0]);
    }

    // ---- the loader over a synthetic bundler ----

    static byte[] zip(Map<String, byte[]> entries) throws java.io.IOException {
        var out = new java.io.ByteArrayOutputStream();
        try (var zip = new java.util.zip.ZipOutputStream(out)) {
            for (var e : entries.entrySet()) {
                zip.putNextEntry(new java.util.zip.ZipEntry(e.getKey()));
                zip.write(e.getValue());
            }
        }
        return out.toByteArray();
    }

    static byte[] number(String name, int value) {
        return cls(name, b -> b.withMethodBody("value", MethodTypeDesc.of(ConstantDescs.CD_int), ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC,
                c -> c.loadConstant(value).ireturn()));
    }

    /** {@link EntryReach#onlyReducesArray}: 26.3's own varargs join, and every way a Mixin could touch its array. */
    static void arrays() {
        ClassDesc shape = ClassDesc.of("g.S"), list = ClassDesc.of("java.util.stream.Stream"), op = ClassDesc.of("java.util.function.BinaryOperator");
        ClassDesc array = shape.arrayType(), objects = ConstantDescs.CD_Object.arrayType();
        MethodTypeDesc desc = MethodTypeDesc.of(shape, shape, array);
        Consumer<CodeBuilder> stream = c -> c.aload(1).invokestatic(ClassDesc.of("java.util.Arrays"), "stream", MethodTypeDesc.of(list, objects));
        Consumer<CodeBuilder> reduce = c -> c.invokeinterface(list, "reduce", MethodTypeDesc.of(ConstantDescs.CD_Object, ConstantDescs.CD_Object, op))
                .checkcast(shape).areturn();
        Map<String, Consumer<CodeBuilder>> bodies = new java.util.TreeMap<>();
        bodies.put("shuffles", c -> { stream.accept(c); c.aload(0).aconst_null().pop().aload(0); reduce.accept(c); });
        bodies.put("plain", c -> { stream.accept(c); c.aload(0).aload(0); reduce.accept(c); });
        bodies.put("keeps", c -> { c.aload(1).putstatic(shape, "kept", array); stream.accept(c); c.aload(0).aload(0); reduce.accept(c); });
        bodies.put("writes", c -> { c.aload(1).iconst_0().aload(0).aastore(); stream.accept(c); c.aload(0).aload(0); reduce.accept(c); });
        bodies.put("passes", c -> { c.aload(0).aload(1).invokestatic(shape, "handler", MethodTypeDesc.of(ConstantDescs.CD_void, shape, array));
            stream.accept(c); c.aload(0).aload(0); reduce.accept(c); });
        bodies.put("replaces", c -> { c.aconst_null().astore(1); stream.accept(c); c.aload(0).aload(0); reduce.accept(c); });
        bodies.put("streams", c -> { stream.accept(c); c.invokestatic(shape, "keep", MethodTypeDesc.of(shape, list)).areturn(); });
        byte[] bytes = cls("g.S", b -> bodies.forEach((name, code) ->
                b.withMethodBody(name, desc, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC | ClassFile.ACC_VARARGS, code)));
        Set<String> yes = new TreeSet<>();
        for (String name : bodies.keySet()) if (EntryReach.onlyReducesArray(CF.parse(bytes), name + desc.descriptorString())) yes.add(name);
        // "shuffles" has code the rule does not know, which is enough to refuse it.
        check(yes.equals(Set.of("plain")), "array entries " + yes);
        check(!EntryReach.onlyReducesArray(CF.parse(bytes), "absent" + desc.descriptorString()), "no such method");
    }

    static void launchJar() throws Exception {
        MethodTypeDesc toInt = MethodTypeDesc.of(ConstantDescs.CD_int);
        byte[] uses = cls("g.Uses", b -> {
            b.withField("n", ConstantDescs.CD_int, ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC);
            clinit(b, c -> c.invokestatic(ClassDesc.of("lib.L"), "value", toInt).putstatic(ClassDesc.of("g.Uses"), "n", ConstantDescs.CD_int));
        });
        // Its initializer runs a class whose weave is uncertain, and swallows the abort.
        byte[] spoils = cls("g.Spoils", b -> clinit(b, c -> c.trying(
                t -> t.invokestatic(ClassDesc.of("g.Unsure"), "value", toInt).pop(), k -> k.catching(THROWABLE, h -> h.pop()))));
        byte[] inner = zip(Map.of("g/Uses.class", uses, "g/Spoils.class", spoils, "g/Unsure.class", number("g.Unsure", 3)));
        byte[] library = zip(Map.of("lib/L.class", number("lib.L", 7)));
        String innerSha = Hashes.sha256(inner), librarySha = Hashes.sha256(library);
        byte[] bundler = zip(Map.of("META-INF/versions.list", (innerSha + "\t1\t1/s.jar").getBytes(java.nio.charset.StandardCharsets.UTF_8),
                "META-INF/versions/1/s.jar", inner, "META-INF/libraries/l.jar", library));
        Path dir = Files.createTempDirectory("decaf-island-jar");
        Path bundled = Files.write(dir.resolve("bundler.jar"), bundler), bare = Files.write(dir.resolve("inner.jar"), inner);
        String text = head().replace(SHA, innerSha) + "library META-INF/libraries/l.jar %s\nclass g.Uses\nclass g.Spoils\nclass g.Unsure\n";
        IslandSet set = IslandSet.parse(text.formatted(librarySha));
        check(ClassShapes.named(uses).contains("lib/L"), "a class names the library class its code calls");
        check(GameJar.open(IslandSet.parse(text.formatted(SHA)), bundled, dir.resolve("bad")).jar() == null, "a library with another hash means no island");
        try (GameJar alone = GameJar.open(set, bare, dir.resolve("none")).jar()) {
            check(alone.has("g/Uses") && alone.libraryClass("lib/L") == null, "the inner jar alone has no library");
        }
        try (GameJar jar = GameJar.open(set, bundled, dir.resolve("cache")).jar()) {
            decaf.rt.mixin.Weaving plain = (decaf.rt.mixin.Weaving) java.lang.reflect.Proxy.newProxyInstance(IslandSelfTest.class.getClassLoader(),
                    new Class<?>[] {decaf.rt.mixin.Weaving.class}, (p, m, a) -> m.getName().equals("weave") ? a[1] : null);
            IslandLoader loader = new IslandLoader(set, jar, null, plain, n -> null, IslandSelfTest.class.getClassLoader(), false);
            loader.excluded(Set.of("g.Unsure"));
            check(Class.forName("g.Uses", true, loader).getField("n").getInt(null) == 7 && "LIBRARY".equals(loader.defined().get("lib.L")),
                    "the bundler's library class runs: " + loader.defined());
            IslandHits.reset();
            long before = IslandHits.mark();
            Class.forName("g.Spoils", true, loader);
            check(IslandHits.mark() > before && "EDGE uncertain".equals(loader.defined().get("g.Unsure")), "an uncertain weave aborts (P1-3)");
            check("g.Spoils".equals(IslandHits.spoiled()), "an abort swallowed by an initializer spoils the island: " + IslandHits.spoiled());
            IslandHits.reset();
            loader.seal();
            try {
                loader.wovenMod("m.Late");
                checks++; // no mod jar has it: nothing to weave
            } catch (IllegalStateException late) {
                throw new AssertionError(late);
            }
            stored(loader, dir.resolve("stored"));
        }
    }

    // ---- the stored island (round 5) ----

    /** {@code built}: launchJar's loader, sealed, with {@code g.Unsure} excluded. */
    static void stored(IslandLoader built, Path cache) throws Exception {
        Map<String, StoredIsland.Stored> classes = new java.util.TreeMap<>();
        Set<String> parents = new TreeSet<>();
        StoredIsland.collect(built, List.of("g.Uses", "g.Spoils", "g.Absent"), classes, parents);
        check(classes.keySet().equals(Set.of("g.Uses", "g.Spoils", "g.Unsure", "lib.L")), "what the seeds reach: " + classes.keySet());
        check(parents.contains("java.lang.Object") && !parents.contains("g.Absent"), "the parent's names: " + parents);
        StoredIsland made = new StoredIsland("PARTIAL", "island-key", List.of("a reason"), List.of("g.Spoils", "g.Uses"),
                List.of("g.Slice"), List.of("g/Uses.nI"), List.of(), List.of("host g.Uses m.A"), classes, parents);
        String key = "a".repeat(64), other = "b".repeat(64);
        check(StoredIsland.load(cache, key) == null, "nothing stored yet");
        made.store(cache, key);
        StoredIsland read = StoredIsland.load(cache, key);
        check(read != null && read.status.equals("PARTIAL") && read.islandKey.equals("island-key") && read.reasons.equals(made.reasons)
                && read.islandClasses.equals(made.islandClasses) && read.watched.equals(made.watched) && read.open.equals(made.open) && read.selection.equals(made.selection)
                && read.classCount() == 4, "a stored island reads back as written");

        ClassLoader loader = read.loader(IslandSelfTest.class.getClassLoader());
        check(Class.forName("g.Uses", true, loader).getField("n").getInt(null) == 7, "a stored class runs, and its library with it");
        IslandHits.reset();
        long before = IslandHits.mark();
        Class.forName("g.Spoils", true, loader);
        check(IslandHits.mark() > before && "g.Spoils".equals(IslandHits.spoiled()), "a stored stub aborts and spoils the island");
        IslandHits.reset();
        for (String name : List.of("g.Absent", "decaf.selftest.None")) {
            before = IslandHits.mark();
            boolean aborted = false;
            try {
                loader.loadClass(name);
            } catch (NoClassDefFoundError e) {
                aborted = e.getCause() instanceof IslandEdge;
            }
            check(aborted && IslandHits.mark() > before, "a name the stored island does not hold aborts and counts: " + name);
        }
        // The parent serves this library, but the stored island never listed it: not its answer to give.
        String unlisted = "org.objectweb.asm.ClassReader";
        check(IslandSelfTest.class.getClassLoader().getResource(unlisted.replace('.', '/') + ".class") != null, "the parent has " + unlisted);
        before = IslandHits.mark();
        try {
            loader.loadClass(unlisted);
        } catch (NoClassDefFoundError expected) {
            // counted below
        }
        check(IslandHits.mark() > before, "a parent class outside the stored list aborts and counts");
        check(loader.loadClass("java.util.concurrent.Phaser") == java.util.concurrent.Phaser.class, "the JDK's classes are the platform's");
        IslandHits.reset();

        // Every byte is under the hash, and the file belongs to one key.
        byte[] file = made.encode(key);
        check(StoredIsland.decode(key, file) != null && StoredIsland.decode(other, file) == null, "a file under another key is a miss");
        for (int at : new int[] {0, 40, file.length / 2, file.length - 40, file.length - 1}) {
            byte[] bad = file.clone();
            bad[at] ^= 1;
            check(StoredIsland.decode(key, bad) == null, "a damaged file is a miss (byte " + at + ")");
        }
        check(StoredIsland.decode(key, java.util.Arrays.copyOf(file, file.length - 5)) == null && StoredIsland.decode(key, new byte[3]) == null,
                "a cut file is a miss");
        StoredIsland closed = new StoredIsland("CLOSED", "k", List.of(), List.of(), List.of(), List.of(), List.of(), List.of(), Map.of(), Set.of());
        check(StoredIsland.decode(key, closed.encode(key)) == null, "a CLOSED island is never served");

        // Old files go; the one just written stays.
        for (int i = 0; i < 5; i++) {
            Path f = cache.resolve("classes").resolve(i + ".bin");
            Files.write(f, new byte[] {1});
            f.toFile().setLastModified(1_000_000L * (i + 1));
        }
        // So does what a writer that died left behind; another server's write in progress stays.
        for (String tmp : List.of("dead.bin1.tmp", "live.bin2.tmp")) Files.write(cache.resolve("classes").resolve(tmp), new byte[] {1});
        cache.resolve("classes").resolve("dead.bin1.tmp").toFile().setLastModified(System.currentTimeMillis() - 7_200_000);
        made.store(cache, other);
        try (var files = Files.list(cache.resolve("classes"))) {
            Set<String> left = new TreeSet<>(files.map(f -> f.getFileName().toString()).toList());
            check(left.equals(Set.of(other + ".bin", key + ".bin", "4.bin", "live.bin2.tmp")), "old stored islands and abandoned writes are deleted: " + left);
        }
        StoredIsland.drop(cache, other);
        check(StoredIsland.load(cache, other) == null && StoredIsland.load(cache, key) != null, "a refused island's file is dropped");
    }

    /**
     * What a launch may differ in from the one that built its stored island ({@link Selections}). The
     * island is {@code g.Uses} and {@code g.Spoils}; the build also read {@code g.Slice} and mod
     * class {@code m.Reached}. {@code m.Mixed} targets both sides: the build's weaver, in island
     * mode, wove it, and a warm start's leaves it out, which is no difference.
     */
    static void selections() throws Exception {
        Map<String, List<String>> audited = Map.of("m.A", List.of("g/Uses"), "m.Mixed", List.of("g/Uses", "m/Reached"),
                "m.R", List.of("m/Reached"), "m.S", List.of("g/Slice", "g/Elsewhere"));
        Map<String, List<String>> left = Map.of("m.S", List.of("g/Slice", "g/Elsewhere"));
        var built = new Weaver(null, Map.of("g.Uses", Set.of("m.A", "m.Mixed"), "m.Reached", Set.of("m.R", "m.Mixed")), left, Set.of(), audited);
        Map<String, List<String>> warmLeft = Map.of("m.S", List.of("g/Slice", "g/Elsewhere"), "m.A", List.of("g/Uses"),
                "m.Mixed", List.of("g/Uses", "m/Reached"));
        Map<String, Set<String>> warmKept = Map.of("m.Reached", Set.of("m.R"));
        Set<String> warmUncertain = Set.of("m.Unrelated");
        var warm = new Weaver(null, warmKept, warmLeft, warmUncertain, audited);
        Map<String, Set<String>> host = Map.of("g.Uses", Set.of("m.A", "m.Mixed"), "g.Spoils", Set.of(), "g.Slice", Set.of("m.S"),
                "m.Reached", Set.of("m.R", "m.Mixed"));
        List<String> own = List.of("g.Spoils", "g.Uses"), watched = List.of("g.Slice", "m.Reached");
        StoredIsland made = new StoredIsland("OPEN", "k", List.of(), own, watched, List.of(), List.of(),
                Selections.read(built.proxy()).rows(own, watched, host), Map.of(), Set.of());
        check(made.refusal(warm.proxy(), n -> host) == null, "the same selection may use it: " + made.refusal(warm.proxy(), n -> host));
        check(StoredIsland.decode("k", made.encode("k")).refusal(warm.proxy(), n -> host) == null, "and so may the file read back");
        Set<String> asked = new TreeSet<>();
        made.refusal(warm.proxy(), n -> { asked.addAll(n); return host; });
        check(asked.equals(Set.of("g.Spoils", "g.Uses", "g.Slice", "m.Reached")), "the host is asked for every class the build read: " + asked);

        // The host's answer, for an island class, a slice, a guard's class or a mod class.
        for (String name : host.keySet()) {
            Map<String, Set<String>> more = new java.util.TreeMap<>(host), fewer = new java.util.TreeMap<>(host);
            more.put(name, Set.of("m.New"));
            fewer.remove(name);
            check(made.refusal(warm.proxy(), n -> more) != null, "another Mixin on " + name + " refuses it");
            check(made.refusal(warm.proxy(), n -> fewer) != null, "no answer for " + name + " refuses it");
        }
        check(made.refusal(new Weaver(null, Map.of("m.Reached", Set.of()), warmLeft, warmUncertain, audited).proxy(), n -> host) != null,
                "a Mixin the weaver no longer weaves into a reached mod class refuses it");
        Map<String, List<String>> moreLeft = new java.util.TreeMap<>(warmLeft);
        moreLeft.put("m.R", List.of("m/Reached"));
        check(made.refusal(new Weaver(null, warmKept, moreLeft, warmUncertain, audited).proxy(), n -> host) != null, "a Mixin now left out refuses it");
        check(made.refusal(new Weaver(null, warmKept, warmLeft, Set.of("g.Slice"), audited).proxy(), n -> host) != null,
                "an uncertain slice refuses it");
        check(made.refusal(new Weaver(null, warmKept, warmLeft, Set.of("g.Spoils"), audited).proxy(), n -> host) != null,
                "an uncertain island class refuses it");
        StoredIsland partial = new StoredIsland("PARTIAL", "k", List.of(), own, watched, List.of(), List.of(),
                Selections.read(new Weaver(null, built.kept(), left, Set.of("g.Spoils"), audited).proxy()).rows(own, watched, host), Map.of(), Set.of());
        check(partial.refusal(warm.proxy(), n -> host) != null, "a class no longer uncertain refuses it too: the island was built without it");
        check(partial.refusal(new Weaver(null, warmKept, warmLeft, Set.of("g.Spoils"), audited).proxy(), n -> host) == null, "the same uncertain class may use it");
        Map<String, Set<String>> doubted = new java.util.TreeMap<>(host);
        doubted.put("g.Uses", Set.of("m.A?", "m.Mixed"));
        check(made.refusal(warm.proxy(), n -> doubted) != null, "a Mixin the host is no longer certain of refuses it");
        Map<String, List<String>> moreAudited = new java.util.TreeMap<>(audited);
        moreAudited.put("m.Late", List.of("g/Elsewhere"));
        check(made.refusal(new Weaver(null, warmKept, warmLeft, warmUncertain, moreAudited).proxy(), n -> host) != null,
                "a Mixin a plugin added anywhere refuses it: the pack pass judged without it");
        check(made.refusal(new Weaver(null, warmKept, warmLeft, null, audited).proxy(), n -> host) != null, "a selection uncertain for every class refuses it");
        check(made.refusal(new Weaver("broken", warmKept, warmLeft, warmUncertain, audited).proxy(), n -> host) != null
                && made.refusal(null, n -> host) != null, "no working weaver refuses it");
        boolean unknown = false;
        try {
            made.refusal(new Weaver(null, warmKept, null, warmUncertain, audited).proxy(), n -> host);
        } catch (IllegalStateException e) {
            unknown = true; // LaunchIsland closes the island on it
        }
        check(unknown, "a weaver that cannot say is no equal selection");
    }

    /**
     * No analysis that ran above left a parsed class in a static map: a method keeps its whole
     * class, so even a weak map would hold every class of the pack for the server's life.
     */
    static void keepsNoClass() throws Exception {
        for (Class<?> c : List.of(EdgeScan.class, EntryReach.class, Methods.class, Island.class)) {
            for (var f : c.getDeclaredFields()) {
                if (!java.lang.reflect.Modifier.isStatic(f.getModifiers()) || !Map.class.isAssignableFrom(f.getType())) continue;
                f.setAccessible(true);
                for (Object k : ((Map<?, ?>) f.get(null)).keySet()) {
                    check(!(k instanceof java.lang.classfile.ClassModel), c.getSimpleName() + "." + f.getName() + " keeps parsed classes");
                }
            }
        }
        checks++;
    }

    /** A weaver with these answers and no others; {@code uncertain} null: every class is. */
    record Weaver(String failure, Map<String, Set<String>> kept, Map<String, List<String>> left, Set<String> uncertain,
            Map<String, List<String>> audited) {
        decaf.rt.mixin.Weaving proxy() {
            return (decaf.rt.mixin.Weaving) java.lang.reflect.Proxy.newProxyInstance(IslandSelfTest.class.getClassLoader(),
                    new Class<?>[] {decaf.rt.mixin.Weaving.class}, (p, m, a) -> switch (m.getName()) {
                        case "failure" -> failure;
                        case "selectedOn" -> kept;
                        case "leftOutOn" -> left;
                        case "selectionUncertain" -> uncertain == null || uncertain.contains(a[0]);
                        case "audited" -> audited;
                        default -> throw new AssertionError(m);
                    });
        }
    }

    // ---- the pack pass (round 5) ----

    static void pack() throws Exception {
        PackFilter f = new PackFilter(Set.of("net/reached/", "net.reached."), Set.of("GUARD"), Set.of("g/Island", "g/Guarded"));
        ClassDesc island = ClassDesc.of("g.Island"), other = ClassDesc.of("g.Other"), i = ConstantDescs.CD_int;
        java.util.function.Function<Consumer<CodeBuilder>, Boolean> code = body ->
                f.keeps("a.jar!p/X.class", cls("p.X", b -> method(b, "m", false, c -> { body.accept(c); c.return_(); })));
        check(!code.apply(c -> c.iconst_1().putstatic(other, "n", i).ldc("net/other/A").pop()), "a class about neither question is skipped");
        check(code.apply(c -> c.iconst_1().putstatic(island, "n", i)), "a write to an island static is read");
        check(!code.apply(c -> c.getstatic(island, "n", i).pop()), "a read of an island static is harmless");
        check(code.apply(c -> c.ldc("GUARD").pop()), "a guard field's name is read");
        check(code.apply(c -> c.invokestatic(ClassDesc.of("net.reached.A"), "m", MethodTypeDesc.of(ConstantDescs.CD_void))), "a class naming a reached one is read");
        check(code.apply(c -> c.ldc("x net.reached.A").pop()), "a reached class named in a string is read");
        check(code.apply(c -> { // the write's index needs both bytes
            for (int n = 0; n < 300; n++) c.ldc("filler " + n).pop();
            c.iconst_1().putstatic(ClassDesc.of("g.Guarded"), "n", i);
        }), "a write through a wide index is read");
        check(f.keeps("a.jar!p/X.class", new byte[] {1, 2, 3}), "a class file it cannot follow is read");
        check(f.keeps("a.jar!x.json", "{\"c\":\"net.reached.A\"}".getBytes()) && !f.keeps("a.jar!x.json", "{\"c\":\"net.reach.A\"}".getBytes()),
                "a resource is read when it names a reached package");
        check(new PackFilter(Set.of("a/"), Set.of(), Set.of()).keeps("a.jar!x.json", new byte[0]), "a text too short to look for keeps every file");
        // A class file spells an emoji or a NUL otherwise than UTF-8: this cannot look for either.
        String emoji = "net/\uD83D\uDE00/";
        byte[] names = cls("p.X", b -> method(b, "m", false, c -> { c.ldc(emoji + "A").pop(); c.return_(); }));
        check(new PackFilter(Set.of(emoji), Set.of(), Set.of()).keeps("a.jar!p/X.class", names)
                && new PackFilter(Set.of(), Set.of("GU\0ARD"), Set.of()).keeps("a.jar!p/X.class", new byte[0])
                && new PackFilter(Set.of(), Set.of(), Set.of(emoji + "B")).keeps("a.jar!p/X.class", names), "a class naming an emoji package is read");

        var confinement = new Confinement(Set.of(emoji + "A", "net/plain/A"));
        check(!confinement.confined(emoji + "A") && confinement.confined("net/plain/A"), "a class whose name is not ASCII is never confined");

        Path dir = Files.createTempDirectory("decaf-island-pack");
        List<Path> jars = new java.util.ArrayList<>();
        Set<String> want = new TreeSet<>();
        for (int j = 0; j < 3; j++) {
            Map<String, byte[]> files = new java.util.TreeMap<>();
            for (int n = 0; n < 150; n++) {
                files.put("p/C" + n + ".class", new byte[] {(byte) n, (byte) j});
                want.add(j + ".jar!p/C" + n + ".class " + (byte) n + " " + j);
            }
            files.put("icon.PNG", new byte[1]);
            files.put("META-INF/jars/nested.jar", new byte[1]);
            jars.add(Files.write(dir.resolve(j + ".jar"), zip(files)));
        }
        Set<String> got = java.util.concurrent.ConcurrentHashMap.newKeySet();
        PackFiles.read(jars, p -> got.add(p.path() + " " + p.bytes()[0] + " " + p.bytes()[1]));
        check(got.equals(want), "every class of every jar once, no image and no nested jar: " + got.size());
        boolean failed = false;
        try {
            PackFiles.read(jars, p -> { if (p.path().startsWith("2.jar!p/C9.")) throw new IllegalArgumentException("x"); });
        } catch (IllegalStateException e) {
            failed = true;
        }
        check(failed, "a failure on any thread fails the scan");
    }
}
