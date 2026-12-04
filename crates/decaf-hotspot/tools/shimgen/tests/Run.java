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
            // Three unmodelled static reference reads: counted once each, and never
            // answered with a null the mod could mistake for the game's own value.
            if (Bridge.statics != 3) throw new AssertionError("counted static reads: " + Bridge.statics);
            var staticRefusals = Bridge.refused.stream()
                    .filter(text -> text.startsWith("counted static field ")).toList();
            if (staticRefusals.size() != 3) throw new AssertionError("static refusals: " + Bridge.refused);
            for (String field : new String[]{"UNMODELLED_OBJECT", "UNMODELLED_LIST", "UNMODELLED_MIDDLE"})
                if (staticRefusals.stream().noneMatch(text -> text.contains("#" + field)))
                    throw new AssertionError("refusal names " + field + ": " + staticRefusals);
        }
    }
}
