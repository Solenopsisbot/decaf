package fixture.blocks;

import java.util.Locale;
import net.minecraft.world.item.DyeColor;
import net.minecraft.core.Direction;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.level.block.state.properties.DoubleBlockHalf;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.PipeBlock;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.StateDefinition;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.level.block.state.properties.BooleanProperty;
import net.minecraft.world.level.block.state.properties.IntegerProperty;
import net.minecraft.world.level.block.state.properties.EnumProperty;
import net.minecraft.world.level.block.state.properties.Property;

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

    /** A label without final that only the constructor assigns. */
    public enum Slot implements StringRepresentable {
        CENTER("center"), UP("up");
        private String label;

        Slot(String label) {
            this.label = label;
        }

        public String getSerializedName() {
            return label;
        }
    }

    /** A default read and written by the constructor over a settled-label property. */
    public static final class Terminal extends Block {
        public static final EnumProperty<Slot> SLOT = EnumProperty.create("pos", Slot.class);

        public Terminal(BlockBehaviour.Properties properties) {
            super(properties);
            BlockState first = defaultBlockState();
            if (first != getStateDefinition().any() || first != first.setValue(SLOT, Slot.CENTER)
                    || first == first.setValue(SLOT, Slot.UP)) {
                throw new AssertionError("settled label");
            }
            registerDefaultState(first.setValue(SLOT, Slot.UP));
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(SLOT);
        }
    }

    /**
     * The test seeds these with actual shim getter results before Cable initializes. The loader
     * rewrites a mod's vanilla static reads to those getters; the shim's own fields stay null,
     * and this fixture is loaded without that rewrite.
     */
    public static BooleanProperty wet;
    public static BooleanProperty down;

    /** PipeBlock takes its Properties second and leaves the definition to the subclass. */
    public static final class Cable extends PipeBlock {
        public static final BooleanProperty WET = wet;

        public Cable(BlockBehaviour.Properties properties) {
            super(4.0F, properties);
            BlockState first = defaultBlockState();
            if (first != getStateDefinition().any() || first == first.setValue(WET, false)
                    || first == first.setValue(down, false)) {
                throw new AssertionError("pipe definition");
            }
            registerDefaultState(first.setValue(WET, false).setValue(down, false));
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BlockStateProperties.UP, BlockStateProperties.DOWN, BlockStateProperties.NORTH,
                    BlockStateProperties.SOUTH, BlockStateProperties.EAST, BlockStateProperties.WEST, WET);
        }
    }

    /** Four slots in a live array plus two flags and four orientations give 256 states. */
    public static final class Arrayed extends Block {
        public static final BooleanProperty[] BOTTLES = {
                BooleanProperty.create("bottle_0"), BooleanProperty.create("bottle_1"),
                BooleanProperty.create("bottle_2"), BooleanProperty.create("bottle_3")};
        public static final BooleanProperty FUEL = BooleanProperty.create("fuel");
        public static final BooleanProperty LIT = BooleanProperty.create("lit");
        public static final IntegerProperty ORIENTATION = IntegerProperty.create("orientation", 0, 3);

        public Arrayed(BlockBehaviour.Properties properties) {
            super(properties);
            BlockState first = getStateDefinition().any();
            BlockState empty = first.setValue(BOTTLES[0], false).setValue(BOTTLES[1], false)
                    .setValue(BOTTLES[2], false).setValue(BOTTLES[3], false);
            if (empty == first || empty == first.setValue(BOTTLES[0], false)
                    || empty != first.setValue(BOTTLES[3], false).setValue(BOTTLES[2], false)
                        .setValue(BOTTLES[1], false).setValue(BOTTLES[0], false)) {
                throw new AssertionError("lazy array element states");
            }
            registerDefaultState(empty.setValue(FUEL, false).setValue(LIT, false).setValue(ORIENTATION, 0));
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(BOTTLES[0], BOTTLES[1], BOTTLES[2], BOTTLES[3], FUEL, LIT, ORIENTATION);
        }
    }

    /** Each block holds the elements its array had at its own construction. */
    public static void arrays(BlockBehaviour.Properties properties) {
        BooleanProperty original = Arrayed.BOTTLES[1];
        BlockState before = new Arrayed(properties).defaultBlockState();
        // No strong local reference to this non-default state survives the collection request.
        var held = new java.lang.ref.WeakReference<>(before.setValue(Arrayed.ORIENTATION, 3));
        System.gc();
        if (held.get() != before.setValue(Arrayed.ORIENTATION, 3)) {
            throw new AssertionError("block lost a materialized array state");
        }
        BooleanProperty replacement = BooleanProperty.create("replacement");
        Arrayed.BOTTLES[1] = replacement;
        BlockState after = new Arrayed(properties).defaultBlockState();
        // hasProperty counts for an absent factory property, so ask only for present ones.
        if (!before.hasProperty(original) || !after.hasProperty(replacement)) {
            throw new AssertionError("live array element");
        }
    }

    /** A shared array holder that no block construction initializes. */
    public static final class Shelf {
        static { ++shelves; }
        public static final BooleanProperty[] BOOKS = {BooleanProperty.create("books")};
    }

    public static int shelves;

    public static void initializeShelf() {
        if (shelves != 0 || Shelf.BOOKS.length != 1 || shelves != 1) {
            throw new AssertionError("a construction initialized the holder");
        }
    }

    public static final class Borrowed extends Block {
        public Borrowed(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(Shelf.BOOKS[0]);
        }
    }

    public static final class Holes extends Block {
        private static final BooleanProperty[] PARTS = {BooleanProperty.create("part"), null};

        public Holes(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(PARTS[0], PARTS[1]);
        }
    }

    public static void duplicateHoles() {
        Holes.PARTS[1] = Holes.PARTS[0];
    }

    public static void fillHoles() {
        Holes.PARTS[1] = BooleanProperty.create("other_part");
    }

    public static final class Short extends Block {
        private static final BooleanProperty[] PARTS = {BooleanProperty.create("part")};

        public Short(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(PARTS[0], PARTS[1]);
        }
    }

    public static final class Wide extends Block {
        private static final Property<?>[] PARTS = new BooleanProperty[] {BooleanProperty.create("part")};

        public Wide(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(PARTS[0]);
        }
    }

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

    /** Eleven properties and 5 * 4 * 2^9 = 10240 states: too many to build at once. */
    public static final class Large extends Block {
        public static final IntegerProperty CORALS = IntegerProperty.create("corals", 0, 4);
        public static final IntegerProperty QUARTER = IntegerProperty.create("quarter", 0, 3);
        public static final EnumProperty<Mode> FILL = EnumProperty.create("fill", Mode.class);
        public static final BooleanProperty B0 = BooleanProperty.create("b0");
        public static final BooleanProperty B1 = BooleanProperty.create("b1");
        public static final BooleanProperty B2 = BooleanProperty.create("b2");
        public static final BooleanProperty B3 = BooleanProperty.create("b3");
        public static final BooleanProperty B4 = BooleanProperty.create("b4");
        public static final BooleanProperty B5 = BooleanProperty.create("b5");
        public static final BooleanProperty B6 = BooleanProperty.create("b6");
        public static final BooleanProperty B7 = BooleanProperty.create("b7");

        public Large(BlockBehaviour.Properties properties) {
            super(properties);
            BlockState first = getStateDefinition().any();
            if (defaultBlockState() != first || getStateDefinition() != getStateDefinition()
                    || first != first.setValue(CORALS, 0) || first != first.setValue(QUARTER, 0)
                    || first != first.setValue(FILL, Mode.OFF) || first != first.setValue(B7, true)) {
                throw new AssertionError("first of a large definition");
            }
            BlockState last = first.setValue(CORALS, 4).setValue(FILL, Mode.ON).setValue(B7, false);
            if (last == first || last.getBlock() != this
                    || last != first.setValue(B7, false).setValue(FILL, Mode.ON).setValue(CORALS, 4)) {
                throw new AssertionError("large state identity");
            }
            registerDefaultState(last);
            if (defaultBlockState() != last || getStateDefinition().any() != first) {
                throw new AssertionError("large default");
            }
        }

        @Override
        protected void createBlockStateDefinition(StateDefinition.Builder<Block, BlockState> builder) {
            builder.add(CORALS, QUARTER, FILL, B0, B1, B2, B3, B4, B5, B6, B7);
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
