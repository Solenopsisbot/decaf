package testprobe;

import decaf.rt.Refused;
import decaf.rt.SymbolicCall;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.MethodType;
import net.minecraft.core.Holder;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeSupplier;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.ai.attributes.RangedAttribute;
import net.minecraft.world.entity.animal.Animal;
import net.minecraft.world.entity.animal.equine.AbstractHorse;
import net.minecraft.world.entity.monster.Monster;

/** Attribute builders as wover's {@code StoryNpc} and BetterEnd's {@code EndAttributes} use them. */
public final class AttributeBuilderProbe {
    private AttributeBuilderProbe() {}

    /** BetterEnd's {@code EndAttribute}: only a constructor. */
    static final class Plain extends Attribute {
        Plain(String id, double value) {
            super(id, value);
        }
    }

    static final class Overriding extends Attribute {
        Overriding() {
            super("probe.overriding", 1);
        }

        @Override
        public double getDefaultValue() {
            return 2;
        }
    }

    private static int handled;
    private static AttributeSupplier.Builder seen;

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    private static void refused(Runnable call) {
        try {
            call.run();
        } catch (Refused expected) {
            return;
        }
        throw new AssertionError("answered a refused call");
    }

    // This fixture runs on the parent loader. It does not get the mod loader's
    // GETSTATIC rewrite. Invoke the exact synthetic getters a rewritten mod uses.
    @SuppressWarnings("unchecked")
    private static <T> T field(Class<?> owner, String name) {
        try {
            Object result = owner.getMethod("$decaf$get$" + name).invoke(null);
            check(result != null, name);
            return (T) result;
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(name, e);
        }
    }

    private static Holder<Attribute> attribute(String name) {
        return field(Attributes.class, name);
    }

    private static Holder<Attribute> register(String path, Attribute attribute) {
        return Registry.registerForHolder(
                AttributeBuilderProbe.<Registry<Attribute>>field(BuiltInRegistries.class, "ATTRIBUTE"),
                Identifier.parse("attributeprobe:" + path), attribute);
    }

    /**
     * The call site the mod loader writes for {@code createBaseHorseAttributes()} in AdventureZ's
     * {@code NightmareEntity}, which extends {@code SkeletonHorse}: this fixture is not rewritten.
     */
    private static AttributeSupplier.Builder inheritedBase(
            Class<?> declared, String method, String receiverInternal) {
        try {
            var lookup = MethodHandles.lookup();
            var type = MethodType.methodType(AttributeSupplier.Builder.class);
            var original = lookup.findStatic(declared, method, type);
            return (AttributeSupplier.Builder) SymbolicCall.bootstrap(lookup, method, type,
                    original, receiverInternal)
                    .dynamicInvoker().invokeExact();
        } catch (RuntimeException | Error e) {
            throw e;
        } catch (Throwable e) {
            throw new AssertionError(e);
        }
    }

    private static AttributeSupplier.Builder nightmareBase() {
        return inheritedBase(AbstractHorse.class, "createBaseHorseAttributes",
                "net/minecraft/world/entity/animal/equine/SkeletonHorse");
    }

