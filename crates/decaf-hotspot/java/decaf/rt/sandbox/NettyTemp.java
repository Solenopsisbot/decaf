package decaf.rt.sandbox;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;

/**
 * M1 (docs/hotspot/sandbox.md, "Netty's platform checks"): the three {@code PlatformDependent}
 * members a declared launch answers by running the real one.
 *
 * <p>The answer is Fabric's when Netty's inputs are: the pinned netty-common jar in the parent
 * loader, the declared JVM and temporary directory, and no protected property Netty reads
 * written by a mod ({@link SystemProperties#nettyInputsUnchanged}). A mod's write of any other
 * property goes through to the real table, where Netty reads it as on Fabric. Running the
 * initializer is bounded: it reads its own jar and {@code /etc/os-release}, starts no thread and
 * writes no file or property (its {@code mkdirs} on the existing {@code /tmp} changes nothing).
 * Every other member, site, thread and launch keeps the ordinary count, except the same three
 * members in an undeclared client's config plugin ({@link #clientExact}, {@link #clientPlatform}).
 */
final class NettyTemp {
    private NettyTemp() {}

    static final String PLATFORM = "io/netty/util/internal/PlatformDependent";
    private static final String NETTY_COMMON =
            "9825ee68a0dc4cd2b53e2f532502401b2211bad9b77e8b04882d9e64487283ff";
    private static volatile Thread dispatch;
    /** Whether the standalone launcher runs a client with a declared client profile. */
    private static volatile boolean standaloneClient;

    // The standalone launcher, through JNI, before Mixin selection. An embedder never calls it.
    private static void standaloneClient() {
        standaloneClient = true;
    }

    // The standalone launcher calls this via JNI before selection and again before dispatch.
    // No property can opt in a reusable VM. Rust independently requires a declared session.
    private static boolean verify() {
        if (!inputsMatch()) return false;
        dispatch = Thread.currentThread();
        return true;
    }

    private static boolean inputsMatch() {
        return System.getProperty("io.netty.native.workdir") == null
                && System.getenv("TMPDIR") == null && initializerInputsMatch();
    }

    /**
     * What {@code PlatformDependent}'s initializer needs to write nothing on Linux. Its
     * {@code tmpdir0} returns at {@code java.io.tmpdir} when that is a directory, before it asks
     * for {@code TMPDIR}, and it never reads {@code io.netty.native.workdir}
     * ({@code NativeLibraryLoader} does).
     */
    private static boolean initializerInputsMatch() {
        try {
            Path tmp = Path.of("/tmp");
            return "Linux".equals(System.getProperty("os.name"))
                    && "/tmp".equals(System.getProperty("java.io.tmpdir"))
                    && System.getProperty("io.netty.tmpdir") == null
                    && Files.isDirectory(tmp, LinkOption.NOFOLLOW_LINKS)
                    && tmp.toRealPath().equals(tmp)
                    // No existing host path can alias the virtual install's parent.
                    && Files.notExists(Path.of("/horizon"), LinkOption.NOFOLLOW_LINKS);
        } catch (IOException | RuntimeException unavailable) {
            return false;
        }
    }

    /**
     * Whether the launch's temporary directory is {@code /tmp}, a directory this process may write,
     * outside every folder the file model holds. The JDK keeps the property's first value, so a mod
     * that wrote it, or may have, ends the answer.
     */
    static boolean temporaryDirectory(ClassLoader loader) {
        return loader != null && loader == decaf.rt.Driver.loader && initializerInputsMatch()
                && Files.isWritable(Path.of("/tmp")) && SystemProperties.nettyInputsUnchanged(loader);
    }

    /** The parent's {@code PlatformDependent}, once its jar's hash matched (one launch per JVM). */
    private static volatile Class<?> pinned;

    /** The real member, initializing Netty if this is its first use; what it throws is the answer too. */
    static Object answer(String name, String desc) throws Throwable {
        return java.lang.invoke.MethodHandles.publicLookup().findStatic(pinned, name,
                java.lang.invoke.MethodType.fromMethodDescriptorString(desc, pinned.getClassLoader())).invoke();
    }

