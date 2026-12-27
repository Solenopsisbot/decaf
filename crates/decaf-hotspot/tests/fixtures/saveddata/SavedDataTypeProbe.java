package testprobe;

import com.mojang.serialization.Codec;
import java.util.function.Supplier;
import net.minecraft.resources.Identifier;
import net.minecraft.util.datafix.DataFixTypes;
import net.minecraft.world.level.saveddata.SavedData;
import net.minecraft.world.level.saveddata.SavedDataType;

/** A mod's saved data in JourneyMap's {@code PlayerData} shape: a static type of its own class. */
public final class SavedDataTypeProbe {
    private SavedDataTypeProbe() {}

    /** Times a type's supplier ran. */
    public static int runs;

    static final class Data extends SavedData {
        static final Identifier ID = Identifier.parse("savedprobe:player_settings");
        static final Supplier<Data> MAKE = Data::made;
        static final Codec<Data> CODEC = Codec.INT.xmap(n -> new Data(), data -> 0);
        static final SavedDataType<Data> TYPE =
                new SavedDataType<>(ID, MAKE, CODEC, DataFixTypes.OPTIONS);

        static Data made() {
            runs++;
            return new Data();
        }
    }

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    /** Every answer of the real record; nothing here is counted. */
    public static void answered() {
        var type = Data.TYPE;
        check(type.id() == Data.ID, "id");
        check(type.constructor() == Data.MAKE, "constructor");
        check(type.codec() == Data.CODEC, "codec");
        check(type.dataFixType() == DataFixTypes.OPTIONS, "dataFixType");

        // Every constant, by the enum's own objects.
        for (var fix : DataFixTypes.values()) {
            check(new SavedDataType<>(Data.ID, Data.MAKE, Data.CODEC, fix).dataFixType() == fix,
                    fix.name());
        }
        var bare = new SavedDataType<Data>(Data.ID, null, null, null);
        check(bare.constructor() == null && bare.codec() == null && bare.dataFixType() == null,
                "nulls");

        // The id alone decides equality, the hash and the text.
        var twin = new SavedDataType<Data>(Identifier.parse("savedprobe:player_settings"),
                Data::made, Data.CODEC, DataFixTypes.LEVEL);
        var other = new SavedDataType<>(Identifier.parse("savedprobe:other"), Data.MAKE,
                Data.CODEC, DataFixTypes.OPTIONS);
        check(twin != type, "two records");
        check(type.equals(type) && type.equals(twin) && twin.equals(type), "equal ids");
        check(!type.equals(other) && !type.equals(null) && !type.equals("type"), "unequal");
        int hash = 31 * "savedprobe".hashCode() + "player_settings".hashCode();
        check(type.hashCode() == hash && twin.hashCode() == hash, "hash");
        check(type.toString().equals("SavedDataType[savedprobe:player_settings]"), "text");
    }

    /** The operands of {@link Data#TYPE}, in order. */
    public static Object[] parts() {
        return new Object[] {Data.ID, Data.MAKE, Data.CODEC, DataFixTypes.OPTIONS};
    }

    /** Data a mod would store. */
    public static Object data() {
        return new Data();
    }
}
