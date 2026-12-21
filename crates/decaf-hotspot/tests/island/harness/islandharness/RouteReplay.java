package islandharness;

import decaf.rt.island.IslandCalls;
import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;

/**
 * I2: the island oracle ported onto the routing path. Replays the P9/S1 core program's pinned
 * lines (the {@code values.txt} of the launch key's expected directory, up to the first
 * {@code SECTION} line, then the {@code varargs-or} section, whose operands are the core
 * program's registers) through {@link IslandCalls}, the one door the bridge uses when
 * {@code voxel_shape_gate::shape_route} says Island, and renders each answer the way
 * {@code OracleCore} prints it. A line passes when it is identical to the pinned real-Fabric line
 * or when the route counted it ({@code COUNTED}); any other difference fails.
 *
 * <p>Operands cross the door exactly as the bridge sends them: doubles as boxes, island shapes as
 * slots, {@code BooleanOp} and {@code Direction$Axis} constants by name, the varargs array of
 * {@code orv} as an {@code Object[]} of slots (and nulls). Results come back as the
 * bridge gets them: a slot (identity interned, so {@code EMPTY}, {@code BLOCK} and {@code SAME k}
 * are slot comparisons), an {@code AABB}'s six doubles, a plain value. {@code forAllBoxes} goes
 * through {@link IslandCalls#boxes}, the bridge's replay path. Steps the bridge counts ({@code toString} of
 * an island object, a thrown exception) print {@code COUNTED}; a register whose step counted is a placeholder, and a step that uses one counts.
 *
 * <p>The class name and {@code toAabbs} a {@code NEW} line shows are read by this observer
 * directly from the island object (as OracleCore reads them in the real game); the bridge never
 * hands either to a mod (getClass of an island object is counted).
 */
final class RouteReplay {
    private RouteReplay() {}

    static final String SHAPES = "net/minecraft/world/phys/shapes/Shapes";
    static final String BLOCK = "net/minecraft/world/level/block/Block";
    static final String VS = "net/minecraft/world/phys/shapes/VoxelShape";
    static final String LVS = "L" + VS + ";";
    static final String OP = "Lnet/minecraft/world/phys/shapes/BooleanOp;";
    static final String AXIS = "net/minecraft/core/Direction$Axis";

    /** Register slots, -1 for a step that counted. */
    static final List<Integer> regs = new ArrayList<>();
    static int emptySlot = -2, blockSlot = -2;
    static int identical, counted, different, unanswered;
    static String first, firstUnanswered;
    /** Why steps counted, with how many. */
    static final java.util.Map<String, Integer> reasons = new java.util.TreeMap<>();

