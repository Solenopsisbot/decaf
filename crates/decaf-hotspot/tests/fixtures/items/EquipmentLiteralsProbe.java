package decaf.rt;

import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassModel;
import java.lang.constant.ClassDesc;
import java.lang.constant.ConstantDescs;
import java.lang.constant.MethodTypeDesc;
import java.lang.invoke.MethodHandle;
import java.lang.invoke.MethodHandles;
import java.util.Map;
import java.util.TreeMap;
import net.minecraft.core.Holder;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.equipment.Equippable;

/** {@link Sites} are inspected and never run. {@link Runs} are run through the bridge as well. */
@SuppressWarnings({"rawtypes", "unchecked"})
public final class EquipmentLiteralsProbe {
    static class Sites {
        static int input;
        static boolean field;

        // Better Archeology 1.3.9 ModBlocks.registerBlockItem: two jumps before the builder.
        static Equippable worn(EquipmentSlot slot, Holder sound, Object rarity, boolean worn) {
            if (rarity != null) input++;
            Equippable made = null;
            if (worn) made = Equippable.builder(slot).setEquipSound(sound).setDamageOnHurt(false).build();
            return made;
        }
        // BCLib's BCLElytraItem and WorldWeaver's Equipment$3.
        static Equippable elytra(EquipmentSlot slot, Holder sound, ResourceKey asset) {
            return Equippable.builder(slot).setEquipSound(sound).setAsset(asset).setDamageOnHurt(false).build();
        }
        static Equippable set(EquipmentSlot slot) {
            return Equippable.builder(slot).setDamageOnHurt(true).build();
        }
        static Equippable afterReturn(EquipmentSlot slot) {
            if (input == 0) return null;
            return Equippable.builder(slot).setDamageOnHurt(false).build();
        }

        static Equippable fromParameter(EquipmentSlot slot, boolean hurt) {
            return Equippable.builder(slot).setDamageOnHurt(hurt).build();
        }
        static Equippable fromField(EquipmentSlot slot) {
            return Equippable.builder(slot).setDamageOnHurt(field).build();
        }
        static Equippable fromCall(EquipmentSlot slot) {
            return Equippable.builder(slot).setDamageOnHurt(Boolean.parseBoolean("true")).build();
        }
        static Equippable merged(EquipmentSlot slot) {
            return Equippable.builder(slot).setDamageOnHurt(input == 0).build();
        }
        // A branch chose something else the builder holds.
        static Equippable soundChosen(EquipmentSlot slot, Holder one, Holder two) {
            return Equippable.builder(slot).setEquipSound(input == 0 ? one : two).setDamageOnHurt(false).build();
        }
        static Equippable setterChosen(EquipmentSlot slot) {
            var builder = Equippable.builder(slot);
            if (input == 0) builder.setDamageOnHurt(false);
            return builder.build();
        }
        // Not the followed operand, though the first is in fact this method's own.
        static Equippable held(EquipmentSlot slot) {
            var builder = Equippable.builder(slot);
            builder.setDamageOnHurt(false);
            return builder.build();
        }
        static Equippable given(Equippable.Builder builder) {
            return builder.setDamageOnHurt(false).build();
        }
        // A setter the bridge does not answer.
        static Equippable unanswered(EquipmentSlot slot) {
            return Equippable.builder(slot).setSwappable(false).setDamageOnHurt(false).build();
        }
        static Equippable switched(EquipmentSlot slot) {
            switch (input) {
                case 0: return Equippable.builder(slot).setDamageOnHurt(false).build();
                default: return null;
            }
        }
    }

