import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.BooleanOp;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/**
 * Wave 1220 P9 differential oracle for Decaf's VoxelShape port (horizon-native-java
 * voxel_shape.rs). Runs a seeded program of shape operations against the REAL Minecraft 26.3
 * classes on JDK 25 and prints one line per step: the operation, its exact operands (doubles as
 * raw IEEE bits in hex, shapes as register numbers) and what real 26.3 answered. The Rust test
 * replays the same lines through the host and compares. Only this harness and its output are
 * committed; it calls Minecraft's API and contains none of Minecraft's code.
 *
 * Result forms:
 *   EMPTY | BLOCK              the Shapes.empty() / Shapes.block() singleton (==)
 *   SAME k                     the very object in register k (smallest k)
 *   NEW <class> <boxes> | <aabbs>   a fresh object: its simple class name, forAllBoxes output in
 *                              call order, then toAabbs (AABB min/max fields)
 *   THROW <class> <message>    the exception the call threw
 *   NULL                       the call returned null
 *   BOOL b | DOUBLE bits | AABB bits*6 | STRING s
 * An operand is a register number, or EMPTY, BLOCK or null by name (the null section at the end).
 * Every shape result is stored in the next register, whatever its form.
 */
public final class ShapeOracle {
    static final List<VoxelShape> regs = new ArrayList<>();
    static final StringBuilder out = new StringBuilder();
    static final Random rnd = new Random(1220L);
    static final String[] OPS = {"FALSE", "NOT_OR", "ONLY_SECOND", "NOT_FIRST", "ONLY_FIRST", "NOT_SECOND",
            "NOT_SAME", "NOT_AND", "AND", "SAME", "SECOND", "CAUSES", "FIRST", "CAUSED_BY", "OR", "TRUE"};

    static String h(double d) {
        return Long.toHexString(Double.doubleToRawLongBits(d));
    }

    static BooleanOp op(String name) throws Exception {
        return (BooleanOp) BooleanOp.class.getField(name).get(null);
    }

    static String boxes(VoxelShape s) {
        StringBuilder b = new StringBuilder();
        s.forAllBoxes((a, c, d, e, f, g) -> b.append(' ').append(h(a)).append(',').append(h(c)).append(',')
                .append(h(d)).append(',').append(h(e)).append(',').append(h(f)).append(',').append(h(g)));
        b.append(" |");
        for (AABB x : s.toAabbs()) {
            b.append(' ').append(h(x.minX)).append(',').append(h(x.minY)).append(',').append(h(x.minZ)).append(',')
                    .append(h(x.maxX)).append(',').append(h(x.maxY)).append(',').append(h(x.maxZ));
        }
        return b.toString();
    }

    interface ShapeCall {
        VoxelShape run() throws Exception;
    }

    /** Runs a shape-valued step and records it; returns the register or -1 on a throw. */
    static int shape(String step, ShapeCall call) {
        VoxelShape s;
        try {
            s = call.run();
        } catch (Throwable t) {
            out.append(step).append(" => THROW ").append(t.getClass().getName()).append(' ')
                    .append(String.valueOf(t.getMessage())).append('\n');
            return -1;
        }
        String res;
        if (s == null) res = "NULL";
        else if (s == Shapes.empty()) res = "EMPTY";
        else if (s == Shapes.block()) res = "BLOCK";
        else {
            int same = -1;
            for (int i = 0; i < regs.size(); i++) if (regs.get(i) == s) { same = i; break; }
            res = same >= 0 ? "SAME " + same : "NEW " + s.getClass().getSimpleName() + boxes(s);
        }
        regs.add(s);
        out.append(step).append(" => ").append(res).append('\n');
        return regs.size() - 1;
    }

    static double pick(int kind) {
        switch (kind) {
            case 0: return rnd.nextInt(17) / 16.0;                 // pixel grid in [0,1]
            case 1: return rnd.nextDouble();                       // any double in [0,1)
            case 2: return rnd.nextInt(9) / 8.0;
            case 3: return rnd.nextInt(33) / 32.0;
            case 4: return rnd.nextInt(49) / 48.0;                 // thirds of pixels
            case 5: return (rnd.nextInt(41) - 12) / 16.0;          // outside [0,1]
            default: return rnd.nextInt(3) / 2.0;
        }
    }

    static double[] randomBox() {
        int kind = rnd.nextInt(7);
        double[] v = new double[6];
        for (int a = 0; a < 3; a++) {
            double p = pick(kind), q = pick(kind);
            v[a] = Math.min(p, q);
            v[a + 3] = Math.max(p, q);
        }
        int odd = rnd.nextInt(40);
        if (odd == 0) { double t = v[0]; v[0] = v[3]; v[3] = t; }          // min > max unless equal
        else if (odd == 1) v[4] = v[1] + 5.0e-8;                             // span below EPSILON
        else if (odd == 2) v[5] = v[2];                                     // zero span
        else if (odd == 3) v[0] = -0.0;
        else if (odd == 4) v[3] = v[0] + 1.0e-7;                            // exactly EPSILON-ish
        return v;
    }

