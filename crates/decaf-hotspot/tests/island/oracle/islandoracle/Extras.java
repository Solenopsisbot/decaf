package islandoracle;

import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Random;
import java.util.concurrent.Callable;
import net.minecraft.core.Direction;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;
import net.minecraft.world.phys.shapes.BooleanOp;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/**
 * S1 additions to the P9 oracle program, run after it (its own Random, so the P9 stream and line
 * numbers are unchanged). Covers what P9 review P3-3 listed as gaps (NaN, infinities, huge values,
 * AABB-owner answers, Shapes.INFINITY) and the members lithium and creativecore rewrite that the
 * P9 program never calls: joinIsNotEmpty (both inject it), collide (lithium overwrites collideX),
 * AABB.min/max(Axis) (lithium overwrites). Each section is guarded, so a section that fails to link
 * (a world-owned class it reaches) shows up as one SECTION line instead of ending the run.
 *
 * Uses only Minecraft's public API; contains none of Minecraft's code.
 */
final class Extras {
    static List<VoxelShape> regs;
    static StringBuilder out;
    static final Random rnd = new Random(20261220L);

    interface Body {
        void run() throws Exception;
    }

    static void section(String name, Body b) {
        out.append("SECTION ").append(name).append('\n');
        try {
            b.run();
        } catch (Throwable t) {
            out.append("SECTION ").append(name).append(" THROW ").append(t.getClass().getName()).append(' ')
                    .append(String.valueOf(t.getMessage())).append('\n');
        }
    }

    static void val(String step, Callable<String> c) {
        String r;
        try {
            r = c.call();
        } catch (Throwable t) {
            String edge = edge(t);
            r = edge != null ? "COUNTED " + edge : "THROW " + t.getClass().getName() + " " + t.getMessage();
        }
        out.append(step).append(" => ").append(r).append('\n');
    }

    /**
     * The island's abort markers: "island edge: <class>" (an EDGE class's initializer or body,
     * decaf.rt.island.IslandEdge, kept by the JVM as the cause of later "Could not initialize
     * class" errors) and "island counted: <member>" (a slice's counted stub,
     * decaf.rt.island.IslandCounted). A real launch never throws either, so on the reference side
     * this is always null. (S1 used "S1-EDGE <class>"; the printed form, COUNTED <name>, is the
     * same.)
     */
    static String edge(Throwable t) {
        for (Throwable c = t; c != null; c = c.getCause()) {
            String m = String.valueOf(c.getMessage());
            for (String marker : new String[] {"island edge: ", "island counted: "}) {
                int i = m.indexOf(marker);
                if (i >= 0) return m.substring(i + marker.length()).split("[\\s\\]]")[0];
            }
        }
        return null;
    }

    /** OracleCore.shape's result text, without registering the shape (so a COUNTED call shifts nothing). */
    static String desc(VoxelShape s) {
        if (s == Shapes.empty()) return "EMPTY";
        if (s == Shapes.block()) return "BLOCK";
        for (int i = 0; i < regs.size(); i++) if (regs.get(i) == s) return "SAME " + i;
        return "NEW " + s.getClass().getName() + OracleCore.boxes(s);
    }

    static String h(double d) {
        return OracleCore.h(d);
    }

    static String aabb(AABB b) {
        return "AABB " + h(b.minX) + " " + h(b.minY) + " " + h(b.minZ) + " " + h(b.maxX) + " " + h(b.maxY) + " "
                + h(b.maxZ);
    }

    static String vec(Vec3 v) {
        return "VEC " + h(v.x) + " " + h(v.y) + " " + h(v.z);
    }

    static int any() {
        return rnd.nextInt(regs.size());
    }

    static final double[] SPECIAL = {Double.NaN, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, 1e300, -1e300,
            Double.MIN_VALUE, -0.0, 0.0, 1.0, 0.5, 1e-7, 1e-8, 16.0, -16.0, Double.MAX_VALUE};

    static double d() {
        int k = rnd.nextInt(10);
        if (k == 0) return SPECIAL[rnd.nextInt(SPECIAL.length)];
        if (k < 4) return rnd.nextInt(33) / 16.0 - 0.5;
        if (k < 7) return rnd.nextDouble() * 3 - 1;
        return rnd.nextInt(17) / 16.0;
    }

    static double[] box6(boolean special) {
        double[] v = new double[6];
        for (int a = 0; a < 3; a++) {
            double p = special ? d() : rnd.nextInt(17) / 16.0, q = special ? d() : rnd.nextInt(17) / 16.0;
            v[a] = Math.min(p, q);
            v[a + 3] = Math.max(p, q);
        }
        return v;
    }

