package testprobe;

import decaf.rt.Refused;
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

    /** Nothing here is counted. */
    public static void answered() {
        var mob = Mob.createMobAttributes();
        check(mob.getClass() == AttributeSupplier.Builder.class, "a real builder");
        check(mob.add(attribute("MAX_HEALTH"), 40.0) == mob, "add(holder, base) returns this");
        check(mob.add(attribute("ARMOR")) == mob, "add(holder) returns this");
        check(Mob.createMobAttributes() != mob, "one builder for each call");
        check(LivingEntity.createLivingAttributes() != null, "living");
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
