package decaf.rt.sandbox;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;

/**
 * Opt-in diagnostic: the game classes a launch asked for by name, in order, each with the launch
 * stage of its first request. Report only. No answer, count or refusal reads anything here, and
 * nothing is recorded before {@link #start}.
 *
 * <p>A row is a <em>candidate</em>: its class may have been resolved, and so may be initialized
 * later. It proves neither. A class literal, a verifier's load, a refused load and a name nothing
 * supplies all make one.
 *
 * <ul>
 * <li><b>Sticky.</b> The JVM asks a loader once for each name it links, so a class resolved in
 *     selection and initialized in {@code preLaunch} makes no second request. A name keeps its
 *     first row, and a later stage never clears it.
 * <li><b>No calls out.</b> {@code FabricClassLoader} calls this with loader monitors held. It
 *     compares strings and takes one lock of its own, under which it calls nothing but JDK
 *     collections and the thread's name. It makes no bridge call, loads and resolves nothing by
 *     name, reads no resource and walks no stack.
 * <li><b>Kinds are packages.</b> Whether a name has a shim is a question for the bridge, so the
 *     reader of the report asks it. A shim outside {@link #PREFIXES} is not seen.
 * </ul>
 */
public final class GameTouch {
    private GameTouch() {}

    /** Names kept of each kind, stages kept, and characters kept of one text. */
    static final int NAMES = 1024;
    static final int STAGES = 256;
    static final int TEXT = 512;

    /** What a row's kind column says, by {@link #kind}. */
    private static final String[] KINDS = {"minecraft", "mojang", "fabric_api", "fabric_loader", "other"};
    /**
     * Internal-name prefixes and the {@link #KINDS} index of each. {@code mojang} also holds real
     * libraries (Brigadier, DataFixerUpper). {@code fabric_loader} is what a clean launch needs.
     */
    private static final String[] PREFIXES = {
        "net/minecraft/", "com/mojang/", "net/fabricmc/fabric/", "net/fabricmc/loader/", "net/fabricmc/api/",
        "net/neoforged/", "com/llamalad7/mixinextras/MixinExtrasBootstrap"
    };
    private static final int[] PREFIX_KINDS = {0, 1, 2, 3, 3, 4, 4};

    private static final class Touch {
        final int seq;
        final int kind;
        final int stage;
        final String door;
        final String caller;
        final String thread;
        final Frame within;

        Touch(int seq, int kind, int stage, String door, String caller, String thread, Frame within) {
            this.seq = seq;
            this.kind = kind;
            this.stage = stage;
            this.door = door;
            this.caller = caller;
            this.thread = thread;
            this.within = within;
        }
    }

    /** Work this thread is inside: a class being defined or a Mixin config plugin's window. */
    private static final class Frame {
        final String what;
        final String name;
        final Frame outer;

        Frame(String what, String name, Frame outer) {
            this.what = what;
            this.name = name;
            this.outer = outer;
        }
    }

    private static final Object LOCK = new Object();
    private static final ThreadLocal<Frame> WITHIN = new ThreadLocal<>();
    /** Whether requests are recorded now. */
    private static volatile boolean on;
    /** Whether {@link #start} ever ran. Frames are kept from then on, so each one is popped. */
    private static volatile boolean used;

    // All guarded by LOCK. They outlive `stop`, for the reader.
    private static final List<String> stages = new ArrayList<>();
    private static final HashMap<String, Touch> touches = new HashMap<>();
    private static final int[] kept = new int[KINDS.length];
    private static final long[] dropped = new long[KINDS.length];
    private static long stagesDropped;
    private static long unread;

    /**
     * Forget any earlier launch and record from here on, in {@code stage}. Call it on the dispatch
     * thread before the mod loader exists.
     */
    public static void start(String stage) {
        synchronized (LOCK) {
            stages.clear();
            touches.clear();
            Arrays.fill(kept, 0);
            Arrays.fill(dropped, 0);
            stagesDropped = 0;
            unread = 0;
            stages.add(bounded(stage));
            // Load both classes now, not inside the mod loader's first request.
            WITHIN.set(new Frame("", "", null));
            WITHIN.remove();
            new Touch(0, 0, 0, "", null, "", null);
            used = true;
            on = true;
        }
    }

    /** What runs from now on. Every later first request belongs to it, on any thread. */
    public static void stage(String label) {
        if (!on) return;
        String text = bounded(label);
        synchronized (LOCK) {
            if (!on || stages.getLast().equals(text)) return;
            if (stages.size() < STAGES) {
                stages.add(text);
            } else {
                // The last row covers every later stage. It must not name only one of them.
                stagesDropped++;
                stages.set(STAGES - 1, "(more than " + STAGES + " stages)");
            }
        }
    }

    /** Record nothing more. No request is added after this returns. The rows stay readable. */
    public static void stop() {
        synchronized (LOCK) {
            on = false;
        }
    }

