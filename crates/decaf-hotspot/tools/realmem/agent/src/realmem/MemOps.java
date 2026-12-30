package realmem;

import java.io.*;
import java.lang.instrument.Instrumentation;
import java.lang.reflect.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.MessageDigest;
import java.util.*;

/**
 * Post-freeze operations: registry verification dump, thread census,
 * release ladder / combined releases, ZipFS reload & BlockState identity verification,
 * and late-class-load Mixin digest checks.
 */
public final class MemOps {
    public static void onPostFreeze(Instrumentation inst, String runDir, String ops) {
        try {
            ClassLoader knotCl = RealMemHelper.findKnotClassLoader(inst);
            if (hasOp(ops, "dump-reg")) {
                dumpRegistries(inst, new File(runDir, "registry.tsv"));
            }
            if (hasOp(ops, "threads")) {
                dumpThreads(new File(runDir, "threads.tsv"));
            }

            // Capture pre-release probes for verification if requested.
            Path cachedZipPath = null;
            byte[] cachedZipBytes = null;
            if (hasOp(ops, "verify") || hasOp(ops, "ladder") || hasOp(ops, "all")) {
                cachedZipPath = pickSampleModRootFile(knotCl);
                if (cachedZipPath != null) {
                    cachedZipBytes = Files.readAllBytes(cachedZipPath);
                }
            }

            List<RealMemHelper.Stats> stats = new ArrayList<>();
            if (hasOp(ops, "datapacks") || hasOp(ops, "dp-opt")) {
                Path packsDir = Path.of(runDir, "empty-datapacks");
                String[] dpInfo = DataPackRunner.load(knotCl, packsDir);
                try (PrintWriter w = new PrintWriter(new OutputStreamWriter(new FileOutputStream(new File(runDir, "datapacks.txt")), StandardCharsets.UTF_8))) {
                    for (String line : dpInfo) w.println(line);
                }
                Hook.checkpoint("after-datapacks-raw");
                if (hasOp(ops, "dp-opt")) {
                    stats.addAll(RealMemHelper.releaseAllSafe(knotCl));
                    Hook.checkpoint("after-datapacks-opt");
                    RealMemHelper.cardCleanYoungGc();
                    Hook.checkpoint("after-datapacks-cardclean");
                }
            } else if (hasOp(ops, "ladder")) {
                stats.add(RealMemHelper.releaseMemoryReserve(knotCl));
                Hook.checkpoint("after-r1-memreserve");
                stats.add(RealMemHelper.closeIdleJarLoaders(knotCl));
                Hook.checkpoint("after-r2-jarclose");
                stats.add(RealMemHelper.evictIdleZipFileSystems());
                Hook.checkpoint("after-r3-zipfs");
                stats.add(RealMemHelper.releaseCompletedMixinState(knotCl));
                Hook.checkpoint("after-r4-mixin");
                stats.add(RealMemHelper.deduplicateBlockStateCaches(knotCl));
                Hook.checkpoint("after-r5-blockcache");
                stats.add(RealMemHelper.releaseLoadedGamePatches(knotCl));
                Hook.checkpoint("after-r6-all");
            } else if (hasOp(ops, "all")) {
                stats.addAll(RealMemHelper.releaseAllSafe(knotCl));
                Hook.checkpoint("after-release");
                if (hasOp(ops, "cardclean")) {
                    RealMemHelper.cardCleanYoungGc();
                    Hook.checkpoint("after-cardclean");
                }
            } else {
                boolean any = false;
                if (hasOp(ops, "memreserve")) { stats.add(RealMemHelper.releaseMemoryReserve(knotCl)); any = true; }
                if (hasOp(ops, "jarclose"))   { stats.add(RealMemHelper.closeIdleJarLoaders(knotCl)); any = true; }
                if (hasOp(ops, "zipfs"))      { stats.add(RealMemHelper.evictIdleZipFileSystems()); any = true; }
                if (hasOp(ops, "mixin"))      { stats.add(RealMemHelper.releaseCompletedMixinState(knotCl)); any = true; }
                if (hasOp(ops, "blockcache")) { stats.add(RealMemHelper.deduplicateBlockStateCaches(knotCl)); any = true; }
                if (hasOp(ops, "loader-misc")){ stats.add(RealMemHelper.releaseLoadedGamePatches(knotCl)); any = true; }
                if (any) Hook.checkpoint("after-release");
            }

            if (!stats.isEmpty()) {
                try (PrintWriter w = new PrintWriter(new OutputStreamWriter(new FileOutputStream(new File(runDir, "release-stats.tsv")), StandardCharsets.UTF_8))) {
                    for (RealMemHelper.Stats s : stats) {
                        w.println(s.name() + "\t" + s.count() + "\t" + s.detail());
                    }
                }
            }

            if (hasOp(ops, "hold30")) {
                Thread.sleep(30_000L);
                Hook.checkpoint("after-hold30");
            }

            // Post-release functional verifications (after checkpoints so they don't pollute steady-state RSS).
            if (cachedZipPath != null && cachedZipBytes != null) {
                verifyCachedZipPath(cachedZipPath, cachedZipBytes, new File(runDir, "verify-zipfs.txt"));
            }
            if (hasOp(ops, "late-check")) {
                checkLateClassLoads(knotCl, new File(runDir, "late-digests.tsv"));
            }
        } catch (Throwable t) {
            t.printStackTrace();
            try (PrintWriter w = new PrintWriter(new FileWriter(new File(runDir, "memops-error.txt"), true))) {
                t.printStackTrace(w);
            } catch (IOException ignored) {
            }
        }
    }

