package decaf.rt.sandbox;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;

/**
 * Two separate things about the game classes a launch may use.
 *
 * <p><b>The signal</b>, {@link #possible}: whether anything so far could have made a real launch
 * initialize a game class. It needs no switch, starts with the JVM and never goes back to false.
 * It is an upper bound. False means that no hook here saw a cause. True does not mean that one
 * was initialized. A second launch in the same JVM inherits it.
 *
 * <p><b>The trace</b>, {@link #start} to {@link #rows}: an opt-in diagnostic with the names a launch
 * asked for, in order, each with the launch stage of its first request. Report only. No answer,
 * count or refusal reads it, and nothing is recorded before {@link #start}. The rest of this
 * comment is about it.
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
 *
 * <p>While the trace is on, {@link #reasons} also keeps each distinct reason for the signal, not
 * only the first. It keeps names only, never a message's text, and no decision reads it.
 */
public final class GameTouch {
    private GameTouch() {}

    /** Names kept of each kind, stages kept, and characters kept of one text. */
    static final int NAMES = 1024;
    static final int STAGES = 256;
    static final int TEXT = 512;
    /** Distinct reasons kept. */
    static final int REASONS = 1024;
    /** Distinct outcomes kept. */
    static final int OUTCOMES = 256;
    /** Distinct {@link #resource} outcomes kept, apart from {@link #OUTCOMES}. */
    static final int RESOURCES = 64;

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

    /** Whose classes the signal is about: the game's, and Fabric's code that runs or reaches it. */
    private static final String[] GAME = {
        "net/minecraft/", "com/mojang/", "net/fabricmc/fabric/", "net/fabricmc/loader/impl/game/"
    };

    /**
     * What set {@link #possible}, or null. One field, so no thread can see the signal without its
     * cause. Nothing writes null to it. Two threads may both find it null; either cause will do.
     */
    private static volatile String cause;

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
    /** Each distinct "door, tab, subject", in order, with the stage it was first seen in. */
    private static final LinkedHashMap<String, Integer> reasons = new LinkedHashMap<>();
    private static long reasonsDropped;
    /** How often each "stage number, tab, what, tab, class, tab, outcome" was seen, in order. */
    private static final LinkedHashMap<String, Integer> outcomes = new LinkedHashMap<>();
    private static long outcomesDropped;
    /** How many keys of {@link #outcomes} are {@link #resource}'s, and its requests with no row. */
    private static int resources;
    private static long resourcesDropped;

