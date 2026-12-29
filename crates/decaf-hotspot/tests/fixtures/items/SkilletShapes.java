package skilletshapes;

import java.util.function.Supplier;
import net.minecraft.core.Holder;
import net.minecraft.resources.Identifier;
import net.minecraft.tags.BlockTags;
import net.minecraft.tags.ItemTags;
import net.minecraft.world.entity.EquipmentSlotGroup;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ToolMaterial;
import net.minecraft.world.item.component.ItemAttributeModifiers;

/**
 * A mod's classes for {@code decaf.rt.AttributeNumbersProbe}, which puts them in a jar of their own,
 * so that {@code ModClassLoader} rewrites and defines them. Every static read is a plain one here.
 */
public final class SkilletShapes {
    /** What a counted false, a counted 0 and other code may have left. */
    public static class Given {
        public static boolean hard;
        public static float input;
        public static ToolMaterial other = ToolMaterial.IRON;
        /** The test puts a counted call's placeholder here. */
        public static Holder<Attribute> attribute;
        public static final Supplier<ToolMaterial> SUPPLIER = () -> other;
        /** A mod's own material with IRON's numbers. */
        public static ToolMaterial own = new ToolMaterial(BlockTags.INCORRECT_FOR_IRON_TOOL, 250, 6.0F, 2.0F, 14,
                ItemTags.IRON_TOOL_MATERIALS);

        static ToolMaterial pick() {
            return hard ? ToolMaterial.DIAMOND : ToolMaterial.IRON;
        }
    }

    /** Farmer's Delight's SkilletItem, its inherited reads included. */
    public static class Skillet extends Item {
        public static final ToolMaterial SKILLET_MATERIAL = ToolMaterial.IRON;
        public static final Identifier KNOCKBACK_ID =
                Identifier.fromNamespaceAndPath("farmersdelight", "base_attack_knockback");

        public Skillet(Item.Properties properties) {
            super(properties);
        }

        public static ItemAttributeModifiers createAttributes(ToolMaterial material, float damage, float speed) {
            return ItemAttributeModifiers.builder()
                    .add(Attributes.ATTACK_DAMAGE, new AttributeModifier(BASE_ATTACK_DAMAGE_ID,
                            damage + material.attackDamageBonus(), AttributeModifier.Operation.ADD_VALUE),
                            EquipmentSlotGroup.MAINHAND)
                    .add(Attributes.ATTACK_SPEED, new AttributeModifier(BASE_ATTACK_SPEED_ID,
                            speed, AttributeModifier.Operation.ADD_VALUE), EquipmentSlotGroup.MAINHAND)
                    .add(Attributes.ATTACK_KNOCKBACK, new AttributeModifier(KNOCKBACK_ID,
                            1.0, AttributeModifier.Operation.ADD_VALUE), EquipmentSlotGroup.MAINHAND)
                    .build();
        }
    }

    public static class Runs {
        static final ToolMaterial GOLD = ToolMaterial.GOLD;
        // Each of these holds IRON, and only because of what other code did.
        static final ToolMaterial PICKED = Given.pick();
        static final ToolMaterial COPIED = Given.other;
        static final ToolMaterial CAST = Given.SUPPLIER.get();
        static final ToolMaterial OWN = Given.own;
        static ToolMaterial changed = ToolMaterial.IRON;
        // Last: the code after it is not followed.
        static final ToolMaterial CHOSEN = Given.hard ? ToolMaterial.DIAMOND : ToolMaterial.IRON;

        public static ItemAttributeModifiers skillet() {
            // ModItems.<clinit> has a Supplier.get() and its cast before its call.
            ToolMaterial cast = Given.SUPPLIER.get();
            return Skillet.createAttributes(Skillet.SKILLET_MATERIAL, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers gold() {
            return Skillet.createAttributes(GOLD, 0.1F, -2.0F);
        }
        public static ItemAttributeModifiers picked() {
            return Skillet.createAttributes(PICKED, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers copied() {
            return Skillet.createAttributes(COPIED, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers cast() {
            return Skillet.createAttributes(CAST, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers own() {
            return Skillet.createAttributes(OWN, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers changed() {
            return Skillet.createAttributes(changed, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers chosen() {
            return Skillet.createAttributes(CHOSEN, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers branched() {
            if (Given.input != 0) return null;
            return Skillet.createAttributes(Skillet.SKILLET_MATERIAL, 5.0F, -3.1F);
        }
        public static ItemAttributeModifiers damageUnknown() {
            return Skillet.createAttributes(Skillet.SKILLET_MATERIAL, Given.input, -3.1F);
        }
        public static ItemAttributeModifiers speedUnknown() {
            return Skillet.createAttributes(Skillet.SKILLET_MATERIAL, 5.0F, Given.input);
        }
        public static ItemAttributeModifiers empty() {
            return ItemAttributeModifiers.builder().build();
        }

        private static AttributeModifier one() {
            return new AttributeModifier(Skillet.KNOCKBACK_ID, 1.0, AttributeModifier.Operation.ADD_VALUE);
        }
        // Every amount in these is a constant, and a false may have left an entry out.
        public static ItemAttributeModifiers skipped() {
            var list = ItemAttributeModifiers.builder()
                    .add(Attributes.ATTACK_DAMAGE, one(), EquipmentSlotGroup.MAINHAND);
            if (Given.hard) list.add(Attributes.ATTACK_SPEED, one(), EquipmentSlotGroup.MAINHAND);
            return list.build();
        }
        public static ItemAttributeModifiers skippedAll() {
            var list = ItemAttributeModifiers.builder();
            if (Given.hard) list.add(Attributes.ATTACK_SPEED, one(), EquipmentSlotGroup.MAINHAND);
            return list.build();
        }
        private static ItemAttributeModifiers.Builder fill(ItemAttributeModifiers.Builder list) {
            if (Given.hard) list.add(Attributes.ATTACK_SPEED, one(), EquipmentSlotGroup.MAINHAND);
            return list;
        }
        public static ItemAttributeModifiers skippedElsewhere() {
            return fill(ItemAttributeModifiers.builder()
                    .add(Attributes.ATTACK_DAMAGE, one(), EquipmentSlotGroup.MAINHAND)).build();
        }
        /** The first add is refused, and the mod goes on. */
        public static ItemAttributeModifiers refused() {
            var list = ItemAttributeModifiers.builder();
            try {
                list.add(Given.attribute, one(), EquipmentSlotGroup.MAINHAND);
            } catch (Throwable ignored) {}
            list.add(Attributes.ATTACK_DAMAGE, one(), EquipmentSlotGroup.MAINHAND);
            return list.build();
        }
    }

    private SkilletShapes() {}
}
