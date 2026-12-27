package decaf.rt.sandbox;

import decaf.rt.sandbox.Policy.Action;

/**
 * H10 in-game round 4 (docs/hotspot/mod-integration.md, "The dispatcher starts without vanilla's
 * commands"): a mod's reads of the game's command tree, counted.
 *
 * <p>In the game, the {@code CommandDispatcher} Fabric hands {@code CommandRegistrationCallback}
 * already holds every vanilla command: {@code Commands}' constructor registers them first. The
 * dispatcher Decaf hands a HotSpot pack (the engine's {@code embed::commands::dispatcher}) is a
 * real Brigadier one, but empty: Decaf's game classes are shims, and vanilla's constructor never
 * runs. So every answer read from that tree that a vanilla node could change would be a silent
 * wrong answer: {@code getRoot().getChild("teleport")} is null where the game's is a node, and
 * {@code parse}, {@code findNode} or {@code getSmartUsage} read a tree without vanilla's half.
 *
 * <p>The engine names the session's dispatcher and its root here ({@link #game}). A mod's call of
 * one of the {@link #member} methods is planned {@link Action#MODEL} ({@link LibraryPolicy}), and
 * {@link #invoke} decides per call, by the receiver's identity:
 * <ul>
 * <li><b>The game's dispatcher or root:</b> counted, with the counted call's neutral answer
 *     ({@code Boundary.counted}), never the empty tree's answer. A {@code CommandNode} keeps
 *     state, so it can have no placeholder ({@code decaf.rt.Placeholders}): {@code getChild}
 *     refuses at return, and a listener that branches on {@code getChild(..) == null} stops
 *     there, counted, taking neither branch. A collection answer is a placeholder or an empty
 *     collection, by the host's shape.
 * <li><b>Anything else</b> (a mod's own {@code new CommandDispatcher()}, a mod's own node): the
 *     call as written. No vanilla node is reachable from them, so the answer is the game's.
 * </ul>
 *
 * <p><b>The root never reaches a mod</b> (H10 in-game r5 re-review B2). {@code getRoot} on the
 * game's dispatcher is counted like the reads above, and a {@code RootCommandNode} can have no
 * placeholder (a concrete library class), so it refuses at return: the listener stops there,
 * counted. Before, {@code getRoot} passed, and the root itself carried the empty tree out of
 * every gate: {@code new CommandDispatcher<>(root)} made a dispatcher this class didn't know
 * ({@code findNode}, {@code parse} and the rest ran on the empty tree), another dispatcher's
 * {@code getAllUsage(root, ..)} and {@code getSmartUsage(root, ..)} read it, and
 * {@code new RootCommandNode<>().equals(root)}, {@code Objects.equals}, an {@code Object}-typed
 * {@code equals} and {@code Set.of(root).contains(..)} answered true where the game's tree is
 * unequal to an empty one, all with nothing counted. Gating every such call by its arguments
 * would chase the root through every JDK and library method that takes an {@code Object}; not
 * handing it out closes them all. The other ways to the root, each closed:
 * <ul>
 * <li>The {@code CommandContext} a command runs with ({@code embed::commands}, "The run"):
 *     {@code getRootNode} is counted when its answer is the game's root, whichever context
 *     ({@code copyFor}, {@code getChild}) it is asked of. A mod's own context answers as written.
 * <li>Brigadier's own answers that hold it: {@code findNode(List.of())} (the root itself),
 *     {@code parse} and {@code execute} (a {@code CommandContext}'s {@code getRootNode}),
 *     {@code getCompletionSuggestions}: gated members, counted. A node has no parent link, so
 *     a node a mod built or {@code register} returned leads nowhere up.
 * <li>The dispatcher's private {@code root} field: {@code setAccessible(true)},
 *     {@code trySetAccessible} and {@code MethodHandles.privateLookupIn} refuse a class the mod
 *     didn't define ({@code Boundary} {@code requireLocal}); {@code sun.misc.Unsafe} and
 *     {@code jdk.internal} refuse ({@code Policy.other}).
 * <li>{@code getRoot} itself through reflection or a handle: {@code Method#invoke} counts a
 *     member whose plan isn't {@code PASS}, a {@code Lookup} refuses one, and a method reference
 *     is a call site like any other.
 * <li>A Mixin into Brigadier ({@code @Accessor("root")}): a library target is never woven and
 *     counts (docs/hotspot/mixin.md, "Uncertain classes", {@code unwoven_library_targets}).
 * <li>Gson, whose reflection reads private fields for the library ({@code LibraryGen}'s one
 *     {@code setAccessible} allowance): {@code gson.toJson(dispatcher)} wrote the empty tree,
 *     and a mod's {@code JsonSerializer<RootCommandNode>} was handed the live root (r5b
 *     re-review B3'). Gson now refuses reflection into Brigadier for a mod, counted
 *     ({@link GameGson}).
 * </ul>
 *
 * <p>The root gates ({@link #NODE}, {@link #ROOT}) stay: they are what a root that reached a mod
 * some other way would meet.
 *
 * <p><b>{@code register} on a tree that was read</b> ({@link #close}): a mod can keep the game's
 * dispatcher and register on it after the engine's walk, where the node would reach no player.
 * That call is refused, counted, with nothing added. Until then, and on every other dispatcher
 * (a mod's own, or an ended world's, which nobody reads in the game either), {@code register}
 * runs as written.
 *
 * <p>Not gated: {@code addChild}, and {@code register} on a tree still to be read (a vanilla name
 * is the walk's to count: {@code embed::commands::walk} leaves a root literal with a vanilla
 * command's name out),
 * {@code setConsumer}, and the root's own constants ({@code getName}, {@code getUsageText},
 * {@code getCommand}, {@code getRedirect}, {@code getRequirement}, {@code isFork},
 * {@code canUse}, {@code getExamples}, {@code listSuggestions}, {@code compareTo},
 * {@code toString}), which no child changes.
 */
