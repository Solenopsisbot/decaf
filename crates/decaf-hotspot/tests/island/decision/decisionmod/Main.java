package decisionmod;

import net.fabricmc.api.ModInitializer;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/** Shape calls (1.0 is the answer once a Mixin applies, 0.5 before), and their answers in an exception: a launch reports a failed entrypoint's message. */
public final class Main implements ModInitializer {
    @Override
    public void onInitialize() {
        VoxelShape two = Shapes.or(Block.box(0, 0, 0, 4, 4, 4), Shapes.box(0.25, 0, 0, 0.5, 0.25, 0.25));
        throw new IllegalStateException("DECISION max=" + two.max(Direction.Axis.X) + " empty=" + two.isEmpty());
    }
}
