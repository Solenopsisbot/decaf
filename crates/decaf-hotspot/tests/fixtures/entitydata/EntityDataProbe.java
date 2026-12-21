package fixture.entitydata;

import net.minecraft.network.syncher.EntityDataAccessor;
import net.minecraft.network.syncher.EntityDataSerializer;
import net.minecraft.network.syncher.SynchedEntityData;

/**
 * Wave 1220 P4 (bridge/entity_data.rs): mod classes that call SynchedEntityData.defineId as an
 * entity class does, from their own code. {@link Child} extends {@link Base} (not an entity: the
 * registry's walk ends at Object), so a JDK 25 run of 26.3 gives Base 0, 1 and Child 2, 3; and
 * {@link Child#foreign} asks for Base's next id from Child's code, which the model leaves to the
 * host.
 */
public final class EntityDataProbe {
    private EntityDataProbe() {}

    public abstract static class Base implements net.minecraft.network.syncher.SyncedDataHolder {
        public static EntityDataAccessor<?> define(EntityDataSerializer<?> serializer) {
            return SynchedEntityData.defineId(Base.class, serializer);
        }
    }

    public abstract static class Child extends Base {
        public static EntityDataAccessor<?> define(EntityDataSerializer<?> serializer) {
            return SynchedEntityData.defineId(Child.class, serializer);
        }

        public static EntityDataAccessor<?> foreign(EntityDataSerializer<?> serializer) {
            return SynchedEntityData.defineId(Base.class, serializer);
        }
    }

    /**
     * Wave 1220 P4 review P1-2: an interface holder. 26.3's ClassTreeIdRegistry.getLastIdFor walks
     * getSuperclass until Object, so for an interface (superclass null) it throws
     * NullPointerException and stores nothing (JDK 25 run of the real class).
     */
    public interface Iface extends net.minecraft.network.syncher.SyncedDataHolder {
        static EntityDataAccessor<?> define(EntityDataSerializer<?> serializer) {
            return SynchedEntityData.defineId(Iface.class, serializer);
        }
    }

    /** A holder outside Base's chain, with a pool of its own. */
    public abstract static class Other implements net.minecraft.network.syncher.SyncedDataHolder {
        public static EntityDataAccessor<?> define(EntityDataSerializer<?> serializer) {
            return SynchedEntityData.defineId(Other.class, serializer);
        }
    }

    /** A serializer whose class the test marks as a selected mixin target. */
    public static final class Marked implements EntityDataSerializer<String> {
        @Override
        public net.minecraft.network.codec.StreamCodec<? super net.minecraft.network.RegistryFriendlyByteBuf, String> codec() {
            return null;
        }

        @Override
        public String copy(String value) {
            return value;
        }
    }

    /** A mod serializer that keeps the interface's createAccessor default. */
    public static final class Plain implements EntityDataSerializer<String> {
        @Override
        public net.minecraft.network.codec.StreamCodec<? super net.minecraft.network.RegistryFriendlyByteBuf, String> codec() {
            return null;
        }

        @Override
        public String copy(String value) {
            return value;
        }
    }
}