    /** Replays {@code expected} (values.txt lines); returns the replay's lines then one summary line. */
    static String run(List<String> expected) throws Exception {
        regs.clear();
        reasons.clear();
        identical = counted = different = unanswered = 0;
        first = firstUnanswered = null;
        // The singletons' slots (EMPTY / BLOCK are identity checks); -2 when the route counts them.
        try {
            emptySlot = slotOf(IslandCalls.call(SHAPES, "empty", "()" + LVS, IslandCalls.STATIC, -1, new Object[0]));
            blockSlot = slotOf(IslandCalls.call(SHAPES, "block", "()" + LVS, IslandCalls.STATIC, -1, new Object[0]));
        } catch (Counted c) {
            emptySlot = blockSlot = -2;
        }
        StringBuilder out = new StringBuilder();
        int lineNo = 0;
        boolean replayed = true;
        for (String want : expected) {
            lineNo++;
            if (want.startsWith("SECTION")) {
                replayed = want.equals("SECTION varargs-or");
                continue;
            }
            if (!replayed) continue;
            int arrow = want.indexOf(" => ");
            String step = want.substring(0, arrow), result = want.substring(arrow + 4);
            boolean registers = !step.startsWith("orx ") && (result.equals("EMPTY") || result.equals("BLOCK") || result.startsWith("SAME ")
                    || result.startsWith("NEW "));
            String got;
            try {
                got = step(step, registers);
            } catch (Counted c) {
                got = "COUNTED island (" + c.why + ")";
                reasons.merge(c.why, 1, Integer::sum);
                if (registers) regs.add(-1);
            }
            String line = step + " => " + got;
            out.append(line).append('\n');
            if (line.equals(want)) identical++;
            else if (got.startsWith("COUNTED ")) {
                counted++;
                // The real game answered it: only toString of an island object may count then.
                if (!result.startsWith("THROW ") && !step.startsWith("tostring ")) {
                    if (unanswered++ == 0) firstUnanswered = line;
                }
            }
            else {
                different++;
                if (first == null) first = "line " + lineNo + "\n  expected " + want + "\n  route    " + line;
            }
        }
        String verdict = different > 0 ? "DIFFERS" : identical > 0 ? "EXACT" : "ALL-COUNTED";
        out.append("ROUTE-REPLAY ").append(verdict).append(": ").append(identical).append(" identical, ").append(counted)
                .append(" counted, ").append(different).append(" different; empty slot ").append(emptySlot)
                .append(" block slot ").append(blockSlot).append('\n');
        // The door's own entry check: an island member that is no open entry (Mth.floor: an
        // island class, not an entry class) must count even when asked directly.
        Object[] probe = IslandCalls.call("net/minecraft/util/Mth", "floor", "(D)I", IslandCalls.STATIC, -1, new Object[] {0.5});
        out.append("ROUTE-PROBE not-an-entry Mth.floor => ").append((Integer) probe[0] == IslandCalls.COUNTED ? "COUNTED" : "ANSWERED " + probe[1]).append('\n');
        out.append("ROUTE-UNANSWERED ").append(unanswered).append(firstUnanswered == null ? "" : " " + firstUnanswered).append('\n');
        // An array only goes to an entry that does nothing but read it: lithium's setFaces keeps it.
        String setFaces = "([" + LVS + ")V";
        Object[] kept = IslandCalls.call("net/minecraft/world/phys/shapes/VoxelShape", "setFaces", setFaces, IslandCalls.VIRTUAL,
                Math.max(blockSlot, 0), new Object[] {new Object[] {Math.max(emptySlot, 0)}});
        out.append("ROUTE-PROBE array-kept VoxelShape.setFaces => ").append((Integer) kept[0] == IslandCalls.COUNTED ? "COUNTED " + kept[1] : "ANSWERED").append('\n');
        reasons.forEach((why, n) -> out.append("ROUTE-COUNTED ").append(n).append(' ').append(why).append('\n'));
        if (first != null) out.append("first difference at ").append(first).append('\n');
        return out.toString();
    }

