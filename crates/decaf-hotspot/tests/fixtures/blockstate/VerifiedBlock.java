package fixture.blocks;

import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.AbstractChestBlock;
import net.minecraft.world.level.block.DoubleBlockCombiner;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.ChestBlockEntity;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.MultifaceSpreadeableBlock;
import net.minecraft.world.level.block.MultifaceSpreader;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BooleanProperty;
import net.minecraft.world.level.block.state.properties.EnumProperty;

/** The test seeds Inputs with actual shim getter results before this class initializes. */
public final class VerifiedBlock extends Block {
    public static final class Inputs {
        public static EnumProperty<Direction> facing;
        public static BooleanProperty lit;
    }

    private static final EnumProperty<Direction> FACING = Inputs.facing;
    private static final BooleanProperty LIT = Inputs.lit;

    public VerifiedBlock(BlockBehaviour.Properties properties) {
        super(properties);
    }

    @Override
    protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
        super.createBlockStateDefinition(builder);
        builder.add(FACING, LIT);
    }

    public static final class Chest extends AbstractChestBlock<ChestBlockEntity> {
        private static final BooleanProperty LIT = Inputs.lit;
        public static int calls;

        public Chest(BlockBehaviour.Properties properties) {
            super(properties, () -> {
                ++calls;
                return null;
            });
            BlockState first = ((Block)this).getStateDefinition().any();
            if (defaultBlockState() != first) throw new AssertionError("initial chest default");
            registerDefaultState(first.setValue(LIT, false));
            if (first == defaultBlockState()) throw new AssertionError("changed chest default");
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(LIT);
        }

        @Override
        public BlockEntity newBlockEntity(BlockPos pos, BlockState state) {
            return null;
        }

        @Override
        public DoubleBlockCombiner.NeighborCombineResult<ChestBlockEntity> combine(
                BlockState state, Level level, BlockPos pos, boolean ignoreBlockage) {
            return null;
        }
    }

    /** A shared holder: no block construction initializes it; the test does. */
    public static final class Holder {
        public static final BooleanProperty LIT = Inputs.lit;
    }

    /** Declares a property held by an unrelated class. */
    public static final class Shared extends Block {
        public Shared(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(Holder.LIT);
        }
    }

    /** Inherits MultifaceBlock's definition and default. */
    public static final class Faces extends MultifaceSpreadeableBlock {
        public Faces(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        public MultifaceSpreader getSpreader() {
            return null;
        }
    }

    public static final class Impure extends Block {
        private static boolean called;

        public Impure(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            called = true;
            builder.add(LIT);
        }
    }
}
