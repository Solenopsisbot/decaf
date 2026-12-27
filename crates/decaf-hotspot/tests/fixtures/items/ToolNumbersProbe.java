package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.util.Map;
import java.util.TreeSet;
import net.minecraft.tags.TagKey;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ToolMaterial;

/** Inspect, but never run, these calls. */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class ToolNumbersProbe {
    static class Sites {
        static int input;
        static TagKey blocks;
        static TagKey items;

        // Advanced Netherite's ModToolMaterials and AdvancedPickaxeItem.
        static ToolMaterial helper(int durability, float bonus, int enchantment) {
            return new ToolMaterial(blocks, durability, 1.0F, bonus, enchantment, items);
        }
        static ToolMaterial literals() { return helper(3092, 5.0F, 15); }
        static ToolMaterial computed() { return helper(input, 5.0F, 15); }
        static ToolMaterial twice(int durability) { return helper(durability, 5.0F, 15); }
        static ToolMaterial direct() { return new ToolMaterial(blocks, 7, 2.0F, 3.0F, 4, items); }

        static ToolMaterial stored(int durability) {
            durability = input;
            return new ToolMaterial(blocks, durability, 1.0F, 5.0F, 15, items);
        }
        static ToolMaterial chosen(int durability) {
            if (input == 0) return null;
            return new ToolMaterial(blocks, durability, 1.0F, 5.0F, 15, items);
        }
        static ToolMaterial looped(int durability) {
            ToolMaterial last;
            do {
                last = new ToolMaterial(blocks, durability, 1.0F, 5.0F, 15, items);
                durability = input;
            } while (durability > 0);
            return last;
        }

        static Item.Properties pickaxe(Item.Properties p, ToolMaterial m, float damage, float speed) {
            return p.pickaxe(m, damage, speed);
        }
        static Item.Properties numbers(Item.Properties p, ToolMaterial m) { return pickaxe(p, m, 1.0F, -2.8F); }
    }

    private static final Object[] MATERIAL = {null, 3092, 1.0F, 5.0F, 15, null};

    public static void verify() throws IOException {
        try (var stream = Sites.class.getResourceAsStream("ToolNumbersProbe$Sites.class")) {
            var calls = new java.util.HashMap<String, ToolNumbers.Call>();
            ToolNumbers.sites(ClassFile.of().parse(stream.readAllBytes()))
                    .forEach((site, call) -> calls.put(site.method(), call));
            var recorded = new TreeSet<>(java.util.Set.of("helper", "literals", "computed", "twice", "direct",
                    "stored", "pickaxe", "numbers"));
            if (!recorded.equals(new TreeSet<>(calls.keySet()))) throw new AssertionError(calls.keySet().toString());

            var helper = calls.get("helper");
            check(true, "literals", MATERIAL, helper, calls);
            check(false, "computed", MATERIAL, helper, calls);
            // A second step is not followed, and no caller at all proves no parameter.
            check(false, "twice", MATERIAL, helper, calls);
            if (ToolNumbers.literal(MATERIAL, helper, null)) throw new AssertionError("no caller");
            // The constant must be the number that arrived.
            check(false, "literals", new Object[] {null, 0, 1.0F, 5.0F, 15, null}, helper, calls);
            if (!ToolNumbers.literal(new Object[] {null, 7, 2.0F, 3.0F, 4, null}, calls.get("direct"), null)) {
                throw new AssertionError("direct");
            }
            // Its parameter is another value by then.
            check(false, "literals", MATERIAL, calls.get("stored"), calls);
            check(true, "numbers", new Object[] {null, 1.0F, -2.8F}, calls.get("pickaxe"), calls);
        }
    }

    private static void check(boolean expected, String outer, Object[] args, ToolNumbers.Call call,
            Map<String, ToolNumbers.Call> calls) {
        if (ToolNumbers.literal(args, call, calls.get(outer)) != expected) throw new AssertionError(outer);
    }

    private ToolNumbersProbe() {}
}
