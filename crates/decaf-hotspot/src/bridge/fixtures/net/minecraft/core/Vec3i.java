package net.minecraft.core;

import decaf.rt.Bridge;
import decaf.rt.SymbolicCall;
import java.lang.ref.Reference;

/**
 * A generated lane stub's shape: the receiver is linked and the route is asked for by
 * the declaration's ID. A mod reaches it as {@code BlockPos.getX()}, whose symbolic
 * owner differs, so the call goes through the inherited-call adapter.
 */
public class Vec3i {
    /** Route 9 of the Rust fixture's table: this declaration. */
    public static final int ROUTE = 9;
    /** Route 10 of the Rust fixture's table: a static declaration. */
    public static final int STATIC_ROUTE = 10;
    /** The route the last stub call was given: the declaration's, or an alias. */
    public static volatile int lastRoute = -1;

    public int getX() {
        try {
            int route = SymbolicCall.route(ROUTE);
            lastRoute = route;
            return (int) Bridge.invoke0(route, Bridge.linkHandle(this));
        } finally {
            Reference.reachabilityFence(this);
        }
    }

    public static int staticX() {
        int route = SymbolicCall.route(STATIC_ROUTE);
        lastRoute = route;
        return (int) Bridge.invoke0(route, 0L);
    }
}
