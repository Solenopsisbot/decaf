import it.unimi.dsi.fastutil.doubles.DoubleArrayList;
import it.unimi.dsi.fastutil.doubles.DoubleList;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import malte0811.ferritecore.ducks.BlockStateCacheAccess;
import malte0811.ferritecore.impl.BlockStateCacheImpl;
import malte0811.ferritecore.mixin.accessors.ArrayVSAccess;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.ArrayVoxelShape;
import net.minecraft.world.phys.shapes.BitSetDiscreteVoxelShape;
import net.minecraft.world.phys.shapes.BooleanOp;
import net.minecraft.world.phys.shapes.CubePointRange;
import net.minecraft.world.phys.shapes.DiscreteVoxelShape;
import net.minecraft.world.phys.shapes.OffsetDoubleList;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/**
 * What the shape Mixins pinned in `tools/graph_mixin_pins.py` are compared with vanilla on: a
 * seeded program over the shape members Decaf's host answers under them (`voxel_shape_gate.rs`,
 * `proven_call`), printing all that can be seen of each answer but its runtime class. Two runs over
 * differently woven game classes print the same text when the Mixins between them change no answer
 * here. `ShapeMixinMatrix.java` runs it over every subset. It calls Minecraft's API and contains
 * none of Minecraft's code.
 *
 * Arguments: MODE SEED COUNT [cache]. With `cache` each shape first goes through FerriteCore's own
 * deduplication ({@link Cached}). MODE `box` prints `OUT` for a shape the host does not hand out under
 * these Mixins (`voxel_shape::mixin_compared`). `move1` and `moveN` also move shapes, once or in
 * chains: lithium's answers do differ there, which is why `move` stays counted.
 */
public final class ShapeMixinOracle {
    static final StringBuilder out = new StringBuilder();
    static final String[] OPS = {"FALSE", "NOT_OR", "ONLY_SECOND", "NOT_FIRST", "ONLY_FIRST", "NOT_SECOND",
            "NOT_SAME", "NOT_AND", "AND", "SAME", "SECOND", "CAUSES", "FIRST", "CAUSED_BY", "OR", "TRUE"};
    static Random rnd;

    static String h(double d) { return Long.toHexString(Double.doubleToRawLongBits(d)); }

    interface Make<T> { T run() throws Throwable; }

    static String say(Make<String> m) {
        try { return m.run(); } catch (Throwable t) { return "!" + t.getClass().getSimpleName() + ":" + t.getMessage(); }
    }

    static String box(AABB x) {
        return h(x.minX) + ',' + h(x.minY) + ',' + h(x.minZ) + ',' + h(x.maxX) + ',' + h(x.maxY) + ',' + h(x.maxZ);
    }

    static boolean moves;

    static boolean cache;

    /** A block state's cache, as FerriteCore sees it, holding one of the program's shapes. */
    static final class Cached implements BlockStateCacheAccess {
        static final Random pick = new Random(9);
        VoxelShape shape;

        Cached(VoxelShape shape) { this.shape = shape; }
        public VoxelShape getCollisionShape() { return shape; }
        public void setCollisionShape(VoxelShape s) { shape = s; }
        public boolean[] getFaceSturdy() { return null; }
        public void setFaceSturdy(boolean[] sturdy) {}

        /** The same coordinates in a list of another class that the game's shapes use. */
        static DoubleList list(DoubleList from) {
            DoubleList copy = new DoubleArrayList(from);
            int parts = from.size() - 1;
            return switch (pick.nextInt(3)) {
                case 0 -> copy;
                case 1 -> new OffsetDoubleList(copy, 0.0);
                default -> parts > 0 && new CubePointRange(parts).equals(copy) ? new CubePointRange(parts) : copy;
            };
        }

        /**
         * Lets `BlockStateCacheImpl` give `s` the insides of an equal shape: the state's last one,
         * or one of another block. It changes `ArrayVoxelShape`s only.
         */
        static void deduplicate(VoxelShape s) throws Exception {
            if (!(s instanceof ArrayVoxelShape) || pick.nextInt(4) == 0) return;
            ArrayVSAccess own = (ArrayVSAccess) s;
            var make = ArrayVoxelShape.class.getDeclaredConstructor(DiscreteVoxelShape.class, DoubleList.class, DoubleList.class, DoubleList.class);
            make.setAccessible(true);
            DiscreteVoxelShape voxels = own.getShape();
            if (voxels.getClass() == BitSetDiscreteVoxelShape.class) voxels = new BitSetDiscreteVoxelShape(voxels);
            ArrayVoxelShape twin = make.newInstance(voxels, list(own.getXPoints()), list(own.getYPoints()), list(own.getZPoints()));
            ArrayVSAccess equal = (ArrayVSAccess) twin;
            boolean last = pick.nextBoolean();
            if (!last) BlockStateCacheImpl.CACHE_COLLIDE.put(equal, equal);
            Method run = BlockStateCacheImpl.class.getDeclaredMethod("deduplicateCollisionShape", BlockStateCacheAccess.class, BlockStateCacheAccess.class);
            run.setAccessible(true);
            run.invoke(null, new Cached(s), last ? new Cached(twin) : null);
            if (own.getXPoints() != equal.getXPoints() || own.getShape() != voxels) throw new IllegalStateException("not deduplicated: " + s);
        }
    }

