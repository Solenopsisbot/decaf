package decaf.rt;

import decaf.rt.Bridge;
import decaf.rt.SymbolicCall;
import java.lang.ref.Reference;

/**
 * A lane stub that is protected and declared in the superclass of the class a mod
 * names, the shape of an inherited {@code Entity.setSharedFlag} call. Its route
 * is asked for by the declaration's ID, so a declared route and an alias are
 * told apart.
 */
public class ProtectedStub {
    /** The Rust fixture's route for this declaration, {@code decaf/rt/ProtectedStub#getX()I}. */
    public static final int ROUTE = 14;
    /** The route the last stub call was given: the declaration's, or an alias. */
    public static volatile int lastRoute = -1;

    protected int getX() {
        try {
            int route = SymbolicCall.route(ROUTE);
            lastRoute = route;
            return (int) Bridge.invoke0(route, Bridge.linkHandle(this));
        } finally {
            Reference.reachabilityFence(this);
        }
    }

    /** The class a mod extends and names as the owner of its inherited call. */
    public static class Middle extends ProtectedStub {}

    /** Overrides the protected method: the adapter must run the override, not park an alias. */
    public static final class Overriding extends Middle {
        @Override
        protected int getX() {
            return 99;
        }
    }
}