    /** One step; registers its shape result when {@code registers}. Throws {@link Counted}. */
    static String step(String step, boolean registers) throws Exception {
        String[] t = step.split(" ");
        String op = t[0];
        switch (op) {
            case "empty": return shape(stat(SHAPES, "empty", "()" + LVS));
            case "block": return shape(stat(SHAPES, "block", "()" + LVS));
            case "box": return shape(stat(SHAPES, "box", "(DDDDDD)" + LVS, d(t, 1, 6)));
            case "create": return shape(stat(SHAPES, "create", "(DDDDDD)" + LVS, d(t, 1, 6)));
            case "blockbox": return shape(stat(BLOCK, "box", "(DDDDDD)" + LVS, d(t, 1, 6)));
            case "cube1": return shape(stat(BLOCK, "cube", "(D)" + LVS, d(t, 1, 1)));
            case "cube3": return shape(stat(BLOCK, "cube", "(DDD)" + LVS, d(t, 1, 3)));
            case "column3": return shape(stat(BLOCK, "column", "(DDD)" + LVS, d(t, 1, 3)));
            case "column4": return shape(stat(BLOCK, "column", "(DDDD)" + LVS, d(t, 1, 4)));
            case "or": return shape(stat(SHAPES, "or", "(" + LVS + LVS + ")" + LVS, reg(t[1]), reg(t[2])));
            case "join": return shape(stat(SHAPES, "join", "(" + LVS + LVS + OP + ")" + LVS, reg(t[1]), reg(t[2]),
                    "net/minecraft/world/phys/shapes/BooleanOp|" + t[3]));
            case "joinu": return shape(stat(SHAPES, "joinUnoptimized", "(" + LVS + LVS + OP + ")" + LVS, reg(t[1]), reg(t[2]),
                    "net/minecraft/world/phys/shapes/BooleanOp|" + t[3]));
            // Shapes.or(VoxelShape, VoxelShape...): the array crosses element by element.
            // "orx" (the edge cases) registers nothing.
            case "orv": return shape(union(t));
            case "orx": return render(union(t));
            case "optimize": return shape(virt(reg(t[1]), "optimize", "()" + LVS));
            case "move": {
                Object[] a = d(t, 2, 3);
                return shape(virt(reg(t[1]), "move", "(DDD)" + LVS, a));
            }
            case "rotate": {
                int x = reg(t[1]);
                double[] boxes = IslandCalls.boxes(x);
                if (boxes == null) throw new Counted("forAllBoxes counted");
                Object[] acc = stat(SHAPES, "empty", "()" + LVS);
                for (int i = 0; i < boxes.length; i += 6) {
                    double x1 = boxes[i], y1 = boxes[i + 1], z1 = boxes[i + 2], x2 = boxes[i + 3], y2 = boxes[i + 4], z2 = boxes[i + 5];
                    Object[] b = stat(SHAPES, "box", "(DDDDDD)" + LVS, 1 - z2, y1, x1, 1 - z1, y2, x2);
                    acc = stat(SHAPES, "or", "(" + LVS + LVS + ")" + LVS, slotOf(acc), slotOf(b));
                }
                return shape(acc);
            }
            case "isEmpty": return "BOOL " + value(virt(reg(t[1]), "isEmpty", "()Z"));
            case "min":
            case "max":
                return "DOUBLE " + h((Double) value(virt(reg(t[1]), op, "(L" + AXIS + ";)D", AXIS + "|" + "XYZ".charAt(Integer.parseInt(t[2])))));
            case "bounds": {
                Object[] r = virt(reg(t[1]), "bounds", "()Lnet/minecraft/world/phys/AABB;");
                if ((Integer) r[0] != IslandCalls.AABB) throw new Counted("bounds not an AABB");
                double[] b = (double[]) r[1];
                StringBuilder s = new StringBuilder("AABB");
                for (double v : b) s.append(' ').append(h(v));
                return s.toString();
            }
            // toString of an island object is counted by the host (ISLAND_OBJECT_METHODS).
            case "tostring": throw new Counted("toString of an island object");
            // "query x q": the real call threw; through the route a throw counts.
            case "query": {
                int x = reg(t[1]);
                int q = Integer.parseInt(t[2]);
                // A bounds call that answers where the real one threw prints its answer, so it differs.
                if (q == 3) return step("bounds " + t[1], false);
                throw new Counted("the real call threw");
            }
            default: throw new Counted("other");
        }
    }

    static Object[] stat(String owner, String name, String desc, Object... args) {
        return checked(IslandCalls.call(owner, name, desc, IslandCalls.STATIC, -1, args));
    }

    static Object[] virt(int receiver, String name, String desc, Object... args) {
        return checked(IslandCalls.call(VS, name, desc, IslandCalls.VIRTUAL, receiver, args));
    }

    static Object[] checked(Object[] r) {
        if ((Integer) r[0] == IslandCalls.COUNTED) {
            String why = String.valueOf(r[1]);
            throw new Counted(why.startsWith("island call threw") ? "island call threw" : why);
        }
        return r;
    }

    static Object value(Object[] r) {
        if ((Integer) r[0] != IslandCalls.VALUE) throw new Counted("not a plain value");
        return r[1];
    }

