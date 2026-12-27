package decaf.rt;

import com.mojang.brigadier.Command;
import com.mojang.brigadier.RedirectModifier;
import com.mojang.brigadier.context.CommandContext;
import com.mojang.brigadier.context.ParsedCommandNode;
import com.mojang.brigadier.context.StringRange;
import com.mojang.brigadier.exceptions.CommandSyntaxException;
import com.mojang.brigadier.tree.CommandNode;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.List;
import java.util.Map;
import java.util.function.Supplier;

/**
 * Kiwi 26.3.2's server {@code /kiwi eval} and {@code /kiwi eval <expression>}, run without the
 * original command line.
 *
 * <p>Sunrise's {@code CommandInvocation} holds the parsed literals and arguments, but no line and no
 * ranges, so a general Brigadier {@code CommandContext} can't be built from it. These two handlers
 * don't need one. In the pinned bytes each uses its context, which it neither stores nor passes on,
 * for exactly this:
 * <pre>
 * lambda$register$3 (eval)                getSource()
 * lambda$register$4 (eval &lt;expression&gt;)   StringArgumentType.getString(ctx, "expression"), getSource()
 * </pre>
 * and {@code getString} is {@code ctx.getArgument(name, String.class)}.
 *
 * <p>Two independent checks hold that. {@link #run} refuses, before any of Kiwi's code runs, a
 * {@code Command} that isn't one of those two lambdas of those exact bytes. And the context it
 * hands over ({@link Narrow}) holds nothing invented: every other member refuses, counted, and the
 * run fails even when the handler catches that refusal ({@code KiwiCommand.eval} catches
 * {@code Throwable}).
 *
 * <p>The caller owes the rest, none of which is checked here: the dispatcher parsed the line to this
 * node, its source passed every node's requirement (Kiwi's {@code eval} needs
 * {@code LEVEL_GAMEMASTERS}), {@code source} is the exact stack of this execution, and
 * {@code expression} is the greedy argument's string exactly as parsed. This is no authorization.
 */
public final class KiwiEval {
    private KiwiEval() {}

    /**
     * {@link ModClassLoader} keeps this class's source digest ({@code AsyncFiles.watched}). A constant,
     * so that asking loads no class that needs Brigadier.
     */
    private static final String OWNER = decaf.rt.sandbox.AsyncFiles.KIWI_COMMAND;
    /** {@code KiwiCommand.class} in Kiwi-mc26.3-Fabric-26.3.2.jar. */
    private static final String SHA256 = "2b998c61cdbbdf9881e9b10dc80b219bbe9aae990a71c0bf15edba6e22b0679b";
    private static final String REGISTER = "snownee/kiwi/command/KiwiCommand#register";
    private static final String COMMAND = "com.mojang.brigadier.Command";
    private static final String RUN = "(Lcom/mojang/brigadier/context/CommandContext;)I";
    private static final String SOURCE = "net.minecraft.commands.CommandSourceStack";
    private static final String HELP = "lambda$register$3";
    private static final String EVAL = "lambda$register$4";
    private static final String ARGUMENT = "expression";
    /** {@code (source, text) -> source.sendSuccess(() -> text, false)}, which makes the supplier. */
    private static final String SEND = "snownee/kiwi/command/KiwiCommand#lambda$register$5";
    private static final String SUPPLIER = "java.util.function.Supplier";
    private static final String SUPPLIED = "lambda$register$6";
    private static final String GET =
            "(Lnet/minecraft/network/chat/Component;)Lnet/minecraft/network/chat/Component;";

    /** Refused before the handler started: none of the mod's code ran, and nothing was counted. */
    public static final class NotRun extends Exception {
        private static final long serialVersionUID = 1;

        NotRun(String why) {
            super(why, null, false, false);
        }
    }

    /**
     * Run {@code command} once. {@code expression} is null for {@code /kiwi eval} itself. Returns or
     * throws what the handler does, unless it asked its context for more than the two members above.
     *
     * @throws NotRun when the handler was not started
     * @throws Refused when it reached a member of the context nobody can answer; what it did before
     *     that stands, its result does not
     */
    public static int run(Object command, Object source, String expression)
            throws NotRun, CommandSyntaxException {
        requireHandler(command, expression == null ? HELP : EVAL);
        // `parseNodes` tries a child only with a character left to read, so no line gives "".
        if (expression != null && expression.isEmpty()) throw new NotRun("an empty expression");
        requireSource(source);
        String open = Narrow.OPEN;
        if (open != null) throw new NotRun("this Brigadier's CommandContext has an unguarded " + open);
        @SuppressWarnings("unchecked")
        Command<Object> handler = (Command<Object>) command;
        return start(handler, source, expression);
    }

    /** {@link #run} after its checks. */
    static int start(Command<Object> handler, Object source, String expression) throws CommandSyntaxException {
        Narrow context = new Narrow(source, expression);
        int result;
        try {
            result = handler.run(context);
        } catch (Throwable thrown) {
            context.requireNarrow();
            throw thrown;
        }
        context.requireNarrow();
        return result;
    }

    /**
     * The text of {@code eval}'s {@code sendSuccess}, from its supplier.
     *
     * <p>26.3's {@code sendSuccess} runs the supplier only when the text goes somewhere, and whether it
     * does (a silent source, {@code sendCommandFeedback}, a command block's output) is not all known
     * here. For this one supplier it doesn't matter: in the pinned bytes {@code lambda$register$6} is
     * {@code aload_0; areturn}, so nobody can tell whether it ran. Any other supplier is refused.
     *
     * @throws NotRun when it isn't that supplier. It did not run
     */
    public static Object supplied(Object supplier) throws NotRun {
        if (!(supplier instanceof Supplier<?> text)) throw new NotRun("not a Supplier");
        requireKiwi(supplier, "supplier");
        if (!Lambdas.callsCapturing(supplier, SEND, SUPPLIER, OWNER, SUPPLIED, GET)) {
            throw new NotRun("the supplier does not call " + OWNER + "." + SUPPLIED);
        }
        return text.get();
    }