public final class GameCommands {
    private GameCommands() {}

    private static final String DISPATCHER = "com/mojang/brigadier/CommandDispatcher";
    private static final String NODE = "com/mojang/brigadier/tree/CommandNode";
    private static final String ROOT = "com/mojang/brigadier/tree/RootCommandNode";
    private static final String CONTEXT = "com/mojang/brigadier/context/CommandContext";

    /** The session's dispatcher and its root; null outside a session or before registration. */
    private static volatile Object dispatcher, root;

    /** {@link #dispatcher} once its tree was read ({@link #close}), or null. */
    private static volatile Object closed;

    /**
     * Name the session's dispatcher and root, or forget them (both null). Called by the engine
     * ({@code embed::commands}) through JNI, never by a mod: a mod's call into Decaf's runtime
     * classes is no library call, and the sandbox refuses it.
     */
    public static void game(Object dispatcher, Object root) {
        closed = null;
        GameCommands.root = root;
        GameCommands.dispatcher = dispatcher;
    }

    /**
     * Stop registrations before the engine reads the tree. The next world names its own
     * dispatcher with {@link #game} and starts open.
     */
    public static void close() {
        closed = dispatcher;
    }

    private static final String REGISTER = "register";

    /** Whether {@code owner#name} (the declaring owner) is Brigadier's {@code register}. */
    static boolean registers(String owner, String name) {
        return owner.equals(DISPATCHER) && name.equals(REGISTER);
    }

    /**
     * Whether a lookup ({@code Lookup#operation}) of Brigadier's {@code register} can only reach a
     * dispatcher of the mod's own, so its handle needs no gate. The game's is exactly a
     * {@code CommandDispatcher}: never the receiver of a handle found on a subclass, nor of a
     * special one (its receiver is the caller's class). {@code bind} names its receiver.
     */
    static boolean ownRegister(String operation, Class<?> target, String name, Object bound) {
        if (!name.equals(REGISTER)) return false;
        Class<?> type = target;
        while (type != null && !isDispatcher(type)) type = type.getSuperclass();
        if (type == null) return false;
        return switch (operation) {
            case "bind" -> bound != dispatcher;
            case "findSpecial", "unreflectSpecial" -> true;
            default -> type != target;
        };
    }

    /** By name: a parent-first library class, so no mod defines one of this name. */
    private static boolean isDispatcher(Class<?> type) {
        return type.getName().equals("com.mojang.brigadier.CommandDispatcher");
    }