    static int slotOf(Object[] r) {
        if ((Integer) r[0] != IslandCalls.OBJECT) throw new Counted("not an island object");
        return (Integer) r[1];
    }

    static int reg(String index) {
        int s = regs.get(Integer.parseInt(index));
        if (s < 0) throw new Counted("operand from a counted step");
        return s;
    }

    /** {@code Shapes.or(first, rest...)}, as the bridge hands it over. */
    static Object[] union(String[] t) {
        Object[] rest = null;
        if (t.length != 3 || !t[2].equals("NULLARRAY")) {
            rest = new Object[t.length - 2];
            for (int i = 0; i < rest.length; i++) rest[i] = operand(t[i + 2]);
        }
        return stat(SHAPES, "or", "(" + LVS + "[" + LVS + ")" + LVS, operand(t[1]), rest);
    }

    /** A shape operand: a register, {@code null}, or a singleton by its call. */
    static Object operand(String name) {
        return switch (name) {
            case "null" -> null;
            case "EMPTY" -> slotOf(stat(SHAPES, "empty", "()" + LVS));
            case "BLOCK" -> slotOf(stat(SHAPES, "block", "()" + LVS));
            default -> reg(name);
        };
    }

    static Object[] d(String[] t, int from, int n) {
        Object[] a = new Object[n];
        for (int i = 0; i < n; i++) a[i] = Double.longBitsToDouble(Long.parseUnsignedLong(t[from + i], 16));
        return a;
    }

    /** OracleCore.shape's rendering of a shape result; registers it. */
    static String shape(Object[] r) throws Exception {
        String res = render(r);
        regs.add(slotOf(r));
        return res;
    }

    /** The same without registering it; a null answer is {@code NULL}. */
    static String render(Object[] r) throws Exception {
        if ((Integer) r[0] == IslandCalls.VALUE && r[1] == null) return "NULL";
        int s = slotOf(r);
        if (s == emptySlot) return "EMPTY";
        if (s == blockSlot) return "BLOCK";
        int same = regs.indexOf(s);
        return same >= 0 ? "SAME " + same : "NEW " + observe(s);
    }

    /** The class name, forAllBoxes (through the bridge's path) and toAabbs of island shape {@code slot}. */
    static String observe(int slot) throws Exception {
        Object shape = object(slot);
        double[] boxes = IslandCalls.boxes(slot);
        if (boxes == null) throw new Counted("forAllBoxes counted");
        StringBuilder b = new StringBuilder(shape.getClass().getName());
        for (int i = 0; i < boxes.length; i += 6) {
            b.append(' ').append(h(boxes[i])).append(',').append(h(boxes[i + 1])).append(',').append(h(boxes[i + 2]))
                    .append(',').append(h(boxes[i + 3])).append(',').append(h(boxes[i + 4])).append(',').append(h(boxes[i + 5]));
        }
        b.append(" |");
        List<?> aabbs = (List<?>) shape.getClass().getMethod("toAabbs").invoke(shape);
        for (Object x : aabbs) {
            Class<?> c = x.getClass();
            b.append(' ').append(h(c.getField("minX").getDouble(x))).append(',').append(h(c.getField("minY").getDouble(x)))
                    .append(',').append(h(c.getField("minZ").getDouble(x))).append(',').append(h(c.getField("maxX").getDouble(x)))
                    .append(',').append(h(c.getField("maxY").getDouble(x))).append(',').append(h(c.getField("maxZ").getDouble(x)));
        }
        return b.toString();
    }

    /** The island object in {@code slot}, read from IslandCalls' table (observer only). */
    static Object object(int slot) throws ReflectiveOperationException {
        Field f = IslandCalls.class.getDeclaredField("objects");
        f.setAccessible(true);
        return ((List<?>) f.get(null)).get(slot);
    }

    static String h(double v) {
        return Long.toHexString(Double.doubleToRawLongBits(v));
    }

    /** A step the route counted. */
    static final class Counted extends RuntimeException {
        final String why;

        Counted(String why) {
            super(why, null, false, false);
            this.why = why;
        }
    }
}