    /** Nothing here is counted. */
    public static void answered() {
        var mob = Mob.createMobAttributes();
        check(mob.getClass() == AttributeSupplier.Builder.class, "a real builder");
        check(mob.add(attribute("MAX_HEALTH"), 40.0) == mob, "add(holder, base) returns this");
        check(mob.add(attribute("ARMOR")) == mob, "add(holder) returns this");
        check(Mob.createMobAttributes() != mob, "one builder for each call");
        check(LivingEntity.createLivingAttributes() != null, "living");

        // Inherited factories across the seven pinned intermediate/leaf entity classes (Tests B4 #8).
        for (String[] call : new String[][] {
            {"net/minecraft/world/entity/PathfinderMob", "createMobAttributes"},
            {"net/minecraft/world/entity/AgeableMob", "createMobAttributes"},
            {"net/minecraft/world/entity/TamableAnimal", "createAnimalAttributes"},
            {"net/minecraft/world/entity/animal/cow/AbstractCow", "createAnimalAttributes"},
            {"net/minecraft/world/entity/animal/equine/AbstractChestedHorse", "createBaseHorseAttributes"},
            {"net/minecraft/world/entity/monster/skeleton/AbstractSkeleton", "createMonsterAttributes"},
            {"net/minecraft/world/entity/monster/skeleton/Skeleton", "createMonsterAttributes"},
        }) {
            Class<?> declared = switch (call[1]) {
                case "createMobAttributes" -> Mob.class;
                case "createAnimalAttributes" -> Animal.class;
                case "createBaseHorseAttributes" -> AbstractHorse.class;
                case "createMonsterAttributes" -> Monster.class;
                default -> throw new AssertionError(call[1]);
            };
            var b = inheritedBase(declared, call[1], call[0]);
            check(b.getClass() == AttributeSupplier.Builder.class, call[0]);
        }

        // AdventureZ's BlackstoneGolemEntity.createStoneGolemAttributes(), add by add.
        var monster = Monster.createMonsterAttributes();
        check(monster.getClass() == AttributeSupplier.Builder.class, "a real monster builder");
        check(monster.add(attribute("MAX_HEALTH"), 600.0)
                .add(attribute("MOVEMENT_SPEED"), 0.24)
                .add(attribute("KNOCKBACK_RESISTANCE"), 2.5)
                .add(attribute("ATTACK_DAMAGE"), 14.0)
                .add(attribute("ATTACK_KNOCKBACK"), 2.8)
                .add(attribute("FOLLOW_RANGE"), 38.0) == monster, "a monster's own adds");
        check(Monster.createMonsterAttributes() != monster, "one monster builder for each call");

        // AdventureZ's MammothEntity.createMammothAttributes().
        var animal = Animal.createAnimalAttributes();
        check(animal.getClass() == AttributeSupplier.Builder.class, "a real animal builder");
        check(animal.add(attribute("MAX_HEALTH"), 40.0)
                .add(attribute("MOVEMENT_SPEED"), 0.25)
                .add(attribute("FOLLOW_RANGE"), 26.0)
                .add(attribute("ATTACK_DAMAGE"), 7.0)
                .add(attribute("ATTACK_KNOCKBACK"), 0.5) == animal, "an animal's own adds");
        check(Animal.createAnimalAttributes() != animal, "one animal builder for each call");

        // AdventureZ's NightmareEntity.createNightmareAttributes(), by its inherited owner.
        var nightmare = nightmareBase();
        check(nightmare.getClass() == AttributeSupplier.Builder.class, "a real horse builder");
        check(nightmare.add(attribute("MAX_HEALTH"), 40.0)
                .add(attribute("MOVEMENT_SPEED"), 0.215)
                .add(attribute("ATTACK_DAMAGE"), 7.0) == nightmare, "a horse's own adds");
        check(nightmareBase() != nightmare, "one horse builder for each call");
        check(AbstractHorse.createBaseHorseAttributes() != null, "the declaring class");

        check(AttributeSupplier.builder() != null, "builder()");

        var attribute = new Plain("probe.plain", 0.0);
        check(attribute.setSyncable(true) == attribute, "setSyncable returns this");
        var holder = register("plain", attribute);
        check(holder.value() == attribute, "the holder keeps the attribute");
        check(mob.add(holder) == mob, "a mod's attribute");
    }

    public static void refused() {
        var builder = new AttributeSupplier.Builder();
        refused(() -> builder.add(null));
        refused(() -> builder.add(register("overriding", new Overriding())));
        // RangedAttribute's constructor is counted, so its object is a placeholder.
        refused(() -> builder.add(register("ranged", new RangedAttribute("probe.ranged", 1, 0, 2))));
    }

    public static void create() {
        Mob.createMobAttributes();
    }

    public static void createMonster() {
        Monster.createMonsterAttributes();
    }

    public static void createAnimal() {
        Animal.createAnimalAttributes();
    }

    public static void createHorse() {
        AbstractHorse.createBaseHorseAttributes();
    }

    public static void createNightmare() {
        nightmareBase();
    }

    public static void buildAnimal() {
        Animal.createAnimalAttributes().build();
    }

    public static void buildNightmare() {
        nightmareBase().build();
    }

    public static void buildMonster() {
        Monster.createMonsterAttributes().build();
    }

    public static void build() {
        Mob.createMobAttributes().build();
    }

    public static void addAfterBuild() {
        var builder = Mob.createMobAttributes();
        try {
            builder.build();
        } catch (Refused opaque) {
            // The supplier may have no placeholder.
        }
        check(builder.add(attribute("ARMOR"), 3.0) != builder, "a frozen builder was answered");
    }

    public static void defaultValue() {
        new Plain("probe.read", 5.0).getDefaultValue();
    }

    public static AttributeSupplier.Builder handler(AttributeSupplier.Builder builder) {
        handled++;
        seen = builder;
        return null;
    }

    public static AttributeSupplier.Builder throwing(AttributeSupplier.Builder builder) {
        throw new IllegalStateException("handler failed");
    }

    public static void handled(AttributeSupplier.Builder returned) {
        check(handled == 1, "the handler ran once");
        check(returned != null && seen == returned, "the return value is the builder");
    }
}
