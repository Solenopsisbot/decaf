package decaf.rt.island;

import java.io.IOException;
import java.io.InputStream;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Consumer;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;
import java.util.zip.ZipInputStream;

/**
 * A mod jar's files as {@link Island.ModFiles} streams them (I2): every class file and every
 * text resource ({@code fabric.mod.json}, Mixin configs, {@code META-INF/services}, other
 * configuration), each named {@code where!entry}. Binary assets (images, sounds, archives, native
 * libraries, models) are skipped: no write to island state or reflective name lives in them.
 */
public final class PackFiles {
    private PackFiles() {}

    /** The extensions of the binary formats. */
    private static final Set<String> BINARY = Set.of("png", "jpg", "jpeg", "gif", "ogg", "wav", "mp3", "nbt", "bin", "dat", "ttf", "otf",
            "so", "dll", "dylib", "jnilib", "zip", "gz", "xz", "bz2", "lzma", "zst", "webp", "ico", "icns", "psd", "blend", "bbmodel",
            "fsh", "vsh", "glsl");

    /** Files a thread takes at a time. */
    private static final int BATCH = 64;

    /**
     * Stream every jar of {@code jars}, on up to four threads: {@code out} is called on several
     * at once, in no order. Nested jars are not opened (a launch's class path already holds
     * every one Fabric selected). Only the entries streamed are inflated.
     */
    public static void read(List<Path> jars, Consumer<Island.PackFile> out) throws IOException {
        record Batch(String jar, ZipFile zip, List<ZipEntry> entries) {}
        List<ZipFile> open = new ArrayList<>();
        try {
            List<Batch> batches = new ArrayList<>();
            for (Path jar : jars) {
                ZipFile zip = new ZipFile(jar.toFile());
                open.add(zip);
                List<ZipEntry> entries = new ArrayList<>();
                for (var all = zip.entries(); all.hasMoreElements(); ) {
                    ZipEntry e = all.nextElement();
                    if (!e.isDirectory() && !e.getName().endsWith(".jar") && scanned(e.getName())) entries.add(e);
                }
                for (int i = 0; i < entries.size(); i += BATCH) {
                    batches.add(new Batch(jar.getFileName().toString(), zip, entries.subList(i, Math.min(entries.size(), i + BATCH))));
                }
            }
            AtomicInteger next = new AtomicInteger();
            AtomicReference<Throwable> failure = new AtomicReference<>();
            Runnable work = () -> {
                try {
                    for (int i; failure.get() == null && (i = next.getAndIncrement()) < batches.size(); ) {
                        Batch batch = batches.get(i);
                        for (ZipEntry e : batch.entries()) {
                            try (InputStream in = batch.zip().getInputStream(e)) {
                                out.accept(new Island.PackFile(batch.jar() + "!" + e.getName(), in.readAllBytes()));
                            }
                        }
                    }
                } catch (Throwable t) {
                    failure.compareAndSet(null, t);
                }
            };
            List<Thread> threads = new ArrayList<>();
            for (int i = 1; i < Math.min(4, Runtime.getRuntime().availableProcessors()); i++) {
                threads.add(Thread.ofPlatform().daemon().name("decaf-island-pack-" + i).inheritInheritableThreadLocals(false).start(work));
            }
            work.run();
            for (Thread t : threads) join(t);
            Throwable t = failure.get();
            if (t instanceof IOException e) throw e;
            if (t != null) throw new IllegalStateException("the pack scan failed: " + t, t);
        } finally {
            for (ZipFile zip : open) zip.close();
        }
    }

    /** Waits for {@code t} whatever happens: it reads files this method closes. */
    private static void join(Thread t) {
        boolean interrupted = false;
        while (true) {
            try {
                t.join();
                break;
            } catch (InterruptedException e) {
                interrupted = true;
            }
        }
        if (interrupted) Thread.currentThread().interrupt();
    }

    /** Whether a file of this name is streamed (class doc). */
    private static boolean scanned(String name) {
        return !BINARY.contains(name.substring(name.lastIndexOf('.') + 1).toLowerCase(java.util.Locale.ROOT));
    }

    /**
     * Stream the jar read from {@code in}. {@code nested}: also open every {@code .jar} inside it,
     * at any depth (the harness, which names only the root jars).
     */
    public static void read(String where, InputStream in, boolean nested, Consumer<Island.PackFile> out) throws IOException {
        ZipInputStream z = new ZipInputStream(in);
        for (ZipEntry e; (e = z.getNextEntry()) != null; ) {
            if (e.isDirectory()) continue;
            String name = e.getName();
            String path = where + "!" + name;
            if (name.endsWith(".jar")) {
                if (nested) read(path, new java.io.ByteArrayInputStream(z.readAllBytes()), true, out);
            } else if (scanned(name)) {
                out.accept(new Island.PackFile(path, z.readAllBytes()));
            }
        }
    }
}
