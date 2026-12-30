package realmem;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;

/**
 * Bootstrap-classpath hook for checkpoints and entrypoint outcome recording.
 * Keeps zero references to game/mod objects so it never skews live-heap measurements.
 */
public final class Hook {
    static String dir;
    static String ops;
    static long t0;
    static long parked;
    static int depth;
    static int okCount;
    static int failCount;
    static boolean parkServerEnd;
    static boolean stopAfterFreeze = true;

    public static volatile Runnable onPostFreeze;
    public static volatile java.util.function.BiConsumer<Object, Boolean> zipFsReloader;
    public static volatile boolean zipFsHookInstalled;

    public static void ensureZipFs(Object zfs, boolean holdingWriteLock) {
        var r = zipFsReloader;
        if (r != null) r.accept(zfs, holdingWriteLock);
    }

    static final ThreadLocal<ArrayDeque<String[]>> STACK = ThreadLocal.withInitial(ArrayDeque::new);

    static void start(String d, String o) {
        dir = d;
        ops = o == null ? "none" : o;
        t0 = System.nanoTime();
        parkServerEnd = hasOp("park-server-end");
        stopAfterFreeze = !hasOp("no-stop");
        writePoint("premain", false);
    }

    public static boolean hasOp(String op) {
        if (ops == null || ops.isEmpty() || "none".equals(ops)) return false;
        for (String p : ops.split("\\+")) {
            if (p.equals(op)) return true;
        }
        return false;
    }

    public static synchronized void checkpoint(String name) {
        writePoint(name, true);
    }

    static synchronized void writePoint(String name, boolean park) {
        long now = System.nanoTime();
        String line = name + "\t" + ((now - t0 - parked) / 1_000_000L) + "\t" + ((now - t0) / 1_000_000L)
            + "\t" + Thread.currentThread().getName() + "\treturned=" + okCount + "\tthrew=" + failCount + "\n";
        appendFile(dir + "/points.tsv", line);
        if (!park) return;
        File ask = new File(dir, "ask." + name);
        File done = new File(dir, "done." + name);
        try {
            new FileOutputStream(ask).close();
            while (!done.exists()) {
                Thread.sleep(20);
            }
        } catch (IOException | InterruptedException e) {
            throw new RuntimeException(e);
        }
        parked += System.nanoTime() - now;
    }

    static void appendFile(String path, String text) {
        try (FileOutputStream f = new FileOutputStream(path, true)) {
            f.write(text.getBytes(StandardCharsets.UTF_8));
        } catch (IOException e) {
            throw new RuntimeException(e);
        }
    }

    public static void stage(String s) {
        depth++;
    }

    public static void stageDone(String s) {
        if (--depth == 0 && "server".equals(s) && parkServerEnd) {
            writePoint("server-end", true);
        }
    }

    static Object call(Object o, String ifaceName, String method) throws Exception {
        for (Class<?> c = o.getClass(); c != null; c = c.getSuperclass()) {
            for (Class<?> i : allInterfaces(c)) {
                if (i.getName().equals(ifaceName)) {
                    return i.getMethod(method).invoke(o);
                }
            }
        }
        throw new IllegalStateException(ifaceName);
    }

    static Set<Class<?>> allInterfaces(Class<?> c) {
        Set<Class<?>> s = new LinkedHashSet<>();
        for (Class<?> i : c.getInterfaces()) {
            s.add(i);
            s.addAll(allInterfaces(i));
        }
        return s;
    }

    public static void begin(String stage, Object container) {
        ArrayDeque<String[]> st = STACK.get();
        String def = "?";
        String mod = "?";
        try {
            Object mc = call(container, "net.fabricmc.loader.api.entrypoint.EntrypointContainer", "getProvider");
            Object md = call(mc, "net.fabricmc.loader.api.ModContainer", "getMetadata");
            mod = (String) call(md, "net.fabricmc.loader.api.metadata.ModMetadata", "getId");
            def = (String) call(container, "net.fabricmc.loader.api.entrypoint.EntrypointContainer", "getDefinition");
        } catch (Throwable t) {
            def = "?? " + t;
        }
        st.push(new String[]{stage, mod, def});
    }

    public static void ok() {
        end(null);
    }

    public static void fail(Throwable t) {
        end(t);
    }

    static void end(Throwable t) {
        ArrayDeque<String[]> st = STACK.get();
        String[] top = st.pop();
        if (st.isEmpty()) {
            if (t == null) {
                okCount++;
            } else {
                failCount++;
            }
            String status = t == null ? "returned" : ("threw: " + t.getClass().getName() + ": " + t.getMessage());
            appendFile(dir + "/outcomes.tsv", top[0] + "\t" + top[2] + "\t" + status + "\t" + top[1] + "\n");
        }
    }

    public static boolean postFreeze() {
        writePoint("post-freeze", true);
        Runnable r = onPostFreeze;
        if (r != null) {
            r.run();
        }
        if (stopAfterFreeze) {
            System.exit(0);
        }
        return stopAfterFreeze;
    }
}
