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
 *     {@code getClass} is counted ({@code FileStreams.jdkClass}: the {@code decaf.rt.mixin.impl}
 *     classes).</li>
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
 * <li>A null message at a logged level (review r19 B1'): Fabric's
 *     {@code Log.log(LogHandler, LogLevel, LogCategory, String, Throwable)} calls
 *     {@code msg.trim()} first (offset 7), so it throws the JVM's helpful
 *     {@code NullPointerException}, "Cannot invoke "String.trim()" because "msg" is null" (Loader
 *     is compiled with its local names, and neither launch turns
 *     {@code -XX:ShowCodeDetailsInExceptionMessages} off). Below the logged levels nothing runs.</li>
 * </ul>
 * The other {@code ILogger} members ({@code debug}, {@code info}, ... and {@code catching(Throwable)})
 * are {@code LoggerAdapterAbstract}'s, shared code that calls these. What Fabric's Log4j handler
 * then does with a logged exception (rendering its stack trace, causes and suppressed
 * exceptions through each of the three appenders of Mojang's {@code log4j2.xml}, whose
 * {@code AppenderControl} swallows what a callback throws) can run a mod's code. Review r19 B2':
 * so a logged exception is written only when every throwable in its cause and suppressed graph
 * is trusted, and counted otherwise. A class is trusted ({@link #trustedClass}) when its whole
 * class chain is Mixin's own {@code org.spongepowered.asm} classes, or {@code java.base} classes
 * that hold nothing a mod could supply (re-review 2 B1: being boot-loaded is not enough). A game library's exception
 * (Brigadier's {@code CommandSyntaxException} renders a mod's {@code Message}, Commons Lang's
 * {@code ContextedRuntimeException} a mod's context value) is not trusted. A null throwable to
 * {@code catching} or {@code throwing} is counted too (the JDK's NullPointerException text names
 * Fabric's frame).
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
        if (message == null) throw nullMessage();
        String msg = message;
        Throwable exc = null;
        // MixinLogger#log(Level, String, Object...), offsets 19-309 (a null message is Fabric's
        // NullPointerException above, whatever the parameters).
        if (params != null && params.length > 0) {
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
        emit(level, msg, exc, "(Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;[Ljava/lang/Object;)V");
    }

    @Override
    public void log(Level level, String message, Throwable t) {
        if (!logged(level)) return;
        if (message == null) throw nullMessage();
        emit(level, message, t, "(Lorg/spongepowered/asm/logging/Level;Ljava/lang/String;Ljava/lang/Throwable;)V");
    }

    /**
     * Review r19 B1': what Fabric's {@code Log.log} throws for a null message at a logged level,
     * the JVM's helpful text for its {@code msg.trim()} (the class comment).
     */
    private static NullPointerException nullMessage() {
        return new NullPointerException("Cannot invoke \"String.trim()\" because \"msg\" is null");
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

    /** The loader that defined Mixin's own classes (the parent's {@code sponge-mixin} jar). */
    private static final ClassLoader MIXIN = Level.class.getClassLoader();

    /**
     * Review r19 B2': whether rendering an instance of {@code type} runs only code Decaf trusts
     * not to reach a mod. Every class from {@code type} up to {@code Throwable} must be one of:
     * <ul>
     * <li>Mixin's ({@code org.spongepowered.asm.}, defined by the loader that defined Mixin). All
     *     42 of sponge-mixin 0.17.5's throwables render from their own strings: only
     *     {@code MixinException} overrides {@code getMessage}, and it appends a string it built
     *     in its constructor.</li>
     * <li>Re-review 2 B1: a {@code java.base} class ({@link #renderOnly}) that holds nothing a
     *     mod supplied. Being boot-loaded is not enough. {@code java.management}'s
     *     {@code BadBinaryOpValueExpException} is boot-loaded, keeps the mod's {@code ValueExp}
     *     and calls its {@code toString} on every {@code toString} of its own.</li>
     * </ul>
     * A game library's or a mod's class is never trusted. Nor is any JDK class outside those
     * rules ({@code java.xml}'s {@code TransformerException} holds a {@code SourceLocator}).
     * Logging an untrusted throwable is counted.
     */
    static boolean trustedClass(Class<?> type) {
        for (Class<?> c = type; c != null; c = c.getSuperclass()) {
            ClassLoader loader = c.getClassLoader();
            if (loader == null) {
                if (!RENDER_ONLY.get(c)) return false;
                continue;
            }
            if (loader == MIXIN && c.getName().startsWith("org.spongepowered.asm.")) continue;
            return false;
        }
        return true;
    }

    private static final ClassValue<Boolean> RENDER_ONLY = new ClassValue<>() {
        @Override protected Boolean computeValue(Class<?> type) { return renderOnly(type); }
    };

    /**
     * Re-review 2 B1, the structural rule: {@code type} is in {@code java.base}, and each instance
     * field it declares is a primitive, a {@code String}, a primitive array or a {@code Class}.
     * Rendering such a class reads only values that run no mod code. {@code Class#getName} is
     * final, and the JDK computes it.
     *
     * <p>{@code Throwable}'s own fields are not judged here. {@link #bootChain} walks its cause
     * and suppressed list, and its message is a {@code String}. Two {@code java.base} classes keep
     * their cause in a field of their own, and {@code getCause} returns that field, so
     * {@link #bootChain} walks it too:
     * <ul>
     * <li>{@code InvocationTargetException#target};</li>
     * <li>{@code WriteAbortedException#detail}, whose {@code getMessage} renders it.</li>
     * </ul>
     * The other {@code java.base} throwables that hold an object do not pass, even where the JDK
     * would not render it today:
     * <ul>
     * <li>{@code UnsupportedCallbackException}, a {@code Callback};</li>
     * <li>{@code AccessControlException}, a {@code Permission};</li>
     * <li>{@code CertPathValidatorException}, a {@code CertPath};</li>
     * <li>{@code CertificateRevokedException}, a {@code Map}, a {@code Date} and a principal;</li>
     * <li>{@code AnnotationTypeMismatchException}, a {@code Method}.</li>
     * </ul>
     * The rule is a field check, not a list of names, so a JDK update that adds an object field
     * to a throwable stops trusting it.
     */
    static boolean renderOnly(Class<?> type) {
        if (type == Throwable.class) return true;
        if (type.getModule() != Throwable.class.getModule()) return false;
        for (var f : type.getDeclaredFields()) {
            if (java.lang.reflect.Modifier.isStatic(f.getModifiers())) continue;
            Class<?> t = f.getType();
            if (t.isPrimitive() || t == String.class || t == Class.class
                    || t.isArray() && t.getComponentType().isPrimitive()) continue;
            String key = type.getName() + "#" + f.getName();
            if (key.equals("java.lang.reflect.InvocationTargetException#target")
                    || key.equals("java.io.WriteAbortedException#detail")) continue;
            return false;
        }
        return true;
    }

    /**
     * Whether {@code t} and every throwable its cause and suppressed graph reaches are of trusted
     * classes. A node's class is checked before its {@code getCause} or {@code getSuppressed} runs,
     * so no untrusted override is ever called here.
     */
    private static boolean bootChain(Throwable t, java.util.Set<Throwable> seen) {
        if (t == null || !seen.add(t)) return true;
        if (!trustedClass(t.getClass())) return false;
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
