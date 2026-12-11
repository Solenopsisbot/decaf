package decaf.rt.mixin.impl;

import decaf.rt.sandbox.Boundary;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

import org.spongepowered.asm.logging.Level;
import org.spongepowered.asm.logging.LoggerAdapterAbstract;

/**
 * Mixin's log, the logger {@code IMixinService#getLogger} answers, which a mod can hold
 * (realpack-r18: MixinSquared's registrars log through it). What a mod can observe of it matches
 * Fabric Loader 0.20.1's own, {@code net.fabricmc.loader.impl.launch.knot.MixinLogger}
 * ({@code MixinServiceKnot#getLogger}), member by member (review r19 B2, from its bytecode):
 * <ul>
 * <li>{@code getId}: {@code LoggerAdapterAbstract}'s, which both extend: the name it was made
 *     with.</li>
 * <li>{@code getType}: {@code ldc "Fabric Mixin Logger"}.</li>
 * <li>{@code toString}, {@code hashCode}, {@code equals}: {@code Object}'s (MixinLogger
 *     overrides none), so {@code toString} names MixinLogger with the identity hash.
 *     {@code getClass} is counted ({@code FileStreams.jdkClass}: any {@code decaf.} class).</li>
 * <li>{@code catching(Level, Throwable)}: {@code log(level, "Catching ".concat(t.toString()), t)};
 *     {@code throwing(T)}: the same at {@code ERROR} with "Throwing ", returning {@code t}. Both
 *     call the throwable's {@code toString} whether or not the level is logged.</li>
 * <li>{@code log(Level, String, Object...)}: nothing unless the level is logged
 *     ({@code Log.shouldLog}: Fabric's Log4j handler asks the category's logger, and the
 *     dedicated server's {@code log4j2.xml} has root {@code INFO}, so FATAL to INFO are logged and
 *     DEBUG and TRACE are not; a null level is {@code INFO}, {@code EnumMap#getOrDefault}). A
 *     logged message is formatted by MixinLogger's own loop, ported below, which calls each
 *     consumed argument's {@code toString} (arrays through {@code Arrays.deepToString}) and takes a
 *     trailing unconsumed {@code Throwable} as the exception.</li>
 * <li>{@code log(Level, String, Throwable)}: straight to Fabric's {@code Log.log}.</li>
 * </ul>
 * The other {@code ILogger} members ({@code debug}, {@code info}, ... and {@code catching(Throwable)})
 * are {@code LoggerAdapterAbstract}'s, shared code that calls these. What Fabric's Log4j handler
 * then does with a logged exception (rendering its stack trace, causes and suppressed
 * exceptions) can run a mod's overrides; a logged exception whose chain has a mod's class (one
 * neither the JDK nor the host's libraries define) is counted instead, as is a null throwable to {@code catching} or
 * {@code throwing} (the JDK's NullPointerException text names Fabric's frame).
 *
 * <p>Warnings and errors go to the host console sink ({@link Boundary#console}), never the
 * process's own stderr, as every other log line a mod set produces does. The last {@value #KEPT}
 * of them are also kept for the launcher's report. Lower levels are dropped unless
 * {@code -Ddecaf.mixin.verbose=true}. The output is not something a mod can read back.
 */
final class Log extends LoggerAdapterAbstract {
    private static final int KEPT = 32;
    private static final Map<String, Log> LOGGERS = new ConcurrentHashMap<>();
    private static final ArrayDeque<String> RECENT = new ArrayDeque<>();
    private static final boolean VERBOSE = Boolean.getBoolean("decaf.mixin.verbose");
    private static final String OWNER = "org/spongepowered/asm/logging/ILogger";

    static Log get(String name) {
        return LOGGERS.computeIfAbsent(name, Log::new);
    }

    /** The most recent warnings and errors, oldest first. */
    static List<String> recent() {
        synchronized (RECENT) {
            return new ArrayList<>(RECENT);
        }
    }

    private Log(String name) {
        super(name);
    }

    /** {@code MixinLogger#getType}: {@code ldc "Fabric Mixin Logger"}. */
    @Override
    public String getType() {
        return "Fabric Mixin Logger";
    }

    /** {@code Object#toString} of a MixinLogger (identity hash, as {@code hashCode} is). */
    @Override
    public String toString() {
        return "net.fabricmc.loader.impl.launch.knot.MixinLogger@" + Integer.toHexString(hashCode());
    }

