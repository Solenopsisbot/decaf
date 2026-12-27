package probe;

import com.mojang.logging.LogUtils;
import java.util.function.Supplier;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Minecraft's {@code LogUtils.getLogger()} from a mod (tests/mixin.rs,
 * {@code logutils_get_logger_is_the_callers_slf4j_logger}), one entrypoint per route. In the game
 * it is {@code LoggerFactory.getLogger(StackWalker.getCallerClass())}: the logger named after the
 * class whose code made the call, the same object {@code LoggerFactory.getLogger(thatName)}
 * returns.
 */
public class LogUtilsProbe {
    static void out(String s) {
        throw new AssertionError("OBSERVED " + s);
    }

    static String describe(Logger logger, Class<?> caller) {
        return logger.getName() + "/" + (logger == LoggerFactory.getLogger(caller.getName())) + "/"
                + logger.getClass().getName() + "/" + logger.isInfoEnabled();
    }

    /** A static field initializer, the usual idiom ({@code private static final Logger LOGGER}). */
    static final class Holder {
        static final Logger LOGGER = LogUtils.getLogger();
    }

    public static void field() {
        out(describe(Holder.LOGGER, Holder.class));
    }

    /** A call in a lambda body: the body is a method of this class, so this class is the caller. */
    public static void lambda() {
        Supplier<Logger> body = () -> LogUtils.getLogger();
        out(describe(body.get(), LogUtilsProbe.class));
    }

    /**
     * A method reference: in the game the lambda proxy (a hidden frame) calls {@code getLogger},
     * so the caller is whoever calls {@code get()}, which Decaf does not answer: the call counts.
     */
    public static void reference() {
        Supplier<Logger> reference = LogUtils::getLogger;
        reference.get(); // a counted placeholder: any use of it (even a null check) refuses
        out("reference");
    }
}
