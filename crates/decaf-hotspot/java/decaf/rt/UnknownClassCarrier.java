package decaf.rt;

/**
 * Marker implemented by a host carrier ({@link Carriers}) whose JVM class is not the host model's
 * exact runtime class (either {@code ClassRule::Unknown}, or a concrete class absent from the
 * shims).
 *
 * <p>Mod bytecode's {@code instanceof}, {@code checkcast}, {@code Object#getClass},
 * {@code Class#isInstance}, {@code Class#cast}, and pattern {@code switch} detect this marker and
 * route to Rust ({@link Bridge#carrierInstanceOf}, {@link Bridge#carrierCheckCast},
 * {@link Bridge#carrierGetClass}) instead of answering from the synthetic carrier class.
 */
public interface UnknownClassCarrier extends HostCarrier {}
