package fixture.blocks;

import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BooleanProperty;
import net.minecraft.world.level.block.state.properties.IntegerProperty;

/** Exercise the generated factory methods and the normal JVM constructor route. */
public final class FactoryBlock extends Block {
    public static final BooleanProperty ACTIVE = BooleanProperty.create("active");
    public static final IntegerProperty PHASE = IntegerProperty.create("phase", 0, 2);

    public FactoryBlock(BlockBehaviour.Properties properties) {
        super(properties);
        BlockState first = getStateDefinition().any();
        if (first != first.setValue(ACTIVE, true) || first != first.setValue(PHASE, 0)) {
            throw new AssertionError("first values");
        }
        BlockState second = first.setValue(ACTIVE, false).setValue(PHASE, 2);
        if (first == second || second != first.setValue(PHASE, 2).setValue(ACTIVE, false)) {
            throw new AssertionError("state identity");
        }
        registerDefaultState(second);
        if (defaultBlockState() != second || getStateDefinition().any() != first) {
            throw new AssertionError("changed default");
        }
        if (ACTIVE == BooleanProperty.create("active") || PHASE == IntegerProperty.create("phase", 0, 2)) {
            throw new AssertionError("fresh factory result");
        }
    }

    @Override
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        builder.add(ACTIVE, PHASE);
    }
}
