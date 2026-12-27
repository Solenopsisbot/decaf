package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.util.List;
import java.util.TreeMap;
import net.minecraft.world.level.block.state.BlockBehaviour.Properties;

/** Inspect, but never run, these calls. */
public final class BlockNumbersProbe {
    static class Sites {
        static int input;
        static float field;

        static Properties both(Properties p) { return p.strength(2.0F, 3.0F); }
        static Properties one(Properties p) { return p.friction(0.98F); }
        // The mcw jars: a chain over several lines, in a method with other calls.
        static Properties lines(Properties p) {
            return p.noOcclusion()
                    .strength(0.5F,
                            2.5F)
                    .requiresCorrectToolForDrops()
                    .jumpFactor(
                            1.0F);
        }

        // What ModClassLoader puts after a static read of a shim, and the same jump by a mod.
        static Properties guarded(Properties p, Object read) {
            if (read == null) throw Bridge.refuse("counted static field");
            return p.strength(1.0F, 4.0F);
        }
        static Properties thrown(Properties p, Object read) {
            if (read == null) throw new IllegalStateException("counted static field");
            return p.strength(1.0F);
        }
        static Properties skipped(Properties p, Object read) {
            if (read == null) p.strength(1.0F);
            return p.strength(2.0F);
        }

        static Properties fromField(Properties p) { return p.strength(field); }
        static Properties fromLocal(Properties p) { float n = input; return p.strength(n); }
        static Properties fromParameter(Properties p, float n) { return p.strength(n); }
        static Properties fromCall(Properties p) { return p.strength(Float.parseFloat("2")); }
        static Properties converted(Properties p) { return p.strength((float) input); }
        static Properties computed(Properties p) { return p.strength(field * 2.0F); }
        static Properties negated(Properties p) { return p.strength(-field); }
        static Properties firstUnknown(Properties p) { return p.strength(field, 3.0F); }
        static Properties secondUnknown(Properties p) { return p.strength(2.0F, field); }
        static Properties merged(Properties p) { return p.strength(input == 0 ? 1.0F : 2.0F); }
        static Properties mergedFirst(Properties p) { return p.strength(input == 0 ? 1.0F : 2.0F, 3.0F); }
        static Properties mergedSecond(Properties p) { return p.strength(2.0F, input == 0 ? 1.0F : 3.0F); }
        static Properties chosen(Properties p) {
            if (input == 0) return p.strength(1.0F);
            return p.strength(2.0F);
        }
        static Properties switched(Properties p) {
            switch (input) {
                case 0: return p.strength(1.0F);
                default: return p.strength(2.0F);
            }
        }
        static Properties caught(Properties p) {
            try { return p.friction(field); } catch (RuntimeException e) { return p.friction(1.0F); }
        }
        // A setter no declaration reads.
        static Properties other(Properties p) { return p.bounceRestitution(1.0F); }
    }

    public static void verify() throws IOException {
        try (var stream = Sites.class.getResourceAsStream("BlockNumbersProbe$Sites.class")) {
            var found = new TreeMap<String, List<Float>>();
            BlockNumbers.literals(ClassFile.of().parse(stream.readAllBytes())).forEach((site, call) ->
                    found.put(site.method() + " " + call.setter(), call.numbers()));
            var expected = new TreeMap<>(java.util.Map.of(
                    "both strength", List.of(2.0F, 3.0F),
                    "one friction", List.of(0.98F),
                    "guarded strength", List.of(1.0F, 4.0F),
                    "lines strength", List.of(0.5F, 2.5F),
                    "lines jumpFactor", List.of(1.0F)));
            if (!found.equals(expected)) throw new AssertionError(found.toString());
        }
    }

    private BlockNumbersProbe() {}
}
