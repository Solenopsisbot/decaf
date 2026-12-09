package decaf.rt.sandbox;

/**
 * The one member of Minecraft's {@code com.mojang.logging} (com.mojang:logging 1.7.12, a COUNT
 * family) whose answer Decaf can give exactly: {@code LogUtils.getLogger()}, planned MODEL by
 * {@link LibraryPolicy} (docs/hotspot/sandbox.md, "Game logging").
 *
 * <p>Its 26.3 bytecode is {@code LoggerFactory.getLogger(STACK_WALKER.getCallerClass())}, with
 * {@code STACK_WALKER = StackWalker.getInstance(RETAIN_CLASS_REFERENCE)} built in the static
 * initializer, and slf4j 2.0.17's {@code getLogger(Class)} is {@code getLogger(clazz.getName())}
 * plus a name-mismatch warning that only the host property {@code slf4j.detectLoggerNameMismatch}
 * turns on. Decaf binds slf4j to the game's Log4j ({@code decaf.rt.logging.GameLogging}), so
 * {@code LoggerFactory.getLogger(name)} is the game's answer, and the mod gets the very object
 * its own {@code LoggerFactory.getLogger(name)} returns (one context: Log4j's
 * {@code ClassLoaderContextSelector} gives a child loader its parent's existing context).
 *
 * <p>What remains is {@code getCallerClass()}: the class of the frame that invoked
 * {@code getLogger}, skipping reflection, method-handle and hidden frames. A rewritten call site
 * runs in the mod method that holds the instruction, so the caller is that method's class, which
 * is the site's lookup class. Two routes reach the same site with a different real answer, and
 * they count instead:
 * <ul>
 * <li>a method reference ({@code LogUtils::getLogger} as a {@code Supplier}): the rewrite gives
 *     it a {@code $decaf$sandbox$N} forwarder in the mod class, but in the game the lambda proxy
 *     (a hidden frame) calls {@code getLogger}, so the caller is whoever runs {@code get()};
 * <li>a site in a hidden class the mod defined: its frames are hidden too.
 * </ul>
 * Reflection ({@code Method.invoke}, {@code findStatic}) on the member is refused or counted by
 * the GUARD plans before it gets here.
 */
final class MojangLogging {
    private MojangLogging() {}

    /** Whether {@code owner#name desc} is {@code LogUtils.getLogger()}. */
    static boolean modeled(String owner, String name, String desc) {
        return owner.equals("com/mojang/logging/LogUtils") && name.equals("getLogger")
                && desc.equals("()Lorg/slf4j/Logger;");
    }

    /** {@code LogUtils.getLogger()} called from a site in {@code site}. */
    static Object getLogger(Class<?> site, String owner, String name, String desc) throws Throwable {
        if (site.isHidden() || forwarded(site)) {
            Class<?> logger = Class.forName("org.slf4j.Logger", false, site.getClassLoader());
            return Boundary.counted(owner, name, desc, logger);
        }
        Class<?> factory = Class.forName("org.slf4j.LoggerFactory", false, site.getClassLoader());
        return factory.getMethod("getLogger", String.class).invoke(null, site.getName());
    }

    /**
     * Whether the nearest frame of {@code site} on this thread's stack is one of the rewrite's
     * method-reference forwarders (or there is none, which no site can produce).
     */
    private static boolean forwarded(Class<?> site) {
        String method = StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE).walk(frames -> frames
                .filter(frame -> frame.getDeclaringClass() == site)
                .findFirst()
                .map(StackWalker.StackFrame::getMethodName)
                .orElse(null));
        return method == null || method.startsWith(Rewrite.FORWARDER_PREFIX);
    }
}
