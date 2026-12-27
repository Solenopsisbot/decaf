package demo;

import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Registry;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;

/** Registers a bench block whose use opens a two-input combiner menu. */
public final class Probe implements ModInitializer {
  public static Block BENCH;

  @Override
  public void onInitialize() {
    Registry.register(
        BuiltInRegistries.MENU, Identifier.fromNamespaceAndPath("demo", "bench"), BenchMenu.TYPE);
    // MC 26.3 `BlockBehaviour.<init>` needs the builder's id ("Block id not set").
    BENCH =
        new Bench(
            BlockBehaviour.Properties.of()
                .setId(
                    ResourceKey.create(
                        Registries.BLOCK, Identifier.fromNamespaceAndPath("demo", "bench"))));
    Registry.register(BuiltInRegistries.BLOCK, Identifier.fromNamespaceAndPath("demo", "bench"), BENCH);
  }
}
