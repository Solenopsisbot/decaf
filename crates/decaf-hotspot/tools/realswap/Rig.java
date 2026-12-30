package decaf.rt.real.swap;

import java.io.BufferedWriter;
import java.io.IOException;
import java.lang.classfile.AnnotationValue;
import java.lang.classfile.Attributes;
import java.lang.classfile.ClassFile;
import java.lang.classfile.CodeBuilder;
import java.lang.classfile.CodeElement;
import java.lang.classfile.CodeTransform;
import java.lang.classfile.MethodModel;
import java.lang.classfile.MethodTransform;
import java.lang.classfile.instruction.InvokeInstruction;
import java.lang.classfile.instruction.ReturnInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.instrument.ClassFileTransformer;
import java.lang.instrument.Instrumentation;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.security.ProtectionDomain;
import java.util.Map;
import java.util.TreeMap;

/**
 * Real Fabric with the transform, for measuring. The launch goes on to the game's own EULA check.
 *
 * <p>Options: {@code run directory,version file,game jar,cache,letters}. Letters: {@code t}
 * transform, {@code d} write the digest of every class as Mixin left it, {@code m} list what Mixin
 * merged into world classes, {@code s} stop once the registries are frozen, before the game
 * touches its properties, and run {@link Trials}.
 */
public final class Rig {
    static Path run;
    static Instrumentation inst;
    static WorldTable table;
    static String letters;
    private static long start;
    private static int depth;
    private static int returned;
    private static int threw;

    public static void premain(String args, Instrumentation i) throws Exception {
        start = System.nanoTime();
        String[] a = args.split(",", -1);
        run = Path.of(a[0]);
        inst = i;
        letters = a[4];
        if (letters.contains("d")) i.addTransformer(new Digests());
        if (letters.contains("t")) {
            table = WorldTable.load(Path.of(a[1]), Path.of(a[2]), Path.of(a[3]));
            if (letters.contains("m")) i.addTransformer(new Merged());
            SwapAgent.install(i, table);
        }
        i.addTransformer(new Hook());
        Runtime.getRuntime().addShutdownHook(new Thread(Rig::late));
        point("premain");
    }

