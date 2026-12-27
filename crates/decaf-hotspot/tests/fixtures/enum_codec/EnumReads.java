package probe;

import com.google.gson.JsonParser;
import com.google.gson.JsonPrimitive;
import com.mojang.serialization.Codec;
import com.mojang.serialization.DataResult;
import com.mojang.serialization.JavaOps;
import com.mojang.serialization.JsonOps;
import com.mojang.serialization.codecs.RecordCodecBuilder;
import java.util.List;
import java.util.Map;
import net.minecraft.util.StringRepresentable;

/**
 * Reads through StringRepresentable.fromEnum. Every expectation in all() also holds on JDK 25
 * against the real 26.3 jar and DFU 10.0.21 (run main). The enum and the record have the shape
 * of Cristel Lib's ConfigType and StructureConfig, the JSON that of Towns and Towers.
 */
public class EnumReads {
    static int names;
    static final RuntimeException LABEL = new RuntimeException("label");

    public enum Kind implements StringRepresentable {
        TOGGLE("ENABLE_DISABLE"), PLACEMENT("PLACEMENT");
        private final String label;
        Kind(String label) { this.label = label; }
        @Override public String getSerializedName() { names++; return label; }
    }

    public enum Broken implements StringRepresentable {
        ONLY;
        @Override public String getSerializedName() { throw LABEL; }
    }

    record Config(String name, Kind kind, List<String> sets) {}

    static final Codec<Config> CONFIG = RecordCodecBuilder.create(i -> i.group(
            Codec.STRING.fieldOf("name").forGetter(Config::name),
            kinds().fieldOf("config_type").forGetter(Config::kind),
            Codec.STRING.listOf().fieldOf("structure_sets").forGetter(Config::sets)).apply(i, Config::new));

    static Codec<Kind> kinds() { return StringRepresentable.fromEnum(Kind::values); }

    static void check(boolean ok, String what) { if (!ok) throw new AssertionError(what); }

    static void error(DataResult<?> result, String expected) {
        check(result.result().isEmpty() && result.error().orElseThrow().message().equals(expected),
                expected + " != " + result);
    }

    static void all() {
        for (Kind kind : Kind.values()) {
            var json = JsonParser.parseString("{\"name\":\"rarity\",\"config_type\":\"" + kind.label
                    + "\",\"structure_sets\":[\"towns_and_towers:towns\"]}");
            Config read = CONFIG.decode(JsonOps.INSTANCE, json).getOrThrow().getFirst();
            check(read.kind() == kind && read.sets().equals(List.of("towns_and_towers:towns")), "config " + kind);
        }
        error(CONFIG.parse(JsonOps.INSTANCE, JsonParser.parseString(
                "{\"name\":\"rarity\",\"config_type\":\"TOGGLE\",\"structure_sets\":[]}")),
                "Unknown element name:TOGGLE");

        Codec<Kind> codec = kinds();
        names = 0;
        check(codec.parse(JavaOps.INSTANCE, "PLACEMENT").getOrThrow() == Kind.PLACEMENT && names == 2, "scan");
        check(codec.parse(JavaOps.INSTANCE, "ENABLE_DISABLE").getOrThrow() == Kind.TOGGLE && names == 3, "first");
        // decode keeps the rest of the input: the empty value, as for any primitive.
        var pair = codec.decode(JsonOps.INSTANCE, new JsonPrimitive("PLACEMENT")).getOrThrow();
        check(pair.getFirst() == Kind.PLACEMENT && pair.getSecond() == JsonOps.INSTANCE.empty(), "pair");
        error(codec.parse(JavaOps.INSTANCE, "placement"), "Unknown element name:placement");
        error(codec.parse(JavaOps.INSTANCE, 1), "Not a string: 1");
        error(codec.parse(JsonOps.INSTANCE, new JsonPrimitive(1)), "Not a string: 1");
        error(kinds().fieldOf("kind").codec().parse(JavaOps.INSTANCE, Map.of()), "No key kind in MapLike[{}]");
        check(codec.listOf().parse(JavaOps.INSTANCE, List.of("PLACEMENT", "ENABLE_DISABLE")).getOrThrow()
                .equals(List.of(Kind.PLACEMENT, Kind.TOGGLE)), "list");
        check(codec.optionalFieldOf("kind", Kind.TOGGLE).codec()
                .parse(JavaOps.INSTANCE, Map.of("kind", "PLACEMENT")).getOrThrow() == Kind.PLACEMENT, "present");

        // Compressed ops read ordinals and never ask for a name.
        names = 0;
        check(codec.parse(JsonOps.COMPRESSED, new JsonPrimitive(1)).getOrThrow() == Kind.PLACEMENT, "ordinal");
        error(codec.parse(JsonOps.COMPRESSED, new JsonPrimitive(2)), "Unknown element id: 2");
        error(codec.parse(JsonOps.COMPRESSED, new JsonPrimitive(-1)), "Unknown element id: -1");
        check(names == 0, "names on the compressed path");

        // The resolver captured the supplier's array, not a copy.
        Kind[] own = Kind.values();
        Codec<Kind> live = StringRepresentable.fromEnum(() -> own);
        check(live.parse(JavaOps.INSTANCE, "PLACEMENT").getOrThrow() == Kind.PLACEMENT, "before");
        own[1] = Kind.TOGGLE;
        error(live.parse(JavaOps.INSTANCE, "PLACEMENT"), "Unknown element name:PLACEMENT");
        try {
            StringRepresentable.fromEnum(Broken::values).parse(JavaOps.INSTANCE, "ONLY");
            throw new AssertionError("swallowed");
        } catch (RuntimeException failure) {
            check(failure == LABEL, "the mod's own exception");
        }
    }

    public void onInitialize() {
        all();
    }

    public static void main(String[] args) {
        all();
        System.out.println("ok");
    }
}
