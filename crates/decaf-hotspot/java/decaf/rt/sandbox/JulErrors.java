package decaf.rt.sandbox;

import decaf.rt.Bridge;
import java.io.PrintStream;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.logging.ErrorManager;
import java.util.logging.Handler;

/**
 * realpack-r6 NB1 (docs/hotspot/sandbox.md, "Logging"): no JUL handler a mod can reach reports
 * to the JDK's default {@link ErrorManager}, which prints to the host's real {@code System.err}.
 *
 * <p>A mod can only make a handler through {@code Handler.<init>} or {@code StreamHandler.<init>}
 * (every other JDK handler's constructor, and {@code ErrorManager}'s, is refused), so the
 * rewrite runs {@link #contain} on the new handler right after that JDK constructor returns,
 * before any more of the mod's constructor. It installs a {@link Contained} manager and records
 * the handler.
 *
 * <p>The JDK constructors call {@code setLevel}, {@code setFilter}, {@code setFormatter},
 * {@code setEncoding} and {@code setOutputStream} virtually, so a mod subclass's overrides run
 * while the handler still holds the JDK's manager. Every member that can reach a handler's
 * manager is therefore a GUARD site (Policy), and {@link #require} refuses it on a handler this
 * class has not contained: that window is the only place such a handler is visible.
 */
public final class JulErrors {
    private JulErrors() {}

    /** What the JDK's default manager does (print once), to the contained stderr. */
    static final class Contained extends ErrorManager {
        private boolean reported;

        @Override public synchronized void error(String msg, Exception ex, int code) {
            if (reported) return;
            reported = true;
            try {
                PrintStream err = Boundary.console(true);
                String text = "java.util.logging.ErrorManager: " + code;
                err.println(msg == null ? text : text + ": " + msg);
                if (ex != null) ex.printStackTrace(err);
            } catch (Throwable ignored) {
                // Nothing about a failed report may reach the host. (The JDK's `reportError`
                // would print a manager's own exception to the host's stderr.)
            }
        }
    }

    private static final String SET_ERROR_MANAGER =
            "java/util/logging/Handler#setErrorManager(Ljava/util/logging/ErrorManager;)V";

    /**
     * The rewrite's hook after a mod's {@code Handler}/{@code StreamHandler} constructor call.
     * A subclass that overrides {@code setErrorManager} is refused: calling the override would run
     * mod code here, and it need not install the manager.
     */
    public static void contain(Handler handler) {
        try {
            if (handler.getClass().getMethod("setErrorManager", ErrorManager.class).getDeclaringClass()
                    != Handler.class) {
                throw Bridge.refuse(SET_ERROR_MANAGER);
            }
        } catch (NoSuchMethodException impossible) {
            throw new AssertionError(impossible);
        }
        handler.setErrorManager(new Contained());
        add(handler);
    }

    /** The runtime's own handler (Boundary's root handler), already given a contained manager. */
    static void register(Handler handler) {
        add(handler);
    }

    /** A GUARD site's check: {@code handler} (when it is one) must have been contained. */
    static void require(Object handler, String member) {
        if (handler instanceof Handler && !contains(handler)) throw Bridge.refuse(member);
    }

    // An identity set that does not keep handlers alive. `WeakHashMap` would call the mod's
    // `equals`/`hashCode` overrides.
    private static final ReferenceQueue<Handler> QUEUE = new ReferenceQueue<>();
    private static final HashMap<Integer, ArrayList<Entry>> ENTRIES = new HashMap<>();

    private static final class Entry extends WeakReference<Handler> {
        final int hash;

        Entry(Handler handler) {
            super(handler, QUEUE);
            hash = System.identityHashCode(handler);
        }
    }

    private static synchronized void add(Handler handler) {
        expunge();
        ENTRIES.computeIfAbsent(System.identityHashCode(handler), k -> new ArrayList<>(1)).add(new Entry(handler));
    }

    static synchronized boolean contains(Object handler) {
        var entries = ENTRIES.get(System.identityHashCode(handler));
        if (entries == null) return false;
        for (Entry entry : entries) {
            if (entry.get() == handler) return true;
        }
        return false;
    }

    private static void expunge() {
        for (Object ref; (ref = QUEUE.poll()) != null; ) {
            Entry entry = (Entry) ref;
            var entries = ENTRIES.get(entry.hash);
            if (entries == null) continue;
            entries.remove(entry);
            if (entries.isEmpty()) ENTRIES.remove(entry.hash);
        }
    }
}