    /**
     * What was recorded, as sorted rows of tab-separated columns, or none if {@link #start} never
     * ran. It reads stored text only and changes nothing.
     *
     * <pre>
     * gap    names_dropped       kind   count
     * gap    stages_dropped      count
     * gap    arguments_unread    count
     * stage  number  label
     * touch  seq  kind  class  stage number  stage label  door  thread  caller  within
     * window open|closed
     * </pre>
     *
     * {@code seq} orders requests over all kinds and threads. {@code caller} is the mod class whose
     * call named the class, or {@code -} when the JVM or trusted code asked the loader.
     * {@code within} lists what the thread was inside, innermost first, or {@code -}.
     */
    public static String[] rows() {
        if (!used) return new String[0];
        var rows = new ArrayList<String>();
        synchronized (LOCK) {
            for (int kind = 0; kind < KINDS.length; kind++) {
                if (dropped[kind] != 0) rows.add("gap\tnames_dropped\t" + KINDS[kind] + "\t" + dropped[kind]);
            }
            if (stagesDropped != 0) rows.add("gap\tstages_dropped\t" + stagesDropped);
            if (unread != 0) rows.add("gap\targuments_unread\t" + unread);
            for (int at = 0; at < stages.size(); at++) {
                rows.add("stage\t" + number(at) + "\t" + stages.get(at));
            }
            touches.forEach((name, touch) -> rows.add("touch\t" + number(touch.seq) + "\t" + KINDS[touch.kind] + "\t"
                    + name + "\t" + number(touch.stage) + "\t" + stages.get(touch.stage) + "\t" + touch.door + "\t"
                    + touch.thread + "\t" + (touch.caller == null ? "-" : touch.caller) + "\t"
                    + within(touch.within)));
            rows.add(on ? "window\topen" : "window\tclosed");
        }
        rows.sort(null);
        return rows.toArray(String[]::new);
    }

    /** Whether a caller has to look for names at all. */
    static boolean on() {
        return on;
    }

    /** The mod loader was asked for {@code name}. Call it before anything can decide the request. */
    public static void loading(String name) {
        if (on) note("loader", null, name);
    }

    /** {@code caller}'s call of {@code door} names {@code name}: a binary or internal name, or an array's. */
    static void named(String door, Class<?> caller, String name) {
        if (on) note(door, caller, name);
    }

    /** {@link #named} for each class a method or field descriptor names. */
    static void described(String door, Class<?> caller, String descriptor) {
        if (!on || descriptor == null) return;
        for (int i = descriptor.indexOf('L'); i >= 0; i = descriptor.indexOf('L', i + 1)) {
            int end = descriptor.indexOf(';', i);
            if (end < 0) return;
            note(door, caller, descriptor.substring(i + 1, end));
            i = end;
        }
    }

    /** A by-name call whose names could not be read without running mod code. */
    static void unread() {
        if (!on) return;
        synchronized (LOCK) {
            if (on) unread++;
        }
    }

    /** This thread starts {@code what} for {@code name}. Pair it with {@link #exit}. */
    public static void enter(String what, String name) {
        if (used) WITHIN.set(new Frame(what, name, WITHIN.get()));
    }

    /** The innermost {@link #enter} of this thread ends. One from before {@link #start} does nothing. */
    public static void exit() {
        if (!used) return;
        Frame frame = WITHIN.get();
        if (frame == null) return;
        if (frame.outer == null) WITHIN.remove();
        else WITHIN.set(frame.outer);
    }

    private static void note(String door, Class<?> caller, String requested) {
        // The caller's own null check still answers for a null name.
        if (requested == null) return;
        String name = DecafNames.element(requested).replace('.', '/');
        int kind = kind(name);
        if (kind < 0) return;
        name = bounded(name);
        // Null from the mod loader. Class#getName can enter the JVM, so not under the lock.
        String by = caller == null ? null : bounded(caller.getName());
        synchronized (LOCK) {
            if (!on || touches.containsKey(name)) return;
            if (kept[kind] == NAMES) {
                dropped[kind]++;
                return;
            }
            kept[kind]++;
            touches.put(name, new Touch(touches.size() + 1, kind, stages.size() - 1, bounded(door), by,
                    bounded(Thread.currentThread().getName()), WITHIN.get()));
        }
    }

    private static int kind(String internal) {
        for (int i = 0; i < PREFIXES.length; i++) {
            if (internal.startsWith(PREFIXES[i])) return PREFIX_KINDS[i];
        }
        return -1;
    }

    private static String within(Frame frame) {
        if (frame == null) return "-";
        var text = new StringBuilder();
        for (Frame at = frame; at != null && text.length() < TEXT; at = at.outer) {
            if (at != frame) text.append(" < ");
            text.append(at.what).append(' ').append(at.name);
        }
        return bounded(text.toString());
    }

    /** At most {@link #TEXT} characters, with nothing in them that could end a column or fail to encode. */
    private static String bounded(String text) {
        if (text == null) return "-";
        int length = Math.min(text.length(), TEXT);
        StringBuilder out = null;
        for (int i = 0; i < length; i++) {
            char c = text.charAt(i);
            if (!Character.isISOControl(c) && !Character.isSurrogate(c)) continue;
            if (out == null) out = new StringBuilder(length).append(text, 0, length);
            out.setCharAt(i, '?');
        }
        return out != null ? out.toString() : length == text.length() ? text : text.substring(0, length);
    }

    /** Zero-padded, so that the order of rows is the order of numbers. */
    private static String number(int value) {
        String digits = Integer.toString(value);
        return "0".repeat(Math.max(0, 6 - digits.length())) + digits;
    }
}
