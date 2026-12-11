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
 * <p>Not gated: {@code getRoot} (the object, not a read of it), {@code register} and
 * {@code addChild} (a vanilla name is the walk's to count: {@code embed::commands::walk} leaves
 * a root literal with a vanilla command's name out), {@code setConsumer}, and the root's own
 * constants ({@code getName}, {@code getUsageText}, {@code getCommand}, {@code getRedirect},
 * {@code getRequirement}, {@code isFork}, {@code canUse}, {@code getExamples},
 * {@code listSuggestions}, {@code compareTo}, {@code toString}), which no child changes. A call
 * that reaches the root through {@code Object} ({@code java/lang/Object#equals}, a JDK
 * collection's own {@code hashCode}) is the JDK's site, not Brigadier's, and runs as written.
 */
public final class GameCommands {
    private GameCommands() {}

    private static final String DISPATCHER = "com/mojang/brigadier/CommandDispatcher";
    private static final String NODE = "com/mojang/brigadier/tree/CommandNode";
    private static final String ROOT = "com/mojang/brigadier/tree/RootCommandNode";

    /** The session's dispatcher and its root; null outside a session or before registration. */
    private static volatile Object dispatcher, root;

    /**
     * Name the session's dispatcher and root, or forget them (both null). Called by the engine
     * ({@code embed::commands}) through JNI, never by a mod: a mod's call into Decaf's runtime
     * classes is no library call, and the sandbox refuses it.
     */
    public static void game(Object dispatcher, Object root) {
        GameCommands.root = root;
        GameCommands.dispatcher = dispatcher;
    }

    /**
     * Whether {@code owner#name} (the declaring owner, as {@code Rewrite} resolves it) is gated:
     * its answer depends on the children of the receiver, for a {@link #NODE}, or on the whole
     * tree, for a {@link #DISPATCHER}.
     */
    static boolean member(String owner, String name) {
        return switch (owner) {
            case DISPATCHER -> switch (name) {
                case "parse", "execute", "getAllUsage", "getSmartUsage", "getCompletionSuggestions",
                        "getPath", "findNode", "findAmbiguities" -> true;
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
            default -> false;
        };
    }

    /**
     * The gated reads that are also file-inert in the game: a lookup in the tree's in-memory maps
     * by a {@code String} or a {@code StringReader}, which reaches no mod code. Their count leaves
     * the file model's epoch alone ({@link Boundary#countedFileInert}). Every other gated member
     * can run a mod's code in the game (an argument type's {@code parse}, a suggestion provider,
     * a requirement, a command, an ambiguity consumer, a {@code Command}'s {@code equals}), so its
     * count sets the epoch as any counted call does.
     */
    private static boolean fileInert(String owner, String name) {
        return owner.equals(NODE) && switch (name) {
            case "getChild", "getChildren", "getRelevantNodes" -> true;
            default -> false;
        };
    }

    /** A call as written, from the call site ({@code Boundary.Site}). */
    interface AsWritten {
        Object run(Object[] args) throws Throwable;
    }

    /** One call of a {@link #member} method: {@code args[0]} is the receiver. */
    static Object invoke(String owner, String name, String desc, Class<?> result, Object[] args,
            AsWritten asWritten) throws Throwable {
        Object receiver = args[0];
        boolean game = receiver != null &&
                (owner.equals(DISPATCHER) ? receiver == dispatcher : receiver == root);
        if (!game) return asWritten.run(args);
        return fileInert(owner, name)
                ? Boundary.countedFileInert(owner, name, desc, result)
                : Boundary.counted(owner, name, desc, result);
    }
}