    /** Whether the site's answer is the real member's (see the class comment). Never initializes it. */
    static boolean exact(ClassLoader loader, String name, String desc) {
        // Only the declared launch's own thread. An inline task (test hooks only today) stands for
        // another thread's run: its count keeps the ordinary effect.
        if (Thread.currentThread() != dispatch || InlineExecutor.inTask() || loader != decaf.rt.Driver.loader
                || loader == null || !LibraryPolicy.library(PLATFORM)) return false;
        return member(name, desc) && pin(loader) && inputsMatch()
                && SystemProperties.nettyInputsUnchanged(loader);
    }

    private static boolean member(String name, String desc) {
        return switch (name) {
            case "isWindows", "isJ9Jvm" -> desc.equals("()Z");
            case "newMpscQueue" -> desc.equals("()Ljava/util/Queue;");
            default -> false;
        };
    }

    /**
     * The three members in a config plugin of the standalone launcher's client. Its reference is
     * real Fabric in a JVM with this one's build, options and environment, so the real member
     * answers for it, on the {@link #clientPlatform} conditions. {@code TMPDIR} may be set: with
     * {@code java.io.tmpdir} a directory the initializer never asks for it. The queue is JCTools'
     * atomic-array one unless the JVM's own options allow {@code Unsafe}, and it follows them here
     * as it does there. {@code JDK_JAVA_OPTIONS} would reach the {@code java} command alone. An
     * embedded client has another process's options, and stays counted.
     */
    static boolean clientExact(ClassLoader loader, String name, String desc) {
        return standaloneClient && member(name, desc) && System.getenv("JDK_JAVA_OPTIONS") == null
                && clientInputs(loader);
    }

    /**
     * Whether an embedded client's config plugin asks {@code isWindows()} while Mixin selects, and
     * the real member can answer it without touching a file the model holds. The flag is a function
     * of {@code os.name} alone, which {@link SystemProperties} answers exactly on every launch, so
     * {@code TMPDIR} cannot change it. It and the embedder's JVM options can change other members,
     * which stay counted with their root mark.
     */
    static boolean clientPlatform(ClassLoader loader, String name, String desc) {
        return name.equals("isWindows") && desc.equals("()Z") && clientInputs(loader);
    }

    private static boolean clientInputs(ClassLoader loader) {
        return PluginCalls.inWindow() && ModThreads.onDispatch() && loader != null
                && loader == decaf.rt.Driver.loader
                && decaf.rt.fabric.IMBlockerVersion.pinnedClient(loader) && LibraryPolicy.library(PLATFORM)
                && pin(loader) && initializerInputsMatch() && SystemProperties.nettyInputsUnchanged(loader);
    }

    /** Count the call without a file mark, then run the real member. */
    static Object answerClient(String name, String desc) throws Throwable {
        Boundary.countInert(PLATFORM, name, desc);
        return answer(name, desc);
    }

    /** Whether the loader's {@code PlatformDependent} is the parent's, from the pinned jar. */
    private static boolean pin(ClassLoader loader) {
        if (pinned != null) return true;
        try {
            // Boundary.link already resolved this owner without initialization. Do not
            // ask the mod for a resource or invoke the initializer to prove its effects.
            Class<?> platform = Class.forName(PLATFORM.replace('/', '.'), false, loader);
            if (platform.getClassLoader() != NettyTemp.class.getClassLoader()) return false;
            var source = platform.getProtectionDomain().getCodeSource();
            if (source == null || !"file".equals(source.getLocation().getProtocol())) return false;
            Path jar = Path.of(source.getLocation().toURI());
            if (!Files.isRegularFile(jar, LinkOption.NOFOLLOW_LINKS)) return false;
            var sha = MessageDigest.getInstance("SHA-256");
            try (var in = Files.newInputStream(jar)) {
                byte[] block = new byte[8192];
                for (int n; (n = in.read(block)) != -1;) sha.update(block, 0, n);
            }
            if (!NETTY_COMMON.equals(HexFormat.of().formatHex(sha.digest()))) return false;
            pinned = platform;
            return true;
        } catch (Exception | LinkageError unverified) {
            return false;
        }
    }
}
