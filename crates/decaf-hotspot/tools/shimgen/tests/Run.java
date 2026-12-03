package decaf.rt;

import java.nio.file.*;

public class Run {
    public static void main(String[] args) throws Exception {
        LaneProbe.verify();
        try (var lines = Files.lines(Path.of(args[0]))) {
            lines.filter(s -> s.startsWith("M ") || s.startsWith("F ")).forEach(Bridge.rows::add);
        }
        try (var loader = new ModClassLoader(new String[]{args[1]}, args[0], Run.class.getClassLoader())) {
            loader.loadClass("mod.Probe").getMethod("verify").invoke(null);
            if (Bridge.unknown != 1) throw new AssertionError("count: " + Bridge.unknown);
        }
    }
}