    /**
     * Forget any earlier launch's rows and record from here on, in {@code stage}. Call it on the
     * dispatch thread before the mod loader exists. {@link #possible} keeps its answer.
     */
    public static void start(String stage) {
        synchronized (LOCK) {
            stages.clear();
            touches.clear();
            Arrays.fill(kept, 0);
            Arrays.fill(dropped, 0);
            stagesDropped = 0;
            unread = 0;
            reasons.clear();
            reasonsDropped = 0;
            outcomes.clear();
            outcomesDropped = 0;
            resources = 0;
            resourcesDropped = 0;
            stages.add(bounded(stage));
            // A signal set before this trace: only its first cause is known.
            String earlier = cause;
            if (earlier != null) {
                int space = earlier.indexOf(' ');
                if (space > 0) keep(earlier.substring(0, space), earlier.substring(space + 1));
            }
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

    /**
     * Whether a game class may have been initialized by now, in this JVM or in the real launch it
     * stands for. Once true, always true. A plain volatile read, for any thread.
     *
     * <p>Each hook sets it before the request, count or refusal it describes goes on, so a thread
     * that learned of the class through synchronization also sees the signal.
     */
    public static boolean possible() {
        return cause != null;
    }

    /** What set {@link #possible} first, for a report, or null. No decision may read the text. */
    public static String cause() {
        return cause;
    }

    /**
     * Every distinct reason seen while the trace was on, in first-seen order, or none if
     * {@link #start} never ran. A signal set before {@code start} adds its first cause only.
     *
     * <pre>
     * gap     reasons_dropped  count
     * reason  seq  stage number  stage label  door  subject
     * </pre>
     *
     * {@code subject} is a class, descriptor or member name. Of a refusal only a leading
     * {@code owner#member} is kept. Anything else is {@code (withheld)}.
     */
    public static String[] reasons() {
        if (!used) return new String[0];
        var rows = new ArrayList<String>();
        synchronized (LOCK) {
            if (reasonsDropped != 0) rows.add("gap\treasons_dropped\t" + reasonsDropped);
            int seq = 0;
            for (var entry : reasons.entrySet()) {
                int stage = entry.getValue();
                // The key already holds the door and subject columns.
                rows.add("reason\t" + number(++seq) + "\t" + number(stage) + "\t" + stages.get(stage) + "\t"
                        + entry.getKey());
            }
        }
        return rows.toArray(String[]::new);
    }

    /**
     * How the calls and tasks that {@link #outcome} names ended, in first-seen order, or none if
     * {@link #start} never ran.
     *
     * <pre>
     * gap      outcomes_dropped  count
     * outcome  stage label  what  class  outcome  count
     * </pre>
     *
     * <p>Requests past {@link #RESOURCES} are one last row with no stage. They are no gap: a gap
     * says that a reason may be missing.
     */
    public static String[] outcomes() {
        if (!used) return new String[0];
        var rows = new ArrayList<String>();
        synchronized (LOCK) {
            if (outcomesDropped != 0) rows.add("gap\toutcomes_dropped\t" + outcomesDropped);
            for (var entry : outcomes.entrySet()) {
                String key = entry.getKey();
                int tab = key.indexOf('\t');
                rows.add("outcome\t" + stages.get(Integer.parseInt(key.substring(0, tab))) + key.substring(tab)
                        + "\t" + entry.getValue());
            }
            if (resourcesDropped != 0) {
                rows.add("outcome\t-\tresource queries past the limit\t-\tdropped\t" + resourcesDropped);
            }
        }
        return rows.toArray(String[]::new);
    }

    /**
     * Report only: {@code what} ended as {@code outcome}, both Decaf's own words or a member's name,
     * never text a mod passed. {@code type} is the class it was about, or null. It sets no signal.
     */
    static void outcome(String what, Class<?> type, String outcome) {
        outcome(what, type, outcome, false);
    }

    /**
     * {@link #outcome} for a request that {@link ResourceQueries} describes. A mod can make many, so
     * they have a limit of their own and never take another outcome's row.
     */
    static void resource(String what, Class<?> caller, String outcome) {
        outcome(what, caller, outcome, true);
    }

    /** Whether the trace records now. Unlike {@link #watching}, it says nothing about the signal. */
    static boolean recording() {
        return on;
    }

    private static void outcome(String what, Class<?> type, String outcome, boolean resource) {
        if (!on) return;
        String name = "-";
        if (type != null) {
            // A hidden class's name ends in an address, which differs in every launch.
            name = type.getName();
            int slash = name.indexOf('/');
            if (slash >= 0) name = name.substring(0, slash);
        }
        String row = bounded(what).concat("\t").concat(bounded(name)).concat("\t").concat(bounded(outcome));
        synchronized (LOCK) {
            if (!on) return;
            String key = number(stages.size() - 1).concat("\t").concat(row);
            Integer count = outcomes.get(key);
            if (count == null && resource) {
                if (resources == RESOURCES) {
                    resourcesDropped++;
                    return;
                }
                resources++;
            } else if (count == null && outcomes.size() - resources == OUTCOMES) {
                outcomesDropped++;
                return;
            }
            outcomes.put(key, count == null ? 1 : count + 1);
        }
    }

    /** Whether a call's names still matter to the signal or the trace. */
    static boolean watching() {
        return wanted();
    }

    /** Whether a reason still has somewhere to go: the signal, or the trace's {@link #reasons}. */
    private static boolean wanted() {
        return cause == null || on;
    }

    private static void set(String door, String what) {
        // The signal first: nothing below may delay it.
        if (cause == null) cause = bounded(door + " " + what);
        if (!on) return;
        synchronized (LOCK) {
            if (on) keep(door, what);
        }
    }

    /** Add one reason. Call with LOCK held. It calls only JDK string and collection methods. */
    private static void keep(String door, String what) {
        // No invokedynamic concatenation here: this can be its first run, under a loader's monitors.
        String reason = bounded(door).concat("\t").concat(subject(door, what));
        if (reasons.containsKey(reason)) return;
        if (reasons.size() == REASONS) {
            reasonsDropped++;
            return;
        }
        reasons.put(reason, stages.size() - 1);
    }

    /**
     * What of {@code what} is safe to keep. A refusal's message and a library call's argument can
     * carry paths, config text or values, so only a whole name or member passes.
     */
    private static String subject(String door, String what) {
        if (door.equals("names")) return "-";
        if (what == null) return "(withheld)";
        int end = what.length();
        if (door.equals("refused")) {
            int space = what.indexOf(' ');
            if (space >= 0) end = space;
            if (end > 0 && what.charAt(end - 1) == ':') end--;
        }
        if (end == 0 || end > TEXT) return "(withheld)";
        int hash = -1;
        for (int i = 0; i < end; i++) {
            char c = what.charAt(i);
            if (c == '#' && hash < 0 && i > 0) {
                hash = i;
                continue;
            }
            if (Character.isSurrogate(c) || Character.isISOControl(c)) return "(withheld)";
            if (Character.isJavaIdentifierPart(c) || c == '/' || c == '[' || c == ';') continue;
            // A binary name's dots before any member; a member's descriptor after it.
            if (hash < 0 ? c == '.' && !door.equals("refused") : c == '(' || c == ')' || c == ':' || c == '<' || c == '>') continue;
            return "(withheld)";
        }
        // A refusal's first word must look like a member with a descriptor, not a path with a '#'.
        if (door.equals("refused") && (hash < 0 || what.charAt(0) == '/'
                || what.substring(hash, end).indexOf('(') < 0 && what.substring(hash, end).indexOf(':') < 0)) {
            return "(withheld)";
        }
        return what.substring(0, end);
    }

    /** Whether {@code requested}, a binary or internal name or an array's, names a class of {@link #GAME}. */
    static boolean game(String requested) {
        String name = DecafNames.element(requested).replace('.', '/');
        // As Boundary.gameClassLookup reads a name. An ordinary one has nothing to normalize.
        if (name.startsWith("/") || name.indexOf('\\') >= 0 || name.contains("//")) name = DecafNames.normalized(name);
        for (String prefix : GAME) {
            if (name.startsWith(prefix)) return true;
        }
        return false;
    }

    /** {@code what} reaches a game member without asking a hooked loader for its class. */
    public static void member(String what) {
        set("member", what);
    }

    /**
     * A refusal ran nothing, and its text does not prove what the refused code would have done.
     * {@code Refused} calls this as it is made, whoever makes it.
     */
    public static void refused(String what) {
        set("refused", String.valueOf(what));
    }

    /**
     * A counted call with operands of {@code Boundary}'s {@code tier} (0 pure, 1 JDK data, 2 anything).
     * Its real body did not run, so it sets the signal unless {@link #reviewed} knows that body.
     */
    static void counted(String owner, String name, String desc, int tier) {
        if (wanted() && !reviewed(owner, name, desc, tier)) set("counted", owner + "#" + name + desc);
    }

    /**
     * Counted bodies that run no mod code and load no class by name. Being file-inert is not enough.
     * A member that finds a provider ({@code probeContentType}, {@code Charset.forName}) or takes a
     * callback is not here, nor is any member nobody has looked at.
     */
    private static boolean reviewed(String owner, String name, String desc, int tier) {
        return switch (owner) {
            // On JDK data these reach only the file system. A mod's Path, filter or option is no JDK data.
            case "java/io/File", "java/nio/file/Files" -> tier <= 1 && !name.equals("probeContentType");
            case "java/nio/file/Path" -> tier <= 1 && (name.equals("toRealPath") || name.equals("toUri"));
            case "java/lang/Math", "java/lang/StrictMath" -> tier == 0;
            case "java/lang/Runtime" -> name.equals("maxMemory") && desc.equals("()J") && tier <= 1;
            // Mixin is up before any mod code, so this is a field read (io_epoch.rs, entry F).
            case "org/spongepowered/asm/service/MixinService" -> name.equals("getService")
                    && desc.equals("()Lorg/spongepowered/asm/service/IMixinService;") && tier == 0;
            // The JDK's own accessors of a thread. A mod's override is called directly, not counted.
            case "java/lang/Thread" -> switch (name) {
                case "getId", "threadId", "getName", "setName", "isDaemon", "setDaemon", "currentThread",
                        "getContextClassLoader" -> true;
                default -> false;
            };
            default -> false;
        };
    }

    /**
     * A count that its caller argued file-inert. These are mostly calls that ran, or class-byte and
     * reflection queries, which initialize nothing. The names in them have their own hooks. An owner
     * that is not listed sets the signal.
     */
    static void countedInert(String owner, String name) {
        if (!wanted()) return;
        if (!game(owner) && (owner.startsWith("java/") || owner.startsWith("org/spongepowered/asm/")
                || owner.startsWith("net/fabricmc/loader/")
                || owner.equals("com/sun/jna/Platform") || owner.equals("io/netty/util/internal/PlatformDependent"))) return;
        set("counted", owner + "#" + name);
    }

    /** A library call that answers no class was given {@code text}. It may still load what that names. */
    static void mentioned(String door, String text) {
        if (wanted() && game(text)) set(door, text);
    }

    /** The mod loader was asked for {@code name}. Call it before anything can decide the request. */
    public static void loading(String name) {
        if (watching()) note("loader", null, name);
    }

    /** {@code caller}'s call of {@code door} names {@code name}: a binary or internal name, or an array's. */
    static void named(String door, Class<?> caller, String name) {
        if (watching()) note(door, caller, name);
    }

    /** {@link #named} for each class a method or field descriptor names. */
    static void described(String door, Class<?> caller, String descriptor) {
        if (!watching() || descriptor == null) return;
        for (int i = descriptor.indexOf('L'); i >= 0; i = descriptor.indexOf('L', i + 1)) {
            int end = descriptor.indexOf(';', i);
            if (end < 0) return;
            note(door, caller, descriptor.substring(i + 1, end));
            i = end;
        }
    }

    /** A by-name call whose names could not be read without running mod code. */
    static void unread() {
        set("names", "that could not be read");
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
        if (wanted() && game(requested)) set(door, requested);
        if (!on) return;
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
