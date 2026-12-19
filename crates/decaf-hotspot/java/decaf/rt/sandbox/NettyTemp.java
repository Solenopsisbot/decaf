package decaf.rt.sandbox;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;

/** Evidence for a scoped count, never permission to run Netty. */
final class NettyTemp {
    private NettyTemp() {}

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
}
