package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.world.item.component.CustomData;

/**
 * What {@code TagLiterals} records, and then the same calls run after a counted number.
 * {@code compound_tag_tests} counts what reached the host.
 */
public final class TagLiteralsProbe {
    static class Sites {
        /** A number the code does not show. The jumps below test it. */
        static int input = 0;
        static String key = "Age";
        static CompoundTag kept;

        // Naturalist's ducklingBucketData().
        static CustomData duck() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", -24000);
            return CustomData.of(t);
        }
        static CustomData several() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", 1);
            t.putInt("Max", Integer.MAX_VALUE);
            t.putInt("Age", 2);
            CustomData first = CustomData.of(t);
            t.putInt("Age", 3);
            return first;
        }
        static CustomData computed() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", input);
            return CustomData.of(t);
        }
        static CustomData sum() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", input + 1);
            return CustomData.of(t);
        }
        static CustomData named() {
            CompoundTag t = new CompoundTag();
            t.putInt(key, 1);
            return CustomData.of(t);
        }
        static CustomData parameter(int age) {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", age);
            return CustomData.of(t);
        }
        static CustomData chosen() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", input == 0 ? 1 : 2);
            return CustomData.of(t);
        }
        static CustomData returned() {
            if (input != 0) return null;
            CompoundTag t = new CompoundTag();
            t.putInt("Age", 1);
            return CustomData.of(t);
        }
        static CustomData looped() {
            CustomData last;
            do {
                CompoundTag t = new CompoundTag();
                t.putInt("Age", 1);
                last = CustomData.of(t);
            } while (input != 0);
            return last;
        }
        // The number is a constant, but another may be missing by the time of() runs.
        static CustomData skipped() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", 1);
            if (input != 0) t.putInt("Max", 2);
            return CustomData.of(t);
        }
        static CustomData handed() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", 1);
            more(t);
            return CustomData.of(t);
        }
        static void more(CompoundTag t) {
            if (input != 0) t.putInt("Max", 2);
        }
        static CustomData stored() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", 1);
            kept = t;
            return CustomData.of(t);
        }
        // Not a tag this method made.
        static CustomData given(CompoundTag t) {
            t.putInt("Age", 1);
            return CustomData.of(t);
        }
    }

    /** The same code as {@code Sites.duck}, in a class nothing was recorded for. */
    static class Unrecorded {
        static CustomData duck() {
            CompoundTag t = new CompoundTag();
            t.putInt("Age", -24000);
            return CustomData.of(t);
        }
    }

    public static CustomData data;

    /** Everything recorded, method by method in code order, then {@code Sites} is the mod's class. */
    public static String record() throws IOException {
        try (var stream = Sites.class.getResourceAsStream("TagLiteralsProbe$Sites.class")) {
            var model = ClassFile.of().parse(stream.readAllBytes());
            var found = new TreeMap<String, TreeMap<Integer, TagLiterals.Proof>>();
            TagLiterals.sites(model).forEach((site, proof) ->
                    found.computeIfAbsent(site.method(), m -> new TreeMap<>()).put(site.bci(), proof));
            var one = new TagLiterals.Put("Age", 1);
            var expected = Map.of(
                    "duck", List.of(new TagLiterals.Put("Age", -24000), new TagLiterals.Data(Map.of("Age", -24000))),
                    "several", List.of(one, new TagLiterals.Put("Max", Integer.MAX_VALUE),
                            new TagLiterals.Put("Age", 2),
                            new TagLiterals.Data(Map.of("Age", 2, "Max", Integer.MAX_VALUE)),
                            new TagLiterals.Put("Age", 3)),
                    "skipped", List.of(one),
                    "handed", List.of(one),
                    "stored", List.of(one));
            var actual = new TreeMap<String, List<TagLiterals.Proof>>();
            found.forEach((method, proofs) -> actual.put(method, List.copyOf(proofs.values())));
            if (!expected.equals(actual)) throw new AssertionError(actual.toString());
            // Neither is the bridge answering a call here.
            if (TagLiterals.put("Age", -24000) || TagLiterals.data(Map.of("Age", -24000))) {
                throw new AssertionError("no call");
            }
            var recorded = new TagLiterals();
            recorded.record(Sites.class, model);
            TagLiterals.withoutLoader = recorded;
            return "recorded";
        }
    }

    interface Make { CustomData get() throws Throwable; }

    private static String run(Make make) {
        data = null;
        try {
            data = make.get();
        } catch (Throwable e) {
            return "threw";
        }
        return "answered";
    }

    public static String duck() { return run(Sites::duck); }
    public static String several() { return run(Sites::several); }

    // What the route answers these is not looked at.
    public static String computed() { run(Sites::computed); return ""; }
    public static String sum() { run(Sites::sum); return ""; }
    public static String named() { run(Sites::named); return ""; }
    public static String parameter() { run(() -> Sites.parameter(1)); return ""; }
    public static String chosen() { run(Sites::chosen); return ""; }
    public static String returned() { run(Sites::returned); return ""; }
    public static String looped() { run(Sites::looped); return ""; }
    public static String skipped() { run(Sites::skipped); return ""; }
    public static String handed() { run(Sites::handed); return ""; }
    public static String stored() { run(Sites::stored); return ""; }
    public static String given() { run(() -> Sites.given(new CompoundTag())); return ""; }
    public static String unrecorded() { run(Unrecorded::duck); return ""; }

    private TagLiteralsProbe() {}
}