    @Override
    public void catching(Level level, Throwable t) {
        if (t == null) {
            Boundary.countTrusted(OWNER, "catching", "(Lorg/spongepowered/asm/logging/Level;Ljava/lang/Throwable;)V");
            return;
        }
        log(level, "Catching ".concat(t.toString()), t);
    }

    @Override
    public <T extends Throwable> T throwing(T t) {
        if (t == null) {
            Boundary.countTrusted(OWNER, "throwing", "(Ljava/lang/Throwable;)Ljava/lang/Throwable;");
            return null;
        }
        log(Level.ERROR, "Throwing ".concat(t.toString()), t);
        return t;
    }

    @Override
    public void log(Level level, String message, Object... params) {
        if (!logged(level)) return;
        String msg = message;
        Throwable exc = null;
        // MixinLogger#log(Level, String, Object...), offsets 19-309.
        if (params != null && params.length > 0) {
            if (msg == null) {
                if (params[0] instanceof Throwable t) exc = t;
            } else {
                StringBuilder sb = new StringBuilder(msg.length() + 20);
                int paramIdx = 0;
                boolean escaped = false;
                for (int i = 0, max = msg.length(); i < max; i++) {
                    char c = msg.charAt(i);
                    if (escaped) {
                        sb.append(c);
                        escaped = false;
                    } else if (c == '\\' && i + 1 < max) {
                        escaped = true;
                    } else if (c == '{' && i + 1 < max && msg.charAt(i + 1) == '}' && paramIdx < params.length) {
                        Object param = params[paramIdx++];
                        if (param == null) {
                            sb.append("null");
                        } else if (param.getClass().isArray()) {
                            String text = java.util.Arrays.deepToString(new Object[] {param});
                            sb.append(text, 1, text.length() - 1);
                        } else {
                            sb.append(param);
                        }
                        i++;
                    } else {
                        sb.append(c);
                    }
                }
                msg = sb.toString();
                if (paramIdx < params.length && params[params.length - 1] instanceof Throwable t) exc = t;
            }
        }
        emit(level, msg, exc, "(Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;[Ljava/lang/Object;)V");
    }

    @Override
    public void log(Level level, String message, Throwable t) {
        if (!logged(level)) return;
        emit(level, message, t, "(Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;Ljava/lang/Throwable;)V");
    }

    /** Whether Fabric logs {@code level} for the Mixin category (see the class comment). */
    private static boolean logged(Level level) {
        return (level == null ? Level.INFO : level).ordinal() <= Level.INFO.ordinal();
    }

    /** A logged line: counted if rendering {@code t} could run a mod's code, else written. */
    private void emit(Level level, String message, Throwable t, String desc) {
        if (t != null && !bootChain(t, java.util.Collections.newSetFromMap(new java.util.IdentityHashMap<>()))) {
            Boundary.countTrusted(OWNER, "log", desc);
            return;
        }
        write(level == null ? Level.INFO : level, message, t);
    }

    /**
     * Whether {@code t}, its causes and suppressed exceptions are all of trusted classes: the
     * JDK's, or the host's own libraries (Mixin logs its own exceptions here), defined by this
     * class's loader or one of its parents. A mod's class is defined by a mod loader below it.
     */
    private static boolean trusted(ClassLoader loader) {
        for (ClassLoader l = Log.class.getClassLoader(); l != null; l = l.getParent()) {
            if (l == loader) return true;
        }
        return loader == null;
    }

    private static boolean bootChain(Throwable t, java.util.Set<Throwable> seen) {
        if (t == null || !seen.add(t)) return true;
        if (!trusted(t.getClass().getClassLoader())) return false;
        if (!bootChain(t.getCause(), seen)) return false;
        for (Throwable s : t.getSuppressed()) {
            if (!bootChain(s, seen)) return false;
        }
        return true;
    }

    private void write(Level level, String message, Throwable t) {
        boolean important = level.ordinal() <= Level.WARN.ordinal();
        if (!important && !VERBOSE) return;
        String line = "[" + getId() + "/" + level + "] " + message + (t == null ? "" : ": " + t);
        if (important) {
            synchronized (RECENT) {
                if (RECENT.size() == KEPT) RECENT.removeFirst();
                RECENT.addLast(line);
            }
        }
        var out = Boundary.console(true);
        out.println(line);
        if (t != null && VERBOSE) t.printStackTrace(out);
        out.flush();
    }
}
