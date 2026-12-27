package mod;

import me.wesley1808.servercore.common.config.data.mob_spawning.MobSpawnEntry;
import me.wesley1808.servercore.common.interfaces.IMobCategory;
import net.minecraft.world.entity.MobCategory;

/** The operations of ServerCore on the interface its Mixin adds. */
public final class CategoryExtensionMod {
    /** A class of the mod's own that really implements it, and an entry that logs its reads. */
    static final class Own implements IMobCategory, MobSpawnEntry {
        private String log = "own";

        private int read(String what, int value) {
            log += " " + what;
            return value;
        }

        public int servercore$getSpawnInterval() { return 7; }

        public int servercore$getOriginalCapacity() { return 11; }

        public void servercore$modifyCapacity(double factor) { log += " x" + factor; }

        public void servercore$modifySpawningConfig(MobSpawnEntry entry) {
            log += " " + (entry.capacity() + entry.despawnDistance() + entry.spawnInterval());
        }

        public int capacity() { return read("capacity", 1); }

        public int despawnDistance() { return read("despawn", 2); }

        public int spawnInterval() { return read("interval", 3); }

        public String toString() { return log; }
    }

    private CategoryExtensionMod() {}

    /** {@code value}, or the mod's own object for "own". */
    private static Object operand(Object value) {
        return "own".equals(value) ? new Own() : value;
    }

    public static Object run(String operation, Object given) {
        Object value = operand(given);
        Own entry = new Own();
        switch (operation) {
            case "is": return value instanceof IMobCategory;
            case "pattern": return value instanceof IMobCategory found ? "found " + found : "none";
            case "cast": return "cast " + (IMobCategory) value;
            case "original": return ((IMobCategory) value).servercore$getOriginalCapacity();
            case "scale":
                ((IMobCategory) value).servercore$modifyCapacity(0.5);
                return "scaled " + value;
            case "settings":
                ((IMobCategory) value).servercore$modifySpawningConfig(entry);
                return "set " + value + ", read " + entry;
            case "interval": return ((IMobCategory) value).servercore$getSpawnInterval();
            default: throw new IllegalArgumentException(operation);
        }
    }

    /**
     * {@code MobSpawnConfig.defaultCategories} and {@code IMobCategory.reload} in one: a loop with
     * wide locals and values on the stack around each call.
     */
    public static long walk(MobCategory[] categories, double factor) {
        long sum = 1;
        for (MobCategory category : categories) {
            if (category == MobCategory.MISC) continue;
            sum += 3L * IMobCategory.getOriginalCapacity(category);
            IMobCategory.of(category).servercore$modifySpawningConfig(new Own());
            IMobCategory.of(category).servercore$modifyCapacity(factor * sum);
        }
        return sum;
    }
}
