package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.util.Map;
import java.util.TreeSet;
import net.minecraft.core.Holder;
import net.minecraft.tags.TagKey;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.food.FoodProperties;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ToolMaterial;
import net.minecraft.world.item.component.Consumable;
import net.minecraft.world.item.consume_effects.ApplyStatusEffectsConsumeEffect;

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

        static Holder poison;
        static boolean flag;
        static FoodProperties.Builder nutrition(FoodProperties.Builder b) { return b.nutrition(3); }
        static FoodProperties.Builder computedNutrition(FoodProperties.Builder b) { return b.nutrition(input); }
        static FoodProperties.Builder saturation(FoodProperties.Builder b) { return b.saturationModifier(0.3F); }
        static Consumable.Builder seconds(Consumable.Builder b) { return b.consumeSeconds(0.8F); }
        static MobEffectInstance effect() { return new MobEffectInstance(poison, 600, 0); }
        static MobEffectInstance flagged() { return new MobEffectInstance(poison, 600, 0, false, true); }
        static MobEffectInstance computedFlag() { return new MobEffectInstance(poison, 600, 0, flag, true); }
        static Object applied(MobEffectInstance e) { return new ApplyStatusEffectsConsumeEffect(e, 0.5F); }
    }

    private static final Object[] MATERIAL = {null, 3092, 1.0F, 5.0F, 15, null};

    public static void verify() throws IOException {
        try (var stream = Sites.class.getResourceAsStream("ToolNumbersProbe$Sites.class")) {
            var calls = new java.util.HashMap<String, ToolNumbers.Call>();
            ToolNumbers.sites(ClassFile.of().parse(stream.readAllBytes()))
                    .forEach((site, call) -> calls.put(site.method(), call));
            var recorded = new TreeSet<>(java.util.Set.of("helper", "literals", "computed", "twice", "direct",
                    "stored", "pickaxe", "numbers", "nutrition", "computedNutrition", "saturation", "seconds",
                    "effect", "flagged", "computedFlag", "applied"));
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

            food(true, calls, "nutrition", 3);
            food(false, calls, "nutrition", 0);
            food(false, calls, "computedNutrition", 3);
            food(true, calls, "saturation", 0.3F);
            food(true, calls, "seconds", 0.8F);
            food(true, calls, "effect", null, 600, 0);
            food(false, calls, "effect", null, 0, 0);
            food(true, calls, "flagged", null, 600, 0, false, true);
            food(false, calls, "flagged", null, 600, 0, false, false);
            // A counted call's false is the constant's value too, and still not known.
            food(false, calls, "computedFlag", null, 600, 0, false, true);
            food(true, calls, "applied", null, 0.5F);
        }
    }

    private static void food(boolean expected, Map<String, ToolNumbers.Call> calls, String site, Object... args) {
        if (ToolNumbers.literal(args, calls.get(site), null) != expected) throw new AssertionError(site);
    }

    private static void check(boolean expected, String outer, Object[] args, ToolNumbers.Call call,
            Map<String, ToolNumbers.Call> calls) {
        if (ToolNumbers.literal(args, call, calls.get(outer)) != expected) throw new AssertionError(outer);
    }

    private ToolNumbersProbe() {}
}