    static String args(double... v) {
        StringBuilder b = new StringBuilder();
        for (double d : v) b.append(' ').append(h(d));
        return b.toString();
    }

    static int any() {
        return rnd.nextInt(regs.size());
    }

    public static void main(String[] a) throws Exception {
        // Singletons and fixed cases first.
        shape("empty", Shapes::empty);
        shape("block", Shapes::block);
        double[][] fixed = {
                {0, 0, 0, 1, 1, 1}, {0, 0, 0, 0.5, 0.5, 0.5}, {0.25, 0, 0.25, 0.75, 1, 0.75},
                {0, 0, 0, 1, 0.5, 1}, {0.0625, 0, 0.0625, 0.9375, 0.875, 0.9375}, {0, 0, 0, 1, 1e-8, 1},
                {1, 0, 0, 0, 1, 1}, {-0.0, 0, 0, 1, 1, 1}, {0.1, 0.2, 0.3, 0.4, 0.5, 0.6},
                {-1, -1, -1, 2, 2, 2}, {0, 0, 0, 1, 1, 1.0000001}, {0.3333333333333333, 0, 0, 0.6666666666666666, 1, 1},
        };
        for (double[] v : fixed) shape("box" + args(v), () -> Shapes.box(v[0], v[1], v[2], v[3], v[4], v[5]));
        for (double[] v : fixed) shape("create" + args(v), () -> Shapes.create(v[0], v[1], v[2], v[3], v[4], v[5]));
        double[][] pixels = {
                {0, 0, 0, 16, 16, 16}, {0, 0, 0, 16, 8, 16}, {1, 0, 1, 15, 14, 15}, {5, 0, 5, 11, 16, 11},
                {0, 0, 0, 16, 2, 16}, {3, 3, 3, 13, 13, 13}, {0, 0, 0, 16, 15, 16}, {7, 0, 7, 9, 10, 9},
                {0.5, 0, 0.5, 15.5, 1.5, 15.5}, {2, 0, 2, 14, 13, 14}, {16, 0, 0, 0, 16, 16}, {4, 4, 4, 4, 12, 12},
        };
        for (double[] v : pixels) shape("blockbox" + args(v), () -> Block.box(v[0], v[1], v[2], v[3], v[4], v[5]));
        for (double s : new double[] {16, 8, 6, 4, 10, 2.5, 0, 17}) shape("cube1" + args(s), () -> Block.cube(s));
        for (double[] v : new double[][] {{8, 4, 2}, {16, 16, 16}, {6, 10, 12}, {1.5, 2.5, 3.5}})
            shape("cube3" + args(v), () -> Block.cube(v[0], v[1], v[2]));
        for (double[] v : new double[][] {{4, 0, 16}, {16, 0, 16}, {6, 2, 10}, {2.5, 0, 9}, {8, 12, 4}})
            shape("column3" + args(v), () -> Block.column(v[0], v[1], v[2]));
        for (double[] v : new double[][] {{4, 6, 0, 16}, {16, 16, 0, 16}, {6, 2, 1, 15}, {3, 5, 0, 8}})
            shape("column4" + args(v), () -> Block.column(v[0], v[1], v[2], v[3]));

        // A random pool of boxes, some through Block.box.
        for (int i = 0; i < 260; i++) {
            double[] v = randomBox();
            if (rnd.nextInt(4) == 0) {
                double[] p = new double[6];
                for (int k = 0; k < 6; k++) p[k] = v[k] * 16.0;
                shape("blockbox" + args(p), () -> Block.box(p[0], p[1], p[2], p[3], p[4], p[5]));
            } else {
                shape("box" + args(v), () -> Shapes.box(v[0], v[1], v[2], v[3], v[4], v[5]));
            }
        }
        // Binary operations over the pool and over earlier results.
        for (int i = 0; i < 900; i++) {
            int x = any(), y = rnd.nextInt(5) == 0 ? x : any();
            VoxelShape p = regs.get(x), q = regs.get(y);
            int pick = rnd.nextInt(10);
            if (pick < 3) {
                shape("or " + x + " " + y, () -> Shapes.or(p, q));
            } else if (pick < 6) {
                String o = OPS[rnd.nextInt(16)];
                shape("join " + x + " " + y + " " + o, () -> Shapes.join(p, q, op(o)));
            } else if (pick < 8) {
                String o = OPS[rnd.nextInt(16)];
                shape("joinu " + x + " " + y + " " + o, () -> Shapes.joinUnoptimized(p, q, op(o)));
            } else if (pick < 9) {
                int n = 1 + rnd.nextInt(4);
                int[] idx = new int[n];
                VoxelShape[] rest = new VoxelShape[n];
                StringBuilder s = new StringBuilder("orv " + x);
                for (int k = 0; k < n; k++) { idx[k] = any(); rest[k] = regs.get(idx[k]); s.append(' ').append(idx[k]); }
                shape(s.toString(), () -> Shapes.or(p, rest));
            } else {
                shape("optimize " + x, p::optimize);
            }
            // Keep the program bounded: a huge result stays recorded but is dropped from the pool
            // by recording the next steps over the base pool more often.
        }
        // move, and the rotate-a-shape loop mods use (forAllBoxes -> Shapes.or(acc, Shapes.box(...))).
        for (int i = 0; i < 120; i++) {
            int x = any();
            VoxelShape p = regs.get(x);
            double[] d = {pick(rnd.nextInt(7)), pick(rnd.nextInt(7)), pick(rnd.nextInt(7))};
            shape("move " + x + args(d), () -> p.move(d[0], d[1], d[2]));
        }
        for (int i = 0; i < 120; i++) {
            int x = any();
            VoxelShape p = regs.get(x);
            shape("rotate " + x, () -> {
                VoxelShape[] buf = {Shapes.empty()};
                p.forAllBoxes((x1, y1, z1, x2, y2, z2) -> buf[0] = Shapes.or(buf[0], Shapes.box(1 - z2, y1, x1, 1 - z1, y2, x2)));
                return buf[0];
            });
        }
        // Queries.
        Direction.Axis[] axes = Direction.Axis.values();
        for (int i = 0; i < 200; i++) {
            int x = any();
            VoxelShape p = regs.get(x);
            int q = rnd.nextInt(5);
            String step;
            String res;
            try {
                if (q == 0) { step = "isEmpty " + x; res = "BOOL " + p.isEmpty(); }
                else if (q == 1) { int ax = rnd.nextInt(3); step = "min " + x + " " + ax; res = "DOUBLE " + h(p.min(axes[ax])); }
                else if (q == 2) { int ax = rnd.nextInt(3); step = "max " + x + " " + ax; res = "DOUBLE " + h(p.max(axes[ax])); }
                else if (q == 3) { step = "bounds " + x; AABB b = p.bounds(); res = "AABB" + args(b.minX, b.minY, b.minZ, b.maxX, b.maxY, b.maxZ); }
                else { step = "tostring " + x; res = "STRING " + p.toString().replaceAll("@[0-9a-f]+", "@HASH"); }
            } catch (Throwable t) {
                step = "query " + x + " " + q;
                res = "THROW " + t.getClass().getName() + " " + t.getMessage();
            }
            out.append(step).append(" => ").append(res).append('\n');
        }
        nulls();
        System.out.print(out);
    }

