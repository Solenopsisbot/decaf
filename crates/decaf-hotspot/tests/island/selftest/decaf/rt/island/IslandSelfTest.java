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
 *   <li>the launch's file-hash memo (I2 round 3, {@link FileHashes}): a large file's hash is
 *       reused only while its stamp and both ends match, a small file is never remembered, and a
 *       gone file's entry is dropped;</li>
 *   <li>the launch caches ({@link LaunchIsland}, "Caches"): only a CLOSED outcome is trusted,
 *       and an entry-cache record reads back as written (escapes included), a damaged one as a
 *       miss.</li>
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
            fileHashes();
            caches();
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

    /** A file of {@code len} bytes, all 7 but byte {@code at} (when in range), which is 8. */
    static Path file(Path dir, String name, int len, int at) throws Exception {
        byte[] b = new byte[len];
        java.util.Arrays.fill(b, (byte) 7);
        if (at >= 0 && at < len) b[at] = 8;
        return Files.write(dir.resolve(name), b);
    }

    static int memoLines(Path cache) throws Exception {
        Path tsv = cache.resolve("file-sha256.tsv");
        return Files.exists(tsv) ? Files.readAllLines(tsv).size() : 0;
    }

    static void fileHashes() throws Exception {
        Path dir = Files.createTempDirectory("decaf-island-hashes");
        Path cache = Files.createDirectories(dir.resolve("cache"));
        int big = (int) FileHashes.DIRECT_HASH_LIMIT * 2;
        Path a = file(dir, "a.jar", big, -1);
        Path small = file(dir, "s.jar", 4096, -1);
        FileHashes h = FileHashes.open(cache);
        check(h.sha256(a).equals(Hashes.sha256(a)), "a large file's hash is its own");
        check(h.sha256(small).equals(Hashes.sha256(small)), "a small file's hash is its own");
        h.save();
        check(memoLines(cache) == 1, "only the large file is remembered");
        // Rewrite the large file's middle byte in place (past both end samples) and put its old
        // modification time back: the status-change time still moves, so the hash is redone.
        // The sleep moves past one coarse timestamp tick: within a tick the stamp may repeat,
        // which is the case file_digest.rs documents and the memo cannot see (nor can the host's).
        Thread.sleep(50);
        var mtime = Files.getLastModifiedTime(a);
        byte[] bytes = Files.readAllBytes(a);
        bytes[big / 2] = 9;
        Files.write(a, bytes);
        Files.setLastModifiedTime(a, mtime);
        check(FileHashes.open(cache).sha256(a).equals(Hashes.sha256(a)), "a rewritten file is hashed again");
        // Change the last byte: the ends sample alone tells it apart.
        Path b = file(dir, "b.jar", big, big - 1);
        FileHashes h2 = FileHashes.open(cache);
        check(h2.sha256(b).equals(Hashes.sha256(b)), "a second large file's hash is its own");
        h2.sha256(a);
        h2.save();
        check(memoLines(cache) == 2, "both large files remembered");
        Files.delete(b);
        FileHashes h3 = FileHashes.open(cache);
        check(h3.sha256(a).equals(Hashes.sha256(a)), "a remembered hash is the file's hash");
        h3.save();
        check(memoLines(cache) == 1, "a gone file's entry is dropped on save");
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
}
