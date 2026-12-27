package decaf.rt;

/**
 * Marker implemented by every runtime-generated carrier for a host value ({@link Carriers}).
 *
 * <p>It declares no methods of its own, so mod code cannot call anything on it that the carried
 * game or library type does not declare.
 */
public interface HostCarrier {}