    static String args(double... v) {
        return OracleCore.args(v);
    }

    static void run(List<VoxelShape> r, StringBuilder o) {
        regs = r;
        out = o;
        int core = r.size();
        section("singletons", () -> {
            val("class empty", () -> Shapes.empty().getClass().getName());
            val("class block", () -> Shapes.block().getClass().getName());
            val("class infinity", () -> Shapes.INFINITY.getClass().getName());
            val("infinity bounds", () -> aabb(Shapes.INFINITY.bounds()));
            val("infinity toAabbs", () -> {
                StringBuilder b = new StringBuilder();
                for (AABB x : Shapes.INFINITY.toAabbs()) b.append(aabb(x)).append(';');
                return b.toString();
            });
            val("block toString", () -> Shapes.block().toString().replaceAll("@[0-9a-f]+", "@HASH"));
            val("empty toString", () -> Shapes.empty().toString().replaceAll("@[0-9a-f]+", "@HASH"));
            OracleCore.shape("infinity", () -> Shapes.INFINITY);
        });
        section("special-boxes", () -> {
            for (int i = 0; i < 120; i++) {
                double[] v = new double[6];
                for (int k = 0; k < 6; k++) v[k] = rnd.nextInt(3) == 0 ? SPECIAL[rnd.nextInt(SPECIAL.length)] : rnd.nextInt(17) / 16.0;
                boolean create = rnd.nextBoolean();
                OracleCore.shape((create ? "create" : "box") + args(v),
                        () -> create ? Shapes.create(v[0], v[1], v[2], v[3], v[4], v[5]) : Shapes.box(v[0], v[1], v[2], v[3], v[4], v[5]));
            }
        });
        section("create-aabb", () -> {
            for (int i = 0; i < 80; i++) {
                double[] v = box6(rnd.nextInt(4) == 0);
                OracleCore.shape("createaabb" + args(v), () -> Shapes.create(new AABB(v[0], v[1], v[2], v[3], v[4], v[5])));
            }
        });
        String[] ops = OracleCore.OPS;
        section("joinIsNotEmpty", () -> {
            for (int i = 0; i < 500; i++) {
                int x = any(), y = rnd.nextInt(6) == 0 ? x : any();
                String op = ops[rnd.nextInt(16)];
                VoxelShape p = regs.get(x), q = regs.get(y);
                val("joinne " + x + " " + y + " " + op, () -> "BOOL " + Shapes.joinIsNotEmpty(p, q, OracleCore.op(op)));
            }
        });
        section("equal", () -> {
            for (int i = 0; i < 120; i++) {
                int x = any(), y = rnd.nextInt(4) == 0 ? x : any();
                VoxelShape p = regs.get(x), q = regs.get(y);
                val("equal " + x + " " + y, () -> "BOOL " + Shapes.equal(p, q));
            }
        });
        Direction.Axis[] axes = Direction.Axis.values();
        section("minmax3", () -> {
            for (int i = 0; i < 150; i++) {
                int x = any(), ax = rnd.nextInt(3);
                double a = d(), b = d();
                VoxelShape p = regs.get(x);
                boolean mx = rnd.nextBoolean();
                val((mx ? "max3 " : "min3 ") + x + " " + ax + args(a, b),
                        () -> "DOUBLE " + h(mx ? p.max(axes[ax], a, b) : p.min(axes[ax], a, b)));
            }
        });
        section("collide", () -> {
            for (int i = 0; i < 400; i++) {
                int ax = rnd.nextInt(3);
                double[] v = box6(rnd.nextInt(8) == 0);
                for (int k = 0; k < 6; k++) v[k] += (rnd.nextInt(5) - 2) * (rnd.nextBoolean() ? 1.0 : 0.25);
                if (v[0] > v[3]) { double t = v[0]; v[0] = v[3]; v[3] = t; }
                if (v[1] > v[4]) { double t = v[1]; v[1] = v[4]; v[4] = t; }
                if (v[2] > v[5]) { double t = v[2]; v[2] = v[5]; v[5] = t; }
                int n = rnd.nextInt(4);
                List<VoxelShape> list = new ArrayList<>();
                StringBuilder s = new StringBuilder("collide " + ax + args(v) + " [");
                for (int k = 0; k < n; k++) {
                    int x = any();
                    list.add(regs.get(x));
                    s.append(' ').append(x);
                }
                double delta = rnd.nextInt(10) == 0 ? SPECIAL[rnd.nextInt(SPECIAL.length)] : (rnd.nextDouble() * 4 - 2);
                s.append(" ]").append(args(delta));
                boolean one = n == 1 && rnd.nextBoolean();
                if (one) {
                    VoxelShape p = list.get(0);
                    val("collide1" + s.substring(7), () -> "DOUBLE " + h(p.collide(axes[ax], new AABB(v[0], v[1], v[2], v[3], v[4], v[5]), delta)));
                } else {
                    val(s.toString(), () -> "DOUBLE " + h(Shapes.collide(axes[ax], new AABB(v[0], v[1], v[2], v[3], v[4], v[5]), list, delta)));
                }
            }
        });
        section("singleEncompassing", () -> {
            for (int i = 0; i < 60; i++) {
                int x = any();
                VoxelShape p = regs.get(x);
                OracleCore.shape("encompass " + x, p::singleEncompassing);
            }
        });
        section("edges", () -> {
            for (int i = 0; i < 50; i++) {
                int x = any();
                VoxelShape p = regs.get(x);
                val("edges " + x, () -> {
                    StringBuilder b = new StringBuilder();
                    p.forAllEdges((a, c, d, e, f, g) -> b.append(' ').append(h(a)).append(',').append(h(c)).append(',')
                            .append(h(d)).append(',').append(h(e)).append(',').append(h(f)).append(',').append(h(g)));
                    return "EDGES" + b;
                });
            }
        });
        section("aabb", () -> {
            for (int i = 0; i < 200; i++) {
                double[] v = box6(rnd.nextInt(3) == 0);
                if (rnd.nextInt(10) == 0) { double t = v[1]; v[1] = v[4]; v[4] = t; }
                AABB b = new AABB(v[0], v[1], v[2], v[3], v[4], v[5]);
                double[] w = box6(rnd.nextInt(3) == 0);
                AABB c = new AABB(w[0], w[1], w[2], w[3], w[4], w[5]);
                int ax = rnd.nextInt(3);
                double dx = d(), dy = d(), dz = d();
                String tag = "aabb" + args(v);
                int q = rnd.nextInt(16);
                switch (q) {
                    case 0 -> val(tag + " min " + ax, () -> "DOUBLE " + h(b.min(axes[ax])));
                    case 1 -> val(tag + " max " + ax, () -> "DOUBLE " + h(b.max(axes[ax])));
                    case 2 -> val(tag + " size", () -> "DOUBLES " + h(b.getXsize()) + " " + h(b.getYsize()) + " " + h(b.getZsize()) + " " + h(b.getSize()));
                    case 3 -> val(tag + " move" + args(dx, dy, dz), () -> aabb(b.move(dx, dy, dz)));
                    case 4 -> val(tag + " inflate" + args(dx), () -> aabb(b.inflate(dx)));
                    case 5 -> val(tag + " deflate" + args(dx, dy, dz), () -> aabb(b.deflate(dx, dy, dz)));
                    case 6 -> val(tag + " intersect" + args(w), () -> aabb(b.intersect(c)));
                    case 7 -> val(tag + " minmax" + args(w), () -> aabb(b.minmax(c)));
                    case 8 -> val(tag + " intersects" + args(w), () -> "BOOL " + b.intersects(c));
                    case 9 -> val(tag + " contains" + args(dx, dy, dz), () -> "BOOL " + b.contains(dx, dy, dz));
                    case 10 -> val(tag + " toString", b::toString);
                    case 11 -> val(tag + " hashCode", () -> "INT " + b.hashCode());
                    case 12 -> val(tag + " equals" + args(w), () -> "BOOL " + b.equals(c) + " " + b.equals(new AABB(v[0], v[1], v[2], v[3], v[4], v[5])));
                    case 13 -> val(tag + " center", () -> vec(b.getCenter()) + " hasNaN " + b.hasNaN());
                    case 14 -> val(tag + " expand" + args(dx, dy, dz), () -> aabb(b.expandTowards(dx, dy, dz)) + " " + aabb(b.contract(dx, dy, dz)));
                    default -> val(tag + " dist" + args(w), () -> "DOUBLE " + h(b.distanceToSqr(c)));
                }
            }
        });
        Direction[] dirs = Direction.values();
        section("faces", () -> {
            for (int i = 0; i < 80; i++) {
                int x = any(), di = rnd.nextInt(6);
                VoxelShape p = regs.get(x);
                OracleCore.shape("face " + x + " " + di, () -> p.getFaceShape(dirs[di]));
            }
            for (int i = 0; i < 150; i++) {
                int x = any(), y = any(), di = rnd.nextInt(6), kind = rnd.nextInt(3);
                VoxelShape p = regs.get(x), q = regs.get(y);
                if (kind == 0) val("faceocc " + x + " " + y, () -> "BOOL " + Shapes.faceShapeOccludes(p, q));
                else if (kind == 1) val("mergedocc " + x + " " + y + " " + di, () -> "BOOL " + Shapes.mergedFaceOccludes(p, q, dirs[di]));
                else val("blockocc " + x + " " + y + " " + di, () -> "BOOL " + Shapes.blockOccludes(p, q, dirs[di]));
            }
        });
        section("closest", () -> {
            for (int i = 0; i < 80; i++) {
                int x = any();
                double a = d(), b = d(), c = d();
                VoxelShape p = regs.get(x);
                val("closest " + x + args(a, b, c), () -> {
                    Optional<Vec3> opt = p.closestPointTo(new Vec3(a, b, c));
                    return opt.isPresent() ? vec(opt.get()) : "EMPTYOPT";
                });
            }
        });
        section("movevec", () -> {
            for (int i = 0; i < 40; i++) {
                int x = any();
                double a = d(), b = d(), c = d();
                VoxelShape p = regs.get(x);
                OracleCore.shape("movevec " + x + args(a, b, c), () -> p.move(new Vec3(a, b, c)));
            }
        });
        section("rotate", () -> {
            for (int i = 0; i < 40; i++) {
                int x = any();
                VoxelShape p = regs.get(x);
                int kind = rnd.nextInt(3);
                String step = (kind == 0 ? "rothoriz " : kind == 1 ? "rotall " : "rothorizaxis ") + x;
                Map<?, VoxelShape> m;
                try {
                    m = kind == 0 ? Shapes.rotateHorizontal(p) : kind == 1 ? Shapes.rotateAll(p) : Shapes.rotateHorizontalAxis(p);
                } catch (Throwable t) {
                    out.append(step).append(" => THROW ").append(t.getClass().getName()).append(' ').append(t.getMessage()).append('\n');
                    continue;
                }
                out.append(step).append(" => MAP ").append(m.getClass().getName()).append(' ').append(m.size()).append('\n');
                for (Map.Entry<?, VoxelShape> e : m.entrySet()) {
                    VoxelShape s = e.getValue();
                    OracleCore.shape(step + " key " + e.getKey(), () -> s);
                }
            }
        });
        section("end", () -> out.append("REGS ").append(regs.size()).append('\n'));
        if (Boolean.getBoolean("oracle.creativecore")) creativecore();
        varargs(core);
        Fingerprint.run(out); // no-op unless -Doracle.fingerprint is set
    }