    /**
     * Null operands, everywhere a mod can pass one: joinUnoptimized compares its operands before it
     * reads them, so two nulls (or an empty first one) need not throw, and the varargs or returns
     * its first operand as it is when nothing follows.
     */
    static void nulls() throws Exception {
        String r = "" + any();
        String[][] pairs = {{"null", "null"}, {"null", "EMPTY"}, {"EMPTY", "null"}, {"null", "BLOCK"}, {"BLOCK", "null"}, {"null", r}, {r, "null"}};
        for (String[] p : pairs) {
            VoxelShape x = operand(p[0]), y = operand(p[1]);
            String both = p[0] + " " + p[1];
            shape("or " + both, () -> Shapes.or(x, y));
            for (String o : OPS) {
                shape("join " + both + " " + o, () -> Shapes.join(x, y, op(o)));
                shape("joinu " + both + " " + o, () -> Shapes.joinUnoptimized(x, y, op(o)));
            }
        }
        for (String line : new String[] {"null", "EMPTY", "BLOCK", r, "null null", "null EMPTY", "null " + r, "EMPTY null", r + " null",
                "EMPTY null EMPTY", "null EMPTY EMPTY"}) {
            String[] names = line.split(" ");
            VoxelShape[] rest = new VoxelShape[names.length - 1];
            for (int k = 0; k < rest.length; k++) rest[k] = operand(names[k + 1]);
            VoxelShape first = operand(names[0]);
            shape("orv " + line, () -> Shapes.or(first, rest));
        }
        shape("createnull", () -> Shapes.create((AABB) null));
    }

    static VoxelShape operand(String name) {
        return switch (name) {
            case "null" -> null;
            case "EMPTY" -> Shapes.empty();
            case "BLOCK" -> Shapes.block();
            default -> regs.get(Integer.parseInt(name));
        };
    }
}
