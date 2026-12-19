package decaf.rt.sandbox;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.HexFormat;

/** Evidence for a scoped count, never permission to run Netty. */
final class NettyTemp {
    private NettyTemp() {}

    static final String PLATFORM = "io/netty/util/internal/PlatformDependent";
    private static final String NETTY_COMMON =
            "9825ee68a0dc4cd2b53e2f532502401b2211bad9b77e8b04882d9e64487283ff";
    private static volatile Thread dispatch;

    // The standalone launcher calls this via JNI before selection and again before dispatch.
    // No property can opt in a reusable VM. Rust independently requires a declared session.
    private static boolean verify() {
        if (!inputsMatch()) return false;
        dispatch = Thread.currentThread();
        return true;
    }

    private static boolean inputsMatch() {
        try {
            Path tmp = Path.of("/tmp");
            return "Linux".equals(System.getProperty("os.name"))
                    && "/tmp".equals(System.getProperty("java.io.tmpdir"))
                    && System.getProperty("io.netty.tmpdir") == null
                    && System.getProperty("io.netty.native.workdir") == null
                    && System.getenv("TMPDIR") == null
                    && Files.isDirectory(tmp, LinkOption.NOFOLLOW_LINKS)
                    && tmp.toRealPath().equals(tmp)
                    // No existing host path can alias the virtual install's parent.
                    && Files.notExists(Path.of("/horizon"), LinkOption.NOFOLLOW_LINKS);
        } catch (IOException | RuntimeException unavailable) {
            return false;
        }
    }

    static boolean scoped(ClassLoader loader, String name, String desc) {
        if (Thread.currentThread() != dispatch || loader != decaf.rt.Driver.loader
                || loader == null || !LibraryPolicy.library(PLATFORM)) return false;
        if (!(switch (name) {
            case "isWindows", "isJ9Jvm" -> desc.equals("()Z");
            case "newMpscQueue" -> desc.equals("()Ljava/util/Queue;");
            default -> false;
        })) return false;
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
            return NETTY_COMMON.equals(HexFormat.of().formatHex(sha.digest()))
                    && inputsMatch() && SystemProperties.nettyInputsUnchanged(loader);
        } catch (Exception | LinkageError unverified) {
            return false;
        }
    }
}
