package bench;

/** Mostly-cold exception path like malformed config handling. */
public final class BenchExceptions {
    public static volatile long SINK;

    private static int parseSlot(String text) {
        try {
            return Integer.parseInt(text);
        } catch (NumberFormatException error) {
            return -1;
        }
    }

    public void onInitialize() {
        long total = 0;
        for (int i = 0; i < 500_000; i++) {
            String value = (i & 2047) == 0 ? "bad-config" : Integer.toString(i & 1023);
            total += parseSlot(value);
        }
        SINK = total;
    }

    public static void main(String[] args) {
        new BenchExceptions().onInitialize();
    }
}
