package bench;

import java.util.ArrayList;
import java.util.List;

/** Machine-network tick: interface calls, overrides, and a neighbour graph. */
public final class BenchGraph {
    public static volatile long SINK;

    private interface Tickable {
        int tick(int input);
    }

    private abstract static class Node implements Tickable {
        final List<Tickable> neighbours = new ArrayList<>(4);
        int value;

        void connect(Tickable node) {
            neighbours.add(node);
        }
    }

    private static final class Producer extends Node {
        @Override
        public int tick(int input) {
            value = (value * 31 + input + 17) & 0x7fff;
            return value;
        }
    }

    private static final class Relay extends Node {
        @Override
        public int tick(int input) {
            value = (value + input * 3 + 1) & 0x7fff;
            return value;
        }
    }

    private static final class Consumer extends Node {
        @Override
        public int tick(int input) {
            value = (value ^ input) + 7;
            return value;
        }
    }

    public void onInitialize() {
        ArrayList<Node> nodes = new ArrayList<>(512);
        for (int i = 0; i < 512; i++) {
            nodes.add((i % 7 == 0) ? new Producer() : (i % 3 == 0 ? new Consumer() : new Relay()));
        }
        for (int i = 0; i < nodes.size(); i++) {
            Node node = nodes.get(i);
            node.connect(nodes.get((i + 1) & 511));
            node.connect(nodes.get((i + 17) & 511));
            node.connect(nodes.get((i + 71) & 511));
            node.connect(nodes.get((i + 233) & 511));
        }
        int total = 0;
        for (int round = 0; round < 300; round++) {
            for (Node node : nodes) {
                int input = round + node.value;
                for (Tickable neighbour : node.neighbours) {
                    input = neighbour.tick(input);
                }
                total += node.tick(input);
            }
        }
        SINK = total;
    }

    public static void main(String[] args) {
        new BenchGraph().onInitialize();
    }
}