    /** Refuse, counted, a {@code register} on the game's dispatcher once its tree was read. */
    static void requireOpen(Object receiver) {
        if (receiver != null && receiver == closed) {
            // No descriptor (there is one `register`): a report keeps a reason's first 200 characters.
            throw decaf.rt.Bridge.refuse(DISPATCHER + "#" + REGISTER
                    + " after the command tree was read: a command registered now would reach no player");
        }
    }

    /**
     * Whether {@code owner#name} (the declaring owner, as {@code Rewrite} resolves it) is gated:
     * its answer depends on the children of the receiver, for a {@link #NODE}, or on the whole
     * tree, for a {@link #DISPATCHER}; or it is the root itself, for a {@link #CONTEXT}; or it is
     * {@link #REGISTER}, which a read tree refuses.
     */
    static boolean member(String owner, String name) {
        return switch (owner) {
            // `getRoot`: the root is never handed out (r5 re-review B2, see the class docs).
            case DISPATCHER -> switch (name) {
                case "getRoot", "parse", "execute", "getAllUsage", "getSmartUsage",
                        "getCompletionSuggestions", "getPath", "findNode", "findAmbiguities",
                        REGISTER -> true;
                default -> false;
            };
            // `equals` and `hashCode` compare and hash the children (`RootCommandNode#equals`
            // calls `CommandNode#equals`).
            case NODE -> switch (name) {
                case "getChild", "getChildren", "getRelevantNodes", "findAmbiguities", "equals",
                        "hashCode" -> true;
                default -> false;
            };
            case ROOT -> name.equals("equals");
            case CONTEXT -> name.equals("getRootNode");
            default -> false;
        };
    }

    /**
     * The gated reads that are also file-inert in the game: {@code getRoot} (a field), and a
     * lookup in the tree's in-memory maps by a {@code String} or Brigadier's own
     * {@code StringReader}, which reaches no mod code. Their count leaves the file model's epoch
     * alone ({@link Boundary#countedFileInert}). {@code StringReader} is not final: a mod's
     * subclass overrides the {@code canRead}, {@code peek} and {@code getCursor} that
     * {@code getRelevantNodes} calls, and its overrides can touch files, so {@code
     * getRelevantNodes} with one is not file-inert (r5 re-review m2). Every other gated member can
     * run a mod's code in the game (an argument type's {@code parse}, a suggestion provider, a
     * requirement, a command, an ambiguity consumer, a {@code Command}'s {@code equals}), so its
     * count sets the epoch as any counted call does.
     */
    static boolean fileInert(String owner, String name, Object[] args) {
        if (owner.equals(DISPATCHER)) return name.equals("getRoot");
        if (!owner.equals(NODE)) return false;
        return switch (name) {
            case "getChild", "getChildren" -> true;
            // By name: a parent-first library class, so no mod defines one of this name.
            case "getRelevantNodes" -> args.length > 1 && (args[1] == null
                    || args[1].getClass().getName().equals(STRING_READER));
            default -> false;
        };
    }

    /** Brigadier's {@code StringReader}, by {@code Class.getName()}. */
    private static final String STRING_READER = "com.mojang.brigadier.StringReader";

    /** A call as written, from the call site ({@code Boundary.Site}). */
    interface AsWritten {
        Object run(Object[] args) throws Throwable;
    }

    /** One call of a {@link #member} method: {@code args[0]} is the receiver. */
    static Object invoke(String owner, String name, String desc, Class<?> result, Object[] args,
            AsWritten asWritten) throws Throwable {
        Object receiver = args[0];
        if (registers(owner, name)) {
            requireOpen(receiver);
            return asWritten.run(args);
        }
        if (owner.equals(CONTEXT)) {
            // A field read, so it is asked first: only the answer says whose context this is.
            Object answer = asWritten.run(args);
            return answer != null && answer == root
                    ? Boundary.counted(owner, name, desc, result) : answer;
        }
        boolean game = receiver != null &&
                (owner.equals(DISPATCHER) ? receiver == dispatcher : receiver == root);
        if (!game) return asWritten.run(args);
        return fileInert(owner, name, args)
                ? Boundary.countedFileInert(owner, name, desc, result)
                : Boundary.counted(owner, name, desc, result);
    }
}
