package decaf.rt.sandbox;

/**
 * What Decaf's policy plans for the logging members the second review found ungated
 * (tests/mixin.rs, {@code logging_state_members_are_gated}). Each argument is
 * {@code ACTION owner#name+descriptor}; it prints every member whose planned action differs and
 * exits 1 if any does. Compiled into Decaf's own package, beside the runtime classes, so it reads
 * {@code Policy.direct} as a call site would.
 */
public final class PolicyTable {
    // Library methods returning Class can go through GUARD, including getClass on a
    // logger. Exercise that call site with a stand-in available without Mixin's service.
    private static void guardedGetClass() throws Throwable {
        var type = java.lang.invoke.MethodType.methodType(Class.class, Object.class);
        var getClass = Boundary.link(java.lang.invoke.MethodHandles.lookup(), "getClass", type,
                "java/lang/Object", "getClass", "()Ljava/lang/Class;", Policy.Action.GUARD.ordinal(), 0)
                .dynamicInvoker();
        Object overlay = new SystemProperties.OverlayProperties(
                new SystemProperties.State(PolicyTable.class.getClassLoader()), java.util.Map.of(), new String[0]);
        Class<?> actual = (Class<?>) getClass.invokeExact(overlay);
        if (actual != java.util.Properties.class) throw new AssertionError("guarded getClass leaked " + actual);
        Object plain = "ordinary";
        if ((Class<?>) getClass.invokeExact(plain) != String.class) throw new AssertionError("ordinary getClass");
    }

    public static void main(String[] rows) throws Throwable {
        guardedGetClass();
        int wrong = 0;
        for (String row : rows) {
            String expected = row.substring(0, row.indexOf(' '));
            String member = row.substring(row.indexOf(' ') + 1);
            int hash = member.indexOf('#'), paren = member.indexOf('(');
            Policy.Action action = Policy.direct(member.substring(0, hash), member.substring(hash + 1, paren),
                    member.substring(paren));
            if (!action.name().equals(expected)) {
                System.out.println(member + ": expected " + expected + ", planned " + action);
                wrong++;
            }
        }
        System.exit(wrong == 0 ? 0 : 1);
    }
}