    /**
     * The varargs {@code Shapes.or(VoxelShape, VoxelShape...)} at its edges: no element, one, the
     * singletons anywhere in the list, a null first operand, a null element, a null array, long
     * lists. After everything else, with its own Random. Operands are the core program's registers
     * ({@code core} of them, what RouteReplay rebuilds), {@code EMPTY}, {@code BLOCK} or
     * {@code null}; {@code NULLARRAY} is a null array. Nothing is registered.
     */
    static void varargs(int core) {
        Random vr = new Random(20261222L);
        section("varargs-or", () -> {
            for (String first : new String[] {"EMPTY", "BLOCK", "null", "" + vr.nextInt(core), "" + vr.nextInt(core)}) {
                orx(first);
                orx(first, "EMPTY");
                orx(first, "BLOCK");
                orx(first, "null");
                orx(first, "EMPTY", "null");
                orx(first, "null", "EMPTY");
                orx(first, "EMPTY", "EMPTY", "EMPTY");
                orx(first, "NULLARRAY");
                String x = "" + vr.nextInt(core), y = "" + vr.nextInt(core);
                orx(first, x);
                orx(first, x, x);
                orx(first, x, "EMPTY", y);
                orx(first, "EMPTY", x, y);
                orx(first, x, y, "EMPTY");
                orx(first, x, "null", y);
                orx(first, x, "BLOCK", y);
            }
            for (int i = 0; i < 80; i++) {
                String[] rest = new String[vr.nextInt(i < 70 ? 6 : 24)];
                for (int k = 0; k < rest.length; k++) rest[k] = vr.nextInt(12) == 0 ? "EMPTY" : "" + vr.nextInt(core);
                orx("" + vr.nextInt(core), rest);
            }
        });
    }

