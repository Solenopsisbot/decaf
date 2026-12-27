package fixture.blocks;

import java.util.LinkedHashSet;
import java.util.List;
import java.util.Optional;
import java.util.Set;
import net.minecraft.core.Holder;
import net.minecraft.world.entity.ai.village.poi.PoiType;
import net.minecraft.world.entity.ai.village.poi.PoiTypes;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;

/** Operands of {@code PoiTypes.registerBlockStates} and the two reads of its map. */
public final class PoiStatesProbe {
    private PoiStatesProbe() {}

    /** A holder of the mod's own: the game stores it and calls nothing on it. */
    static final class Held extends Holder.Reference<PoiType> {
        Held() {
            super(Type.STAND_ALONE, null, null, null);
        }
    }

    /** Its iteration is mod code. */
    static final class Odd extends LinkedHashSet<BlockState> {}

    public static Object holder() {
        return new Held();
    }

    private static List<BlockState> all(Block block) {
        return block.getStateDefinition().getPossibleStates();
    }

    /** States {@code from} to {@code to} in that order, with a null element or a subclass if asked. */
    public static Object states(Block block, int from, int to, String kind) {
        Set<BlockState> set = kind.equals("subclass") ? new Odd() : new LinkedHashSet<>();
        set.addAll(all(block).subList(from, to));
        if (kind.equals("null")) set.add(null);
        return set;
    }

    /** Each of those states answers {@code holder}, by identity. */
    public static void holds(Block block, int from, int to, Object holder) {
        for (BlockState state : all(block).subList(from, to)) {
            Optional<Holder<PoiType>> found = PoiTypes.forState(state);
            if (found.orElseThrow() != holder || !PoiTypes.hasPoi(state)) {
                throw new AssertionError("point of interest of " + from + ".." + to);
            }
        }
    }

    /** One read each. The caller reads the counts. */
    public static void read(Block block, int at, boolean has) {
        BlockState state = all(block).get(at);
        if (has) PoiTypes.hasPoi(state);
        else PoiTypes.forState(state);
    }
}
