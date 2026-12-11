//! Round 18: the item-builder models through a javac-built Fabric jar (review17's jar probe made
//! permanent). The game classes are compiled onto a separate classpath and not packaged, so
//! every `getstatic` of a material or an armour type and every builder call crosses the host as
//! it does in a real pack, and each answer is the item component the game side reads
//! (`recipe_models::prototype_component`).
//!
//! Covered: the tool helpers on every vanilla `ToolMaterial` (r17 R1), a jar's own material, the
//! armour helpers, `ArmorType.getDurability` (review17 F2), `ToolMaterial.apply*Properties`
//! called directly (F1), a counted call given a builder (rule (b)), a counted number passed to
//! a setter (rule (a)) next to constants and modelled results that stay exact, an unmodelled
//! setter, an item built from a builder with no id (R2), a builder past its setting bound (R3),
//! the declarations that cannot carry what the builder set (F5), and a mod component on an item
//! 26.3 rejects (F3).
//!
//! Round 19 (review18): a boxed component value (M1); numbers read back through a getter, an
//! instance getter, a lambda's capture or a helper's parameter, against constant helpers (M2);
//! a `@ModifyArg` replacement (M3, `M3Mixin` on `M.m3`); a static field and a builder only a
//! saturated reachability walk reaches (L2); and `useItemDescriptionPrefix()` (L3).
//!
//! Round 20 (review19): host calls given an unproven receiver or reference argument, and a jar
//! method's returned reference (N1); two jar frames under one call instruction (N2, two
//! `@ModifyArg` handlers, `N20Mixin` on `M.n2`); an `@Accessor` getter (N3, `HAcc`); a
//! `@ModifyVariable` replacement (N4, `N20Mixin` on `M.mv`); and a jar callee whose argument a
//! `@ModifyArg` replaced (N5, `N20Mixin` on `M.ma`). A host callback (the review's N2 stream)
//! is given an unproven object (a lambda, a `new` object, a field), so N1 already makes the
//! host call's answer unproven. The direct-entry rule is pinned by `m2_lambda` (a lambda's
//! capture is a parameter of the frame the host enters) and in `primitive_origin.rs`.
//!
//! r20fix (review20): a callback's answer, host method references included (F9, `f9_*`); a
//! `boolean` return of a jar method and of an `@Accessor` (F10); reflection on a field and an
//! array (F11); and a `@ModifyArg` handler returning a constant, which only the direct-entry
//! rule's `args_modified` keeps unproven (F13, `f13_n5_const`, `N20Mixin.constArg`).

use super::*;
use std::io::Write as _;

