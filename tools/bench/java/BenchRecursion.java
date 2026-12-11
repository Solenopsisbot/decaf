package bench;

/** Deep-ish recursive traversal used by a config/tree evaluator. */
public final class BenchRecursion {
    public static volatile long SINK;

    private static int walk(int depth, int value) {
        if (depth == 0) {
            return value;
        }
        return walk(depth - 1, value * 33 + depth) ^ (value >>> 3);
    }

    public void onInitialize() {
        long total = 0;
        for (int i = 0; i < 30_000; i++) {
            total += walk(72, i);
        }
        SINK = total;
    }

    public static void main(String[] args) {
        new BenchRecursion().onInitialize();
    }
}
