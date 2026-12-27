package probe;

import java.lang.ref.WeakReference;
import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.entrypoint.PreLaunchEntrypoint;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.damagesource.DamageTypes;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.Items;

// Also runs against the real 26.3 server on Java 25 with -Xmx256m.
public final class ResourceKeyBootstrap implements PreLaunchEntrypoint, ModInitializer {
    private static ResourceKey<Item> held;
    private static WeakReference<?> item, name, location, damage, damageId;

    private static void check(boolean ok, String message) {
        if (!ok) throw new AssertionError(message);
    }

    private static WeakReference<?>[] temporaryKeys() {
        var fire = Identifier.parse("in_fire");
        var stone = Identifier.parse("stone");
        var d = ResourceKey.create(Registries.DAMAGE_TYPE, fire);
        var i = ResourceKey.create(Registries.ITEM, stone);
        check(d.identifier() == fire && i.identifier() == stone, "factory before bootstrap");
        return new WeakReference<?>[] { new WeakReference<>(d), new WeakReference<>(i),
                new WeakReference<>(fire), new WeakReference<>(stone) };
    }

    private static void collect(WeakReference<?>... refs) {
        var pressure = new byte[1024][];
        for (var ref : refs) {
            for (int i = 0; i < 32768 && !ref.refersTo(null); i++) {
                pressure[i % pressure.length] = new byte[1 << 16];
                if (i % 128 == 0) ResourceKey.createRegistryKey(Identifier.parse("fixture:gc_" + i));
            }
            check(ref.refersTo(null), "unowned key or identifier retained");
        }
        java.lang.ref.Reference.reachabilityFence(pressure);
    }

    public void onPreLaunch() {
        collect(temporaryKeys());
        var fire = Identifier.parse("in_fire");
        var key = ResourceKey.create(Registries.DAMAGE_TYPE, fire);
        check(DamageTypes.CAMPFIRE != null, "initialize sibling");
        check(key == DamageTypes.IN_FIRE && key.identifier() == fire, "live damage key");
        damage = new WeakReference<>(key);
        damageId = new WeakReference<>(fire);
        var lightning = Identifier.parse("lightning_bolt");
        check(ResourceKey.create(Registries.DAMAGE_TYPE, lightning).identifier() != lightning,
                "damage owner already initialized");

        var top = ResourceKey.<Registry<Item>>createRegistryKey(Identifier.parse("fixture:top"));
        var registry = Identifier.parse("item");
        var stone = Identifier.parse("stone");
        held = ResourceKey.create(ResourceKey.create(top, registry), stone);
        check(held.identifier() == stone && held.registry() == registry, "replacement generation");
        item = new WeakReference<>(held);
        name = new WeakReference<>(registry);
        location = new WeakReference<>(stone);
    }

    private static WeakReference<?> duplicate() {
        var loser = Identifier.parse("stone");
        check(ResourceKey.create(Registries.ITEM, loser) == held, "bootstrap replaced early key");
        held = null;
        return new WeakReference<>(loser);
    }

    public void onInitialize() {
        collect(duplicate());
        var key = ResourceKey.create(Registries.ITEM, Identifier.parse("stone"));
        check(key == item.get() && key.identifier() == location.get() && key.registry() == name.get(),
                "bootstrap must retain both original fields");
        check(BuiltInRegistries.ITEM.getKey(Items.STONE) == key.identifier(), "reverse lookup");
        check(ResourceKey.create(Registries.BLOCK, Identifier.parse("stone")).identifier()
                != key.identifier(), "unclaimed block has a distinct identifier");
        check(DamageTypes.IN_FIRE == damage.get() && DamageTypes.IN_FIRE.identifier() == damageId.get(),
                "damage owner retains sibling");
        var stick = Identifier.parse("stick");
        check(ResourceKey.create(Registries.ITEM, stick).identifier() != stick, "post-bootstrap item");
    }

    public static void main(String[] args) {
        var probe = new ResourceKeyBootstrap();
        probe.onPreLaunch();
        net.minecraft.SharedConstants.tryDetectVersion();
        net.minecraft.server.Bootstrap.bootStrap();
        probe.onInitialize();
    }
}