    static Path pickSampleModRootFile(ClassLoader knotCl) throws Exception {
        Class<?> flClass = Class.forName("net.fabricmc.loader.impl.FabricLoaderImpl", false, knotCl);
        Object fl = flClass.getField("INSTANCE").get(null);
        @SuppressWarnings("unchecked")
        Collection<?> mods = (Collection<?>) flClass.getMethod("getAllMods").invoke(fl);
        for (Object mc : mods) {
            @SuppressWarnings("unchecked")
            List<Path> roots = (List<Path>) mc.getClass().getMethod("getRootPaths").invoke(mc);
            for (Path r : roots) {
                if ("jar".equals(r.getFileSystem().provider().getScheme())) {
                    Path fmj = r.resolve("fabric.mod.json");
                    if (Files.isRegularFile(fmj)) return fmj;
                }
            }
        }
        return null;
    }

    static void verifyCachedZipPath(Path p, byte[] expected, File out) throws IOException {
        boolean isOpenBefore = p.getFileSystem().isOpen();
        boolean exists = Files.exists(p);
        byte[] actual = Files.readAllBytes(p);
        boolean bytesEq = Arrays.equals(expected, actual);
        int dirEntries = 0;
        try (var ds = Files.newDirectoryStream(p.getParent())) {
            for (Path ignored : ds) dirEntries++;
        }
        boolean isOpenAfter = p.getFileSystem().isOpen();
        try (PrintWriter w = new PrintWriter(new OutputStreamWriter(new FileOutputStream(out), StandardCharsets.UTF_8))) {
            w.println("path=" + p);
            w.println("fs_open_before=" + isOpenBefore);
            w.println("exists=" + exists);
            w.println("bytes_equal=" + bytesEq + " len=" + actual.length);
            w.println("dir_entries=" + dirEntries);
            w.println("fs_open_after=" + isOpenAfter);
        }
        if (!isOpenBefore || !exists || !bytesEq || dirEntries == 0 || !isOpenAfter) {
            throw new AssertionError("Cached ZipPath verification failed!");
        }
    }

    static boolean hasOp(String ops, String name) {
        if (ops == null || ops.isEmpty() || "none".equals(ops)) return false;
        for (String p : ops.split("\\+")) {
            if (p.equals(name)) return true;
        }
        return false;
    }

