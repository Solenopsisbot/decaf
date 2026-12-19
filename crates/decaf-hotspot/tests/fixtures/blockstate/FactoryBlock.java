package fixture.blocks;

import java.util.Locale;
import net.minecraft.world.item.DyeColor;
import net.minecraft.core.Direction;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.level.block.state.properties.DoubleBlockHalf;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BooleanProperty;
import net.minecraft.world.level.block.state.properties.IntegerProperty;
import net.minecraft.world.level.block.state.properties.EnumProperty;

/** Exercise the generated factory methods and the normal JVM constructor route. */
public final class FactoryBlock extends Block {
    public enum Mode implements StringRepresentable {
        OFF("inactive"), ON("active");
        private final String label;

        Mode(String label) {
            this.label = label;
        }

        public String getSerializedName() {
            return label;
        }
    }

    public enum Axis implements StringRepresentable {
        X, Z;

        public String getSerializedName() {
            return name().toLowerCase(Locale.ROOT);
        }
    }

    public static int observations;

    public enum Impure implements StringRepresentable {
        X, Z;

        public String getSerializedName() {
            ++observations;
            return name();
        }
    }

    public static final EnumProperty<Mode> MODE = EnumProperty.create("mode", Mode.class);
    public static final EnumProperty<Mode> ALT = EnumProperty.create("alternate", Mode.class, Mode.OFF, Mode.ON);
    public static final EnumProperty<Axis> AXIS = EnumProperty.create("axis", Axis.class);
    public static final EnumProperty<Direction> ORIENTATION =
            EnumProperty.create("orientation", Direction.class, Direction.NORTH, Direction.EAST);
    public static final EnumProperty<DoubleBlockHalf> HALF =
            EnumProperty.create("half", DoubleBlockHalf.class);
    public static final BooleanProperty ACTIVE = BooleanProperty.create("active");
    public static final IntegerProperty PHASE = IntegerProperty.create("phase", 0, 2);

    public static final class Dyed extends Block {
        private static final EnumProperty<DyeColor> COLOR = EnumProperty.create("color", DyeColor.class);
        private static final IntegerProperty ROTATION = IntegerProperty.create("rotation", 0, 15);
        private static final BooleanProperty OPEN = BooleanProperty.create("open");

        public Dyed(BlockBehaviour.Properties properties) {
            super(properties);
            BlockState first = getStateDefinition().any();
            if (first != first.setValue(COLOR, DyeColor.WHITE)) throw new AssertionError("first dye");
            BlockState last = first.setValue(COLOR, DyeColor.BLACK).setValue(ROTATION, 15).setValue(OPEN, false);
            if (last == first || last != first.setValue(OPEN, false).setValue(ROTATION, 15).setValue(COLOR, DyeColor.BLACK))
                throw new AssertionError("dyed state identity");
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(ROTATION, OPEN, COLOR);
        }
    }

    public static class Parent extends Block {
        public static final BooleanProperty LIGHT = ACTIVE;
        public static final IntegerProperty LEVEL = PHASE;

        public Parent(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(LIGHT);
        }
    }

    public interface Leaf {
        default boolean visible() { return true; }
    }

    public static final class Child extends Parent implements net.minecraft.world.level.block.EntityBlock, Leaf {
        public Child(BlockBehaviour.Properties properties) {
            super(properties);
            BlockState first = getStateDefinition().any();
            if (first == first.setValue(LIGHT, false) || first == first.setValue(LEVEL, 2)) {
                throw new AssertionError("parent and child declarations");
            }
        }

        @Override
        public net.minecraft.world.level.block.entity.BlockEntity newBlockEntity(
                net.minecraft.core.BlockPos pos, BlockState state) {
            return null;
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            super.createBlockStateDefinition(builder);
            builder.add(LEVEL);
        }
    }

    public static void badConstants() {
        EnumProperty.create("duplicate", Mode.class, Mode.ON, Mode.ON);
    }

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
        if (first != first.setValue(MODE, Mode.OFF) || first != first.setValue(AXIS, Axis.X)) {
            throw new AssertionError("first enum constants");
        }
        BlockState other = second.setValue(MODE, Mode.ON).setValue(AXIS, Axis.Z);
        if (other == second || other != second.setValue(AXIS, Axis.Z).setValue(MODE, Mode.ON)) {
            throw new AssertionError("constant identity");
        }
        if (MODE == EnumProperty.create("mode", Mode.class)) {
            throw new AssertionError("fresh enum property");
        }
        if (ALT == MODE || first != first.setValue(ALT, Mode.OFF)
                || first.setValue(ALT, Mode.ON) == first.setValue(MODE, Mode.ON)) {
            throw new AssertionError("ordered enum array");
        }
        if (first != first.setValue(ORIENTATION, Direction.NORTH)
                || first == first.setValue(ORIENTATION, Direction.EAST)) {
            throw new AssertionError("selected direction constants");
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
        builder.add(ACTIVE, PHASE, MODE, AXIS, ALT, ORIENTATION);
    }
}
