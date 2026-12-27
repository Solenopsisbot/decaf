package fixture.blocks;

import java.util.Locale;
import net.minecraft.world.item.DyeColor;
import net.minecraft.core.Direction;
import net.minecraft.util.StringRepresentable;
import net.minecraft.world.level.block.state.properties.DoubleBlockHalf;
import net.minecraft.world.entity.ai.village.poi.PoiType;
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
            if (first.getValue(SLOT) != Slot.CENTER || first.setValue(SLOT, Slot.UP).getValue(SLOT) != Slot.UP) {
                throw new AssertionError("settled label value");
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

    /** getPossibleStates on an eager graph, a lazy one and one at the lazy bound. */
    public static void possibleStates(BlockBehaviour.Properties properties) {
        // Declared ACTIVE, PHASE, MODE, AXIS, ALT, ORIENTATION. The game sorts by name.
        FactoryBlock eager = new FactoryBlock(properties);
        var states = allStates(eager, 96);
        BlockState first = eager.getStateDefinition().any();
        int at = 0;
        for (boolean active : new boolean[] {true, false})
            for (Mode alternate : Mode.values())
                for (Axis axis : Axis.values())
                    for (Mode mode : Mode.values())
                        for (Direction side : new Direction[] {Direction.NORTH, Direction.EAST})
                            for (int phase = 0; phase < 3; ++phase)
                                if (states.get(at++) != first.setValue(ACTIVE, active).setValue(ALT, alternate)
                                        .setValue(AXIS, axis).setValue(MODE, mode)
                                        .setValue(ORIENTATION, side).setValue(PHASE, phase))
                                    throw new AssertionError("eager order at " + (at - 1));
        // Waystones filters this way: the constant itself against each state's own value.
        if (states.stream().filter(state -> state.getValue(MODE) == Mode.ON).count() != 48) {
            throw new AssertionError("eager states by value");
        }

        Large large = new Large(properties);
        BlockState last = large.defaultBlockState();
        states = allStates(large, 10240);
        // b7 false, corals 4 of 5, fill ON of 2, quarter 0 of 4.
        if (states.get(((1 * 5 + 4) * 2 + 1) * 4) != last) {
            throw new AssertionError("large order");
        }

        Terminal single = new Terminal(properties);
        states = allStates(single, 2);
        if (states.get(1) != single.defaultBlockState()) throw new AssertionError("single property order");

        BooleanProperty bottle = Arrayed.BOTTLES[0];
        Arrayed lazy = new Arrayed(properties);
        var known = new java.lang.ref.WeakReference<>(lazy.defaultBlockState().setValue(Arrayed.ORIENTATION, 2));
        states = allStates(lazy, 256);
        first = lazy.getStateDefinition().any();
        if (states.get(1) != first.setValue(Arrayed.ORIENTATION, 1)
                || states.get(4) != first.setValue(Arrayed.LIT, false)
                || states.get(8) != first.setValue(Arrayed.FUEL, false)
                || states.get(128) != first.setValue(bottle, false)
                || states.get(254) != known.get()) {
            throw new AssertionError("lazy order");
        }
        if (states.stream().filter(state -> state.getValue(Arrayed.ORIENTATION) == 3).count() != 64) {
            throw new AssertionError("lazy states by value");
        }
        // The definition owns the list, and the list owns every state.
        var list = new java.lang.ref.WeakReference<>(states);
        var middle = new java.lang.ref.WeakReference<>(states.get(77));
        states = null;
        System.gc();
        if (list.get() != lazy.getStateDefinition().getPossibleStates()
                || middle.get() != lazy.getStateDefinition().getPossibleStates().get(77)
                || first != lazy.getStateDefinition().any()) {
            throw new AssertionError("possible states identity");
        }
        hashes(eager, eager.getStateDefinition().any().setValue(MODE, Mode.ON), 96);
        hashes(lazy, first.setValue(Arrayed.LIT, false), 256);
    }

    /** Collectors.toSet() hashes each state, as Waystones does. 26.3 states keep Object.hashCode. */
    private static void hashes(Block block, BlockState one, int size) {
        var all = block.getStateDefinition().getPossibleStates();
        var set = all.stream().collect(java.util.stream.Collectors.toSet());
        if (set.size() != size || !set.contains(one) || !set.containsAll(all)) {
            throw new AssertionError("state set");
        }
        for (BlockState state : set) {
            if (state.hashCode() != System.identityHashCode(state)) throw new AssertionError("state hash");
        }
        // StateHolder.equals is Object.equals, whichever states share a hash.
        BlockState next = all.get(all.get(0) == one ? 1 : 0);
        if (!one.equals(one) || one.equals(next) || next.equals(one) || one.equals(null)
                || all.indexOf(next) != (all.get(0) == next ? 0 : 1)) {
            throw new AssertionError("state equals");
        }
        poiType(set, one, next);
        // The block keeps the object, so the hash holds across a collection.
        int at = 0;
        while (all.get(at) != one) ++at;
        int hash = one.hashCode();
        one = null;
        set = null;
        all = null;
        System.gc();
        if (block.getStateDefinition().getPossibleStates().get(at).hashCode() != hash) {
            throw new AssertionError("state hash after a collection");
        }
    }

    /** Waystones' {@code new PoiType(set, 1, 1)}: Set.copyOf in the record's own field. */
    private static void poiType(java.util.Set<BlockState> set, BlockState one, BlockState other) {
        var copied = new PoiType(set, 1, 2);
        var states = copied.matchingStates();
        if (states == set || states != copied.matchingStates() || !states.equals(set)
                || copied.maxTickets() != 1 || copied.validRange() != 2 || !copied.is(other)) {
            throw new AssertionError("poi type");
        }
        // The copy is the record's own: a later change to the mod's set does not reach it.
        var mutable = new java.util.HashSet<>(java.util.List.of(one));
        var single = new PoiType(mutable, 0, 1);
        mutable.add(other);
        if (single.matchingStates().size() != 1 || !single.is(one) || single.is(other)) {
            throw new AssertionError("poi type copy");
        }
        // Set.copyOf hands an immutable set back.
        var fixed = java.util.Set.of(one, other);
        if (new PoiType(fixed, 1, 1).matchingStates() != fixed
                || !new PoiType(java.util.Set.of(), 1, 1).matchingStates().isEmpty()) {
            throw new AssertionError("immutable poi type");
        }
    }

    /**
     * What {@code PoiTypes.getBlockStates(block)} gave twice. The method is private without a
     * mod's access widener, so the caller asks through JNI.
     */
    public static void poiBlockStates(Block block, java.util.Set<BlockState> set,
            java.util.Set<BlockState> again, int size) {
        var all = block.getStateDefinition().getPossibleStates();
        if (!(set instanceof com.google.common.collect.ImmutableSet) || set == again
                || set.size() != size || all.size() != size || !set.equals(again)) {
            throw new AssertionError("poi block states");
        }
        // The definition's own objects, in its order.
        int at = 0;
        for (Object state : (java.util.Set<?>) set) {
            if (state != all.get(at++)) throw new AssertionError("poi block state at " + (at - 1));
        }
        // VillagersPlus: new PoiType(getBlockStates(block), 1, 1), then the first state's block.
        var type = new PoiType(set, 1, 1);
        if (!type.matchingStates().equals(set)
                || type.matchingStates().iterator().next().getBlock() != block) {
            throw new AssertionError("poi type of a block");
        }
    }

    /** Its own getter runs in the game, and no answer may skip it. */
    public static final class OwnGetter extends Block {
        public OwnGetter(BlockBehaviour.Properties properties) {
            super(properties);
        }

        @Override
        public StateDefinition<Block, BlockState> getStateDefinition() {
            ++observations;
            return super.getStateDefinition();
        }
    }

    public static final class OddSet extends java.util.HashSet<BlockState> {
        @Override
        public Object[] toArray() {
            ++observations;
            return super.toArray();
        }
    }

    /** One constructor call. The caller reads the counts: only "states" may be answered. */
    public static void poiTypeOf(String kind, Block block) {
        BlockState state = block.getStateDefinition().any();
        java.util.Set<BlockState> set = switch (kind) {
            case "states" -> new java.util.HashSet<>();
            case "subclass" -> new OddSet();
            case "null" -> new java.util.HashSet<>(java.util.Collections.singleton(null));
            default -> throw new AssertionError(kind);
        };
        set.add(state);
        new PoiType(set, 1, 1);
    }

    private static com.google.common.collect.ImmutableList<BlockState> allStates(Block block, int size) {
        StateDefinition<Block, BlockState> definition = block.getStateDefinition();
        var states = definition.getPossibleStates();
        if (states != definition.getPossibleStates() || states.size() != size
                || states.get(0) != definition.any()) {
            throw new AssertionError("possible states list");
        }
        var seen = new java.util.IdentityHashMap<Object, Boolean>();
        // An Object loop: a chain cell must not hide behind a cast failure.
        for (Object state : (java.util.List<?>) states) {
            if (!(state instanceof BlockState member) || member.getBlock() != block
                    || seen.put(state, true) != null) {
                throw new AssertionError("possible states member");
            }
        }
        if (states.stream().filter(state -> state.getBlock() == block).count() != size) {
            throw new AssertionError("possible states stream");
        }
        return states;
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
            if (first.getValue(COLOR) != DyeColor.WHITE || last.getValue(COLOR) != DyeColor.BLACK
                    || last.getValue(ROTATION) != 15 || last.getValue(OPEN))
                throw new AssertionError("dyed values");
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
            if (first.getValue(FILL) != Mode.OFF || last.getValue(FILL) != Mode.ON
                    || last.getValue(CORALS) != 4 || last.getValue(B7) || !last.getValue(B0)) {
                throw new AssertionError("large state values");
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
        // The constants themselves, compared as Waystones' filter does, and the shared boxes.
        BlockState east = other.setValue(ORIENTATION, Direction.EAST);
        if (first.getValue(MODE) != Mode.OFF || other.getValue(MODE) != Mode.ON
                || other.getValue(ALT) != Mode.OFF || other.getValue(AXIS) != Axis.Z
                || first.getValue(ORIENTATION) != Direction.NORTH
                || east.getValue(ORIENTATION) != Direction.EAST
                || (Object) first.getValue(ACTIVE) != Boolean.TRUE
                || (Object) other.getValue(ACTIVE) != Boolean.FALSE
                || (Object) other.getValue(PHASE) != Integer.valueOf(2)) {
            throw new AssertionError("state values");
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
