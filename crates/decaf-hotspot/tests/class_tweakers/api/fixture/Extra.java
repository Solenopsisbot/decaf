package fixture;

/** The mod's own interface, which its tweaker injects into game/Item. */
public interface Extra extends Parent, java.util.function.IntSupplier, java.util.function.UnaryOperator<Object>,
        java.util.function.LongBinaryOperator, java.util.random.RandomGenerator {
    @Override
    default <V> java.util.function.Function<V, Object> compose(
            java.util.function.Function<? super V, ?> before) {
        return ignored -> "injected";
    }
    @Override
    default int inherited() { return 8; }
    default int extra() { return 7; }
    default int getAsInt() { return 7; }
    default long nextLong() { return 7; }
    default long applyAsLong(long a, long b) { return 10 * a + b; }
    default Object apply(Object value) { return value; }
}
