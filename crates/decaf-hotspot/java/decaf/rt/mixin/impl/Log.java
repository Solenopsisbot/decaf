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
 * Mixin's log. Warnings and errors go to the host console sink ({@link Boundary#console}),
 * never the process's own stderr, as every other log line a mod set produces does. The last
 * {@value #KEPT} of them are also kept for the launcher's report. Lower levels are dropped
 * unless {@code -Ddecaf.mixin.verbose=true}.
 */
final class Log extends LoggerAdapterAbstract {
    private static final int KEPT = 32;
    private static final Map<String, Log> LOGGERS = new ConcurrentHashMap<>();
    private static final ArrayDeque<String> RECENT = new ArrayDeque<>();
    private static final boolean VERBOSE = Boolean.getBoolean("decaf.mixin.verbose");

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

    @Override
    public String getType() {
        return "Decaf console";
    }

    @Override
    public void catching(Level level, Throwable t) {
        log(level, "Catching " + t, t);
    }

    @Override
    public void log(Level level, String message, Object... params) {
        var formatted = new FormattedMessage(message, params);
        write(level, formatted.getMessage(), formatted.hasThrowable() ? formatted.getThrowable() : null);
    }

    @Override
    public void log(Level level, String message, Throwable t) {
        write(level, message, t);
    }

    @Override
    public <T extends Throwable> T throwing(T t) {
        write(Level.WARN, "Throwing " + t, t);
        return t;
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
