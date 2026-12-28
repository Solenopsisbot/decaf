package fixture.registry;

import java.util.HashMap;
import net.fabricmc.fabric.api.particle.v1.FabricParticleTypes;
import net.minecraft.core.Registry;
import net.minecraft.core.particles.ParticleOptions;
import net.minecraft.core.particles.ParticleType;
import net.minecraft.core.particles.SimpleParticleType;
import net.minecraft.resources.Identifier;

/** Particle types as WorldWeaver and Farmer's Delight make and register them. */
public final class FabricParticleProbe {
    private FabricParticleProbe() {}

    private static void check(boolean holds, String what) {
        if (!holds) throw new AssertionError(what);
    }

    @SuppressWarnings("unchecked")
    private static Object register(String id, Object type) throws Exception {
        var registry = (Registry<ParticleType<?>>) Class.forName("net.minecraft.core.registries.BuiltInRegistries")
                .getMethod("$decaf$get$PARTICLE_TYPE").invoke(null);
        return Registry.register(registry, Identifier.parse(id), (ParticleType<?>) type);
    }

    public static void made() throws Exception {
        Object[] types = { FabricParticleTypes.simple(), FabricParticleTypes.simple(false), FabricParticleTypes.simple(true) };
        var seen = new HashMap<Object, Integer>();
        for (int i = 0; i < types.length; i++) {
            Object type = types[i];
            check(type.getClass().getName().equals("net.fabricmc.fabric.api.particle.v1.FabricParticleTypes$1"), "class");
            check(type instanceof SimpleParticleType && type instanceof ParticleOptions, "types");
            check(type.hashCode() == System.identityHashCode(type), "identity hash");
            check(type.equals(type) && !type.equals(null) && seen.put(type, i) == null, "equals");
            SimpleParticleType registered = (SimpleParticleType) register("demo:p" + i, type);
            check(registered == type, "the registry answers the object");
        }
    }

    public static Object one() {
        return FabricParticleTypes.simple();
    }
}
