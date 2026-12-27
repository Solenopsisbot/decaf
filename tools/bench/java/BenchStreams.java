package bench;

import java.util.ArrayList;
import java.util.List;
import java.util.stream.Collectors;

/** Collection stream pipeline representative of a mod's registry query. */
public final class BenchStreams {
    public static volatile long SINK;

    public void onInitialize() {
        ArrayList<Integer> values = new ArrayList<>(1_000);
        for (int i = 0; i < 1_000; i++) {
            values.add(i);
        }
        long total = 0;
        for (int round = 0; round < 150; round++) {
            final int tick = round;
            List<Integer> selected = values.stream()
                    .filter(value -> ((value + tick) & 7) == 0)
                    .map(value -> value * 3 + tick)
                    .collect(Collectors.toList());
            for (Integer value : selected) {
                total += value;
            }
        }
        SINK = total;
    }

    public static void main(String[] args) {
        new BenchStreams().onInitialize();
    }
}
