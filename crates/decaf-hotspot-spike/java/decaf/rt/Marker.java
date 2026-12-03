package decaf.rt;

/**
 * Parameter type of every shim's private-chain constructor {@code <init>(Marker)}. Shim
 * constructors with the real signature call it, so no shim constructor ever runs real
 * superclass logic; then they hand the call to the host ({@link Bridge#call}).
 */
public final class Marker {
    private Marker() {}
}