    static void dumpThreads(File out) throws IOException {
        Map<Thread, StackTraceElement[]> all = Thread.getAllStackTraces();
        List<Thread> list = new ArrayList<>(all.keySet());
        list.sort(Comparator.comparing(Thread::getName));
        try (PrintWriter w = new PrintWriter(new OutputStreamWriter(new FileOutputStream(out), StandardCharsets.UTF_8))) {
            w.println("name\tdaemon\tstate\tgroup\tcl\ttop_frame");
            for (Thread t : list) {
                StackTraceElement[] st = all.get(t);
                String top = (st != null && st.length > 0) ? st[0].toString() : "-";
                String grp = t.getThreadGroup() != null ? t.getThreadGroup().getName() : "-";
                String cl = t.getContextClassLoader() != null ? t.getContextClassLoader().getClass().getName() : "boot";
                w.println(t.getName() + "\t" + t.isDaemon() + "\t" + t.getState() + "\t" + grp + "\t" + cl + "\t" + top);
            }
        }
    }

    static Method find1(Object o, String name) {
        for (Class<?> c = o.getClass(); c != null; c = c.getSuperclass()) {
            for (Method m : c.getMethods()) {
                if (m.getName().equals(name) && m.getParameterCount() == 1) {
                    m.setAccessible(true);
                    return m;
                }
            }
        }
        throw new IllegalStateException("method not found: " + name + " on " + o.getClass());
    }

    static void dumpRegistries(Instrumentation inst, File out) throws Exception {
        for (Class<?> c : inst.getAllLoadedClasses()) {
            if ("net.minecraft.core.registries.BuiltInRegistries".equals(c.getName())) {
                try (PrintWriter w = new PrintWriter(new OutputStreamWriter(new FileOutputStream(out), StandardCharsets.UTF_8))) {
                    Object root = c.getField("REGISTRY").get(null);
                    Method rootKey = find1(root, "getKey");
                    int r = 0;
                    for (Object reg : (Iterable<?>) root) {
                        Object regName = rootKey.invoke(root, reg);
                        w.println("all\tROOT\t" + (r++) + "\t" + regName);
                        Method key = find1(reg, "getKey");
                        int i = 0;
                        for (Object entry : (Iterable<?>) reg) {
                            w.println("all\t" + regName + "\t" + (i++) + "\t" + key.invoke(reg, entry));
                        }
                    }
                }
                return;
            }
        }
        throw new IllegalStateException("BuiltInRegistries not loaded");
    }