    static void line(String file, String text) {
        try {
            Files.writeString(run.resolve(file), text + "\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    private static boolean stopped;

    /** Ends a launch whose stop never came: without it a run would look clean. */
    public static void late() {
        if (letters.contains("s") && !stopped) line("trials.txt", "the trials broke: the launch passed the stop");
    }

    static void point(String name) {
        try {
            Map<String, String> s = new TreeMap<>();
            for (String l : Files.readAllLines(Path.of("/proc/self/status"))) {
                int c = l.indexOf(':');
                if (c > 0) s.put(l.substring(0, c), l.substring(c + 1).strip().replaceAll(" kB$", ""));
            }
            String[] stat = Files.readString(Path.of("/proc/self/stat")).replaceAll("^.*\\) ", "").split(" ");
            line("points.tsv", name + "\tms=" + (System.nanoTime() - start) / 1_000_000 + "\tcpu_ms="
                + (Long.parseLong(stat[11]) + Long.parseLong(stat[12])) * 10 + "\trss_mib=" + Long.parseLong(s.get("VmRSS")) / 1024
                + "\thwm_mib=" + Long.parseLong(s.get("VmHWM")) / 1024 + "\tswap_mib=" + Long.parseLong(s.get("VmSwap")) / 1024
                + "\tthreads=" + s.get("Threads") + "\theap_mib="
                + (Runtime.getRuntime().totalMemory() - Runtime.getRuntime().freeMemory()) / (1 << 20) + "/"
                + Runtime.getRuntime().totalMemory() / (1 << 20) + "\treturned=" + returned + "\tthrew=" + threw);
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    public static void stage(String s) {
        if (depth++ == 0) point(s + "-start");
    }

    public static void ok() {
        if (depth == 1) returned++;
    }

    public static void fail() {
        if (depth == 1) threw++;
    }

    public static void stageDone(String s) {
        if (--depth != 0) return;
        point(s + "-end");
    }

    /** In {@code Main.main}, after the call at which Fabric's Mixin freezes the registries. */
    public static void frozen() {
        stopped = true;
        point("frozen");
        line("stats.tsv", "classes loaded\t" + inst.getAllLoadedClasses().length);
        if (table == null) return;
        Rewriter.stats().forEach((k, v) -> line("stats.tsv", k + "\t" + v));
        Guard.uncovered().forEach(u -> line("uncovered.txt", u));
        if (letters.contains("s")) {
            Trials.run();
            point("trials-end");
        }
    }

    /**
     * What the JVM was about to define, before the transform: Mixin's output. Mixin names each
     * launch with a random UUID and writes it into what it merges, so that is blanked first.
     */
    private static final class Digests implements ClassFileTransformer {
        private static final java.util.regex.Pattern SESSION = java.util.regex.Pattern.compile(
            "[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}|(?<=[mf]d\\$?)[0-9a-f]{6}(?=\\$)");
        private final BufferedWriter out;

        Digests() throws IOException {
            out = Files.newBufferedWriter(run.resolve("digests.tsv"));
        }

        @Override public synchronized byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
            if (l == null || c != null) return null;
            try {
                String text = new String(b, StandardCharsets.ISO_8859_1);
                String same = SESSION.matcher(text).replaceAll(x -> "0".repeat(x.group().length()));
                out.write(n + "\t" + WorldTable.sha256(same.getBytes(StandardCharsets.ISO_8859_1)) + "\n");
                out.flush();
            } catch (IOException e) {
                throw new java.io.UncheckedIOException(e);
            }
            return null;
        }
    }

    /** Every method Mixin merged into a world class of the game, with the Mixin it came from. */
    private static final class Merged implements ClassFileTransformer {
        @Override public byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
            WorldTable.Type t = l == null || c != null ? null : table.type(n);
            if (t == null || !t.world()) return null;
            for (MethodModel m : ClassFile.of().parse(b).methods()) {
                m.findAttribute(Attributes.runtimeVisibleAnnotations()).ifPresent(a -> a.annotations().forEach(x -> {
                    if (!x.className().stringValue().endsWith("/MixinMerged;")) return;
                    x.elements().forEach(e -> {
                        if (e.name().equalsString("mixin") && e.value() instanceof AnnotationValue.OfString v) {
                            line("merged.tsv", n + "\t" + m.methodName().stringValue() + "\t" + v.stringValue());
                        }
                    });
                }));
            }
            return null;
        }
    }

    private static final class Hook implements ClassFileTransformer {
        private static final ClassDesc RIG = ClassDesc.of(Rig.class.getName());
        private static final MethodTypeDesc NAMED = MethodTypeDesc.of(ConstantDescs.CD_void, ConstantDescs.CD_String);

        @Override public byte[] transform(ClassLoader l, String n, Class<?> c, ProtectionDomain d, byte[] b) {
            if ("net/minecraft/server/Main".equals(n)) {
                ClassFile cf = ClassFile.of(ClassFile.ClassHierarchyResolverOption.of(
                    java.lang.classfile.ClassHierarchyResolver.ofResourceParsing(l)));
                return cf.transformClass(cf.parse(b), (cb, e) -> {
                    if (!(e instanceof MethodModel m) || !m.methodName().equalsString("main")) {
                        cb.with(e);
                        return;
                    }
                    cb.transformMethod(m, MethodTransform.transformingCode((x, y) -> {
                        x.with(y);
                        if (y instanceof InvokeInstruction i && i.name().equalsString("startTimerHackThread")) {
                            x.invokestatic(RIG, "frozen", ConstantDescs.MTD_void);
                        }
                    }));
                });
            }
            if (!"net/fabricmc/loader/impl/FabricLoaderImpl".equals(n)) return null;
            ClassFile cf = ClassFile.of();
            return cf.transformClass(cf.parse(b), (cb, e) -> {
                if (!(e instanceof MethodModel m) || !m.methodName().equalsString("invokeEntrypoints")) {
                    cb.with(e);
                    return;
                }
                cb.transformMethod(m, MethodTransform.transformingCode(new CodeTransform() {
                    @Override public void atStart(CodeBuilder x) {
                        x.aload(1).invokestatic(RIG, "stage", NAMED);
                    }

                    @Override public void accept(CodeBuilder x, CodeElement e) {
                        if (e instanceof InvokeInstruction i && i.name().equalsString("gatherExceptions")) {
                            x.invokestatic(RIG, "fail", ConstantDescs.MTD_void);
                        }
                        if (e instanceof ReturnInstruction) x.aload(1).invokestatic(RIG, "stageDone", NAMED);
                        x.with(e);
                        if (e instanceof InvokeInstruction i && i.name().equalsString("accept")) {
                            x.invokestatic(RIG, "ok", ConstantDescs.MTD_void);
                        }
                    }
                }));
            });
        }
    }
}