    /** One varargs join; also says whether the call left the caller's array as it was. */
    static void orx(String first, String... rest) {
        val("orx " + first + (rest.length == 0 ? "" : " " + String.join(" ", rest)), () -> {
            VoxelShape[] array = rest.length == 1 && rest[0].equals("NULLARRAY") ? null : new VoxelShape[rest.length];
            for (int i = 0; array != null && i < rest.length; i++) array[i] = operand(rest[i]);
            VoxelShape[] before = array == null ? null : array.clone();
            VoxelShape s = Shapes.or(operand(first), array);
            return (s == null ? "NULL" : desc(s)) + (java.util.Arrays.equals(array, before) ? "" : " ARRAY-WRITTEN");
        });
    }

    static VoxelShape operand(String name) {
        return switch (name) {
            case "null" -> null;
            case "EMPTY" -> Shapes.empty();
            case "BLOCK" -> Shapes.block();
            default -> regs.get(Integer.parseInt(name));
        };
    }

    /**
     * creativecore 2.14.25's ShapesMixin injects (cancellable, HEAD) into Shapes.joinUnoptimized and
     * Shapes.joinIsNotEmpty, but only acts when an operand is creativecore's own BoxesVoxelShape. The
     * vanilla-built registers never are, so the main program cannot see that Mixin at all. This
     * section (only with -Doracle.creativecore=true, after everything else, its own Random) builds
     * BoxesVoxelShapes through creativecore's public factory, reflectively so the oracle still
     * compiles and runs without the mod, and joins them with each other and with vanilla registers.
     */
    static void creativecore() {
        Random cr = new Random(20261221L);
        String[] ops = OracleCore.OPS;
        List<Integer> cc = new ArrayList<>();
        section("creativecore-create", () -> {
            java.lang.reflect.Method create = Class.forName("team.creative.creativecore.common.util.math.box.BoxesVoxelShape",
                    true, Extras.class.getClassLoader()).getMethod("createVanilla", List.class);
            for (int i = 0; i < 24; i++) {
                List<AABB> bs = new ArrayList<>();
                int n = 1 + cr.nextInt(3);
                for (int k = 0; k < n; k++) {
                    double[] v = new double[6];
                    for (int a = 0; a < 3; a++) {
                        double p = cr.nextInt(17) / 16.0, q = cr.nextInt(17) / 16.0;
                        if (p == q) q = Math.min(1.0, p + 1 / 16.0);
                        v[a] = Math.min(p, q);
                        v[a + 3] = Math.max(p, q);
                    }
                    bs.add(new AABB(v[0], v[1], v[2], v[3], v[4], v[5]));
                }
                StringBuilder d = new StringBuilder("cc-create " + i);
                for (AABB b : bs) d.append(' ').append(aabb(b));
                int r = OracleCore.shape(d.toString(), () -> (VoxelShape) create.invoke(null, bs));
                if (r >= 0) cc.add(r);
            }
        });
        if (Boolean.getBoolean("oracle.ccdebug")) { // diagnosis only: prints the first failure's stack to stderr
            outer:
            for (int a = 0; a < cc.size(); a++) for (String o : ops) {
                try { Shapes.joinUnoptimized(regs.get(cc.get(a)), regs.get(a), OracleCore.op(o)); }
                catch (IllegalArgumentException e) { } catch (Throwable t) { System.err.println("ORACLE-CCDEBUG " + o); t.printStackTrace(); break outer; }
            }
        }
        section("creativecore-join", () -> {
            if (cc.isEmpty()) { // never in a real launch: the island counted every creation above
                out.append("SECTION creativecore-join COUNTED no operand\n");
                return;
            }
            for (int i = 0; i < 300; i++) {
                int x = cc.get(cr.nextInt(cc.size()));
                int y = cr.nextBoolean() ? cc.get(cr.nextInt(cc.size())) : cr.nextInt(regs.size());
                if (cr.nextBoolean()) { int t = x; x = y; y = t; }
                String op = ops[cr.nextInt(16)];
                VoxelShape p = regs.get(x), q = regs.get(y);
                int kind = cr.nextInt(3);
                if (kind == 0) val("ccjoin " + x + " " + y + " " + op, () -> desc(Shapes.join(p, q, OracleCore.op(op))));
                else if (kind == 1) val("ccjoinu " + x + " " + y + " " + op, () -> desc(Shapes.joinUnoptimized(p, q, OracleCore.op(op))));
                else val("ccjoinne " + x + " " + y + " " + op, () -> "BOOL " + Shapes.joinIsNotEmpty(p, q, OracleCore.op(op)));
            }
        });
    }
}