    /** {@code command} is Kiwi's own lambda over {@code method}, made by the pinned, unwoven bytes. */
    private static void requireHandler(Object command, String method) throws NotRun {
        if (Driver.loader == null) throw new NotRun("there is no mod class loader");
        if (!(command instanceof Command<?>)) throw new NotRun("not a Brigadier Command");
        requireKiwi(command, "command");
        if (!Lambdas.calls(command, REGISTER, COMMAND, OWNER, method, RUN)) {
            throw new NotRun("the command does not call " + OWNER + "." + method);
        }
    }

    /** {@code lambda}, a {@code what}, was made by the pinned, unwoven bytes of {@code KiwiCommand}. */
    private static void requireKiwi(Object lambda, String what) throws NotRun {
        ModClassLoader loader = Driver.loader;
        if (loader == null) throw new NotRun("there is no mod class loader");
        Class<?> type = lambda.getClass();
        // A hidden nestmate can only be made with KiwiCommand's own lookup, so by its own code.
        Class<?> host = type.getNestHost();
        if (!type.isHidden() || host == type || host.getClassLoader() != loader || !host.getName().equals(OWNER)) {
            throw new NotRun("the " + what + " is not a lambda of " + OWNER);
        }
        // Null for a class a Mixin changed.
        if (!SHA256.equals(loader.sourceDigest(OWNER))) {
            throw new NotRun(OWNER + " is not Kiwi 26.3.2's, unchanged");
        }
    }

    /** The handler casts its source, and a null one would pass that cast. */
    private static void requireSource(Object source) throws NotRun {
        Class<?> stack;
        try {
            stack = Class.forName(SOURCE, false, Driver.loader);
        } catch (ClassNotFoundException e) {
            throw new NotRun("there is no " + SOURCE);
        }
        if (!stack.isInstance(source)) throw new NotRun("the source is not a " + SOURCE);
    }

    /**
     * A context that knows its source and at most one argument. Brigadier's own fields stay null or
     * empty, and every member that would read one refuses, so no made-up line, range or node is
     * ever answered.
     */
    static final class Narrow extends CommandContext<Object> {
        /** A member of {@code CommandContext} this class leaves readable, or null when there is none. */
        static final String OPEN = open();

        private final String expression;
        /** The first member asked for that has no answer. Volatile: a handler may ask on any thread. */
        private volatile String asked;

        Narrow(Object source, String expression) {
            super(source, null, Map.of(), null, null, List.of(), null, null, null, false);
            this.expression = expression;
        }

        /** Another Brigadier could add a member or open a field, which would answer from the nulls. */
        private static String open() {
            for (Field field : CommandContext.class.getDeclaredFields()) {
                if (!Modifier.isStatic(field.getModifiers()) && !Modifier.isPrivate(field.getModifiers())) {
                    return field.getName();
                }
            }
            if (CommandContext.class.getSuperclass() != Object.class) return "superclass";
            for (Method method : CommandContext.class.getDeclaredMethods()) {
                int flags = method.getModifiers();
                if (Modifier.isStatic(flags) || Modifier.isPrivate(flags) || method.getName().equals("getSource")) {
                    continue;
                }
                try {
                    Narrow.class.getDeclaredMethod(method.getName(), method.getParameterTypes());
                } catch (NoSuchMethodException e) {
                    return method.getName();
                }
            }
            return null;
        }

        private Refused refuse(String member) {
            if (asked == null) asked = member;
            return Bridge.refuse("com/mojang/brigadier/context/CommandContext#" + member
                    + " in /kiwi eval: the server gave no command line");
        }

        /** Fail a run that asked for more, whatever the handler made of the refusal. */
        void requireNarrow() {
            String member = asked;
            if (member != null) {
                throw Refused.alreadyCounted("/kiwi eval read CommandContext#" + member + " and caught its refusal");
            }
        }

        @Override
        public <V> V getArgument(String name, Class<V> type) {
            if (expression == null || !ARGUMENT.equals(name) || type != String.class) {
                throw refuse("getArgument(" + name + ", " + (type == null ? null : type.getName()) + ")");
            }
            return type.cast(expression);
        }

        @Override public CommandContext<Object> copyFor(Object source) { throw refuse("copyFor"); }
        @Override public CommandContext<Object> getChild() { throw refuse("getChild"); }
        @Override public CommandContext<Object> getLastChild() { throw refuse("getLastChild"); }
        @Override public Command<Object> getCommand() { throw refuse("getCommand"); }
        @Override public RedirectModifier<Object> getRedirectModifier() { throw refuse("getRedirectModifier"); }
        @Override public StringRange getRange() { throw refuse("getRange"); }
        @Override public String getInput() { throw refuse("getInput"); }
        @Override public CommandNode<Object> getRootNode() { throw refuse("getRootNode"); }
        @Override public List<ParsedCommandNode<Object>> getNodes() { throw refuse("getNodes"); }
        @Override public boolean hasNodes() { throw refuse("hasNodes"); }
        @Override public boolean isForked() { throw refuse("isForked"); }
        @Override public boolean equals(Object other) { throw refuse("equals"); }
        @Override public int hashCode() { throw refuse("hashCode"); }
        /** {@code Object}'s, but it would name this class. */
        @Override public String toString() { throw refuse("toString"); }
    }
}
