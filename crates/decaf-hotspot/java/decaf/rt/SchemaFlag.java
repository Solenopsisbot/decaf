package decaf.rt;

import java.util.Set;

/**
 * Who stores {@code SharedConstants.CHECK_DATA_FIXER_SCHEMA}, the one game field a mod may store
 * ({@code bridge/schema_flag.rs}).
 */
final class SchemaFlag {
    private static final StackWalker WALK = StackWalker.getInstance(
            Set.of(StackWalker.Option.RETAIN_CLASS_REFERENCE, StackWalker.Option.SHOW_HIDDEN_FRAMES));

    private SchemaFlag() {}

    /**
     * The internal name of the mod class whose static initializer executes the store that
     * {@link Bridge#putStatic} is answering, or {@code ""} for a store by any other code. A mod's
     * {@code putstatic} calls the shim's accessor directly, so the two frames above the bridge's
     * own are that accessor and the initializer. Hidden frames are shown: a method handle or a
     * reflective call in between is other code.
     */
    static String initializer() {
        ModClassLoader loader = Driver.loader;
        if (loader == null) return "";
        return WALK.walk(frames -> {
            var callers = frames.dropWhile(f -> f.getDeclaringClass() != Bridge.class)
                    .dropWhile(f -> f.getDeclaringClass() == Bridge.class).limit(2).toList();
            if (callers.size() != 2) return "";
            var accessor = callers.get(0);
            var writer = callers.get(1);
            Class<?> type = writer.getDeclaringClass();
            return accessor.getClassName().equals("net.minecraft.SharedConstants")
                    && accessor.getMethodName().equals("$decaf$put$CHECK_DATA_FIXER_SCHEMA")
                    && writer.getMethodName().equals("<clinit>")
                    && type.getClassLoader() == loader && !type.isHidden()
                    ? type.getName().replace('.', '/') : "";
        });
    }
}
