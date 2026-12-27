package mod;

import de.ambertation.wover.poi.api.PoiTypeExtension;
import net.minecraft.tags.TagKey;
import net.minecraft.world.entity.ai.village.poi.PoiType;

/** The operations of WorldWeaver's {@code PoiManagerImpl} on the interface its Mixin adds. */
public final class PoiExtensionMod {
    /** A class of the mod's own that really implements it. */
    static final class Own implements PoiTypeExtension {
        private int stores;

        public void wover_setTag(TagKey tag) { stores++; }

        public TagKey wover_getTag() { return null; }

        public String toString() { return "own " + stores; }
    }

    private PoiExtensionMod() {}

    /** {@code value}, or the mod's own object for "own". */
    private static Object operand(Object value) {
        return "own".equals(value) ? new Own() : value;
    }

    public static Object run(String operation, Object given) {
        Object value = operand(given);
        switch (operation) {
            case "is": return value instanceof PoiTypeExtension;
            case "pattern": return value instanceof PoiTypeExtension found ? "found " + found : "none";
            case "cast": return "cast " + (PoiTypeExtension) value;
            case "set":
                ((PoiTypeExtension) value).wover_setTag(null);
                return "set " + value;
            case "get": return "got " + ((PoiTypeExtension) value).wover_getTag();
            default: throw new IllegalArgumentException(operation);
        }
    }

    /** {@code PoiManagerImpl.setTag}: the local is a {@code PoiType}, which the cast's frames meet. */
    public static boolean setTag(PoiType type, TagKey tag) {
        if ((Object) type instanceof PoiTypeExtension extension) {
            extension.wover_setTag(tag);
            return true;
        }
        return false;
    }
}