/// The game surface the fixture compiles against (stubs, never packaged). Every source ends in
/// code, not a bare `}` line.
const STUBS: &[(&str, &str)] = &[
    (
        "net/fabricmc/api/ModInitializer.java",
        "package net.fabricmc.api; public interface ModInitializer { void onInitialize(); }",
    ),
    (
        "net/minecraft/resources/Identifier.java",
        "package net.minecraft.resources; public final class Identifier { private Identifier() {} public static Identifier fromNamespaceAndPath(String a, String b) { return null; } }",
    ),
    (
        "net/minecraft/resources/ResourceKey.java",
        "package net.minecraft.resources; import net.minecraft.core.Registry; public final class ResourceKey<T> { private ResourceKey() {} public static <T> ResourceKey<T> create(ResourceKey<? extends Registry<T>> r, Identifier id) { return null; } }",
    ),
    (
        "net/minecraft/tags/TagKey.java",
        "package net.minecraft.tags; import net.minecraft.core.Registry; import net.minecraft.resources.Identifier; import net.minecraft.resources.ResourceKey; public final class TagKey<T> { private TagKey() {} public static <T> TagKey<T> create(ResourceKey<? extends Registry<T>> registry, Identifier id) { return null; } }",
    ),
    (
        "net/minecraft/tags/BlockTags.java",
        "package net.minecraft.tags; public final class BlockTags { public static final TagKey<Object> MINEABLE_WITH_PICKAXE = null, INCORRECT_FOR_IRON_TOOL = null; }",
    ),
    (
        "net/minecraft/tags/ItemTags.java",
        "package net.minecraft.tags; public final class ItemTags { public static final TagKey<Object> REPAIRS_IRON_ARMOR = null; }",
    ),
    (
        "net/minecraft/core/Registry.java",
        "package net.minecraft.core; import net.minecraft.resources.Identifier; public interface Registry<T> { static <V, T extends V> T register(Registry<V> r, Identifier id, T v) { return v; } }",
    ),
    (
        "net/minecraft/core/DefaultedRegistry.java",
        "package net.minecraft.core; public interface DefaultedRegistry<T> extends Registry<T> {}",
    ),
    (
        "net/minecraft/core/registries/BuiltInRegistries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.DefaultedRegistry; import net.minecraft.core.Registry; import net.minecraft.core.component.DataComponentType; import net.minecraft.world.item.Item; public final class BuiltInRegistries { public static final DefaultedRegistry<Item> ITEM = null; public static final DefaultedRegistry<net.minecraft.world.level.block.Block> BLOCK = null; public static final Registry<DataComponentType<?>> DATA_COMPONENT_TYPE = null; }",
    ),
    (
        "net/minecraft/core/registries/Registries.java",
        "package net.minecraft.core.registries; import net.minecraft.core.Registry; import net.minecraft.resources.ResourceKey; import net.minecraft.world.item.Item; public final class Registries { public static final ResourceKey<Registry<Item>> ITEM = null; public static final ResourceKey<Registry<net.minecraft.world.level.block.Block>> BLOCK = null; }",
    ),
    (
        "net/minecraft/core/component/DataComponentType.java",
        "package net.minecraft.core.component; public interface DataComponentType<T> { static <T> Builder<T> builder() { return null; } class Builder<T> { public DataComponentType<T> build() { return null; } } }",
    ),
    (
        "net/minecraft/world/entity/EquipmentSlot.java",
        "package net.minecraft.world.entity; public enum EquipmentSlot { MAINHAND, OFFHAND, FEET, LEGS, CHEST, HEAD, BODY, SADDLE }",
    ),
    (
        "net/minecraft/world/food/FoodProperties.java",
        "package net.minecraft.world.food; public final class FoodProperties { public FoodProperties(int nutrition, float saturation, boolean canAlwaysEat) {} }",
    ),
    (
        "net/minecraft/world/item/ToolMaterial.java",
        "package net.minecraft.world.item; import net.minecraft.tags.TagKey; public final class ToolMaterial { public static final ToolMaterial WOOD = null, STONE = null, COPPER = null, IRON = null, DIAMOND = null, GOLD = null, NETHERITE = null; public ToolMaterial(TagKey<Object> incorrect, int durability, float speed, float damage, int enchantment, TagKey<Object> repair) {} public int durability() { return 0; } public Item.Properties applyToolProperties(Item.Properties p, TagKey<?> mineable, float damage, float speed, float disable) { return p; } public Item.Properties applySwordProperties(Item.Properties p, float damage, float speed) { return p; } }",
    ),
    (
        "net/minecraft/world/item/equipment/ArmorType.java",
        "package net.minecraft.world.item.equipment; public enum ArmorType { HELMET, CHESTPLATE, LEGGINGS, BOOTS, BODY; public int getDurability(int unit) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/world/item/equipment/ArmorMaterial.java",
        "package net.minecraft.world.item.equipment; public final class ArmorMaterial { public ArmorMaterial(int durability, java.util.Map<ArmorType, Integer> defense, int enchantment, net.minecraft.core.Holder<Object> sound, float toughness, float knockback, net.minecraft.tags.TagKey<Object> repair, net.minecraft.resources.ResourceKey<Object> asset) {} }",
    ),
    (
        "net/minecraft/core/Holder.java",
        "package net.minecraft.core; public interface Holder<T> {}",
    ),
    (
        "net/minecraft/world/item/Item.java",
        "package net.minecraft.world.item; import net.minecraft.core.component.DataComponentType; import net.minecraft.resources.ResourceKey; import net.minecraft.world.entity.EquipmentSlot; import net.minecraft.world.food.FoodProperties; import net.minecraft.world.item.equipment.ArmorMaterial; import net.minecraft.world.item.equipment.ArmorType; public class Item { public Item(Properties p) {} public static class Properties { public Properties() {} public Properties setId(ResourceKey<Item> id) { return this; } public Properties stacksTo(int n) { return this; } public Properties durability(int n) { return this; } public Properties sword(ToolMaterial m, float a, float b) { return this; } public Properties pickaxe(ToolMaterial m, float a, float b) { return this; } public Properties axe(ToolMaterial m, float a, float b) { return this; } public Properties spear(ToolMaterial m, float a, float b, float c, float d, float e, float f, float g, float h, float i) { return this; } public Properties humanoidArmor(ArmorMaterial m, ArmorType t) { return this; } public Properties horseArmor(ArmorMaterial m) { return this; } public Properties food(FoodProperties f) { return this; } public Properties equippable(EquipmentSlot s) { return this; } public Properties setNoCombineRepair() { return this; } public <T> Properties component(DataComponentType<T> t, T v) { return this; } public Properties useBlockDescriptionPrefix() { return this; } public Properties useItemDescriptionPrefix() { return this; } } }",
    ),
    (
        "net/minecraft/world/level/block/state/BlockBehaviour.java",
        "package net.minecraft.world.level.block.state; import net.minecraft.resources.ResourceKey; import net.minecraft.world.level.block.Block; public abstract class BlockBehaviour { public static class Properties { public static Properties of() { return null; } public static Properties ofFullCopy(BlockBehaviour b) { return null; } public static Properties ofLegacyCopy(BlockBehaviour b) { return null; } public Properties setId(ResourceKey<Block> id) { return this; } public Properties strength(float f) { return this; } public Properties noCollision() { return this; } public Properties explosionResistance(float f) { return this; } public Properties setFlammable() { return this; } public Properties friction(float f) { return this; } public Properties requiresCorrectToolForDrops() { return this; } } }",
    ),
    (
        "net/minecraft/world/level/block/Block.java",
        "package net.minecraft.world.level.block; import net.minecraft.world.level.block.state.BlockBehaviour; public class Block extends BlockBehaviour { public Block(BlockBehaviour.Properties p) {} }",
    ),
    (
        "net/minecraft/world/level/block/Blocks.java",
        "package net.minecraft.world.level.block; public final class Blocks { public static final Block STONE = null; }",
    ),
    // Not modelled by the host: each call is counted (`base` answers the neutral `0`).
    (
        "net/minecraft/world/item/Gauges.java",
        "package net.minecraft.world.item; public final class Gauges { public static int base() { throw new AssertionError(); } public static boolean flag() { throw new AssertionError(); } public static void tune(Item.Properties p) { throw new AssertionError(); } public static void touch(Object o) { throw new AssertionError(); } }",
    ),
    (
        "net/minecraft/core/component/DataComponents.java",
        "package net.minecraft.core.component; public final class DataComponents { public static final DataComponentType<Integer> MAX_STACK_SIZE = null; public static final DataComponentType<Integer> MAX_DAMAGE = null; public static final DataComponentType<Integer> DAMAGE = null; }",
    ),
    // Mixin's annotations, for `M3Mixin` (round 19, review18 M3).
    (
        "org/spongepowered/asm/mixin/Mixin.java",
        "package org.spongepowered.asm.mixin; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.TYPE) public @interface Mixin { Class<?>[] value() default {}; String[] targets() default {}; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/At.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target({}) public @interface At { String value() default \"\"; String target() default \"\"; int ordinal() default -1; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/ModifyArg.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface ModifyArg { String[] method(); At at(); int index() default 0; }",
    ),
    // Round 20 (review19 N3, N4).
    (
        "org/spongepowered/asm/mixin/gen/Accessor.java",
        "package org.spongepowered.asm.mixin.gen; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface Accessor { String value() default \"\"; }",
    ),
    (
        "org/spongepowered/asm/mixin/injection/ModifyVariable.java",
        "package org.spongepowered.asm.mixin.injection; import java.lang.annotation.*; @Retention(RetentionPolicy.RUNTIME) @Target(ElementType.METHOD) public @interface ModifyVariable { String[] method(); At at(); int ordinal() default -1; int index() default -1; }",
    ),
];