    static void checkLateClassLoads(ClassLoader knotCl, File out) throws Exception {
        Field df = knotCl.getClass().getDeclaredField("delegate");
        df.setAccessible(true);
        Object delegate = df.get(knotCl);
        Method getPost = delegate.getClass().getDeclaredMethod("getPostMixinClassByteArray", String.class, boolean.class);
        getPost.setAccessible(true);
        Method isLoaded = delegate.getClass().getDeclaredMethod("isClassLoaded", String.class);
        isLoaded.setAccessible(true);

        Field mtf = delegate.getClass().getDeclaredField("mixinTransformer");
        mtf.setAccessible(true);
        Object processor = RealMemHelper.findMixinProcessor(mtf.get(delegate));
        Field sidf = processor.getClass().getDeclaredField("sessionId");
        sidf.setAccessible(true);
        String sessionId = (String) sidf.get(processor);
        byte[] sidBytes = sessionId != null ? sessionId.getBytes(StandardCharsets.UTF_8) : null;
        byte[] zeroSid = "00000000-0000-0000-0000-000000000000".getBytes(StandardCharsets.UTF_8);

        Field cf = processor.getClass().getDeclaredField("configs");
        cf.setAccessible(true);
        List<?> configs = (List<?>) cf.get(processor);

        TreeSet<String> targets = new TreeSet<>();
        for (Object cfg : configs) {
            Method gt = cfg.getClass().getMethod("getTargets");
            gt.setAccessible(true);
            @SuppressWarnings("unchecked")
            Collection<String> ts = (Collection<String>) gt.invoke(cfg);
            if (ts != null) targets.addAll(ts);
        }

        List<String> unloaded = new ArrayList<>();
        for (String t : targets) {
            String dot = t.replace('/', '.');
            if (!(Boolean) isLoaded.invoke(delegate, dot)) {
                unloaded.add(dot);
            }
        }

        MessageDigest sha = MessageDigest.getInstance("SHA-256");
        try (PrintWriter w = new PrintWriter(new OutputStreamWriter(new FileOutputStream(out), StandardCharsets.UTF_8))) {
            w.println("# total_targets=" + targets.size() + " unloaded_targets=" + unloaded.size());
            int step = Math.max(1, unloaded.size() / 30);
            int checked = 0;
            for (int i = 0; i < unloaded.size() && checked < 30; i += step) {
                String cls = unloaded.get(i);
                try {
                    byte[] bytes = (byte[]) getPost.invoke(delegate, cls, true);
                    if (bytes == null) {
                        w.println(cls + "\tNULL\t0");
                    } else {
                        // Normalize MixinProcessor's per-JVM random UUID sessionId (in @MixinMerged)
                        // and MethodMapper's load-order-dependent 3-letter class UID ($[a-z]{3}[0-9a-f]{3}$)
                        // so identical transformed bytecode produces identical SHA-256 across JVM runs.
                        byte[] norm = normalizeBytes(bytes, sidBytes, zeroSid);
                        norm = normalizeMixinUid(norm);
                        sha.reset();
                        byte[] d = sha.digest(norm);
                        w.println(cls + "\t" + hex(d) + "\t" + bytes.length);
                    }
                    checked++;
                } catch (Throwable ex) {
                    Throwable cause = ex instanceof InvocationTargetException ite ? ite.getCause() : ex;
                    w.println(cls + "\tERR:" + cause.getClass().getName() + ":" + cause.getMessage() + "\t0");
                    checked++;
                }
            }
        }
    }

    static byte[] normalizeBytes(byte[] src, byte[] needle, byte[] repl) {
        if (needle == null || needle.length == 0 || needle.length != repl.length || src.length < needle.length) {
            return src;
        }
        byte[] out = src.clone();
        int lim = out.length - needle.length;
        for (int i = 0; i <= lim; i++) {
            boolean match = true;
            for (int j = 0; j < needle.length; j++) {
                if (out[i + j] != needle[j]) { match = false; break; }
            }
            if (match) {
                System.arraycopy(repl, 0, out, i, repl.length);
                i += needle.length - 1;
            }
        }
        return out;
    }

    /** Normalize Mixin MethodMapper's load-order-dependent $<3 lowercase letters><3 hex digits>$ token. */
    static byte[] normalizeMixinUid(byte[] src) {
        byte[] out = src;
        for (int i = 0; i + 7 < out.length; i++) {
            if (out[i] == '$' && out[i + 7] == '$'
                && isLower(out[i + 1]) && isLower(out[i + 2]) && isLower(out[i + 3])
                && isHex(out[i + 4]) && isHex(out[i + 5]) && isHex(out[i + 6])) {
                if (out == src) out = src.clone();
                out[i + 1] = 'z'; out[i + 2] = 'z'; out[i + 3] = 'z';
                i += 7;
            }
        }
        return out;
    }

    static boolean isLower(byte b) { return b >= 'a' && b <= 'z'; }
    static boolean isHex(byte b) { return (b >= '0' && b <= '9') || (b >= 'a' && b <= 'f'); }

    static String hex(byte[] b) {
        StringBuilder sb = new StringBuilder(b.length * 2);
        for (byte x : b) {
            sb.append(Character.forDigit((x >> 4) & 0xf, 16));
            sb.append(Character.forDigit(x & 0xf, 16));
        }
        return sb.toString();
    }
}