    /** What the host never answers under a Mixin: no box, or a side that is not finite or is -0.0. `Shapes.empty()` is fine. */
    static boolean outside(VoxelShape s) {
        if (s == Shapes.empty() || s == Shapes.block()) return false;
        boolean[] bad = {false};
        s.forAllBoxes((a, b, c, d, e, f) -> { for (double v : new double[] {a, b, c, d, e, f}) bad[0] |= !Double.isFinite(v) || Double.compare(v, -0.0) == 0; });
        return bad[0] || s.isEmpty();
    }

    static VoxelShape emit(String tag, Make<VoxelShape> m, VoxelShape... from) {
        VoxelShape s;
        try { s = m.run(); } catch (Throwable t) {
            out.append(tag).append(" !").append(t.getClass().getSimpleName()).append(':').append(t.getMessage()).append('\n');
            return null;
        }
        if (!moves && outside(s)) {
            out.append(tag).append(" OUT\n");
            return null;
        }
        if (cache) {
            try { Cached.deduplicate(s); } catch (Exception e) { throw new IllegalStateException(e); }
        }
        out.append(tag).append(s == Shapes.empty() ? " E" : s == Shapes.block() ? " B" : " -");
        for (VoxelShape f : from) out.append(s == f ? '=' : '.');
        StringBuilder b = new StringBuilder();
        s.forAllBoxes((a, c, d, e, f, g) -> b.append(' ').append(h(a)).append(',').append(h(c)).append(',').append(h(d))
                .append(',').append(h(e)).append(',').append(h(f)).append(',').append(h(g)));
        out.append(' ').append(s.isEmpty()).append(b).append(" |");
        for (AABB x : s.toAabbs()) out.append(' ').append(box(x));
        out.append(" | ").append(say(() -> box(s.bounds()))).append(' ').append(say(s::toString));
        for (Direction.Axis x : Direction.Axis.values()) out.append(' ').append(h(s.min(x))).append(',').append(h(s.max(x)));
        VoxelShape o = s.optimize();
        out.append(o == s ? " O=" : o == Shapes.empty() ? " OE" : o == Shapes.block() ? " OB" : " O-").append(o.toAabbs().size());
        out.append(s.equals(s)).append(s.equals(Shapes.block())).append('\n');
        return s;
    }

    /** A coordinate pair as mods write them: pixels, half and quarter pixels, tenths, thirds, noise, edges. */
    static double coord(int kind) {
        return switch (kind) {
            case 0 -> rnd.nextInt(17);
            case 1 -> rnd.nextInt(33) / 2.0;
            case 2 -> rnd.nextInt(65) / 4.0;
            case 3 -> rnd.nextInt(161) / 10.0;
            case 4 -> rnd.nextInt(49) / 3.0;
            case 5 -> rnd.nextDouble() * 16;
            case 6 -> rnd.nextInt(65) - 24;
            case 7 -> rnd.nextInt(9) * 2 + (rnd.nextInt(5) - 2) * 8e-7;
            case 8 -> rnd.nextInt(9) * 2 + (rnd.nextInt(5) - 2) * 1.6e-6;
            default -> rnd.nextBoolean() ? -0.0 : 16.0;
        };
    }

    static double[] six() {
        int kind = rnd.nextInt(14);
        double[] v = new double[6];
        for (int i = 0; i < 3; i++) {
            int k = kind < 10 ? kind : rnd.nextInt(10);
            double a = coord(k), b = coord(k);
            if (rnd.nextInt(6) == 0) { a = 0; b = 16; }
            if (rnd.nextInt(60) != 0 && a > b) { double t = a; a = b; b = t; }
            v[i] = a; v[i + 3] = b;
        }
        return v;
    }

    static VoxelShape make(int i) {
        double[] v = six();
        return switch (rnd.nextInt(10)) {
            case 0 -> emit("shapes.box" + i, () -> Shapes.box(v[0] / 16, v[1] / 16, v[2] / 16, v[3] / 16, v[4] / 16, v[5] / 16));
            case 1 -> emit("create" + i, () -> Shapes.create(v[0] / 16, v[1] / 16, v[2] / 16, v[3] / 16, v[4] / 16, v[5] / 16));
            case 2 -> emit("aabb" + i, () -> Shapes.create(new AABB(v[0] / 16, v[1] / 16, v[2] / 16, v[3] / 16, v[4] / 16, v[5] / 16)));
            case 3 -> emit("column" + i, () -> Block.column(Math.abs(v[0]), Math.min(v[1], v[4]), Math.max(v[1], v[4])));
            case 4 -> emit("cube" + i, () -> Block.cube(Math.abs(v[3])));
            case 5 -> emit("cube3" + i, () -> Block.cube(Math.abs(v[3]), Math.abs(v[4]), Math.abs(v[5])));
            case 6 -> emit("column4" + i, () -> Block.column(Math.abs(v[0]), Math.abs(v[3]), Math.min(v[1], v[4]), Math.max(v[1], v[4])));
            default -> emit("block.box" + i, () -> Block.box(v[0], v[1], v[2], v[3], v[4], v[5]));
        };
    }