    /** One signature, so that the test can name them. */
    public static class Runs {
        public static Equippable literal(EquipmentSlot slot, Holder sound, boolean worn) {
            if (!worn) return null;
            return Equippable.builder(slot).setEquipSound(sound).setDamageOnHurt(false).build();
        }
        public static Equippable set(EquipmentSlot slot, Holder sound, boolean worn) {
            return Equippable.builder(slot).setEquipSound(sound).setDamageOnHurt(true).build();
        }
        public static Equippable parameter(EquipmentSlot slot, Holder sound, boolean hurt) {
            return Equippable.builder(slot).setEquipSound(sound).setDamageOnHurt(hurt).build();
        }
        public static Equippable held(EquipmentSlot slot, Holder sound, boolean hurt) {
            var builder = Equippable.builder(slot);
            builder.setDamageOnHurt(hurt);
            return builder.build();
        }
        public static Equippable swappable(EquipmentSlot slot, Holder sound, boolean swap) {
            return Equippable.builder(slot).setSwappable(swap).build();
        }
        /** The same chain with the static read as {@code ModClassLoader} emits it. */
        public static Equippable guarded(EquipmentSlot slot, Holder sound, boolean worn) throws Throwable {
            return (Equippable) guarded.invoke(slot, worn);
        }
    }

    private static MethodHandle guarded;

    public static void verify() throws IOException {
        var found = new TreeMap<String, Boolean>();
        EquipmentLiterals.sites(model(Sites.class)).forEach((site, value) -> found.put(site.method(), value));
        var expected = new TreeMap<>(Map.of("worn", false, "elytra", false, "set", true, "afterReturn", false));
        if (!found.equals(expected)) throw new AssertionError(found.toString());
    }

    public static void install() throws IOException, ReflectiveOperationException {
        var recorded = new EquipmentLiterals();
        recorded.record(Runs.class, model(Runs.class));
        byte[] bytes = guardedBytes();
        var lookup = MethodHandles.lookup();
        Class<?> made = lookup.defineClass(bytes);
        recorded.record(made, ClassFile.of().parse(bytes));
        guarded = lookup.unreflect(made.getMethod("worn", EquipmentSlot.class, boolean.class));
        EquipmentLiterals.withoutLoader = recorded;
    }

    private static ClassModel model(Class<?> type) throws IOException {
        String file = type.getName().substring(type.getName().lastIndexOf('.') + 1) + ".class";
        try (var stream = type.getResourceAsStream(file)) {
            return ClassFile.of().parse(stream.readAllBytes());
        }
    }

    private static byte[] guardedBytes() {
        var equip = ClassDesc.ofInternalName(EquipmentLiterals.EQUIP);
        var builder = ClassDesc.ofInternalName(EquipmentLiterals.BUILDER);
        var slot = ClassDesc.of("net.minecraft.world.entity.EquipmentSlot");
        var holder = ClassDesc.of("net.minecraft.core.Holder");
        var read = new ShimFields.Access(ClassDesc.of("net.minecraft.sounds.SoundEvents"),
                "$decaf$get$ARMOR_EQUIP_IRON", MethodTypeDesc.of(holder), false, "counted static field");
        return ClassFile.of().build(ClassDesc.of("decaf.rt.EquipmentLiteralsGuarded"), type -> type.withMethodBody(
                "worn", MethodTypeDesc.of(equip, slot, ConstantDescs.CD_boolean),
                ClassFile.ACC_PUBLIC | ClassFile.ACC_STATIC, code -> {
                    var bare = code.newLabel();
                    code.iload(1).ifeq(bare).aload(0)
                            .invokestatic(equip, "builder", MethodTypeDesc.of(builder, slot));
                    read.emit(code);
                    code.invokevirtual(builder, "setEquipSound", MethodTypeDesc.of(builder, holder))
                            .iconst_0()
                            .invokevirtual(builder, "setDamageOnHurt",
                                    MethodTypeDesc.of(builder, ConstantDescs.CD_boolean))
                            .invokevirtual(builder, "build", MethodTypeDesc.of(equip))
                            .areturn()
                            .labelBinding(bare)
                            .aconst_null()
                            .areturn();
                }));
    }

    private EquipmentLiteralsProbe() {}
}
