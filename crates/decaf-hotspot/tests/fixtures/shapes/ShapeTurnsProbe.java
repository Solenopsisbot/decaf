package decaf.rt;

import com.lunazstudios.cobblefurnies.util.block.ConnectedCounterShapes;
import com.lunazstudios.cobblefurnies.util.block.ShapeUtil;
import java.io.IOException;
import java.lang.classfile.ClassFile;
import java.lang.classfile.ClassTransform;
import java.lang.classfile.Opcode;
import java.lang.classfile.instruction.ArrayStoreInstruction;
import java.lang.constant.ClassDesc;
import java.lang.constant.MethodTypeDesc;
import java.util.List;
import java.util.TreeMap;
import net.minecraft.core.Direction;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.phys.shapes.Shapes;
import net.minecraft.world.phys.shapes.VoxelShape;

/** Inspect, but never run, these initializers. */
public final class ShapeTurnsProbe {
    static double made;
    static VoxelShape other;
    static Direction way;
    static VoxelShape[] kept;

    // CobbleFurnies' own forms: one box, two joined, and several.
    static class One {
        static final VoxelShape NORTH = Block.box(0, 0, 6, 16, 16, 16);
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
        static final VoxelShape WEST = ShapeUtil.rotateShape(NORTH, Direction.WEST);
    }
    static class Joined {
        static final VoxelShape NORTH = Shapes.or(Block.box(0, 0, 6, 16, 16, 16), Block.box(1, 2, 3, 4, 5, 6));
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class Several {
        static final Object BEFORE = String.valueOf("a property");
        static final VoxelShape NORTH = Shapes.or(Block.box(0, 0, 6, 16, 16, 16),
                Block.box(1, 2, 3, 4, 5, 6), Block.box(2, 2, 3, 4, 5, 6), Block.box(3, 2, 3, 4, 5, 6));
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
        static final VoxelShape[] ALL = {NORTH, EAST};
    }

    // The sink's form: the shape goes to a constructor that turns it.
    static class Counter {
        static final VoxelShape NORTH = Shapes.or(Block.box(0, 11, 0, 16, 16, 16),
                Block.box(1, 2, 3, 4, 5, 6), Block.box(2, 2, 3, 4, 5, 6));
        static final ConnectedCounterShapes ALL = new ConnectedCounterShapes(NORTH);
    }
    static class CounterMade {
        static final VoxelShape NORTH = Block.box(0, 11, 0, 16, made, 16);
        static final ConnectedCounterShapes ALL = new ConnectedCounterShapes(NORTH);
    }
    /** One proved call does not prove the next. */
    static class CounterMixed {
        static final VoxelShape NORTH = Block.box(0, 11, 0, 16, 16, 16);
        static final ConnectedCounterShapes FIRST = new ConnectedCounterShapes(NORTH);
        static final ConnectedCounterShapes SECOND = new ConnectedCounterShapes(Block.box(0, 0, 0, 16, made, 16));
    }
    static class CounterOther {
        static final ConnectedCounterShapes ALL = new ConnectedCounterShapes(other);
    }
    static class CounterInMethod {
        static ConnectedCounterShapes literal() {
            return new ConnectedCounterShapes(Block.box(0, 11, 0, 16, 16, 16));
        }
    }
    /** Another class's {@code new} still ends the walk. */
    static class AfterNew {
        static final Object BEFORE = new Object();
        static final VoxelShape NORTH = Block.box(0, 0, 6, 16, 16, 16);
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }

    static class MadeSide {
        static final VoxelShape NORTH = Block.box(0, 0, 6, 16, made, 16);
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class MadeSecond {
        static final VoxelShape NORTH = Shapes.or(Block.box(0, 0, 6, 16, 16, 16), Block.box(1, 2, 3, 4, made, 6));
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class MadeElement {
        static final VoxelShape NORTH = Shapes.or(Block.box(0, 0, 6, 16, 16, 16),
                Block.box(1, 2, 3, 4, 5, 6), Block.box(2, 2, 3, 4, made, 6));
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class SharedArray {
        static final VoxelShape NORTH = Shapes.or(Block.box(0, 0, 6, 16, 16, 16),
                kept = new VoxelShape[] {Block.box(1, 2, 3, 4, 5, 6)});
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class OtherShape {
        static final VoxelShape NORTH = other;
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class OtherDirection {
        static final VoxelShape NORTH = Block.box(0, 0, 6, 16, 16, 16);
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, way);
    }
    static class OpenField {
        static VoxelShape north = Block.box(0, 0, 6, 16, 16, 16);
        static final VoxelShape EAST = ShapeUtil.rotateShape(north, Direction.EAST);
    }
    static class Chosen {
        static final VoxelShape NORTH = made == 0 ? Block.box(0, 0, 6, 16, 16, 16) : Block.box(0, 0, 6, 16, 8, 16);
        static final VoxelShape EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
    }
    static class ChosenCall {
        static final VoxelShape NORTH = Block.box(0, 0, 6, 16, 16, 16);
        static final VoxelShape EAST;
        static {
            if (made == 0) EAST = ShapeUtil.rotateShape(NORTH, Direction.EAST);
            else EAST = ShapeUtil.rotateShape(NORTH, Direction.WEST);
        }
    }
    static class TurnedTwice {
        static final VoxelShape EAST = ShapeUtil.rotateShape(
                ShapeUtil.rotateShape(other, Direction.EAST), Direction.EAST);
    }
    static class InMethod {
        static VoxelShape turn(VoxelShape shape) { return ShapeUtil.rotateShape(shape, Direction.EAST); }
        static VoxelShape literal() {
            return ShapeUtil.rotateShape(Block.box(0, 0, 6, 16, 16, 16), Direction.EAST);
        }
    }

    /** The marks {@code ModClassLoader} puts before a write, as the trace reads them. */
    static class Marks {
        double x;
        void fromVector3d() {}
        void store() { Bridge.vec3Written(); x = 1; }
        void call() { Bridge.vec3Written(); fromVector3d(); }
        Runnable reference() { Bridge.vec3Written(); return this::fromVector3d; }
        void nothing() { Bridge.vec3Written(); }
    }

    public static void verify() throws IOException {
        // Without --fabric-epoch-ladder there is no trace, whatever is asked.
        if (ShapeTurns.tracing()) throw new AssertionError("traced");
        proofs();
        if (ShapeTurns.traceRows().length != 0) throw new AssertionError("rows without a trace");
        ShapeTurns.traceStart();
        try {
            // The answers are the same with one.
            proofs();
            trace();
        } finally {
            ShapeTurns.traceRows();
        }
        if (ShapeTurns.tracing()) throw new AssertionError("still traced");
    }

    private static void trace() throws IOException {
        var turns = new ShapeTurns();
        for (String name : new String[] {"One", "Joined", "Several", "MadeSide", "MadeSecond", "MadeElement",
                "SharedArray", "OtherShape", "OtherDirection", "OpenField", "Chosen", "ChosenCall", "TurnedTwice",
                "InMethod", "Counter", "CounterMade", "CounterOther", "CounterInMethod", "AfterNew"}) {
            Class<?> type;
            try {
                type = Class.forName("decaf.rt.ShapeTurnsProbe$" + name, false, ShapeTurnsProbe.class.getClassLoader());
            } catch (ClassNotFoundException missing) {
                throw new AssertionError(missing);
            }
            try (var stream = ShapeTurnsProbe.class.getResourceAsStream("ShapeTurnsProbe$" + name + ".class")) {
                turns.record(type, ClassFile.of().parse(stream.readAllBytes()));
            }
        }
        try (var stream = ShapeTurnsProbe.class.getResourceAsStream("ShapeTurnsProbe$Marks.class")) {
            ShapeTurns.traceWrites(ClassFile.of().parse(stream.readAllBytes()));
        }
        var expected = List.of(
                "count\tproof\tasked\t1",
                "count\tcaller\tend\t14",
                "count\tcaller\tno_initializer\t2",
                "count\tcaller\tstopped_at_new_object\t1",
                "count\tcaller\tstopped_at_operator\t2",
                "count\trefused\tno_loader\t1",
                "count\tsite\tdirection_unknown\t1",
                "count\tsite\tproved\t5",
                "count\tsite\tshape_unknown\t10",
                "count\twrite\tadded_method_call\t1",
                "count\twrite\tadded_method_reference\t1",
                "count\twrite\tfield_store\t1",
                "count\twrite\tother\t1",
                "row\t0\tno_loader\t-\t-");
        var rows = List.of(ShapeTurns.traceRows());
        if (!rows.equals(expected)) throw new AssertionError(rows.toString());
    }

    private static void proofs() throws IOException {
        var expected = new TreeMap<String, Integer>();
        expected.put("One", 2);
        expected.put("Joined", 1);
        expected.put("Several", 1);
        expected.put("Counter", 1);
        expected.put("CounterMixed", 1);
        for (String none : new String[] {"MadeSide", "MadeSecond", "MadeElement", "SharedArray", "OtherShape",
                "OtherDirection", "OpenField", "Chosen", "ChosenCall", "TurnedTwice", "InMethod",
                "CounterMade", "CounterOther", "CounterInMethod", "AfterNew"}) {
            expected.put(none, 0);
        }
        var found = new TreeMap<String, Integer>();
        for (String name : expected.keySet()) {
            try (var stream = ShapeTurnsProbe.class.getResourceAsStream("ShapeTurnsProbe$" + name + ".class")) {
                var cf = ClassFile.of();
                var model = cf.parse(stream.readAllBytes());
                found.put(name, ShapeTurns.sites(model).size());
                // Repeat both the positive and negative cases after the sandbox's AASTORE rewrite.
                for (String owner : List.of("decaf.rt.Placeholders", "other.Placeholders")) {
                    var bytes = cf.transformClass(model, ClassTransform.transformingMethodBodies((code, element) -> {
                        if (element instanceof ArrayStoreInstruction store && store.opcode() == Opcode.AASTORE) {
                            code.invokestatic(ClassDesc.of(owner), "store",
                                    MethodTypeDesc.ofDescriptor("([Ljava/lang/Object;ILjava/lang/Object;)V"));
                        } else {
                            code.with(element);
                        }
                    }));
                    int count = ShapeTurns.sites(cf.parse(bytes)).size();
                    int want = (name.equals("Several") || name.equals("Counter")) && owner.equals("other.Placeholders") ? 0 : expected.get(name);
                    if (count != want) throw new AssertionError(name + " " + owner + " " + count);
                }
            }
        }
        if (!found.equals(expected)) throw new AssertionError(found.toString());
        // Outside a launch there is no call to prove.
        if (ShapeTurns.verified()) throw new AssertionError("no loader");
    }

    private ShapeTurnsProbe() {}
}