const MATERIALS: [(&str, i32); 7] = [
    ("WOOD", 59),
    ("STONE", 131),
    ("COPPER", 190),
    ("IRON", 250),
    ("DIAMOND", 1561),
    ("GOLD", 32),
    ("NETHERITE", 2031),
];

/// The mod: every case registers one `z:<id>` item. The counted number (`Gauges.base()`) comes
/// last, so every case before it runs before any counted call has answered a number.
fn mod_source() -> String {
    let mut body = String::from(
        "package demo;
import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.component.DataComponentType;
import net.minecraft.core.component.DataComponents;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.tags.BlockTags;
import net.minecraft.tags.ItemTags;
import net.minecraft.tags.TagKey;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.food.FoodProperties;
import net.minecraft.world.item.Gauges;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ToolMaterial;
import net.minecraft.world.item.equipment.ArmorMaterial;
import net.minecraft.world.item.equipment.ArmorType;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockBehaviour;
public final class M implements ModInitializer {
 static Item.Properties p(String id) { return new Item.Properties().setId(ResourceKey.create(Registries.ITEM, Identifier.fromNamespaceAndPath(\"z\", id))); }
 static void reg(String id, Item item) { Registry.register(BuiltInRegistries.ITEM, Identifier.fromNamespaceAndPath(\"z\", id), item); }
 static ResourceKey<Block> block(String id) { return ResourceKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath(\"z\", id)); }
 static void regBlock(String id, Block block) { Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath(\"z\", id), block); }
 static DataComponentType<Charge> type(String id) { return Registry.register(BuiltInRegistries.DATA_COMPONENT_TYPE, Identifier.fromNamespaceAndPath(\"z\", id), DataComponentType.<Charge>builder().build()); }
 // Round 19 (review18 M2, L2): numbers read back through a jar method or a field.
 static int cached;
 static int DUR = 300;
 static void fill() { cached = Gauges.base(); }
 static int cached() { return cached; }
 static int twice(int d) { return d * 2; }
 static int three00() { return 300; }
 static Item.Properties withDur(Item.Properties p, int d) { return p.durability(d); }
 static final class H { int x; int getX() { return x; } }
 // Review18 M3: `M3Mixin` replaces this `durability` argument with a counted product.
 public static void m3() { reg(\"m3\", new Item(p(\"m3\").durability(300))); }
 // Round 20 (review19 N1): a boxed static, an atomic, and a box unboxed in a jar method.
 static Integer BOXED = 300;
 static final java.util.concurrent.atomic.AtomicInteger ATOMIC = new java.util.concurrent.atomic.AtomicInteger(300);
 static int unbox(Integer b) { return b; }
 static java.util.concurrent.atomic.AtomicInteger at() { return ATOMIC; }
 // N2: `N20Mixin` replaces both arguments of each call, one with the counted field and one with
 // a constant computed through a call, in both orders.
 public static void n2() {
  reg(\"n2_max\", new Item(p(\"n2_max\").durability(Math.max(1, 2))));
  reg(\"n2_min\", new Item(p(\"n2_min\").durability(Math.min(3, 4)))); }
 // N4: `N20Mixin` adds the counted field to the local `d` where it is loaded.
 public static void mv() { int d = 300; reg(\"mv\", new Item(p(\"mv\").durability(d))); }
 // N5: `N20Mixin` replaces `ident`'s argument with the counted field.
 static int ident(int d) { return d; }
 public static void ma() { reg(\"ma_direct\", new Item(p(\"ma_direct\").durability(ident(300)))); }
 // r20fix (review20 F13): `N20Mixin.constArg` replaces `ident`'s argument with a constant, so
 // only the direct-entry rule's `@ModifyArg` half keeps `ident`'s parameter unproven.
 public static void n5Const() { reg(\"f13_n5_const\", new Item(p(\"f13_n5_const\").durability(ident(300)))); }
 // r20fix (review20 F9-F11): values a counted call filled, read back through a callback, a
 // `boolean` return and reflection.
 static final class Box { Integer boxed; String str; }
 static boolean FLAG;
 static boolean getFlag() { return FLAG; }
 static int RDUR = 300;
 public void onInitialize() {
",
    );
    for (material, _) in MATERIALS {
        let l = material.to_lowercase();
        body += &format!(
            "  reg(\"{l}_sword\", new Item(p(\"{l}_sword\").sword(ToolMaterial.{material}, 3f, -2.4f)));
  reg(\"{l}_pick\", new Item(p(\"{l}_pick\").pickaxe(ToolMaterial.{material}, 1f, -2.8f)));
  reg(\"{l}_axe\", new Item(p(\"{l}_axe\").stacksTo(64).axe(ToolMaterial.{material}, 6f, -3.1f)));
  reg(\"{l}_spear\", new Item(p(\"{l}_spear\").spear(ToolMaterial.{material}, 1f, 1f, 1f, 1f, 1f, 1f, 1f, 1f, 1f)));
"
        );
    }
    body += r#"  reg("sword_then_stack", new Item(p("sword_then_stack").sword(ToolMaterial.IRON, 3f, -2.4f).stacksTo(1)));
  // F1: the helpers' own delegate, called by the mod.
  Item.Properties direct = p("direct");
  ToolMaterial.IRON.applyToolProperties(direct, TagKey.create(Registries.BLOCK, Identifier.fromNamespaceAndPath("minecraft", "mineable/pickaxe")), 1f, -2.8f, 0f);
  reg("direct", new Item(direct));
  Item.Properties directSword = p("direct_sword");
  ToolMaterial.IRON.applySwordProperties(directSword, 3f, -2.4f);
  reg("direct_sword", new Item(directSword));
  // A jar's own material: its durability is not modelled.
  ToolMaterial ruby = new ToolMaterial(BlockTags.INCORRECT_FOR_IRON_TOOL, 300, 6f, 2f, 14, ItemTags.REPAIRS_IRON_ARMOR);
  reg("ruby_sword", new Item(p("ruby_sword").sword(ruby, 3f, -2.4f)));
  Item.Properties rubyDirect = p("ruby_direct").stacksTo(16);
  ruby.applyToolProperties(rubyDirect, BlockTags.MINEABLE_WITH_PICKAXE, 1f, -2.8f, 0f);
  reg("ruby_direct", new Item(rubyDirect));
  // Armour, of a jar's own material (no `ArmorMaterial` durability is modelled).
  ArmorMaterial steel = new ArmorMaterial(15, java.util.Map.of(), 9, null, 0f, 0f, ItemTags.REPAIRS_IRON_ARMOR, null);
  reg("helmet", new Item(p("helmet").humanoidArmor(steel, ArmorType.HELMET)));
  reg("horse", new Item(p("horse").horseArmor(steel)));
  // F2: `ArmorType.getDurability` (unit x 11/16/15/13/16).
  reg("f2_helmet", new Item(p("f2_helmet").durability(ArmorType.HELMET.getDurability(15))));
  reg("f2_chest", new Item(p("f2_chest").durability(ArmorType.CHESTPLATE.getDurability(37))));
  reg("f2_legs", new Item(p("f2_legs").durability(ArmorType.LEGGINGS.getDurability(33))));
  reg("f2_boots", new Item(p("f2_boots").durability(ArmorType.BOOTS.getDurability(37))));
  reg("f2_body", new Item(p("f2_body").durability(ArmorType.BODY.getDurability(4))));
  // An unmodelled setter.
  reg("mystery", new Item(p("mystery").stacksTo(16).setNoCombineRepair()));
  // R2: no `setId`.
  reg("no_id", new Item(new Item.Properties().stacksTo(16)));
  // Rule (b): a counted call given the builder.
  Item.Properties tuned = p("tuned").stacksTo(16);
  Gauges.tune(tuned);
  reg("tuned", new Item(tuned));
  // F5: components the declaration cannot carry.
  reg("snack", new Item(p("snack").stacksTo(16).food(new FoodProperties(4, 2.4f, false))));
  reg("hat", new Item(p("hat").equippable(EquipmentSlot.HEAD)));
  // F3: a mod component on an item 26.3 rejects (durability, then a stack size), and on one it
  // accepts.
  DataComponentType<Charge> charge = type("charge");
  reg("f3", new Item(p("f3").durability(100).stacksTo(16).component(charge, new Charge(3))));
  reg("charged", new Item(p("charged").component(charge, new Charge(3))));
  // Blocks: a copy holds what the host cannot read, an unmodelled setter may write anything,
  // `explosionResistance` applies `Math.max(0.0F, v)` (r17 R1, block side).
  // `legacy` writes every declared facet its copy left unknown but occlusion, which
  // `noCollision` writes, so it is declared; `full` leaves them all copied.
  regBlock("full", new Block(BlockBehaviour.Properties.ofFullCopy(Blocks.STONE).setId(block("full"))));
  regBlock("legacy", new Block(BlockBehaviour.Properties.ofLegacyCopy(Blocks.STONE).setId(block("legacy")).noCollision().strength(1f).friction(0.6f).requiresCorrectToolForDrops()));
  regBlock("odd", new Block(BlockBehaviour.Properties.of().setId(block("odd")).strength(1f).setFlammable()));
  regBlock("plain", new Block(BlockBehaviour.Properties.of().setId(block("plain")).explosionResistance(-3f)));
  // R3: more settings than a record keeps.
  Item.Properties many = p("many");
  for (int i = 0; i < 17; i++) { many.component(type("c" + i), new Charge(i)); }
  reg("many", new Item(many));
  // Rule (a): from here a counted call has answered a number.
  int n = Gauges.base();
  reg("derived", new Item(p("derived").durability(n * 2 + 5)));
  reg("laundered", new Item(p("laundered").durability(ArmorType.BOOTS.getDurability(n))));
  reg("after_constant", new Item(p("after_constant").stacksTo(16)));
  reg("after_modelled", new Item(p("after_modelled").durability(ArmorType.BOOTS.getDurability(37))));
  int d = 300;
  reg("after_local", new Item(p("after_local").durability(d)));
  // Round 19 (review18 M1): javac boxes a component value through `Integer.valueOf`; a box of the
  // counted number is not known, a box of a constant is.
  reg("m1_boxed", new Item(p("m1_boxed").stacksTo(1).component(DataComponents.MAX_DAMAGE, n)));
  reg("m1_stack", new Item(p("m1_stack").component(DataComponents.MAX_STACK_SIZE, n + 16)));
  reg("m1_const", new Item(p("m1_const").component(DataComponents.MAX_STACK_SIZE, 16)));
  // M2: what a jar method returns: a static or instance field a counted call filled, a lambda's
  // capture, or a parameter it was given, against a constant and a constant argument.
  fill();
  reg("m2_getter", new Item(p("m2_getter").durability(cached())));
  H h = new H();
  h.x = Gauges.base();
  reg("m2_instance", new Item(p("m2_instance").durability(h.getX())));
  int k = Gauges.base();
  java.util.function.IntSupplier captured = () -> k;
  reg("m2_lambda", new Item(p("m2_lambda").durability(captured.getAsInt())));
  reg("m2_param", new Item(p("m2_param").durability(twice(n))));
  reg("m2_const", new Item(p("m2_const").durability(three00())));
  reg("m2_twice", new Item(p("m2_twice").durability(twice(150))));
  java.util.function.IntSupplier constant = () -> 300;
  reg("m2_lambda_const", new Item(p("m2_lambda_const").durability(constant.getAsInt())));
  // A setter in a helper given the counted number, and the number through a box or a string and
  // back (a call's proven receiver or reference argument is part of its result).
  reg("helper_counted", new Item(withDur(p("helper_counted"), n)));
  reg("box_round_trip", new Item(p("box_round_trip").durability(Integer.valueOf(n).intValue())));
  reg("string_round_trip", new Item(p("string_round_trip").durability(Integer.parseInt(String.valueOf(n)))));
  reg("box_const", new Item(p("box_const").durability(Integer.valueOf(300).intValue())));
  // L2: a static field is never proven.
  reg("l2_static", new Item(p("l2_static").durability(DUR)));
  // Round 20 (review19 N1): a host call given an unproven receiver or reference argument (a static
  // field, a reference parameter) answers something unproven; `box_const` above stays exact.
  reg("n1_boxed", new Item(p("n1_boxed").durability(BOXED)));
  reg("n1_unbox", new Item(p("n1_unbox").durability(unbox(300))));
  reg("n1_atomic", new Item(p("n1_atomic").durability(ATOMIC.get())));
  reg("n1_tool", new Item(p("n1_tool").durability(ToolMaterial.IRON.durability())));
  // A jar method's returned reference is proven in its frame as a number is.
  reg("n1_returned", new Item(p("n1_returned").durability(at().get())));
  // N3: an `@Accessor` getter answers a field without a return instruction.
  reg("n3_accessor", new Item(p("n3_accessor").durability(HAcc.getSx())));
  // r20fix (review20 F9): a callback's answer is never proven, a host method reference's
  // (`Integer::intValue`, bound `str::length`) included.
  Box box = new Box();
  box.boxed = n;
  box.str = String.valueOf(n);
  java.util.function.ToIntFunction<Integer> unboxRef = Integer::intValue;
  reg("f9_unbox_mref", new Item(p("f9_unbox_mref").durability(unboxRef.applyAsInt(box.boxed) + 1)));
  java.util.function.ToIntFunction<String> parseRef = Integer::parseInt;
  reg("f9_parse_mref", new Item(p("f9_parse_mref").durability(parseRef.applyAsInt(box.str) + 1)));
  java.util.function.Function<String, Integer> valueOfRef = Integer::valueOf;
  reg("f9_fn_mref", new Item(p("f9_fn_mref").durability(valueOfRef.apply(box.str).intValue() + 1)));
  java.util.function.IntSupplier lengthRef = box.str::length;
  reg("f9_bound_mref", new Item(p("f9_bound_mref").durability(lengthRef.getAsInt() + 1)));
  // F10: a counted `boolean` read back through a jar method's and an `@Accessor`'s `Z` return.
  boolean fl = Gauges.flag();
  FLAG = fl;
  Holder.bflag = fl;
  reg("f10_bool_method", new Item(p("f10_bool_method").durability(String.valueOf(getFlag()).length() * 100)));
  reg("f10_bool_acc", new Item(p("f10_bool_acc").durability(String.valueOf(HAcc.getBflag()).length() * 100)));
  // F11: reflection reads a field or an array its constant arguments only name.
  RDUR = n;
  try {
   java.lang.reflect.Field f = M.class.getDeclaredField("RDUR");
   reg("f11_reflect_field", new Item(p("f11_reflect_field").durability(f.getInt(null) + 1)));
  } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
  Object arr = java.lang.reflect.Array.newInstance(Integer.class, 1);
  java.lang.reflect.Array.set(arr, 0, Integer.valueOf(n));
  reg("f11_reflect_array", new Item(p("f11_reflect_array").durability(((Integer) java.lang.reflect.Array.get(arr, 0)).intValue() + 1)));
  // L3: `useItemDescriptionPrefix()` puts the default description id back.
  reg("desc_block", new Item(p("desc_block").useBlockDescriptionPrefix()));
  reg("desc_item", new Item(p("desc_item").useBlockDescriptionPrefix().useItemDescriptionPrefix()));
  // L2: a builder only a saturated walk reaches (an array past the walk's edges), last.
  Item.Properties sat = p("sat").stacksTo(16);
  Object[] wide = new Object[5000];
  wide[4999] = sat;
  Gauges.touch(wide);
  reg("sat", new Item(sat)); } }
"#;
    body
}

const CHARGE: &str =
    "package demo; public final class Charge { final int n; Charge(int n) { this.n = n; } }";

/// Review18 M3: a mod's `@ModifyArg` on another class's setter argument, answering a counted
/// product. `M.m3` runs with it after the entrypoint.
const M3_MIXIN: &str = "package demo;
import net.minecraft.world.item.Gauges;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;
@Mixin(targets = {\"Ldemo/M;\"})
public abstract class M3Mixin {
  @ModifyArg(method = \"m3()V\", at = @At(value = \"INVOKE\", target = \"Lnet/minecraft/world/item/Item$Properties;durability(I)Lnet/minecraft/world/item/Item$Properties;\"), index = 0)
  private static int scaled(int d) { return d * Gauges.base(); } }
";

/// Round 20: an `@Accessor` on a jar class's static field (review19 N3).
const HOLDER: &str =
    "package demo; public final class Holder { static int sx = 300; static boolean bflag; }";
const HACC: &str = "package demo;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.gen.Accessor;
@Mixin(Holder.class)
public interface HAcc {
  @Accessor(\"sx\") static int getSx() { throw new AssertionError(); }
  @Accessor(\"bflag\") static boolean getBflag() { throw new AssertionError(); } }
";

/// Round 20: a `@ModifyVariable` on `M.mv`'s local (review19 N4), a `@ModifyArg` on `ident`'s
/// argument inside `M.ma` (N5), and two `@ModifyArg`s on each of `Math.max`/`Math.min` in `M.n2`
/// (N2), answering the field a counted call filled or a constant through `Math.abs`. `M.mv`,
/// `M.ma` and `M.n2` run with it after the entrypoint.
const N20_MIXIN: &str = "package demo;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.ModifyArg;
import org.spongepowered.asm.mixin.injection.ModifyVariable;
@Mixin(targets = {\"Ldemo/M;\"})
public abstract class N20Mixin {
  @ModifyVariable(method = \"mv()V\", at = @At(\"LOAD\"), ordinal = 0)
  private static int bump(int d) { return d + M.cached; }
  @ModifyArg(method = \"ma()V\", at = @At(value = \"INVOKE\", target = \"Ldemo/M;ident(I)I\"), index = 0)
  private static int replaced(int d) { return M.cached; }
  @ModifyArg(method = \"n2()V\", at = @At(value = \"INVOKE\", target = \"Ljava/lang/Math;max(II)I\"), index = 0)
  private static int max0(int d) { return M.cached; }
  @ModifyArg(method = \"n2()V\", at = @At(value = \"INVOKE\", target = \"Ljava/lang/Math;max(II)I\"), index = 1)
  private static int max1(int d) { return Math.abs(-2); }
  @ModifyArg(method = \"n2()V\", at = @At(value = \"INVOKE\", target = \"Ljava/lang/Math;min(II)I\"), index = 0)
  private static int min0(int d) { return Math.abs(-3); }
  @ModifyArg(method = \"n2()V\", at = @At(value = \"INVOKE\", target = \"Ljava/lang/Math;min(II)I\"), index = 1)
  private static int min1(int d) { return M.cached; }
  @ModifyArg(method = \"n5Const()V\", at = @At(value = \"INVOKE\", target = \"Ldemo/M;ident(I)I\"), index = 0)
  private static int constArg(int d) { return 42; } }
";

fn javac() -> std::path::PathBuf {
    std::env::var_os("JAVA_HOME")
        .map(|home| std::path::PathBuf::from(home).join("bin/javac"))
        .unwrap_or_else(|| "javac".into())
}

fn compile(
    out: &std::path::Path,
    classpath: Option<&std::path::Path>,
    sources: &[std::path::PathBuf],
) {
    let mut command = std::process::Command::new(javac());
    command.args(["--release", "17", "-nowarn", "-d"]).arg(out);
    if let Some(classpath) = classpath {
        command.arg("-cp").arg(classpath);
    }
    let status = command.args(sources).status().expect("javac runs");
    assert!(status.success(), "javac failed");
}

/// Build the jar (only `demo/` and `fabric.mod.json`), run its `main` entrypoint on a fresh
/// host, and hand back the host.
fn run_fixture() -> StdHost {
    let root = std::env::temp_dir().join(format!(
        "horizon-native-java-builder-models-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    let write = |base: &std::path::Path, relative: &str, source: &str| {
        let path = base.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        path
    };
    let stubs = STUBS
        .iter()
        .map(|(path, source)| write(&root.join("stub-src"), path, source))
        .collect::<Vec<_>>();
    compile(&root.join("stubs"), None, &stubs);
    let sources = [
        write(&root.join("src"), "demo/M.java", &mod_source()),
        write(&root.join("src"), "demo/Charge.java", CHARGE),
        write(&root.join("src"), "demo/M3Mixin.java", M3_MIXIN),
        write(&root.join("src"), "demo/Holder.java", HOLDER),
        write(&root.join("src"), "demo/HAcc.java", HACC),
        write(&root.join("src"), "demo/N20Mixin.java", N20_MIXIN),
    ];
    compile(&root.join("classes"), Some(&root.join("stubs")), &sources);
    let jar_path = root.join("builder-models.jar");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&jar_path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("fabric.mod.json", options).unwrap();
    zip.write_all(
        br#"{"schemaVersion":1,"id":"z","version":"1.0","entrypoints":{"main":"demo.M"}}"#,
    )
    .unwrap();
    // Every class javac made in `demo/` (`M`, its nested `M$H`, `Charge`, the mixins, `Holder`).
    let mut classes = std::fs::read_dir(root.join("classes/demo"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    classes.sort();
    for class in classes {
        zip.start_file(format!("demo/{class}"), options).unwrap();
        zip.write_all(&std::fs::read(root.join("classes/demo").join(&class)).unwrap())
            .unwrap();
    }
    zip.finish().unwrap();
    let jar = NativeJar::from_path(&jar_path).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    let entry = jar.discover_entrypoint("main").unwrap();
    let mut host = jar.seed_host(StdHost::new());
    jar.execute(&entry.class, entry.method.as_deref(), "main", &mut host)
        .unwrap();
    // `n5Const` first: the runs before it leave its row unproven by themselves, which would hide
    // what review20 F13 pins (the `@ModifyArg` half of the direct-entry rule).
    for name in ["n5Const", "m3", "mv", "ma", "n2"] {
        let method = MethodRef {
            owner: "demo/M".into(),
            name: name.into(),
            descriptor: "()V".into(),
        };
        jar.execute_discovered_mixins(&method, None, &[], &mut host)
            .unwrap();
    }
    host
}

/// One component as the game side reads it: a number, `absent`, `?` when the read is counted
/// (not known), `object` for an object value.
fn component(host: &StdHost, id: &str, component: &str) -> String {
    match recipe_models::prototype_component(host, &format!("z:{id}"), component) {
        None => "?".into(),
        Some(None) => "absent".into(),
        Some(Some(Value::Boxed(Boxed::Integer(n)) | Value::Int(n))) => n.to_string(),
        Some(Some(_)) => "object".into(),
    }
}

/// `<id> <max stack>/<max damage>/<damage>` for every item.
fn rows(host: &StdHost, ids: &[String]) -> String {
    ids.iter()
        .map(|id| {
            format!(
                "{id} {}/{}/{}\n",
                component(host, id, "minecraft:max_stack_size"),
                component(host, id, "minecraft:max_damage"),
                component(host, id, "minecraft:damage"),
            )
        })
        .collect()
}

/// Every answer above as 26.3 gives it (javap of `Item$Properties`, `ToolMaterial` and
/// `ArmorType`), or `?` where the host cannot know it. Reverting any of round 17's R1 models
/// or round 18's rules changes a row.
#[test]
fn r18_builder_models_through_a_jar() {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(r18_builder_models_through_a_jar_body)
        .unwrap()
        .join()
        .unwrap();
}

fn r18_builder_models_through_a_jar_body() {
    let host = run_fixture();
    let mut ids = Vec::new();
    let mut expected = String::new();
    for (material, durability) in MATERIALS {
        let l = material.to_lowercase();
        for kind in ["sword", "pick", "axe", "spear"] {
            ids.push(format!("{l}_{kind}"));
            expected += &format!("{l}_{kind} 1/{durability}/0\n");
        }
    }
    let cases = [
        ("sword_then_stack", "1/250/0"),
        // F1: exact for a vanilla constant.
        ("direct", "1/250/0"),
        ("direct_sword", "1/250/0"),
        // A jar material's durability is not known; its `applyToolProperties` is a counted
        // call given the builder, which could have set anything on it (rule (b)).
        ("ruby_sword", "1/?/0"),
        ("ruby_direct", "?/?/?"),
        // `humanoidArmor` runs `durability(type.getDurability(material.durability()))`: no
        // `ArmorMaterial` durability is modelled. `horseArmor` ends in `stacksTo(1)`.
        ("helmet", "1/?/0"),
        ("horse", "1/absent/absent"),
        // F2: 15 x 11, 37 x 16, 33 x 15, 37 x 13, 4 x 16.
        ("f2_helmet", "1/165/0"),
        ("f2_chest", "1/592/0"),
        ("f2_legs", "1/495/0"),
        ("f2_boots", "1/481/0"),
        ("f2_body", "1/64/0"),
        ("mystery", "?/?/?"),
        // R2: built from a builder with no id (26.3 would throw "Item id not set").
        ("no_id", "?/?/?"),
        ("tuned", "?/?/?"),
        ("snack", "16/absent/absent"),
        ("hat", "64/absent/absent"),
        // 26.3 refuses the item ("Item cannot have both durability and be stackable").
        ("f3", "?/?/?"),
        ("charged", "64/absent/absent"),
        ("many", "?/?/?"),
        // Rule (a): `Gauges.base()` answered a placeholder `0`.
        ("derived", "1/?/0"),
        ("laundered", "1/?/0"),
        ("after_constant", "16/absent/absent"),
        ("after_modelled", "1/481/0"),
        ("after_local", "1/300/0"),
        // Round 19 (review18 M1): a box is proven as a primitive is.
        ("m1_boxed", "1/?/absent"),
        // An unknown stack size leaves 26.3's validity check (durability with a stack size
        // above 1) open, so no default is answered.
        ("m1_stack", "?/?/?"),
        ("m1_const", "16/absent/absent"),
        // M2: a jar method's return is proven in its own frame; a field, a capture, or a
        // counted argument is not.
        ("m2_getter", "1/?/0"),
        ("m2_instance", "1/?/0"),
        ("m2_lambda", "1/?/0"),
        ("m2_param", "1/?/0"),
        ("m2_const", "1/300/0"),
        ("m2_twice", "1/300/0"),
        // r20fix (review20 F9): a callback's answer is never proven, even a lambda returning a
        // constant (exact before r20fix; now unknown, never wrong).
        ("m2_lambda_const", "1/?/0"),
        ("helper_counted", "1/?/0"),
        ("box_round_trip", "1/?/0"),
        ("string_round_trip", "1/?/0"),
        ("box_const", "1/300/0"),
        // L2: a static field.
        ("l2_static", "1/?/0"),
        // Round 20 (review19 N1): the host's answer from an unproven receiver or reference
        // argument (a jar static `Integer`, a reference parameter, a jar static `AtomicInteger`).
        ("n1_boxed", "1/?/0"),
        ("n1_unbox", "1/?/0"),
        ("n1_atomic", "1/?/0"),
        // A vanilla `ToolMaterial` constant is a game `static final` the host models exactly.
        ("n1_tool", "1/250/0"),
        ("n1_returned", "1/?/0"),
        // N3: the `@Accessor` getter's answer is not proven.
        ("n3_accessor", "1/?/0"),
        ("desc_block", "64/absent/absent"),
        ("desc_item", "64/absent/absent"),
        // L2: reached only through the walk's saturation.
        ("sat", "?/?/?"),
        // M3: the `@ModifyArg` replacement is not proven.
        ("m3", "1/?/0"),
        // Round 20 (review19 N4): the `@ModifyVariable` replacement is not proven.
        ("mv", "1/?/0"),
        // N5: nor is a jar callee's parameter a `@ModifyArg` replaced.
        ("ma_direct", "1/?/0"),
        // N2: two handlers under one call; the first one's unproven return survives the
        // second's call (`Math.abs`), in either order.
        ("n2_max", "1/?/0"),
        ("n2_min", "1/?/0"),
        // r20fix (review20 F9): what a host method reference answers. Before: 1/1/0, 1/1/0,
        // 1/1/0, 1/2/0 (the counted placeholder `0` laundered).
        ("f9_unbox_mref", "1/?/0"),
        ("f9_parse_mref", "1/?/0"),
        ("f9_fn_mref", "1/?/0"),
        ("f9_bound_mref", "1/?/0"),
        // F10: a `boolean` return (before: 1/500/0, `"false".length() * 100`).
        ("f10_bool_method", "1/?/0"),
        ("f10_bool_acc", "1/?/0"),
        // F11: reflection (before: 1/1/0).
        ("f11_reflect_field", "1/?/0"),
        ("f11_reflect_array", "1/?/0"),
        // F13: the `@ModifyArg` half of the direct-entry rule (before it, 1/42/0).
        ("f13_n5_const", "1/?/0"),
    ];
    for (id, row) in cases {
        ids.push(id.to_owned());
        expected += &format!("{id} {row}\n");
    }
    assert_eq!(
        rows(&host, &ids),
        expected,
        "counted: {:?}",
        host.unknown_host_calls()
    );

    // F3: the mod component's default on the item 26.3 rejects is counted; on the valid item it
    // is the object the jar built.
    assert_eq!(component(&host, "f3", "z:charge"), "?");
    assert_eq!(component(&host, "charged", "z:charge"), "object");
    // R2 / R3: an item built from a builder with no id, or from one past its setting bound, has
    // no record, so no default of a mod component is known either (a record would answer
    // "absent": the missing id, or the 17th setting, dropped). In a jar R3 is also held by
    // rule (b): the overflowing setter is a counted call given the builder.
    assert_eq!(component(&host, "no_id", "z:charge"), "?");
    assert_eq!(component(&host, "many", "z:charge"), "?");

    // A record the host does not wholly know (an unmodelled setter, a counted call given the
    // builder, a builder past its bound, components 26.3 rejects, no id) declares nothing.
    let declaration = |id: &str| {
        host.registrations()
            .iter()
            .rev()
            .find(|entry| entry.id == format!("z:{id}"))
            .and_then(|entry| entry.declaration.clone())
    };
    for id in ["mystery", "tuned", "ruby_direct", "many", "f3", "no_id"] {
        assert_eq!(declaration(id), None, "{id}");
    }
    // A tool on a vanilla material is declared with its stack size.
    assert_eq!(
        declaration("direct"),
        Some(RegistryDeclaration::Item {
            template: "minecraft:stick".into(),
            properties: BTreeMap::from([("max_stack_size".into(), "1".into())]),
        })
    );

    // Blocks: collision (what `getCollisionShape` reads) and the declaration.
    let block = |id: &str| {
        let entry = host
            .registrations()
            .iter()
            .rev()
            .find(|entry| entry.registry == "minecraft:block" && entry.id == format!("z:{id}"))
            .unwrap_or_else(|| panic!("z:{id} is not registered"));
        let marker = expect_ref(&entry.value).unwrap().clone();
        (
            host.block_has_collision_by_marker(&marker),
            entry.declaration.is_some(),
            host.block_properties(&marker),
        )
    };
    assert_eq!(block("full").0, None);
    assert!(!block("full").1);
    assert_eq!(block("legacy").0, Some(false));
    assert!(block("legacy").1);
    assert_eq!(block("odd").0, None);
    assert!(!block("odd").1);
    assert_eq!(
        block("plain"),
        (
            Some(true),
            true,
            Some(BTreeMap::from([("explosionResistance".into(), "0".into())]))
        )
    );

    // F5: a declaration that cannot carry what its builder set is counted, once per kind.
    let calls = host.unknown_host_calls();
    use builder_settings::uncarried as u;
    let set = u::MAX_DAMAGE | u::FOOD | u::EQUIPPABLE | u::TOOL | u::ATTRIBUTES | u::ENCHANT_REPAIR;
    for (kind, key) in u::KEYS {
        if kind & set != 0 {
            assert!(
                calls.iter().any(|(call, _)| call == key),
                "{key} not counted: {calls:?}"
            );
        }
    }
    // Round 19 (review18 L3): `useBlockDescriptionPrefix()` is counted on `desc_block` only;
    // `desc_item` put the default description id back.
    let description = u::KEYS
        .iter()
        .find(|(kind, _)| *kind == u::DESCRIPTION)
        .unwrap()
        .1;
    assert_eq!(
        calls
            .iter()
            .find(|(call, _)| call == description)
            .map(|(_, count)| *count),
        Some(1),
        "{calls:?}"
    );
    assert!(declaration("desc_item").is_some());
    // The snack is still declared (with its stack size) and its food counted.
    assert_eq!(
        declaration("snack"),
        Some(RegistryDeclaration::Item {
            template: "minecraft:stick".into(),
            properties: BTreeMap::from([("max_stack_size".into(), "16".into())]),
        })
    );
}

/// Round 20 (review19 N1): the only reference statics a frame's proof accepts are the game's
/// `static final`s the host models exactly; any other game static may hold anything.
#[test]
fn r20_only_exactly_modelled_game_statics_are_proven() {
    assert!(proven_game_static(
        "net/minecraft/world/item/equipment/ArmorType",
        "BOOTS"
    ));
    assert!(proven_game_static(
        "net/minecraft/world/item/ToolMaterial",
        "IRON"
    ));
    assert!(!proven_game_static(
        "net/minecraft/world/item/equipment/ArmorType",
        "$VALUES"
    ));
    assert!(!proven_game_static(
        "net/minecraft/world/item/ToolMaterial",
        "MINE"
    ));
    assert!(!proven_game_static(
        "net/minecraft/SharedConstants",
        "IS_RUNNING_IN_IDE"
    ));
    assert!(!proven_game_static(
        "net/minecraft/world/item/Gauges",
        "LEVEL"
    ));
}
