package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.util.HashMap;
import java.util.Map;
import net.minecraft.world.item.component.BlockItemStateProperties;
import net.minecraft.world.level.block.state.properties.IntegerProperty;

/** Inspect, but never run, these calls. */
public final class StateLiteralsProbe {
    static class Sites {
        static int input;
        static IntegerProperty level;
        static BlockItemStateProperties states;

        // FriendsAndFoes' registerBeehive.
        static BlockItemStateProperties zero() { return states.with(level, 0); }
        static BlockItemStateProperties one() { return states.with(level, 1); }

        // Each of these may hand on a number a counted call made up, or depend on one.
        static BlockItemStateProperties field() { return states.with(level, input); }
        static BlockItemStateProperties parameter(int value) { return states.with(level, value); }
        static BlockItemStateProperties sum() { return states.with(level, 0 + input); }
        static BlockItemStateProperties local() {
            Integer value = 0;
            return states.with(level, value);
        }
        static BlockItemStateProperties chosen() { return states.with(level, input == 0 ? 0 : 1); }
        static BlockItemStateProperties skipped() {
            if (input != 0) return null;
            return states.with(level, 0);
        }
        static BlockItemStateProperties looped() {
            BlockItemStateProperties last;
            do {
                last = states.with(level, 0);
            } while (input > 0);
            return last;
        }
        static BlockItemStateProperties caught() {
            try {
                input = Integer.parseInt("x");
            } catch (NumberFormatException e) {
                return states.with(level, 0);
            }
            return null;
        }
    }

    public static void verify() throws IOException {
        try (var stream = Sites.class.getResourceAsStream("StateLiteralsProbe$Sites.class")) {
            var found = new HashMap<String, Integer>();
            StateLiterals.sites(ClassFile.of().parse(stream.readAllBytes()))
                    .forEach((site, literal) -> found.put(site.method(), literal));
            if (!found.equals(Map.of("zero", 0, "one", 1))) throw new AssertionError(found.toString());
        }
        check(true, new Object[] {null, 0}, 0);
        // The number that arrived is not the one in the code, or not the one that is answered.
        check(false, new Object[] {null, 1}, 0);
        check(false, new Object[] {null, 0}, 1);
        check(false, new Object[] {null, 1}, 1);
        check(false, new Object[] {null, 0}, null);
        check(false, new Object[] {null, 0L}, 0);
        check(false, new Object[] {null, null}, 0);
        check(false, new Object[] {0}, 0);
        check(false, null, 0);
        // This is no recorded call.
        if (StateLiterals.verified(new Object[] {null, 0})) throw new AssertionError("verified");
    }

    private static void check(boolean expected, Object[] args, Integer literal) {
        if (StateLiterals.zero(args, literal) != expected) {
            throw new AssertionError(java.util.Arrays.toString(args) + " for " + literal);
        }
    }

    private StateLiteralsProbe() {}
}