    static double step() {
        return switch (rnd.nextInt(9)) {
            case 0 -> 0.0;
            case 1 -> (rnd.nextInt(33) - 16) / 16.0;
            case 2 -> rnd.nextInt(5) - 2;
            case 3 -> (rnd.nextInt(21) - 10) / 10.0;
            case 4 -> (rnd.nextInt(13) - 6) / 3.0;
            case 5 -> rnd.nextDouble() - 0.5;
            case 6 -> (rnd.nextInt(5) - 2) * 5e-8;
            case 7 -> (rnd.nextInt(5) - 2) * 1e-7;
            default -> rnd.nextInt(60000) - 30000 + rnd.nextInt(16) / 16.0;
        };
    }

    static VoxelShape move(int i, VoxelShape s) {
        double x = step(), y = step(), z = step();
        return emit("move" + i, () -> s.move(x, y, z), s);
    }

    static VoxelShape join(int i, VoxelShape a, VoxelShape b) throws Exception {
        int k = rnd.nextInt(6);
        String name = OPS[rnd.nextInt(OPS.length)];
        BooleanOp op = (BooleanOp) BooleanOp.class.getField(name).get(null);
        return switch (k) {
            case 0 -> emit("join" + i + name, () -> Shapes.join(a, b, op), a, b);
            case 1 -> emit("raw" + i + name, () -> Shapes.joinUnoptimized(a, b, op), a, b);
            case 2 -> emit("ors" + i, () -> Shapes.or(a, new VoxelShape[] {b, a}), a, b);
            default -> emit("or" + i, () -> Shapes.or(a, b), a, b);
        };
    }

    static void aabb(int i) {
        double[] v = six();
        AABB a = new AABB(v[0], v[1], v[2], v[3], v[4], v[5]);
        out.append("AABB").append(i).append(' ').append(box(a)).append(' ').append(h(a.getXsize())).append(' ')
                .append(h(a.getYsize())).append(' ').append(h(a.getZsize())).append(' ').append(a);
        for (Direction.Axis x : Direction.Axis.values()) out.append(' ').append(h(a.min(x))).append(',').append(h(a.max(x)));
        double x = step(), y = step(), z = step();
        out.append(' ').append(box(a.move(x, y, z))).append(' ').append(a.hashCode()).append(' ')
                .append(a.equals(new AABB(v[0], v[1], v[2], v[3], v[4], v[5]))).append('\n');
    }

    public static void main(String[] args) throws Exception {
        String mode = args[0];
        moves = !mode.equals("box");
        rnd = new Random(Long.parseLong(args[1]));
        int count = Integer.parseInt(args[2]);
        cache = args.length > 3;
        List<VoxelShape> regs = new ArrayList<>(List.of(Shapes.empty(), Shapes.block()));
        double inf = Double.POSITIVE_INFINITY;
        for (double e : new double[] {0, 1e-7, 9e-8, 1.1e-7, 2e-7, 3e-7, -0.0, Double.NaN, inf, -inf, 1e300, 5e-324}) {
            for (double f : new double[] {1, 1 - 1e-7, 1 - 9e-8, 1 + 1e-7, 0, inf, Double.NaN, 1e300}) {
                emit("edge" + h(e) + "," + h(f), () -> Shapes.box(e, 0, 0, f, 1, 1));
                emit("edgc" + h(e) + "," + h(f), () -> Shapes.create(0, e, e, 1, f, f));
            }
        }
        for (int i = 0; i < count; i++) {
            if (regs.size() > 60) regs = new ArrayList<>(List.of(Shapes.empty(), Shapes.block()));
            VoxelShape s = make(i);
            if (s == null) continue;
            if (!mode.equals("box")) {
                int n = mode.equals("move1") ? 1 : 1 + rnd.nextInt(4);
                for (int k = 0; k < n; k++) s = move(i, s);
            }
            VoxelShape other = regs.get(rnd.nextInt(regs.size()));
            VoxelShape j = rnd.nextBoolean() ? join(i, s, other) : join(i, other, s);
            regs.add(s);
            if (j != null && j.toAabbs().size() < 40 && (mode.equals("box") || mode.equals("moveN"))) regs.add(j);
            if (i % 8 == 0) aabb(i);
        }
        System.out.print(out);
    }
}
