package decaf.rt;

import java.util.List;
import java.util.Set;

/**
 * {@link GameMixins#unwovenBlock} over the block classes on the class path: whether a vanilla
 * block the host knows by id could have an interface that a filtered game mixin adds.
 */
public final class BlockInterfacesProbe {
    private static final String BLOCKS = "net/minecraft/world/level/block/";
    private static final String VARIANT = "demo/Variant";

    private BlockInterfacesProbe() {}

    private static void check(boolean refused, String iface, String block) {
        String row = GameMixins.unwovenBlock(iface, block == null ? null : BLOCKS + block);
        if ((row != null) != refused) throw new AssertionError(iface + " on " + block + ": " + row);
    }

    private static void install(String target) {
        GameMixins.install(List.of(new GameMixins.Missing("demo", "demo.VariantMixin", target, Set.of(VARIANT))));
    }

    public static void main(String[] args) {
        check(false, VARIANT, null);
        install("net.minecraft.world.level.block.SnowLayerBlock");
        check(true, VARIANT, "SnowLayerBlock");
        check(false, VARIANT, "CraftingTableBlock");
        check(false, VARIANT, "Block");
        check(false, VARIANT, "LeafLitterBlock");
        // Which block it is isn't known, so it may be the snow. Nor are a missing class's parents.
        check(true, VARIANT, null);
        check(true, VARIANT, "Absent");
        check(true, VARIANT, "PartlyReadBlock");
        check(false, "demo/Other", null);
        String row = GameMixins.unwovenBlock(VARIANT, BLOCKS + "SnowLayerBlock");
        if (!row.equals("unwoven game interface: mod=demo mixin=demo.VariantMixin"
                + " target=net.minecraft.world.level.block.SnowLayerBlock observation=" + VARIANT)) {
            throw new AssertionError(row);
        }
        // A mixin above the class reaches it, one on a class that is no block doesn't, and an
        // interface may be any unknown block's.
        install("net.minecraft.world.level.block.state.BlockBehaviour");
        check(true, VARIANT, "CraftingTableBlock");
        for (String above : List.of("VegetationBlock", "SegmentableBlock")) {
            install("net.minecraft.world.level.block." + above);
            check(true, VARIANT, "LeafLitterBlock");
            check(false, VARIANT, "CraftingTableBlock");
        }
        install("net.minecraft.world.entity.Entity");
        check(false, VARIANT, "CraftingTableBlock");
        check(false, VARIANT, null);
        install("net.minecraft.world.level.block.EntityBlock");
        check(false, VARIANT, "CraftingTableBlock");
        check(true, VARIANT, null);
        System.out.println("block interfaces checked");
    }
}
