package bench;

/** Tight integer/double arithmetic resembling energy-transfer updates. */
public final class BenchMath {
    public static volatile long SINK;

    public void onInitialize() {
        int state = 0x13579bdf;
        double energy = 0.125;
        for (int i = 0; i < 8_000_000; i++) {
            state = state * 1_664_525 + 1_013_904_223;
            int signal = (state >>> 8) & 0x3ff;
            double transfer = (signal * 0.0009765625) + energy * 0.03125;
            energy = energy * 0.9997 + transfer * 0.0003;
            if ((state & 1023) == 0) {
                energy += (state & 255) * 0.00001;
            }
        }
        SINK = state ^ Double.doubleToRawLongBits(energy);
    }

    public static void main(String[] args) {
        new BenchMath().onInitialize();
    }
}
