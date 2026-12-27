package testprobe;

import decaf.rt.Refused;
import java.util.Collection;
import java.util.List;
import java.util.function.Supplier;
import net.minecraft.core.Holder;
import net.minecraft.core.HolderOwner;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;

/**
 * Mod classes that extend {@code Holder.Reference} as the 198 pack's do: puzzleslib's
 * {@code LazyHolder} and {@code StandAloneHolder}, Kiwi's {@code DeferredHolder}.
 */
public final class HolderReferenceProbe {
    private HolderReferenceProbe() {}

    static final class Owner implements HolderOwner<Object> {
        @Override
        public String toString() {
            return "probe-owner";
        }
    }

    /** LazyHolder: no value of its own; {@code value()} asks a supplier. */
    static final class Lazy extends Holder.Reference<Object> {
        private final Supplier<Object> supplier;

        Lazy(ResourceKey<Object> key, Supplier<Object> supplier) {
            super(Type.STAND_ALONE, new Owner(), key, null);
            this.supplier = supplier;
        }

        @Override
        public Object value() {
            return supplier.get();
        }

        @Override
        public boolean isBound() {
            return true;
        }
    }

    /** StandAloneHolder and DeferredHolder: the base members, reached by {@code super}. */
    static final class Plain extends Holder.Reference<Object> {
        Plain(boolean intrusive, ResourceKey<Object> key, Object value) {
            super(intrusive ? Type.INTRUSIVE : Type.STAND_ALONE, new Owner(), key, value);
        }

        /** {@code Type} is protected: only a subclass can name it. */
        static boolean ordinals() {
            return Type.STAND_ALONE.ordinal() == 0 && Type.INTRUSIVE.ordinal() == 1;
        }

        void bind(Object value) {
            super.bindValue(value);
        }
    }

    /** A subclass whose {@code key()} is not the stored one: the base bodies call it. */
    static final class Rekeyed extends Holder.Reference<Object> {
        private final ResourceKey<Object> other;

        Rekeyed(ResourceKey<Object> key, ResourceKey<Object> other) {
            super(Type.STAND_ALONE, new Owner(), key, null);
            this.other = other;
        }

        @Override
        public ResourceKey<Object> key() {
            return other;
        }
    }

    private static void check(boolean ok, String what) {
        if (!ok) throw new AssertionError(what);
    }

    private static void illegal(String message, Runnable call) {
        try {
            call.run();
        } catch (IllegalStateException expected) {
            check(message.equals(expected.getMessage()), "message: " + expected.getMessage());
            return;
        }
        throw new AssertionError("no IllegalStateException: " + message);
    }

    private static void refused(Runnable call) {
        try {
            call.run();
        } catch (Refused expected) {
            return;
        }
        throw new AssertionError("answered a refused call");
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    private static ResourceKey<Object> key(String path) {
        return (ResourceKey) ResourceKey.create(Registries.MENU, id(path));
    }

    private static Identifier id(String path) {
        return Identifier.parse("holderprobe:" + path);
    }

    /** Every answer of the real class; nothing here is counted. */
    public static void answered() {
        check(Plain.ordinals(), "Type constants");
        var key = key("anvil");
        var other = key("other");
        var value = new Object();

        var lazy = new Lazy(key, () -> value);
        check(lazy.key() == key, "lazy key");
        check(lazy.value() == value && ((Holder<Object>) lazy).value() == value, "lazy value");
        check(lazy.unwrapKey().orElseThrow() == key, "unwrapKey");
        check(lazy.is(key) && !lazy.is(other), "is(key)");
        check(lazy.is(id("anvil")) && !lazy.is(id("other")), "is(id)");
        check(lazy.kind() == Holder.Kind.REFERENCE, "kind");
        check(!lazy.areComponentsBound(), "components");

        var plain = new Plain(false, key, value);
        check(plain.isBound() && plain.value() == value && plain.key() == key, "stand-alone");

        var deferred = new Plain(false, key, null);
        check(!deferred.isBound(), "unbound");
        illegal("Trying to access unbound value '" + key + "' from registry probe-owner",
                deferred::value);
        deferred.bind(value);
        check(deferred.isBound() && deferred.value() == value, "bound");
        // A stand-alone reference may be bound again; the game checks only INTRUSIVE.
        deferred.bind("again");
        check("again".equals(deferred.value()), "rebound");

        var intrusive = new Plain(true, null, "first");
        check(!intrusive.isBound(), "keyless");
        illegal("Trying to access unbound value 'first' from registry probe-owner", intrusive::key);
        intrusive.bind(intrusive.value());
        illegal("Can't change holder null value: existing=first, new=second",
                () -> intrusive.bind("second"));
        check("first".equals(intrusive.value()), "kept");

        var rekeyed = new Rekeyed(key, other);
        check(rekeyed.is(other) && !rekeyed.is(key), "virtual key");
        check(rekeyed.unwrapKey().orElseThrow() == other, "virtual unwrapKey");
        check(!rekeyed.isBound(), "isBound reads the fields");
    }

    /** A counted call's placeholder never becomes a reference's key, or its value. */
    public static void placeholders(ResourceKey<Object> unknownKey) {
        refused(() -> new Plain(false, unknownKey, "value"));
        refused(() -> new Plain(false, key("anvil"), unknownKey));
        var made = new Plain(false, key("anvil"), "value");
        refused(() -> made.bind(unknownKey));
        check("value".equals(made.value()), "a refused bind stored nothing");
    }

    public static Object made() {
        return new Plain(false, key("anvil"), "value");
    }

    /** One call each the module leaves to the host. The caller reads the counts. */
    public static void components(Object holder) {
        ((Plain) holder).areComponentsBound();
    }

    public static void bindTags(Object holder) throws ReflectiveOperationException {
        var bind = Holder.Reference.class.getDeclaredMethod("bindTags", Collection.class);
        bind.setAccessible(true);
        bind.invoke(holder, List.of());
    }

    public static void isBound(Object holder) {
        ((Plain) holder).isBound();
    }
}
